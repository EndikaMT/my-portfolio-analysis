# User guide

- [First launch](#first-launch)
- [Sidebar](#sidebar)
- [Title bar: window, report, theme and Refresh](#title-bar-window-report-theme-and-refresh)
- [Report](#report)
- [Pension plans (DGS code)](#pension-plans-dgs-code)
- [Chart](#chart)
- [Portfolio](#portfolio)
- [Deposits](#deposits)
- [Treasury](#treasury)
- [Contributions & allocation](#contributions--allocation)
- [Forecast](#forecast)
- [Fees & settings](#fees--settings)
  - [Database file](#database-file)
- [Input formats](#input-formats)
- [Backups](#backups)
- [Upgrading from earlier versions](#upgrading-from-earlier-versions)
- [FAQ](#faq)

## First launch

1. Run the application (`cargo run --release` or the compiled binary).
2. `portfolio.db` is created in the application folder. Its exact path is shown in
   **Fees & settings → Database**, where you can also choose another file (see
   [Database file](#database-file)).
3. Set up your fees in **Fees & settings**. They default to 0, and the deposit withholding tax
   defaults to 19%.
4. Enter your available cash in **Treasury**.
5. Record your purchases in **Portfolio** and your deposits in **Deposits**.

## Sidebar

The sections of the app are listed in the **sidebar on the left**, each with its icon: Chart,
Portfolio, Deposits, Treasury, Contributions & allocation, Forecast and Fees & settings. Click one to
open it; the active section is highlighted.

The button at the top of the sidebar collapses it to **icons only** (hovering an icon shows the
section's name) and expands it again to **icon and name**. The app remembers whether it was
collapsed the next time you open it.

## Title bar: window, report, theme and Refresh

The application draws its own title bar, so it behaves the same on GNOME (Wayland), KDE, X11 and
Windows:

- **Move the window**: drag any empty area of the bar.
- **Minimise, maximise / restore and close**: the three buttons at the far right of the bar
  (– ☐ ✕; the close button turns red on hover). You can also double-click the bar to maximise.
- **Resize**: drag the edges or the corners.

Application buttons:

- **PDF report** is a split button:
  - click **PDF report** to generate the full report as a PDF (see [Report](#report)) and open it in
    your PDF viewer;
  - click the **arrow** next to it to open the **Generate report as** menu and pick **PDF (.pdf)**,
    **Word (.docx)**, **Web page (.html)** or **Excel workbook (.xlsx)**. The file opens in the
    default application for that format.

  While a report is being generated the button shows a spinner.
- **Sun / moon**: toggles between **light mode** and **dark mode** (tooltip “Switch to light mode” /
  “Switch to dark mode”). The choice is saved in the database. If you have never changed it, the
  system theme is used.
- The grey line next to the title shows the status: the last update, download errors or what has
  just been saved.
- **Refresh** downloads again:
  - the price history of every ISIN and DGS code used by the app (purchases, allocation and
    recurring contributions);
  - the ECB data;
  - the factsheet of each of those funds and plans, and the ECB and Federal Reserve interest-rate
    outlook (used only by the report).

  It then recalculates positions, profit, treasury and the forecast.
- A Refresh runs automatically when the app opens. Until it finishes, data from the local cache is
  shown, so the app also works offline. Factsheets and the rate outlook are cached in the database
  too, so reports can be generated offline with the last download.

## Report

The report is generated from the data currently on screen, so it is a good idea to press **Refresh**
first. It is saved as `reports/Portfolio-report-YYYY-MM-DD_HHMM.<ext>` (`Informe-cartera-…` in Spanish) in the application folder
(next to the executable, or the project root with `cargo run`) and opened automatically.

| Format | Menu entry | Good for |
|---|---|---|
| PDF | **PDF (.pdf)** (also the main button) | Reading and printing; A4 pages with vector charts |
| Word | **Word (.docx)** | Editing or annotating; headings appear in Word's navigation pane, charts are images |
| HTML | **Web page (.html)** | Any browser; a single file with a clickable table of contents, follows the system's dark mode and prints cleanly |
| Excel | **Excel workbook (.xlsx)** | Working with the numbers: a *Summary* sheet with the contents, one sheet per section with real numeric cells, native charts and a *Chart data* sheet |

All formats contain the same sections:

1. **Executive summary**: total wealth, invested amount, profit, return, IRR, fees, custody costs,
   estimated income tax and net profit, followed by a list of automatic **key points**:
   concentration, deviation from the target allocation, cash versus inflation, deposits about to
   mature, exposure to 20% and 35% market falls, costs and contributions.
2. **Treasury**: distribution bar and a table by fund, plan, deposit and cash.
3. **Performance by holding**, with a chart of the portfolio value against the capital invested.
4. **Historical performance of each fund**: 1 month, 6 months, 1 year, 3, 5 and 10 years
   (annualised), full history, volatility and maximum drawdown, with a 5-year comparison chart
   rebased to 100.
5. **Fund and plan factsheets**, for every fund, ETF and pension plan you track (holdings, target
   allocation and recurring contributions):
   - a **costs overview**: ongoing charge of each fund, the value you hold and what it costs you per
     year, and the weighted cost of the portfolio;
   - for each fund or plan, its **key facts** (fund type, category, launch date, domicile, size,
     charges, manager, benchmark… or, for pension plans, plan type, management company, depositary
     and fees), with source and download date;
   - **ratios calculated by the app** from the price history for 1, 3, 5 and 10 years and since
     inception: annualised return, volatility, Sharpe, Sortino and maximum drawdown (risk-free rate:
     the ECB deposit facility rate), plus calendar-year returns (the current year is YTD), best and
     worst month, share of positive months and current drawdown from the all-time high;
   - the **published risk measures** (Morningstar, via Financial Times) when available: alpha,
     beta, information ratio, R², Sharpe and standard deviation for 1, 3 and 5 years, with their
     benchmark and date.
6. **Purchase history**, with the result of each purchase.
7. **Deposits**: APY, equivalent nominal rate, gross and net interest, current value.
8. **Target allocation and recurring contributions**: current versus target allocation, scheduled
   contributions and how to split the next contribution.
9. **Interest-rate outlook: ECB and Federal Reserve**:
   - current policy rates: the ECB deposit facility, main refinancing and marginal lending rates,
     and the Fed funds target range;
   - the latest **ECB/Eurosystem staff macroeconomic projections** (3-month EURIBOR and 10-year
     yield assumptions, inflation, GDP growth and unemployment per year);
   - the **FOMC Summary of Economic Projections** (median and range of the fed funds rate at the end
     of each year, longer-run rate, PCE inflation, GDP growth and unemployment);
   - a chart of the expected path of short-term rates;
   - **What it means**: expected Fed cuts or hikes, the market path of EURIBOR against the current
     deposit rate, inflation against the ECB's 2% target, whether your *Cash return % per year*
     setting is realistic, and the renewal risk of each active deposit.
10. **Outlook and simulation**: ECB data, assumptions per fund, Monte Carlo chart and year-by-year
    table (P10/P50/P90, also in today's euros) for both “Everything” and “Everything except
    deposits and cash”.
    - **10b. Scenarios by fund and plan (excluding deposits and cash)**: a chart of the median
      value of each fund and plan, and a year-by-year table for each one (contributed, P10, P50,
      P90, mean and median in today's €), with the scheduled contributions already split according
      to the allocation.
11. **Methodology and disclaimer**, including the data sources.

The formulas are in [Financial calculations](calculations.md#fund-ratios-factsheets) and the
sources in [Data sources](data-sources.md#fund-and-plan-factsheets). If a factsheet or the rate
outlook has not been downloaded yet, the section says so: press **Refresh** and generate the report
again.

Reports created by the earlier Spanish version of the app are in `informes/` and are left untouched.

## Pension plans (DGS code)

Spanish pension plans (*planes de pensiones*) have no ISIN. Instead they are identified by a **DGS
code** assigned by the Spanish insurance and pension funds regulator (Dirección General de Seguros
y Fondos de Pensiones), for example `N5138`. You can use it in any field that asks for an ISIN:
Chart, Portfolio, allocation and recurring contributions.

- Valid formats: `N5138`, `n5138`, `N-5138`. `N21` is normalised to `N0021`.
- The daily net asset value is downloaded from comparadorfondos.com since the plan's inception.
- In Portfolio, units and price are the ones on your provider's statement, and the amount is the
  contribution you made.

## Chart

1. Type an ISIN (e.g. `IE00B03HCZ61`) or a DGS code (e.g. `N5138`) in **ISIN (fund / ETF) or DGS
   (pension plan)** and press **Show history** or Enter.
2. Next to the button there are shortcuts to the ISINs you already track.
3. The header shows the fund name, the ISIN, the currency, the source and the number of prices.
4. The range buttons (*All, 10 years, 5 years, 3 years, 2 years, 1 year, 6 months, 1 month*) show
   the return of each period in brackets.
5. The cards show:
   - **Last price** and its **Date**;
   - **Period return** and **Annualised** return (the latter only for periods of 1 year or more);
   - **Min / Max**.
6. **Hovering over the chart** shows the date, the price, the change since the start of the range
   and the base price. The horizontal reference line marks that base price. The line is green if the
   period is positive and red if it is negative.

> If the ISIN fails the check-digit validation, the app warns you but looks it up anyway.

## Portfolio

### Recording a purchase

The **Record purchase** section has these fields:

| Field | Example | Notes |
|---|---|---|
| ISIN / DGS | `IE00B4L5Y983` or `N5138` | Fund or ETF ISIN, pension plan DGS code, Morningstar code (`0P0001CLDJ`, translated to its ISIN) or an ISIN with spaces |
| Date | `2026-03-16` | `16/03/2026` (DD/MM/YYYY) also works. Cannot be in the future |
| Units | `25.375` | Decimals allowed |
| Price | `49.180` | Price per unit in the fund's currency |
| Total amount € | `1250.40` | **Required.** What was actually charged to your account |

The **fee is calculated automatically** as `total amount − units × price`, rounded to cents. A
preview is shown below the form as you type. If the amount is lower than units × price (with a
1-cent tolerance for rounding), the purchase is not saved and the reason is explained.

Press **Add purchase** or Enter in any field. A green notice summarises the purchase, or a red one
lists every error to fix. You can record as many purchases of the same ISIN as you like, with
different dates, units, prices and amounts. If the ISIN is new, the app downloads its price history
straight away.

### Indicators

- **Invested (incl. fees)**: sum of `units × price + fee` over all purchases.
- **Market value**: units × latest available price.
- **Gross capital gain**: value − invested.
- **Purchase fees**: sum of the fees of all purchases.
- **Custody + other fees (est.)**: estimate accrued since each purchase (see
  [calculations](calculations.md)).
- **Est. income tax if sold today**: Spanish savings income tax (IRPF) scale applied to the profit
  before tax. It can be turned off in [Fees & settings](#fees--settings).
- **Net profit**: capital gain − custody − other costs − income tax.
- **Annual IRR (XIRR)**: annualised return taking the date of each purchase into account.

The **Positions by ISIN / DGS** table shows, for each fund: units, average price, last price, amount
invested, value, profit, % and IRR.

The **Purchase history** table shows the origin of each purchase in the *Source* column: *Manual*, or
*Plan #N* if it was recorded by a recurring contribution. Each purchase can be deleted with
**Delete**.

## Deposits

### Simulator

1. In **Deposit simulator**, enter the **Amount €**, the **APY %** (annual percentage yield, the
   *TAE* quoted by Spanish banks) and the **Start date**.
2. Choose the **Term**: **1 to 11 months or 1 year**.
3. You will see:
   - the **Maturity** date;
   - **Gross interest**, **Withholding tax** and **Net interest**;
   - the **Total at maturity**;
   - the **Equivalent nominal rate** (the *TIN* in Spanish bank terms).
4. The **Comparison of all terms (same amount and APY)** table calculates all 12 terms at once with
   the same amount and APY. The selected term is highlighted.
5. The ECB deposit facility rate is shown as a reference.

### Saving a deposit

Enter a **Name / bank** (one is generated if you leave it empty) and press **Save deposit**. **My
deposits** shows the principal, APY, term, maturity, interest accrued to date, current value, net
amount at maturity and status (*Active* or *Matured*).

## Treasury

- **Available cash (current account / liquidity)**: what you hold in your current account. Type it
  in **Cash €** and press **Save**. The app does not change it when you record purchases or
  deposits; keep it up to date yourself.
- Cards:
  - **Total treasury balance** = cash + value of the funds + current value of the deposits (matured
    deposits count at their final net amount);
  - **Cash**, **Funds / ETFs** and **Deposits**, each with its weight;
  - **Scheduled contributions 12 m**: recurring contributions due over the next 12 months;
  - **Deposit maturities 12 m**: deposits maturing over the next 12 months.
- **Breakdown by ISIN / DGS** and **Breakdown by deposit**, with the weight of each item in the
  total.

## Contributions & allocation

### Target allocation

In **Portfolio target allocation**, add each fund with its **Target %**, for example:

| ISIN | Fund | % |
|---|---|---|
| `IE00B03HCZ61` | Vanguard Global Stock Index (MSCI World) | 90 |
| `IE00B3VVMM84` | Vanguard FTSE Emerging Markets | 10 |

The table shows the target % against the current % based on market value. If the percentages do not
add up to 100%, the app warns you and splits proportionally.

**Pension plans: annual cap.** When you add a DGS code to the allocation you can set its **Annual
cap € (DGS plans only)**. It defaults to €1,500, the 2026 contribution limit for Spanish individual
pension plans; employer and self-employed plans have higher limits. When the law changes, add the
plan again with the new cap: **Add / update** overwrites both the percentage and the cap. The table
shows, for the current calendar year, the cap, what has already been contributed (sum of that plan's
purchases in the year) and what is left. The cap resets every 1 January.

> **Keeping a pension plan outside the split (recommended).** If you do not want the plan to alter
> the split between your funds (e.g. 90% MSCI World / 10% Emerging Markets), add it to the
> allocation with **0%** and its cap (€1,500). At 0% it receives nothing from contributions to
> `PORTFOLIO` and is not part of the rebalancing. To contribute to it, schedule a **recurring
> contribution with its DGS code as the target** (e.g. `N5138`, €125 per month); it is recorded,
> and simulated, only up to the annual cap. In the table, the funds' “Current %” includes the plan's
> value; the split does not.

### Contribution simulator

In **Simulator: how to split a contribution?**, type the **Amount to contribute €**. For each fund
you will see:

- **Simple split**: amount × target %.
- **With rebalancing and caps**: takes into account **what you already hold in each fund**. Money
  goes first to the funds below their target, moving the portfolio towards the percentages without
  selling anything. A pension plan receives at most what is left of its annual cap, and the excess is
  split among the other funds according to their percentages. **This is the amount you should
  contribute to each fund.** If every target has a cap and all of them are full, the unassigned
  amount is shown.
- **% after contributing**: what the portfolio would look like afterwards.

### Recurring contributions

In **Scheduled recurring contributions**:

| Field | Notes |
|---|---|
| Target (ISIN, DGS or PORTFOLIO) | A specific ISIN or DGS code, or `PORTFOLIO` to split according to the target allocation with rebalancing |
| Amount € | Total amount of each contribution. No units or price are needed |
| Start / End (optional) | Without an end date the plan runs indefinitely |
| Frequency | Monthly, Bimonthly, Quarterly, Half-yearly or Yearly |
| Automatically record each due contribution as a purchase | If ticked, each due contribution is recorded as a purchase on its own |

Press **Schedule** to save it.

**Automatic recording.** When the app opens or you press Refresh, every contribution whose date has
passed and that has not yet been recorded becomes a purchase:

- price: that day's closing price, or the last one before it if it was a holiday;
- fee: according to the settings;
- units: `(amount − fee) / price`.

For `PORTFOLIO`, the amount is split with rebalancing based on the portfolio value on that date,
respecting the pension plans' annual cap. If the target is a pension plan itself, it is only
recorded up to its annual cap. If there is no price for that date yet, it is retried on the next
Refresh. If you enter a start date in the past, every contribution since then is filled in, which is
useful to simulate a plan that has already started.

**Upcoming contributions (12 months) and how to split them**: a calendar with the recommended split
for each date. It simulates how balances and annual caps evolve; the cap resets on 1 January.

Deleting a plan does **not** delete the purchases it has already recorded; you can delete them one by
one in Portfolio.

## Forecast

1. **Official forecasts — European Central Bank (ECB Data Portal)**:
   - **ECB deposit facility rate**;
   - **Expected inflation next year (SPF)** and **Long-term inflation (SPF)** (Survey of
     Professional Forecasters);
   - **Long-term real GDP growth (SPF)**.
2. **Horizon**: 1, 3, 5, 10, 15, 20 or 30 years.
3. **Expected annual return % (empty = 10-year historical)**: leave it empty to use each fund's
   historical return (CAGR over at most the last 10 years) or enter a % for all funds. Press Enter or
   **Recalculate**.
4. **Show**: choose what the cards, the chart and the yearly table display:
   - **Everything (funds, plans, deposits and cash)**;
   - **Everything except deposits and cash (funds and plans only)**: to follow how your invested
     money evolves. In this view the contributed capital is what goes into funds and plans; whatever
     does not fit under the pension plans' annual cap stays as cash and is not counted.

   The report includes both views and puts the selected one first.
5. **Cards**:
   - **Initial capital + contributions by** the end of the horizon;
   - **Pessimistic scenario (P10)**, **Central scenario (P50)** and **Optimistic scenario (P90)**;
   - **P50 in today's € (ECB inflation)**, discounted with the ECB long-term inflation;
   - **P50 net profit after income tax**.
6. **Chart**: P90/P50/P10 bands and the contributed-capital line. Hovering shows the values for each
   month.
7. **Forecast yearly evolution** and **Assumptions per fund**: historical CAGR, volatility and the
   return actually used.

The simulation includes:

- the current funds and plans, with their return and volatility;
- **scheduled contributions, split month by month according to your target allocation**. For
  example, €1,000/month to `PORTFOLIO` with 90% MSCI World and 10% Emerging Markets is split in each
  scenario with rebalancing against the simulated values at that moment. If a fund falls behind, it
  receives more that month, just as you would do with the simulator;
- the pension plans' annual cap, which resets every year; whatever does not fit stays as cash;
- deposits, which grow to their net value at maturity and then become cash;
- cash, which earns the **Cash return % per year** set in “Fees & settings” (0% by default);
- purchase fees, custody fees and other costs.

## Fees & settings

### Language

The **Language / Idioma** section at the top switches between **English** and **Español**. The
change is immediate (no restart) and applies to the whole interface and to every report generated
afterwards, in all four formats. It also changes how numbers and dates are shown:

| Language | Amounts | Percentages | Dates | Report file name |
|---|---|---|---|---|
| English | `€1,234.56` | `12.34%` | `2026-03-16` | `Portfolio-report-…` |
| Español | `1.234,56 €` | `12,34 %` | `16/03/2026` | `Informe-cartera-…` |

The choice is saved in the database (`language` setting). Until you choose one, the app follows the
operating system's language (Spanish if it is Spanish, English otherwise). Input fields accept both
number and date formats whatever the language.

### Simulated fees and costs

The **Simulated fees and costs** section:

| Setting | Effect |
|---|---|
| Purchase fee % | Used for automatically recorded recurring contributions and for the forecast. For manual purchases the fee is derived from the amount paid |
| Fixed fee per purchase € | Added to the previous one |
| Annual custody fee % | Accrues daily on the cost of each purchase and is deducted from profit |
| Other annual costs € | Prorated from the first purchase and deducted from profit |
| Deposit withholding tax % | 19% by default (the Spanish withholding rate on savings income) |
| Cash return % per year | What your account pays (0 if it pays no interest). The forecast applies it to cash and to the money from matured deposits |
| Estimate Spanish savings tax (IRPF) on capital gains | Turns the capital-gains tax estimate on or off (Spanish savings scale, 19%–30%) |

Press **Save settings** to apply them.

Funds' ongoing charges (TER) are **already included** in their net asset value; do not add them.
The report's factsheet section shows each fund's ongoing charge and what it costs you per year.

### Database file

The **Database** section shows the SQLite database in use (**SQLite database in use: …**) and
whether it is the default location (next to the application) or a file you chose. You can:

- **Open database…**: use an existing `.db` file, for example one kept in a synced folder or a copy
  of another installation. Files that are not databases of this app (other SQLite files or any
  other file) are rejected and the current
  database stays open.
- **New database…**: choose a folder and a name (`portfolio.db` by default) to start with an empty
  database, e.g. to try the app with sample data or to keep a second portfolio.
- **Back to the default location**: only shown when you are using a chosen file; reopens
  `portfolio.db` next to the application.

After switching, everything is reloaded from the new file (purchases, deposits, contributions,
allocation, settings and cached prices) and a Refresh starts. Your choice is remembered in
`my-portfolio-analysis.conf` next to the application, so the same file is opened next time. If that
file has been moved or deleted, or cannot be opened, the app falls back to the default location. The
`MPA_DB` environment variable, if set, always takes precedence (see
[Building](building.md#environment-variables)).

Switching databases **does not copy or delete anything**: the previous file stays where it is.
Close the app before copying a database file elsewhere. Reports are always saved in the `reports/`
folder of the application folder, whichever database is open.

## Input formats

- **Numbers**: `1234.56`, `1,234.56`, `1234,56` and `1.234,56` are all valid. A single comma with no
  dot is read as a decimal comma. The `€` and `%` symbols are ignored.
- **Dates**: `YYYY-MM-DD` (as displayed), `DD/MM/YYYY` or `DD-MM-YYYY`.
- **Display**: in English amounts are shown as `€1,234.56`, percentages as `12.34%` and dates as
  `YYYY-MM-DD`; in Spanish as `1.234,56 €`, `12,34 %` and `DD/MM/YYYY` (see [Language](#language)).

## Backups

All your data is in `portfolio.db` (or the file shown in **Fees & settings → Database**). To back it
up, close the app and copy the file. If `portfolio.db-wal` and `portfolio.db-shm` exist, copy them
too. Downloaded prices, factsheets and the rate outlook are in the same file; they are only a cache
and are downloaded again on the next Refresh.

## Upgrading from earlier versions

- **From “Fondos Tracker”**: the first launch copies `fondos.db` to `portfolio.db`. The old file is
  kept as a backup; you can delete it once you have checked that everything is fine.
- **From the Spanish version of this app**: the whole-portfolio contribution target `CARTERA` is now
  `PORTFOLIO`. Existing recurring contributions are migrated automatically when the database is
  opened. New reports are saved in `reports/`; earlier reports in `informes/` are not moved or
  deleted.
- **From versions with a PDF-only report**: the **PDF report** button still creates a PDF; the
  other formats are in its arrow menu. Report sections have been renumbered: factsheets are now
  section 5 and the interest-rate outlook section 9, so the outlook and simulation is section 10
  (10b for scenarios by fund and plan) and the methodology section 11. Factsheets and the rate
  outlook appear after the first Refresh.

## FAQ

**Where are my reports?** In the `reports/` folder of the application folder (next to the
executable, or the project root when you use `cargo run`), named
`Portfolio-report-YYYY-MM-DD_HHMM` with the extension of the chosen format.

**Why do the Sharpe ratios in a factsheet differ?** The *ratios calculated by the app* use the
fund's own price history up to the last price and the ECB deposit facility rate as the risk-free
rate. The *published risk measures* come from Morningstar, with their own end date, risk-free rate
and benchmark. See [Fund ratios](calculations.md#fund-ratios-factsheets).

**I have the Morningstar code (`0P…`) rather than the ISIN.** Type it as is in Portfolio, Chart, the
allocation or recurring contributions: the app translates it to the ISIN.

**I have a Spanish pension plan.** Use its DGS code (`N` + 4 digits, e.g. `N5138`); you will find it
on the plan's fact sheet or on your provider's statement.

**An ISIN cannot be found.** The lookup uses Financial Times and, for ETFs, also justETF. Some
uncommon funds or recently launched share classes may be missing. The error message appears in the
title bar and in the red notice.

**The fund is quoted in USD or GBP.** If FT has a EUR listing, that one is used; otherwise the first
available listing. Amounts are shown in that currency without conversion.

**Why is the last price one or two days old?** Funds publish their net asset value with a delay, and
FT shows it as soon as it is available.
