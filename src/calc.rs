//! Financial calculations: positions, deposits, plans, allocation split and projection.

use crate::db::{Allocation, Deposit, Plan, Purchase, Settings};
use chrono::{Datelike, Months, NaiveDate};
use std::collections::BTreeMap;

pub fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

pub fn add_months(d: NaiveDate, m: u32) -> NaiveDate {
    d.checked_add_months(Months::new(m)).unwrap_or(d)
}

/// Last known close on or before `date`.
pub fn price_at(prices: &[(NaiveDate, f64)], date: NaiveDate) -> Option<f64> {
    let idx = prices.partition_point(|p| p.0 <= date);
    if idx == 0 { None } else { Some(prices[idx - 1].1) }
}

pub fn last_price(prices: &[(NaiveDate, f64)]) -> Option<(NaiveDate, f64)> {
    prices.last().copied()
}

// ------------------------------------------------------------------ ranges
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Range {
    All,
    Y10,
    Y5,
    Y3,
    Y2,
    Y1,
    M6,
    M1,
}

impl Range {
    pub const ALL: [Range; 8] = [
        Range::All,
        Range::Y10,
        Range::Y5,
        Range::Y3,
        Range::Y2,
        Range::Y1,
        Range::M6,
        Range::M1,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Range::All => t!("All", "Todo"),
            Range::Y10 => t!("10 years", "10 años"),
            Range::Y5 => t!("5 years", "5 años"),
            Range::Y3 => t!("3 years", "3 años"),
            Range::Y2 => t!("2 years", "2 años"),
            Range::Y1 => t!("1 year", "1 año"),
            Range::M6 => t!("6 months", "6 meses"),
            Range::M1 => t!("1 month", "1 mes"),
        }
    }
    pub fn months(self) -> Option<u32> {
        match self {
            Range::All => None,
            Range::Y10 => Some(120),
            Range::Y5 => Some(60),
            Range::Y3 => Some(36),
            Range::Y2 => Some(24),
            Range::Y1 => Some(12),
            Range::M6 => Some(6),
            Range::M1 => Some(1),
        }
    }
    pub fn slice(self, prices: &[(NaiveDate, f64)]) -> &[(NaiveDate, f64)] {
        let Some(last) = prices.last() else { return prices };
        match self.months() {
            None => prices,
            Some(m) => {
                let from = last.0.checked_sub_months(Months::new(m)).unwrap_or(last.0);
                // include the last point before `from` as the base
                let idx = prices.partition_point(|p| p.0 < from);
                &prices[idx.saturating_sub(1)..]
            }
        }
    }
}

/// Reduces the series to at most `max` points, keeping the first and last.
pub fn downsample(prices: &[(NaiveDate, f64)], max: usize) -> Vec<(NaiveDate, f64)> {
    if prices.len() <= max || max < 2 {
        return prices.to_vec();
    }
    let step = (prices.len() - 1) as f64 / (max - 1) as f64;
    (0..max)
        .map(|i| prices[((i as f64 * step).round() as usize).min(prices.len() - 1)])
        .collect()
}

/// Total and annualised return of a slice.
pub fn range_return(slice: &[(NaiveDate, f64)]) -> Option<(f64, Option<f64>)> {
    let (a, b) = (slice.first()?, slice.last()?);
    if a.1 <= 0.0 {
        return None;
    }
    let total = b.1 / a.1 - 1.0;
    let years = (b.0 - a.0).num_days() as f64 / 365.25;
    let ann = (years >= 1.0).then(|| (b.1 / a.1).powf(1.0 / years) - 1.0);
    Some((total, ann))
}

// ------------------------------------------------------------------ stats
#[derive(Clone, Copy, Debug)]
pub struct FundStats {
    /// Compound annual growth rate (CAGR)
    pub cagr: f64,
    /// Annualised volatility (std. dev. of monthly log returns)
    pub vol: f64,
    pub years: f64,
}

/// Statistics over the last `max_years` (or the whole history if shorter).
pub fn fund_stats(prices: &[(NaiveDate, f64)], max_years: u32) -> Option<FundStats> {
    let last = prices.last()?;
    let from = last.0.checked_sub_months(Months::new(max_years * 12))?;
    let idx = prices.partition_point(|p| p.0 < from);
    let s = &prices[idx..];
    if s.len() < 30 {
        return None;
    }
    // monthly series (last close of each month)
    let mut monthly: Vec<f64> = Vec::new();
    let mut cur = (s[0].0.year(), s[0].0.month());
    let mut last_val = s[0].1;
    monthly.push(s[0].1);
    for p in s.iter().skip(1) {
        let k = (p.0.year(), p.0.month());
        if k != cur {
            monthly.push(last_val);
            cur = k;
        }
        last_val = p.1;
    }
    monthly.push(last_val);
    let rets: Vec<f64> = monthly.windows(2).map(|w| (w[1] / w[0]).ln()).collect();
    if rets.len() < 6 {
        return None;
    }
    let mean = rets.iter().sum::<f64>() / rets.len() as f64;
    let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (rets.len() - 1) as f64;
    let years = (s.last()?.0 - s[0].0).num_days() as f64 / 365.25;
    let cagr = (s.last()?.1 / s[0].1).powf(1.0 / years.max(0.1)) - 1.0;
    Some(FundStats { cagr, vol: var.sqrt() * 12f64.sqrt(), years })
}

// ------------------------------------------------------------- fund ratios

/// Risk/return ratios over one period, computed from the price history.
#[derive(Clone, Debug, PartialEq)]
pub struct PeriodRatios {
    /// "1 year", "3 years", "5 years", "10 years", "Since inception" (in the current language)
    pub label: String,
    pub years: f64,
    /// Annualised return (CAGR); total return for periods under one year
    pub annual_return: f64,
    /// Annualised volatility of monthly returns
    pub volatility: f64,
    /// (annual return − risk-free) / volatility
    pub sharpe: Option<f64>,
    /// (annual return − risk-free) / downside deviation
    pub sortino: Option<f64>,
    /// Largest peak-to-trough fall within the period (negative)
    pub max_drawdown: f64,
}

