# Financial calculations

All formulas live in `src/calc.rs` and are covered by unit tests (`cargo test`).

## Fee of a manual purchase

`fee = round_to_cents(total_amount − units × price)`

The total amount is what was actually paid and is entered by hand. The cost of the purchase
(`units × price + fee`) therefore equals that amount.

## Positions by ISIN

For the purchases *i* of the same ISIN:

| Quantity | Formula |
|---|---|
| Units | `Σ sᵢ` |
| Invested | `Σ (sᵢ · pᵢ + feeᵢ)` |
| Average price | `Σ (sᵢ · pᵢ) / Σ sᵢ` (excluding fees) |
| Value | `Σ sᵢ · last_price` (if there is no price, the invested amount is used) |
| Accrued custody | `Σ sᵢ · pᵢ · custody% · daysᵢ / 365` |
| Profit | `value − invested − custody` |
| % | `profit / invested` |

`daysᵢ` is the number of days between the purchase and today.

## Portfolio total

- **Other costs** = `other_annual_costs · years since the first purchase`.
- **Profit before tax** = `Σ value − Σ invested − custody − other costs`.
- **Estimated income tax** = Spanish savings scale applied to that profit (if positive).
- **Net profit** = profit before tax − income tax.

### Spanish savings income tax scale (IRPF, in force since 2025)

In Spain, capital gains and other savings income are taxed under a separate progressive scale of the
personal income tax (*IRPF*). The app uses it to estimate the tax due if everything were sold today:

| Gain bracket | Rate |
|---|---|
| €0 – €6,000 | 19% |
| €6,000 – €50,000 | 21% |
| €50,000 – €200,000 | 23% |
| €200,000 – €300,000 | 27% |
| > €300,000 | 30% |

This is an estimate: it does not take into account offsetting losses, tax-free switches between
funds (which defer the tax in Spain) or FIFO lot matching. The estimate can be turned off in
**Fees & settings**.

## IRR (XIRR)

`Σ Fⱼ / (1 + r)^(tⱼ/365) = 0` is solved by bisection for `r ∈ (−99%, 1000%)`, where:

- purchases are negative cash flows on their dates;
- the current value net of custody (and of other costs, for the total) is a positive cash flow
  today.

At least 30 days between the first and the last cash flow are required.

## Return over a range (chart)

- Total: `P_end / P_start − 1`.
- Annualised (only for ≥ 1 year): `(P_end / P_start)^(1/years) − 1`.

The start of a range is the last close on or before `end_date − N months`.

## Deposits

With amount `A`, APY `t`, term `m` months, start date `d₀` and maturity `d₁ = d₀ + m months`:

| Quantity | Formula |
|---|---|
| Days | `D = d₁ − d₀` |
| Gross interest | `A · ((1 + t)^(D/365) − 1)` |
| Withholding | `gross · withholding%` |
| Net interest | `gross − withholding` |
| Total at maturity | `A + net` |
| Equivalent nominal rate | `(gross / A) · 365 / D` (single payment at maturity) |
| Accrued to date | `A · ((1 + t)^(min(today − d₀, D)/365) − 1)` |
| Current value | `A + accrued · (1 − withholding%)` |

The APY (*TAE* in Spain) already includes compounding, so the interest on a 12-month deposit is
exactly `A · t`. The withholding rate defaults to 19%, the Spanish withholding on savings income.

## Treasury

`Total = cash + Σ fund value + Σ deposit value`

A matured deposit counts at its net total at maturity; an active one at its current value.

## Split with rebalancing

Given the current values `Vᵢ` of the funds in the allocation, the percentages `wᵢ` (normalised to
100%) and a contribution `C`:

```
targetᵢ = (Σ Vⱼ + C) · wᵢ
needᵢ   = max(0, targetᵢ − Vᵢ)
contribᵢ = C · needᵢ / Σ needⱼ
```

Money therefore goes first to underweight funds and nothing ever needs to be sold. If the portfolio
is already exactly on target, the result equals the simple split (`C · wᵢ`).

### Pension plans' annual cap

Each target with a cap (DGS code; €1,500 by default, the limit for Spanish individual pension plans,
editable) has an annual room:

```
roomᵢ = capᵢ − Σ contributions to i in the calendar year (purchases of that plan)
```

If the rebalancing split assigns a plan more than its room, the plan gets exactly `roomᵢ` and the
remainder `C − roomᵢ` is split again with rebalancing among the other targets, with their
percentages renormalised. This repeats until no plan exceeds its room. If every target has a cap and
all are full, the remainder is left unassigned (cash). Implemented in `calc::split_core` and
`calc::capped_split`.

In the **upcoming contributions** calendar the calculation is chained: each simulated contribution
is added to the values and deducted from the room before the next one is calculated, at constant
prices. On 1 January the room goes back to the full cap.

## Automatic recording of recurring contributions

The plan dates are `start + k · frequency` (in months) up to today or the end date. For each pending
date (table `plan_runs`):

1. If the target is `PORTFOLIO`, the amount is split with rebalancing using the portfolio value on
   that date.
2. For each fund: `fee = min(amount, amount · % + fixed)`, price = that day's close (or the last one
   before it) and `units = (amount − fee) / price`.
3. The purchase is inserted with its `plan_id` and the date is marked as done.

If the price history does not reach that date yet, it is left pending until the next Refresh.

## Per-fund statistics

Over at most the last 10 years (at least 30 prices and 6 months are required):

- A monthly series is built from the last close of each month.
- **CAGR**: `(P_end / P_start)^(1/years) − 1`.
- **Annual volatility**: standard deviation of monthly log returns × √12.

Without enough data, CAGR = 5% and volatility = 15% are used.

