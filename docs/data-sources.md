# Data sources

All network access lives in `src/data.rs`. Requests run on a background thread so the UI is never
blocked, with a 30 s timeout and a browser User-Agent (except FRED, see
[Federal Reserve](#federal-reserve-fred)).

- [Historical prices](#historical-prices)
- [Fund and plan factsheets](#fund-and-plan-factsheets)
- [Macro data and forecasts: ECB](#macro-data-and-forecasts-ecb)
- [Interest-rate outlook: ECB and Federal Reserve](#interest-rate-outlook-ecb-and-federal-reserve)
- [Cache of factsheets and rates](#cache-of-factsheets-and-rates)

## Historical prices

### 1. Financial Times Markets Data (primary source)

1. **Search by ISIN**

   ```
   GET https://markets.ft.com/data/searchapi/searchsecurities?query=<ISIN>
   ```

   Returns the security's listings (`symbol`, `xid`, `name`, `isPrimary`). The listing is chosen in
   this order:
   1. the EUR listing (`symbol` ends in `:EUR`);
   2. the primary listing;
   3. the first one.
2. **Daily series**

   ```
   POST https://markets.ft.com/data/chartapi/series
   {"days":20000,"dataPeriod":"Day","dataInterval":1,
    "elements":[{"Type":"price","Symbol":"<xid>"}], ...}
   ```

   Returns `Dates[]` and the Open/High/Low/Close series. The **close** is used. For funds it is the
   daily net asset value since launch.

It covers UCITS funds (Vanguard, Amundi, Fidelity, etc.) and ETFs listed on the main European
exchanges.

### Identifiers other than ISINs

`resolve_isin()` uses the same FT search to translate a **Morningstar code** (`0P0001CLDJ`), a ticker
or an ISIN with a wrong check digit into its ISIN. For example,
`0P0001CLDJ → IE00BYX5NF50` (Fidelity MSCI Japan Index Fund GBP P Acc (Hedged)). The ISIN is always what gets
stored.

### Spanish pension plans (DGS code)

Spanish pension plans have no ISIN; they are identified by the code assigned by the DGSFP, the
Spanish insurance and pension funds regulator (`N` + 4 digits). `fetch_dgs()` downloads the public
page `https://comparadorfondos.com/plans/<DGS>`, which embeds the full daily net asset value series in
its initial payload (Next.js data with escaped JSON):
`{"date":"2026-12-21T00:00:00.000Z","performance":27.32723,"performance_type":"DAILY",...}`.
The plan name (`"name":"…","identifier":"N5138"`) and the currency are extracted too.

- Example: `N5138` (Indexa Más Rentabilidad Acciones PP) returns 3,468 values since 2017-02-21.
- `data::dgs_code()` normalises the code: `n-21` → `N0021`.
- If the website changes its format, the download fails with a clear message and the cached data
  keeps being used.

### 2. justETF (fallback for ETFs)

```
GET https://www.justetf.com/api/etfs/<ISIN>/performance-chart?locale=es&currency=EUR&valuesType=MARKET_VALUE&reduceData=false&includeDividends=false
```

Only used if FT fails or returns no data. The series is already in EUR. Weekends, which justETF fills
by repeating the previous value, are removed.

### Cache

Every download is stored in the `securities` and `prices` tables. The app starts from the cache and
updates in the background, so offline it shows the last downloaded data.

### Limitations

- These endpoints are public but **not officially documented**: if FT or justETF change them, the
  download fails and the error is shown in the header. The code is isolated in `data.rs` so the
  source is easy to replace.
- Prices in currencies other than EUR are not converted.

## Fund and plan factsheets

`data::fetch_fund_info(id)` downloads a factsheet (`FundInfo`) for every tracked security: the
ISINs and DGS codes of the purchases, the target allocation and the recurring contributions. They
are only used by the report (section 5, *Fund and plan factsheets*).

### Funds and ETFs (ISIN): Financial Times / Morningstar

1. The same FT search as for prices picks the listing (EUR, primary, first).
2. **Summary page**: `https://markets.ft.com/data/funds/tearsheet/summary?s=<symbol>` (or the
   tearsheet URL returned by the search). The `<th>`/`<td>` pairs give the key facts: fund type,
   income treatment, Morningstar category, launch date, domicile, manager, fund and share-class
   size, ongoing charge, initial/exit charges, minimum investment, benchmark, replication method,
   total expense ratio… The **ongoing charge** (or TER) is also parsed as a number for the report's
   costs overview.
3. **Risk page**: the same URL with `/risk?` instead of `/summary?`. From the 1-, 3- and 5-year
   panels it reads the Morningstar **risk measures**: alpha, beta, information ratio, R², Sharpe
   ratio and standard deviation, together with the benchmark used and the *as of* date.

### Spanish pension plans (DGS code): comparadorfondos.com

The same page as for prices (`https://comparadorfondos.com/plans/<DGS>`) also contains the
register data of the plan: plan type, category, status, management company, depositary, approval
date, currency, minimum investment, management/depositary/subscription/redemption fees and the
date of the last NAV. Spanish register values are translated into English (e.g. *Renta variable
internacional* → *International equity*); unknown values are kept as published. No risk measures
are published for plans: the report shows only the ratios the app computes from the price history
(see [Fund ratios](calculations.md#fund-ratios-factsheets)).

## Macro data and forecasts: ECB

The [ECB Data Portal](https://data.ecb.europa.eu/) is the European Central Bank's official database,
with a free public SDMX API:

```
GET https://data-api.ecb.europa.eu/service/data/<flow>/<key>?format=csvdata&lastNObservations=1
```

| Data | Series | Use in the app |
|---|---|---|
| Deposit facility rate | `FM/D.U2.EUR.4F.KR.DFR.LEV` | Benchmark for deposits and for the return on cash |
| Expected HICP inflation next year (SPF) | `SPF/Q.U2.HICP.POINT.<year+1>.Q.AVG` | Informational |
| Long-term HICP inflation (SPF) | `SPF/Q.U2.HICP.POINT.LT.Q.AVG` | Converts the P50 result into today's euros |
| Long-term real GDP growth (SPF) | `SPF/Q.U2.RGDP.POINT.LT.Q.AVG` | Informational |

SPF is the *Survey of Professional Forecasters*, the ECB's quarterly survey of professional
forecasters. It is the reference consensus forecast for the euro area.

### Why are there no per-fund return forecasts?

There is no reliable public database of per-fund return forecasts: asset managers publish *capital
market assumptions* as PDFs, without an API. The app therefore combines:

- official ECB macro forecasts (rates and inflation);
- each fund's own statistics (historical CAGR and volatility);
- the option to set the expected return by hand.

The interest-rate outlook below (ECB staff projections and the Fed's FOMC projections) is shown in
the report for context; it does not change the Monte Carlo assumptions.

## Interest-rate outlook: ECB and Federal Reserve

`data::fetch_rates_outlook()` builds a `RatesOutlook` for report section 9, *Interest-rate outlook:
ECB and Federal Reserve*. Each source is optional: whatever fails is listed in the report's notes
(`errors`) and the rest is still shown.

### ECB key interest rates and staff projections

From the same ECB Data Portal API (`format=csvdata`):

| Data | Series | Notes |
|---|---|---|
| Key ECB interest rates | `FM/D.U2.EUR.4F.KR.DFR.LEV`, `FM/D.U2.EUR.4F.KR.MRR_FR.LEV`, `FM/D.U2.EUR.4F.KR.MLFR.LEV` | Deposit facility, main refinancing operations and marginal lending facility rates (last observation) |
| Eurosystem/ECB staff macroeconomic projections | `MPD/A.U2.STN+LTN+HIC+YER+URX.A+I+F.<exercises>.0000` | 3-month EURIBOR and 10-year yield (market-based technical assumptions), HICP inflation, real GDP growth and unemployment, annual averages |

The **MPD** dataset identifies each projection exercise by a code: `W` (March), `S` (June), `G`
(September) and `A` (December) followed by the two-digit year, e.g. `A26` = December 2026. The app
requests the exercises of the current and previous year in one call and keeps the most recent one
present in the answer, from the current year onwards.

### Federal Reserve (FRED)

The Federal Reserve data are downloaded as keyless CSV from FRED (Federal Reserve Bank of
St. Louis):

```
GET https://fred.stlouisfed.org/graph/fredgraph.csv?id=<SERIES>&cosd=<previous year>-01-01
```

| Series | Data |
|---|---|
| `DFEDTARL`, `DFEDTARU` | Lower and upper limit of the fed funds target range (latest value) |
| `FEDTARMD`, `FEDTARRL`, `FEDTARRH` | FOMC Summary of Economic Projections: median, lowest and highest projection of the fed funds rate at the end of each year (the “dot plot”) |
| `PCECTPIMD`, `GDPC1MD`, `UNRATEMD` | SEP medians for PCE inflation, real GDP growth and unemployment |
| `FEDTARMDLR` | Longer-run median of the fed funds rate |

FRED's CDN silently drops requests (they hang until the timeout) that carry a browser-like or bare
`name/version` User-Agent. These requests therefore use an **application User-Agent with a contact
URL**: `my-portfolio-analysis/<version> (+<repository URL>)`, with a 20 s timeout.

### Limitations

- EURIBOR and 10-year yields in the ECB projections are market assumptions, not a forecast of ECB
  decisions; the FOMC projections are the participants' views, not commitments.
- ECB Data Portal requests can be slow. If everything fails (e.g. offline), the previously cached
  outlook is kept.

## Cache of factsheets and rates

Factsheets and the rate outlook are downloaded by `refresh_factsheets()` on a separate background
task, so prices are not delayed, every time prices are refreshed (on start-up, with **Refresh** and
after switching database). They are stored as JSON in the `remote_cache` table of the database:

| Key | Content |
|---|---|
| `fundinfo:<ISIN or DGS>` | `FundInfo` of that security (with its download date) |
| `rates` | `RatesOutlook` (with its download date and the sources that failed) |

The cache is loaded on start-up, so reports can be generated offline with the last download. A
factsheet that fails to download keeps its previous copy, and the rate outlook is only replaced if at
least the ECB rates or the Fed target range were obtained.