/// Ratios of a fund computed locally from its price history.
#[derive(Clone, Debug, Default)]
pub struct FundRatios {
    pub periods: Vec<PeriodRatios>,
    /// Calendar-year returns, most recent first; the current year is year-to-date.
    pub calendar: Vec<(i32, f64)>,
    pub best_month: Option<(NaiveDate, f64)>,
    pub worst_month: Option<(NaiveDate, f64)>,
    /// Share of months with a positive return
    pub positive_months: Option<f64>,
    /// Fall from the all-time high to the last price (≤ 0)
    pub current_drawdown: Option<f64>,
    pub first_date: Option<NaiveDate>,
    pub last: Option<(NaiveDate, f64)>,
    /// Risk-free rate used for Sharpe/Sortino (annual, e.g. 0.0275)
    pub risk_free: f64,
}

/// Month-end closes: (last trading date of the month, close), plus the first price.
fn month_ends(prices: &[(NaiveDate, f64)]) -> Vec<(NaiveDate, f64)> {
    let mut out: Vec<(NaiveDate, f64)> = Vec::new();
    if let Some(f) = prices.first() {
        out.push(*f);
    }
    for w in prices.windows(2) {
        if (w[0].0.year(), w[0].0.month()) != (w[1].0.year(), w[1].0.month()) && out.last().map(|l| l.0) != Some(w[0].0) {
            out.push(w[0]);
        }
    }
    if let Some(l) = prices.last() {
        if out.last().map(|x| x.0) != Some(l.0) {
            out.push(*l);
        }
    }
    out
}

fn drawdown(prices: &[(NaiveDate, f64)]) -> f64 {
    let mut peak = f64::MIN;
    let mut mdd: f64 = 0.0;
    for &(_, p) in prices {
        peak = peak.max(p);
        if peak > 0.0 {
            mdd = mdd.min(p / peak - 1.0);
        }
    }
    mdd
}

/// Computes per-period ratios, calendar-year returns and monthly statistics.
/// `risk_free` is the annual risk-free rate (the ECB deposit facility rate is used).
pub fn fund_ratios(prices: &[(NaiveDate, f64)], risk_free: f64) -> Option<FundRatios> {
    let (first, last) = (*prices.first()?, *prices.last()?);
    if prices.len() < 20 {
        return None;
    }
    let mut out = FundRatios { first_date: Some(first.0), last: Some(last), risk_free, ..Default::default() };
    let total_years = (last.0 - first.0).num_days() as f64 / 365.25;
    let mut specs: Vec<(String, Option<u32>)> = vec![];
    let periods = [
        (t!("1 year", "1 año"), 1u32),
        (t!("3 years", "3 años"), 3),
        (t!("5 years", "5 años"), 5),
        (t!("10 years", "10 años"), 10),
    ];
    for (label, y) in periods {
        if total_years >= y as f64 - 0.02 {
            specs.push((label.into(), Some(y)));
        }
    }
    specs.push((t!("Since inception", "Desde el inicio").into(), None));
    for (label, y) in specs {
        let from = match y {
            Some(y) => last.0.checked_sub_months(Months::new(y * 12))?,
            None => first.0,
        };
        let idx = prices.partition_point(|p| p.0 < from).min(prices.len() - 1);
        // start from the last price on or before `from` when available
        let idx = if idx > 0 && prices[idx].0 > from { idx - 1 } else { idx };
        let s = &prices[idx..];
        if s.len() < 2 {
            continue;
        }
        let years = ((s[s.len() - 1].0 - s[0].0).num_days() as f64 / 365.25).max(1.0 / 365.0);
        let growth = s[s.len() - 1].1 / s[0].1;
        let annual_return = if years >= 1.0 { growth.powf(1.0 / years) - 1.0 } else { growth - 1.0 };
        let me = month_ends(s);
        let rets: Vec<f64> = me.windows(2).map(|w| w[1].1 / w[0].1 - 1.0).collect();
        let (volatility, downside) = if rets.len() >= 3 {
            let mean = rets.iter().sum::<f64>() / rets.len() as f64;
            let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (rets.len() - 1) as f64;
            let mar = risk_free / 12.0;
            let dvar = rets.iter().map(|r| (r - mar).min(0.0).powi(2)).sum::<f64>() / rets.len() as f64;
            (var.sqrt() * 12f64.sqrt(), dvar.sqrt() * 12f64.sqrt())
        } else {
            (0.0, 0.0)
        };
        let excess = annual_return - risk_free;
        out.periods.push(PeriodRatios {
            label,
            years,
            annual_return,
            volatility,
            sharpe: (volatility > 1e-9).then(|| excess / volatility),
            sortino: (downside > 1e-9).then(|| excess / downside),
            max_drawdown: drawdown(s),
        });
    }
    // calendar years (the current one is YTD), most recent first, max. 10
    let mut year = last.0.year();
    while year >= first.0.year() && out.calendar.len() < 10 {
        let start_idx = prices.partition_point(|p| p.0.year() < year);
        let end_idx = prices.partition_point(|p| p.0.year() <= year);
        if end_idx == 0 || start_idx >= prices.len() {
            break;
        }
        let base = if start_idx > 0 { prices[start_idx - 1].1 } else { prices[start_idx].1 };
        let end = prices[end_idx - 1].1;
        // a partial first year only counts if the history starts in early January
        if start_idx > 0 || prices[start_idx].0 < NaiveDate::from_ymd_opt(year, 1, 15)? {
            out.calendar.push((year, end / base - 1.0));
        }
        year -= 1;
    }
    let me = month_ends(prices);
    let monthly: Vec<(NaiveDate, f64)> = me.windows(2).map(|w| (w[1].0, w[1].1 / w[0].1 - 1.0)).collect();
    if !monthly.is_empty() {
        out.best_month = monthly.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1));
        out.worst_month = monthly.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1));
        out.positive_months = Some(monthly.iter().filter(|m| m.1 > 0.0).count() as f64 / monthly.len() as f64);
    }
    let ath = prices.iter().map(|p| p.1).fold(f64::MIN, f64::max);
    out.current_drawdown = (ath > 0.0).then(|| last.1 / ath - 1.0);
    Some(out)
}