## Monte Carlo simulation (Forecast)

Monthly simulation with 1,000 paths and a fixed seed, so results are reproducible.

For each fund with expected return `μ` (the CAGR or your manual value) and volatility `σ`:

```
σₘ = σ / √12
μₘ = ln(1 + μ) / 12 − σₘ² / 2
zᵢ = √ρ · z_market + √(1 − ρ) · εᵢ      (ρ = 0.8)
Vᵢ ← Vᵢ · exp(μₘ + σₘ · zᵢ) · (1 − custody% / 12) + (contributionᵢ − fee)
```

- **Cash**: grows at the *Cash return % per year* from the settings (0% by default), and
  `other_costs / 12` is deducted every month. Contributions to an ISIN without data, and whatever
  does not fit under the annual caps, also go to cash.
- **Deposits**: interpolated linearly up to their net value at maturity; afterwards they move to a
  separate cash bucket earning the same rate.
- **`PORTFOLIO` contributions**: every month and **on every path** they are split with the
  rebalancing-and-caps split against the simulated values at that moment, so the portfolio tends to
  keep the target percentages (e.g. 90/10) as it evolves. Each pension plan's annual room starts
  from what is left this year and resets every January.
- **Contributions to a specific plan**: at most its annual room; the excess goes to cash.
- **Two views**: *Everything* = funds + plans + deposits + cash from matured deposits + cash, with
  contributed capital = initial wealth + all contributions; *Everything except deposits and cash* =
  funds and plans only, with contributed capital = initial value of funds and plans + what is
  contributed to them (excluding what goes to cash because of the caps).
- **Per-fund detail** (report, section 10b): for each fund and plan, its value and the amount
  contributed are stored for every month and path, and its own P10/P50/P90 are calculated.
  “Contributed” is the median across paths, because rebalancing makes the split depend on how the
  funds evolve. Percentiles do not add up: the sum of the per-fund medians is not the median of the
  total.
- **Monthly results**: P10, P50 and P90 percentiles, the deterministic path at the expected return
  (*Expected value*) and the cumulative contributed capital (initial wealth + contributions).
- **P50 in today's €**: `P50 / (1 + ECB_long_term_inflation)^years`.
- **P50 net profit**: `(P50 − contributed) − income_tax(P50 − contributed)`.

### Limitations

- Past returns do not guarantee future ones. A 10-year CAGR can be optimistic or pessimistic
  depending on the cycle.
- The 0.8 correlation is a reasonable assumption for equity funds, but not for a mix of equities and
  bonds.
- Currencies, dividends of distributing share classes and rebalancing by selling are not modelled.
  The pension plans' cap is kept constant in the future (the one you set today).

## Fund ratios (factsheets)

`calc::fund_ratios(prices, risk_free)` computes, from each fund's or plan's own price history (at
least 20 prices), the ratios shown in section 5 of the report. The **risk-free rate** `r_f` is the
ECB deposit facility rate (0% if it has not been downloaded yet).

**Periods**: 1, 3, 5 and 10 years (each one only if the history covers it) and *Since inception*.
A period starts at the last price on or before `last_date − N years`. For each period:

| Ratio | Formula |
|---|---|
| Annualised return | `(P_end / P_start)^(1/years) − 1`; total return `P_end / P_start − 1` for periods under one year |
| Volatility | sample standard deviation of month-end returns `rₘ = Pₘ / Pₘ₋₁ − 1` × √12 (needs ≥ 3 monthly returns, otherwise 0) |
| Downside deviation | `√(Σ min(rₘ − r_f/12, 0)² / n) · √12` |
| Sharpe | `(annualised return − r_f) / volatility` |
| Sortino | `(annualised return − r_f) / downside deviation` |
| Maximum drawdown | `min(Pₜ / max(P₀…Pₜ) − 1)` over the daily prices of the period |

Month-end returns use the last close of each month (plus the first and the last price of the
period). Sharpe or Sortino is left empty when its denominator is zero.

Over the whole history:

- **Calendar-year returns** (at most the last 10 years, most recent first): last price of the year /
  last price of the previous year − 1. The current year is year-to-date (*YTD*); the first year only
  counts if the history starts before 15 January.
- **Best and worst month**, and **positive months** = share of month-end returns above 0.
- **Current drawdown** = `last_price / all-time high − 1`.

These ratios are calculated locally and can differ from the **published risk measures**
(Morningstar, via FT) shown next to them, which use their own period ends, risk-free rate and
benchmark (see [Data sources](data-sources.md#fund-and-plan-factsheets)).

## Report indicators

Calculated in `src/report/build.rs` using the same functions from `calc.rs`, so every format (PDF,
Word, HTML, Excel) shows the same figures:

| Indicator | Formula |
|---|---|
| Total wealth | value of funds + current value of deposits (net at maturity once matured) + cash |
| Overall IRR | XIRR with every purchase as a negative cash flow and the current value (minus custody) as the final cash flow |
| Income tax if redeemed today | Spanish savings scale on the positive unrealised profit |
| Real return | `(1 + r) / (1 + ECB expected inflation) − 1` |
| Maximum drawdown (5 years) | `min(priceₜ / max(price₀…ₜ) − 1)` |
| Effective number of holdings | `1 / Σ weightᵢ²` (inverse of the Herfindahl index) |
| Weighted volatility | `Σ volatilityᵢ · valueᵢ / Σ valueᵢ` (5-year volatility of each fund) |
| Portfolio evolution | `Σ units bought up to t × price(t)`, against cumulative invested capital; daily, or weekly if longer than 13 months |
| Median in today's euros | `P50 / (1 + inflation)^years` |