// ---------------------------------------------------------------------- tax
/// Spanish personal income tax on savings income (IRPF savings base, brackets in force since 2025).
pub fn spanish_savings_tax(gain: f64) -> f64 {
    if gain <= 0.0 {
        return 0.0;
    }
    let brackets = [
        (6_000.0, 0.19),
        (50_000.0, 0.21),
        (200_000.0, 0.23),
        (300_000.0, 0.27),
        (f64::INFINITY, 0.30),
    ];
    let mut tax = 0.0;
    let mut prev = 0.0;
    for (limit, rate) in brackets {
        if gain > prev {
            tax += (gain.min(limit) - prev) * rate;
        }
        prev = limit;
    }
    tax
}

pub fn buy_fee(s: &Settings, amount: f64) -> f64 {
    amount * s.buy_fee_pct / 100.0 + s.buy_fee_fixed
}

// ---------------------------------------------------------------- positions
#[derive(Clone, Debug)]
pub struct Position {
    pub isin: String,
    pub name: String,
    pub shares: f64,
    /// Total cost (shares × price + purchase fees)
    pub invested: f64,
    pub buy_fees: f64,
    pub avg_price: f64,
    pub last_price: Option<f64>,
    pub last_date: Option<NaiveDate>,
    pub value: f64,
    /// Estimated custody fee accrued since each purchase
    pub custody_accrued: f64,
    pub pnl: f64,
    pub pnl_pct: f64,
    pub xirr: Option<f64>,
}

pub fn positions(
    purchases: &[Purchase],
    prices: &BTreeMap<String, Vec<(NaiveDate, f64)>>,
    names: &BTreeMap<String, String>,
    s: &Settings,
) -> Vec<Position> {
    let mut by: BTreeMap<String, Vec<&Purchase>> = BTreeMap::new();
    for p in purchases {
        by.entry(p.isin.clone()).or_default().push(p);
    }
    let now = today();
    by.into_iter()
        .map(|(isin, list)| {
            let shares: f64 = list.iter().map(|p| p.shares).sum();
            let buy_fees: f64 = list.iter().map(|p| p.fees).sum();
            let invested: f64 = list.iter().map(|p| p.shares * p.price + p.fees).sum();
            let lp = prices.get(&isin).and_then(|v| last_price(v));
            let value = lp.map(|(_, px)| shares * px).unwrap_or(invested);
            // custody: annual % on the cost of each purchase, prorated by days
            let custody_accrued: f64 = list
                .iter()
                .map(|p| {
                    let days = (now - p.date).num_days().max(0) as f64;
                    p.shares * p.price * s.custody_fee_pct / 100.0 * days / 365.0
                })
                .sum();
            let pnl = value - invested - custody_accrued;
            let mut flows: Vec<(NaiveDate, f64)> =
                list.iter().map(|p| (p.date, -(p.shares * p.price + p.fees))).collect();
            flows.push((now, value - custody_accrued));
            Position {
                name: names.get(&isin).cloned().unwrap_or_else(|| isin.clone()),
                isin,
                shares,
                invested,
                buy_fees,
                avg_price: if shares > 0.0 { (invested - buy_fees) / shares } else { 0.0 },
                last_price: lp.map(|x| x.1),
                last_date: lp.map(|x| x.0),
                value,
                custody_accrued,
                pnl,
                pnl_pct: if invested > 0.0 { pnl / invested } else { 0.0 },
                xirr: xirr(&flows),
            }
        })
        .collect()
}

/// Annualised IRR for dated cash flows (bisection).
pub fn xirr(flows: &[(NaiveDate, f64)]) -> Option<f64> {
    let t0 = flows.iter().map(|f| f.0).min()?;
    let span = (flows.iter().map(|f| f.0).max()? - t0).num_days();
    if span < 30 {
        return None;
    }
    let npv = |r: f64| -> f64 {
        flows
            .iter()
            .map(|(d, v)| v / (1.0 + r).powf((*d - t0).num_days() as f64 / 365.0))
            .sum()
    };
    let (mut lo, mut hi) = (-0.99, 10.0);
    let (flo, fhi) = (npv(lo), npv(hi));
    if flo.signum() == fhi.signum() {
        return None;
    }
    for _ in 0..200 {
        let mid = (lo + hi) / 2.0;
        let fm = npv(mid);
        if fm.signum() == flo.signum() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some((lo + hi) / 2.0)
}

// ----------------------------------------------------------------- deposits
#[derive(Clone, Debug)]
pub struct DepositCalc {
    pub maturity: NaiveDate,
    pub gross_interest: f64,
    pub withholding: f64,
    pub net_interest: f64,
    pub final_net: f64,
    /// Gross interest accrued up to today (or up to maturity)
    pub accrued_gross: f64,
    /// Current value (principal + net accrued interest)
    pub current_value: f64,
    pub matured: bool,
    /// Equivalent nominal annual rate (interest paid at maturity)
    pub tin: f64,
}

pub fn deposit_calc(amount: f64, tae_pct: f64, months: u32, start: NaiveDate, wh_pct: f64) -> DepositCalc {
    let tae = tae_pct / 100.0;
    let maturity = add_months(start, months);
    let total_days = (maturity - start).num_days().max(1) as f64;
    let gross_interest = amount * ((1.0 + tae).powf(total_days / 365.0) - 1.0);
    let withholding = gross_interest * wh_pct / 100.0;
    let net_interest = gross_interest - withholding;
    let elapsed = (today() - start).num_days().clamp(0, total_days as i64) as f64;
    let accrued_gross = amount * ((1.0 + tae).powf(elapsed / 365.0) - 1.0);
    let matured = today() >= maturity;
    let current_value = amount + accrued_gross * (1.0 - wh_pct / 100.0);
    let tin = (gross_interest / amount) * 365.0 / total_days;
    DepositCalc {
        maturity,
        gross_interest,
        withholding,
        net_interest,
        final_net: amount + net_interest,
        accrued_gross,
        current_value,
        matured,
        tin,
    }
}

pub fn deposit_status(d: &Deposit, s: &Settings) -> DepositCalc {
    deposit_calc(d.amount, d.tae, d.months, d.start, s.deposit_withholding_pct)
}

// ----------------------------------------------------------------------- plans
/// Scheduled dates of a plan from its start up to `until` (inclusive).
pub fn plan_dates(p: &Plan, until: NaiveDate) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut k = 0u32;
    loop {
        let d = add_months(p.start, k * p.every_months);
        if d > until || p.end.is_some_and(|e| d > e) || k > 2000 {
            break;
        }
        out.push(d);
        k += 1;
    }
    out
}

pub fn next_plan_date(p: &Plan, from: NaiveDate) -> Option<NaiveDate> {
    let mut k = 0u32;
    loop {
        let d = add_months(p.start, k * p.every_months);
        if p.end.is_some_and(|e| d > e) || k > 5000 {
            return None;
        }
        if d > from {
            return Some(d);
        }
        k += 1;
    }
}

/// Periodic-contribution target meaning "the whole portfolio, split by the target allocation".
pub const PORTFOLIO: &str = "PORTFOLIO";

// ---------------------------------------------------------------- allocation
/// Default annual cap for individual pension plans (Spain, 2026).
/// It can be edited per plan in the allocation because the law changes it often.
pub const DEFAULT_PENSION_CAP: f64 = 1500.0;

/// Rebalancing split over vectors: `values` = current value of each target,
/// `pcts` = target percentage, `room` = remaining room (None = no cap).
/// Returns the amount assigned to each target and the amount that fits nowhere.
///
/// 1. Split with rebalancing (underweight targets first, without selling).
/// 2. If a capped target receives more than its room, it gets exactly its room
///    and the rest is split again among the others (renormalised percentages).
pub fn split_core(values: &[f64], pcts: &[f64], room: &[Option<f64>], amount: f64) -> (Vec<f64>, f64) {
    let k = values.len();
    let mut alloc = vec![0.0; k];
    if k == 0 || amount <= 0.0 {
        return (alloc, amount.max(0.0));
    }
    let mut active: Vec<usize> = (0..k).filter(|&i| pcts[i] > 0.0 && room[i].is_none_or(|r| r > 1e-9)).collect();
    let mut left = amount;
    loop {
        if active.is_empty() || left <= 1e-9 {
            return (alloc, left.max(0.0));
        }
        let total_pct: f64 = active.iter().map(|&i| pcts[i]).sum();
        let cur_total: f64 = active.iter().map(|&i| values[i]).sum();
        let goal_total = cur_total + left;
        let needs: Vec<f64> =
            active.iter().map(|&i| (goal_total * pcts[i] / total_pct - values[i]).max(0.0)).collect();
        let sum_needs: f64 = needs.iter().sum();
        let trial: Vec<f64> = active
            .iter()
            .zip(&needs)
            .map(|(&i, nd)| if sum_needs > 0.0 { left * nd / sum_needs } else { left * pcts[i] / total_pct })
            .collect();
        let violators: Vec<usize> = active
            .iter()
            .zip(&trial)
            .filter(|(i, t)| room[**i].is_some_and(|r| **t > r + 1e-9))
            .map(|(i, _)| *i)
            .collect();
        if violators.is_empty() {
            for (&i, t) in active.iter().zip(&trial) {
                alloc[i] += t;
            }
            return (alloc, 0.0);
        }
        for i in violators {
            let r = room[i].unwrap_or(0.0);
            alloc[i] += r;
            left -= r;
            active.retain(|&x| x != i);
        }
    }
}

/// Splits `amount` among the funds of the target allocation so that, after the
/// contribution, the portfolio gets as close as possible to the target
/// percentages without selling anything (rebalancing with contributions).
#[cfg_attr(not(test), allow(dead_code))]
pub fn rebalance_split(
    current: &BTreeMap<String, f64>,
    targets: &[Allocation],
    amount: f64,
) -> Vec<(String, f64)> {
    capped_split(current, targets, amount, &BTreeMap::new()).0
}

/// Like [`rebalance_split`] but respecting the remaining annual room of capped
/// targets (pension plans). Returns the split and the amount that does not fit.
pub fn capped_split(
    current: &BTreeMap<String, f64>,
    targets: &[Allocation],
    amount: f64,
    room: &BTreeMap<String, f64>,
) -> (Vec<(String, f64)>, f64) {
    if targets.is_empty() || amount <= 0.0 {
        return (vec![], amount.max(0.0));
    }
    let values: Vec<f64> = targets.iter().map(|t| current.get(&t.isin).copied().unwrap_or(0.0)).collect();
    let pcts: Vec<f64> = targets.iter().map(|t| t.pct).collect();
    let rooms: Vec<Option<f64>> = targets.iter().map(|t| room.get(&t.isin).copied()).collect();
    let (alloc, left) = split_core(&values, &pcts, &rooms, amount);
    (targets.iter().map(|t| t.isin.clone()).zip(alloc).collect(), left)
}

/// Annual cap of a target: the one set in the allocation or, for a pension plan
/// (DGS code) without an explicit cap, the default cap.
pub fn annual_cap(isin: &str, targets: &[Allocation]) -> Option<f64> {
    let explicit = targets.iter().find(|t| t.isin == isin).and_then(|t| t.cap);
    explicit.or_else(|| crate::data::is_dgs(isin).then_some(DEFAULT_PENSION_CAP))
}

/// Amount contributed to `isin` in calendar year `year` up to `until` (inclusive).
pub fn contributed_in_year(purchases: &[Purchase], isin: &str, year: i32, until: NaiveDate) -> f64 {
    purchases
        .iter()
        .filter(|p| p.isin == isin && p.date.year() == year && p.date <= until)
        .map(|p| p.shares * p.price + p.fees)
        .sum()
}

// ---------------------------------------------------------------- projection
#[derive(Clone, Debug)]
pub struct FundProjection {
    pub isin: String,
    pub value0: f64,
    /// expected annual return (decimal)
    pub mu: f64,
    /// annual volatility (decimal)
    pub sigma: f64,
}

#[derive(Clone, Debug)]
pub struct ProjectionInput {
    pub funds: Vec<FundProjection>,
    pub deposits: Vec<(f64, NaiveDate, f64)>, // (net value at maturity, maturity date, current value)
    pub cash: f64,
    /// annual return on cash (including what matured deposits release), decimal
    pub cash_rate: f64,
    pub plans: Vec<Plan>,
    pub targets: Vec<Allocation>,
    /// Annual contribution cap per identifier (pension plans)
    pub caps: BTreeMap<String, f64>,
    /// Already contributed in the current calendar year to each capped identifier
    pub used_this_year: BTreeMap<String, f64>,
    pub settings: Settings,
    pub months: u32,
    pub paths: usize,
}

#[derive(Clone, Debug)]
pub struct ProjectionPoint {
    pub date: NaiveDate,
    pub p10: f64,
    pub p50: f64,
    pub p90: f64,
    pub expected: f64,
    pub contributed: f64,
}

/// Simulation result in two views.
#[derive(Clone, Debug, Default)]
pub struct Projection {
    /// Everything: funds + plans + deposits + cash
    pub all: Vec<ProjectionPoint>,
    /// Everything except deposits and cash: only funds and pension plans
    pub ex_deposits: Vec<ProjectionPoint>,
    /// Breakdown per fund or plan: (identifier, scenarios). `contributed` is the fund's
    /// initial value plus what was contributed to it (median across scenarios, since the
    /// rebalancing split depends on how each scenario evolves).
    pub per_fund: Vec<(String, Vec<ProjectionPoint>)>,
}

impl Projection {
    pub fn view(&self, ex_deposits: bool) -> &Vec<ProjectionPoint> {
        if ex_deposits { &self.ex_deposits } else { &self.all }
    }
}

struct Rng(u64);
impl Rng {
    fn next_f64(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn normal(&mut self) -> f64 {
        let u1 = self.next_f64().max(1e-12);
        let u2 = self.next_f64();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

/// Monthly Monte Carlo simulation. Funds share a common market factor
/// (correlation 0.8) plus an idiosyncratic component.
///
/// Contributions to [`PORTFOLIO`] are split **every month and in every path** using
/// the rebalancing split over the simulated values at that moment, respecting the
/// target percentages and the annual cap of pension plans (which resets every
/// 1 January). Whatever fits in no fund stays as cash.
pub fn project(input: &ProjectionInput) -> Projection {
    let start = today();
    let n = input.funds.len();
    let months = input.months.max(1) as usize;
    let s = &input.settings;
    let fund_idx: BTreeMap<&str, usize> =
        input.funds.iter().enumerate().map(|(i, f)| (f.isin.as_str(), i)).collect();

    // targets that exist as a simulated fund
    let tgt: Vec<(usize, f64)> = input
        .targets
        .iter()
        .filter_map(|t| fund_idx.get(t.isin.as_str()).map(|&i| (i, t.pct)))
        .filter(|t| t.1 > 0.0)
        .collect();
    let caps: Vec<Option<f64>> = input.funds.iter().map(|f| input.caps.get(&f.isin).copied()).collect();
    let used0: Vec<f64> =
        input.funds.iter().map(|f| input.used_this_year.get(&f.isin).copied().unwrap_or(0.0)).collect();

    // scheduled contributions per month: (target: None = portfolio, Some(i) = fund, Some(usize::MAX) = not simulable)
    let mut events: Vec<Vec<(Option<usize>, f64)>> = vec![vec![]; months + 1];
    let mut contributed = vec![0.0; months + 1];
    for p in &input.plans {
        let end = add_months(start, months as u32);
        for d in plan_dates(p, end) {
            if d <= start {
                continue;
            }
            let m = ((d.year() - start.year()) * 12 + d.month() as i32 - start.month() as i32)
                .clamp(1, months as i32) as usize;
            contributed[m] += p.amount;
            let dest = if p.target == PORTFOLIO {
                None
            } else {
                Some(fund_idx.get(p.target.as_str()).copied().unwrap_or(usize::MAX))
            };
            events[m].push((dest, p.amount));
        }
    }
    for m in 1..=months {
        contributed[m] += contributed[m - 1];
    }
    let funds0: f64 = input.funds.iter().map(|f| f.value0).sum();
    let deps0: f64 = input.deposits.iter().map(|d| d.2).sum();
    let contributed_all: Vec<f64> = contributed.iter().map(|c| c + funds0 + deps0 + input.cash).collect();

    let monthly_custody = s.custody_fee_pct / 100.0 / 12.0;
    let monthly_other = s.other_fees_year / 12.0;
    let cash_m = (1.0 + input.cash_rate).powf(1.0 / 12.0) - 1.0;
    let rho: f64 = 0.8;

    // per month: total, funds and plans only, cumulative invested contributions and, per
    // fund, its value and cumulative contributions
    struct PathOut {
        all: Vec<f64>,
        ex: Vec<f64>,
        inv: Vec<f64>,
        fval: Vec<Vec<f64>>,
        finv: Vec<Vec<f64>>,
    }
    let run = |rng: Option<&mut Rng>| -> PathOut {
        let mut rng = rng;
        let mut funds: Vec<f64> = input.funds.iter().map(|f| f.value0).collect();
        let mut used = used0.clone();
        let mut year = start.year();
        let mut cash = input.cash; // own cash
        let mut dep_cash = 0.0; // cash released by matured deposits
        let mut matured = vec![false; input.deposits.len()];
        let mut all = Vec::with_capacity(months + 1);
        let mut ex = Vec::with_capacity(months + 1);
        let mut inv = Vec::with_capacity(months + 1);
        let mut invested = funds.iter().sum::<f64>();
        all.push(invested + cash + deps0);
        ex.push(invested);
        inv.push(invested);
        let mut fval: Vec<Vec<f64>> = funds.iter().map(|v| {
            let mut x = Vec::with_capacity(months + 1);
            x.push(*v);
            x
        }).collect();
        let mut finv = fval.clone();
        let mut fcum: Vec<f64> = funds.clone();
        let mut tv = vec![0.0; tgt.len()];
        let mut tp = vec![0.0; tgt.len()];
        let mut tr: Vec<Option<f64>> = vec![None; tgt.len()];
        for m in 1..=months {
            let date = add_months(start, m as u32);
            if date.year() != year {
                year = date.year();
                used.iter_mut().for_each(|u| *u = 0.0);
            }
            // 1) market moves
            let z_market = rng.as_mut().map(|r| r.normal()).unwrap_or(0.0);
            for (i, f) in input.funds.iter().enumerate() {
                let sig_m = f.sigma / 12f64.sqrt();
                let growth = match rng.as_mut() {
                    Some(r) => {
                        let z = rho.sqrt() * z_market + (1.0 - rho).sqrt() * r.normal();
                        let mu_log_m = (1.0 + f.mu).ln() / 12.0 - 0.5 * sig_m * sig_m;
                        (mu_log_m + sig_m * z).exp()
                    }
                    None => (1.0 + f.mu).powf(1.0 / 12.0),
                };
                funds[i] *= growth * (1.0 - monthly_custody);
            }
            // 2) this month's contributions, split over this path's current values
            let mut add = vec![0.0; n];
            for &(dest, amount) in &events[m] {
                match dest {
                    None => {
                        for (k, &(i, pct)) in tgt.iter().enumerate() {
                            tv[k] = funds[i] + add[i];
                            tp[k] = pct;
                            tr[k] = caps[i].map(|c| (c - used[i]).max(0.0));
                        }
                        let (alloc, left) = split_core(&tv, &tp, &tr, amount);
                        for (k, &(i, _)) in tgt.iter().enumerate() {
                            add[i] += alloc[k];
                            used[i] += alloc[k];
                        }
                        cash += left;
                    }
                    Some(i) if i < n => {
                        let a = match caps[i] {
                            Some(c) => amount.min((c - used[i]).max(0.0)),
                            None => amount,
                        };
                        add[i] += a;
                        used[i] += a;
                        cash += amount - a;
                    }
                    Some(_) => cash += amount,
                }
            }
            invested += add.iter().sum::<f64>();
            for i in 0..n {
                fcum[i] += add[i];
            }
            for i in 0..n {
                if add[i] > 0.0 {
                    let fee = buy_fee(s, add[i]).min(add[i]);
                    funds[i] += add[i] - fee;
                }
            }
            // 3) cash and deposits
            cash = cash * (1.0 + cash_m) - monthly_other;
            dep_cash *= 1.0 + cash_m;
            let mut dep_val = 0.0;
            for (k, d) in input.deposits.iter().enumerate() {
                if !matured[k] && d.1 <= date {
                    matured[k] = true;
                    dep_cash += d.0;
                }
                if !matured[k] {
                    // linear interpolation between current value and value at maturity
                    let total = (d.1 - start).num_days().max(1) as f64;
                    let el = (date - start).num_days() as f64;
                    dep_val += d.2 + (d.0 - d.2) * (el / total).min(1.0);
                }
            }
            let f: f64 = funds.iter().sum();
            all.push(f + cash + dep_cash + dep_val);
            ex.push(f);
            inv.push(invested);
            for i in 0..n {
                fval[i].push(funds[i]);
                finv[i].push(fcum[i]);
            }
        }
        PathOut { all, ex, inv, fval, finv }
    };

    // In the view without deposits and cash, contributed capital is only what goes into
    // funds and plans (what doesn't fit the annual caps stays as cash). That amount
    // does not depend on the scenario, so it is taken from the deterministic path.
    let exp = run(None);
    let paths = input.paths.max(50);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let sims: Vec<PathOut> = (0..paths).map(|_| run(Some(&mut rng))).collect();
    let quantiles = |pick: &dyn Fn(&PathOut) -> &Vec<f64>, m: usize, col: &mut Vec<f64>| -> (f64, f64, f64) {
        for (k, path) in sims.iter().enumerate() {
            col[k] = pick(path)[m];
        }
        col.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let q = |p: f64| col[((paths - 1) as f64 * p).round() as usize];
        (q(0.10), q(0.50), q(0.90))
    };
    let summarize = |pick: &dyn Fn(&PathOut) -> &Vec<f64>, expected: &[f64], contributed: &[f64]| {
        let mut out = Vec::with_capacity(months + 1);
        let mut col = vec![0.0; paths];
        for m in 0..=months {
            for (k, path) in sims.iter().enumerate() {
                col[k] = pick(path)[m];
            }
            col.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let q = |p: f64| col[((paths - 1) as f64 * p).round() as usize];
            out.push(ProjectionPoint {
                date: add_months(start, m as u32),
                p10: q(0.10),
                p50: q(0.50),
                p90: q(0.90),
                expected: expected[m],
                contributed: contributed[m],
            });
        }
        out
    };
    let per_fund = input
        .funds
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut col = vec![0.0; paths];
            let contributed: Vec<f64> = (0..=months).map(|m| quantiles(&|p| &p.finv[i], m, &mut col).1).collect();
            (f.isin.clone(), summarize(&|p| &p.fval[i], &exp.fval[i], &contributed))
        })
        .collect();
    Projection {
        all: summarize(&|p| &p.all, &exp.all, &contributed_all),
        ex_deposits: summarize(&|p| &p.ex, &exp.ex, &exp.inv),
        per_fund,
    }
}

// ------------------------------------------------------------------ formats
/// Euro amount in the current language: `€1,234.56` / `-€12.50` (English) or
/// `1.234,56 €` / `-12,50 €` (Spanish).
pub fn eur(v: f64) -> String {
    eur_body(&num(v, 2))
}

/// Puts the euro sign on an already formatted number (`"1,234"` → `€1,234` / `1.234 €`).
pub fn eur_body(s: &str) -> String {
    if crate::i18n::is_es() {
        format!("{s} €")
    } else {
        match s.strip_prefix('-') {
            Some(abs) => format!("-€{abs}"),
            None => format!("€{s}"),
        }
    }
}

/// Number with thousands separators in the current language: `1,234.56` / `1.234,56`.
pub fn num(v: f64, dec: usize) -> String {
    let s = num_en(v, dec);
    if crate::i18n::is_es() {
        s.chars()
            .map(|c| match c {
                ',' => '.',
                '.' => ',',
                c => c,
            })
            .collect()
    } else {
        s
    }
}

fn num_en(v: f64, dec: usize) -> String {
    let s = format!("{:.*}", dec, v.abs());
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i.to_string(), Some(f.to_string())),
        None => (s.clone(), None),
    };
    let mut grouped = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let sign = if v < 0.0 && v.abs() >= 0.5 * 10f64.powi(-(dec as i32)) { "-" } else { "" };
    match frac {
        Some(f) => format!("{sign}{grouped}.{f}"),
        None => format!("{sign}{grouped}"),
    }
}

/// Percentage of a fraction: `12.34%` (English) / `12,34 %` (Spanish).
pub fn pct(v: f64) -> String {
    pct_body(&num(v * 100.0, 2))
}

/// Puts the percent sign on an already formatted number.
pub fn pct_body(s: &str) -> String {
    if crate::i18n::is_es() { format!("{s} %") } else { format!("{s}%") }
}

pub fn parse_num(s: &str) -> Option<f64> {
    let t = s.trim().replace(['€', '%', ' '], "");
    if t.is_empty() {
        return None;
    }
    // Accepts "1234.56", "1,234.56", "1234,56" and "1.234,56":
    // - with both separators, the last one is the decimal separator;
    // - a single comma (and no dot) is a decimal comma;
    // - several commas or several dots are thousands separators.
    let commas = t.matches(',').count();
    let dots = t.matches('.').count();
    let norm = match (commas, dots) {
        (0, 0) => t,
        (c, d) if c > 0 && d > 0 => {
            if t.rfind(',') > t.rfind('.') { t.replace('.', "").replace(',', ".") } else { t.replace(',', "") }
        }
        (1, 0) => t.replace(',', "."),
        (_, 0) => t.replace(',', ""),
        (0, 1) => t,
        _ => t.replace('.', ""),
    };
    norm.parse().ok()
}

pub fn parse_date(s: &str) -> Option<NaiveDate> {
    let t = s.trim();
    NaiveDate::parse_from_str(t, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(t, "%d/%m/%Y"))
        .or_else(|_| NaiveDate::parse_from_str(t, "%d-%m-%Y"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spanish_formats() {
        crate::i18n::with_lang(crate::i18n::Lang::Es, || {
            assert_eq!(eur(1234.5), "1.234,50 €");
            assert_eq!(eur(-12.5), "-12,50 €");
            assert_eq!(num(1234567.891, 2), "1.234.567,89");
            assert_eq!(pct(0.1234), "12,34 %");
        });
        crate::i18n::with_lang(crate::i18n::Lang::En, || {
            assert_eq!(eur(1234.5), "€1,234.50");
            assert_eq!(pct(0.1234), "12.34%");
        });
    }

    #[test]
    fn fund_ratios_on_synthetic_series() {
        // +1 % per month for 6 years, with one -10 % month in the middle
        let mut prices = vec![];
        let mut p = 100.0;
        let start = NaiveDate::from_ymd_opt(2020, 1, 31).unwrap();
        for m in 0..=72u32 {
            let d = start.checked_add_months(Months::new(m)).unwrap();
            if m > 0 {
                p *= if m == 30 { 0.90 } else { 1.01 };
            }
            prices.push((d, p));
        }
        let r = crate::i18n::with_lang(crate::i18n::Lang::En, || fund_ratios(&prices, 0.02)).unwrap();
        let labels: Vec<&str> = r.periods.iter().map(|x| x.label.as_str()).collect();
        assert_eq!(labels, ["1 year", "3 years", "5 years", "Since inception"]);
        let es = crate::i18n::with_lang(crate::i18n::Lang::Es, || fund_ratios(&prices, 0.02)).unwrap();
        let labels: Vec<&str> = es.periods.iter().map(|x| x.label.as_str()).collect();
        assert_eq!(labels, ["1 año", "3 años", "5 años", "Desde el inicio"]);
        let y1 = &r.periods[0];
        assert!((y1.annual_return - (1.01f64.powi(12) - 1.0)).abs() < 0.002, "{}", y1.annual_return);
        assert!(y1.volatility < 1e-6 && y1.max_drawdown == 0.0);
        let all = r.periods.last().unwrap();
        assert!((all.max_drawdown + 0.10).abs() < 1e-9);
        assert!(all.sharpe.unwrap() > 0.0 && all.sortino.unwrap() > 0.0);
        assert_eq!(r.calendar[0].0, 2026);
        assert!((r.calendar[1].1 - (1.01f64.powi(12) - 1.0)).abs() < 1e-9); // 2025 full year
        assert!((r.worst_month.unwrap().1 + 0.10).abs() < 1e-9);
        assert_eq!(r.current_drawdown, Some(0.0));
    }

    #[test]
    fn tax() {
        assert!((spanish_savings_tax(6000.0) - 1140.0).abs() < 1e-6);
        assert!((spanish_savings_tax(10000.0) - (1140.0 + 840.0)).abs() < 1e-6);
    }

    #[test]
    fn deposit_one_year() {
        let d = deposit_calc(10_000.0, 3.0, 12, NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(), 19.0);
        assert!((d.gross_interest - 300.0).abs() < 1.0);
        assert!((d.net_interest - 243.0).abs() < 1.0);
    }

    #[test]
    fn split() {
        let mut cur = BTreeMap::new();
        cur.insert("A".to_string(), 900.0);
        cur.insert("B".to_string(), 0.0);
        let t = vec![
            Allocation { isin: "A".into(), pct: 90.0, cap: None },
            Allocation { isin: "B".into(), pct: 10.0, cap: None },
        ];
        let s = rebalance_split(&cur, &t, 100.0);
        // total target 1000 -> A 900 (already there), B 100
        assert!((s[0].1 - 0.0).abs() < 1e-9);
        assert!((s[1].1 - 100.0).abs() < 1e-9);
    }

    #[test]
    fn split_with_pension_cap() {
        // MSCI 70%, Emerging 10%, pension plan 20% with €100 of remaining room
        let cur = BTreeMap::new();
        let t = vec![
            Allocation { isin: "W".into(), pct: 70.0, cap: None },
            Allocation { isin: "E".into(), pct: 10.0, cap: None },
            Allocation { isin: "N5138".into(), pct: 20.0, cap: Some(1500.0) },
        ];
        let mut room = BTreeMap::new();
        room.insert("N5138".to_string(), 100.0);
        let (s, left) = capped_split(&cur, &t, 1000.0, &room);
        assert!((s[2].1 - 100.0).abs() < 1e-9, "{s:?}");
        // the remaining 900, 70/10 -> 787.5 / 112.5
        assert!((s[0].1 - 787.5).abs() < 1e-6, "{s:?}");
        assert!((s[1].1 - 112.5).abs() < 1e-6, "{s:?}");
        assert!(left.abs() < 1e-9);
        // everything capped and exhausted -> leftover
        let only = vec![Allocation { isin: "N5138".into(), pct: 100.0, cap: Some(1500.0) }];
        let (_, left) = capped_split(&cur, &only, 500.0, &room);
        assert!((left - 400.0).abs() < 1e-9);
        assert_eq!(annual_cap("N5138", &[]), Some(DEFAULT_PENSION_CAP));
        assert_eq!(annual_cap("IE00B4L5Y983", &[]), None);
    }

    /// `cargo test --release -- --ignored --nocapture projection_speed`
    #[test]
    #[ignore]
    fn projection_speed() {
        let fp = |isin: &str| FundProjection { isin: isin.into(), value0: 10_000.0, mu: 0.07, sigma: 0.16 };
        let plan = Plan { id: 1, target: PORTFOLIO.into(), amount: 1000.0, every_months: 1, start: add_months(today(), 1), end: None, auto_register: false };
        let mut caps = BTreeMap::new();
        caps.insert("N5138".to_string(), 1500.0);
        let input = ProjectionInput {
            funds: vec![fp("W"), fp("E"), fp("N5138")],
            deposits: vec![],
            cash: 1000.0,
            cash_rate: 0.0,
            plans: vec![plan],
            targets: vec![
                Allocation { isin: "W".into(), pct: 80.0, cap: None },
                Allocation { isin: "E".into(), pct: 10.0, cap: None },
                Allocation { isin: "N5138".into(), pct: 10.0, cap: Some(1500.0) },
            ],
            caps,
            used_this_year: BTreeMap::new(),
            settings: Settings::default(),
            months: 360,
            paths: 1000,
        };
        let t = std::time::Instant::now();
        let pr = project(&input);
        println!("30 years, 1000 paths: {:?} · final P50 {}", t.elapsed(), pr.all.last().unwrap().p50);
    }

    #[test]
    fn projection_respects_split_and_caps() {
        let s = Settings::default();
        let fp = |isin: &str| FundProjection { isin: isin.into(), value0: 0.0, mu: 0.0, sigma: 0.0 };
        let plan = Plan {
            id: 1,
            target: PORTFOLIO.into(),
            amount: 1000.0,
            every_months: 1,
            start: add_months(today(), 1),
            end: None,
            auto_register: false,
        };
        let mut caps = BTreeMap::new();
        caps.insert("N5138".to_string(), 1500.0);
        let input = ProjectionInput {
            funds: vec![fp("W"), fp("E"), fp("N5138")],
            deposits: vec![(10_300.0, add_months(today(), 6), 10_000.0)],
            cash: 0.0,
            cash_rate: 0.0,
            plans: vec![plan],
            targets: vec![
                Allocation { isin: "W".into(), pct: 80.0, cap: None },
                Allocation { isin: "E".into(), pct: 10.0, cap: None },
                Allocation { isin: "N5138".into(), pct: 10.0, cap: Some(1500.0) },
            ],
            caps,
            used_this_year: BTreeMap::new(),
            settings: s,
            months: 36,
            paths: 50,
        };
        let pr = project(&input);
        let last = pr.all.last().unwrap();
        // no return and no volatility: total = contributed (36,000) + deposit at maturity
        assert!((last.p50 - (36_000.0 + 10_300.0)).abs() < 1.0, "{}", last.p50);
        let ex = pr.ex_deposits.last().unwrap();
        assert!((ex.p50 - 36_000.0).abs() < 1.0, "{}", ex.p50);
        // per-fund breakdown: respects 80/10/10 and the sum matches the total
        let fund = |id: &str| pr.per_fund.iter().find(|f| f.0 == id).unwrap().1.last().unwrap().clone();
        assert!((fund("W").p50 - 28_800.0).abs() < 1.0, "{}", fund("W").p50);
        assert!((fund("E").p50 - 3_600.0).abs() < 1.0);
        assert!((fund("N5138").p50 - 3_600.0).abs() < 1.0);
        assert!((fund("W").contributed - 28_800.0).abs() < 1.0);
        assert!((ex.contributed - 36_000.0).abs() < 1e-6);

        // with cash and a capped plan: the view without deposits and cash excludes them
        let mut input2 = input.clone();
        input2.cash = 5_000.0;
        input2.targets = vec![Allocation { isin: "N5138".into(), pct: 100.0, cap: Some(1500.0) }];
        let pr2 = project(&input2);
        let ex2 = pr2.ex_deposits.last().unwrap();
        // at most 3 full years of cap (3 or 4 calendar years depending on the start month)
        assert!(ex2.p50 <= 4.0 * 1500.0 + 1.0 && ex2.p50 >= 3.0 * 1500.0 - 1.0, "{}", ex2.p50);
        assert!((ex2.p50 - ex2.contributed).abs() < 1.0);
        let all2 = pr2.all.last().unwrap();
        assert!((all2.p50 - (36_000.0 + 10_300.0 + 5_000.0)).abs() < 1.0, "{}", all2.p50);
    }

    #[test]
    fn formats() {
        assert_eq!(num(1234567.891, 2), "1,234,567.89");
        assert_eq!(num(-12.5, 2), "-12.50");
        assert_eq!(eur(1234.5), "€1,234.50");
        assert_eq!(eur(-12.5), "-€12.50");
        assert_eq!(pct(0.1234), "12.34%");
        assert_eq!(parse_num("1.234,5"), Some(1234.5));
        assert_eq!(parse_num("1,234.5"), Some(1234.5));
        assert_eq!(parse_num("1234.5"), Some(1234.5));
        assert_eq!(parse_num("25,375"), Some(25.375));
        assert_eq!(parse_num("1,234,567"), Some(1234567.0));
        assert_eq!(parse_num("€1,250.40"), Some(1250.40));
    }

    #[test]
    fn xirr_simple() {
        let a = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let b = NaiveDate::from_ymd_opt(2021, 1, 1).unwrap();
        let r = xirr(&[(a, -100.0), (b, 110.0)]).unwrap();
        assert!((r - 0.0997).abs() < 0.002);
    }
}
