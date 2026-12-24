//! Report content: builds the format-neutral [`Report`] from a [`ReportInput`] snapshot.
//! Written once; the renderers only lay the blocks out.

use super::ReportInput;
use super::model::*;
use crate::calc::{self, DepositCalc, Range, eur, num, pct};
use crate::data::{self, EcbData};
use crate::db::{Deposit, Plan};
use chrono::{Datelike, Local, Months, NaiveDate};
use std::collections::BTreeMap;

const TODAY_EUR: &str = "Median in today's €";

fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>().trim_end())
    }
}

fn freq(every: u32) -> String {
    match every {
        1 => "Monthly".into(),
        2 => "Every 2 months".into(),
        3 => "Quarterly".into(),
        6 => "Half-yearly".into(),
        12 => "Yearly".into(),
        n => format!("Every {n} months"),
    }
}

fn name_of(input: &ReportInput, id: &str) -> String {
    input
        .names
        .get(id)
        .cloned()
        .filter(|n| !n.is_empty())
        .or_else(|| input.fund_info.get(id).map(|f| f.name.clone()).filter(|n| !n.is_empty()))
        .unwrap_or_else(|| id.to_string())
}

fn kind_of(id: &str) -> &'static str {
    if data::is_dgs(id) { "Spanish pension plan" } else { "Fund / ETF" }
}

/// Maximum peak-to-trough decline within the series.
fn max_drawdown(prices: &[(NaiveDate, f64)]) -> Option<f64> {
    if prices.len() < 2 {
        return None;
    }
    let mut peak = prices[0].1;
    let mut mdd: f64 = 0.0;
    for &(_, p) in prices {
        peak = peak.max(p);
        if peak > 0.0 {
            mdd = mdd.min(p / peak - 1.0);
        }
    }
    Some(mdd)
}

/// Evolution of the fund portfolio value and of the invested capital
/// (daily; weekly if there are more than ~13 months of history).
fn portfolio_evolution(input: &ReportInput) -> (Vec<(NaiveDate, f64)>, Vec<(NaiveDate, f64)>) {
    let Some(first) = input.purchases.iter().map(|p| p.date).min() else {
        return (vec![], vec![]);
    };
    let today = calc::today();
    let step = if (today - first).num_days() > 400 { 7 } else { 1 };
    let mut d = first;
    let (mut value, mut invested) = (vec![], vec![]);
    loop {
        let mut v = 0.0;
        let mut inv = 0.0;
        for p in input.purchases.iter().filter(|p| p.date <= d) {
            inv += p.shares * p.price + p.fees;
            let px = input.histories.get(&p.isin).and_then(|h| calc::price_at(h, d)).unwrap_or(p.price);
            v += p.shares * px;
        }
        value.push((d, v));
        invested.push((d, inv));
        if d >= today {
            break;
        }
        d = (d + chrono::Duration::days(step)).min(today);
    }
    (value, invested)
}

/// All tracked securities: positions, target allocation and plan targets (in that order).
fn tracked_ids(input: &ReportInput) -> Vec<String> {
    let mut ids: Vec<String> = input.positions.iter().map(|p| p.isin.clone()).collect();
    let more = input
        .allocations
        .iter()
        .map(|a| a.isin.clone())
        .chain(input.plans.iter().filter(|p| p.target != calc::PORTFOLIO).map(|p| p.target.clone()));
    for id in more {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// ECB deposit facility rate as a fraction, with its date (SPF download first, then the
/// rate outlook download).
fn deposit_facility(input: &ReportInput) -> Option<(f64, String)> {
    input
        .ecb
        .as_ref()
        .and_then(|e| e.deposit_rate.as_ref())
        .map(|(d, v)| (v / 100.0, d.clone()))
        .or_else(|| {
            input
                .rates
                .as_ref()
                .and_then(|r| r.ecb_rates.iter().find(|x| x.0.starts_with("Deposit")))
                .map(|(_, v, d)| (v / 100.0, d.clone()))
        })
}

/// Risk-free rate for Sharpe/Sortino and a sentence describing it.
fn risk_free(input: &ReportInput) -> (f64, String) {
    match deposit_facility(input) {
        Some((v, d)) => (v, format!("the ECB deposit facility rate, {} (as of {d})", pct(v))),
        None => (0.0, "0% (no ECB deposit facility rate downloaded yet)".into()),
    }
}

fn scenario_rows(pts: &[calc::ProjectionPoint], years: u32, infl: Option<f64>) -> Vec<Vec<Cell>> {
    let today = calc::today();
    let mut rows = vec![];
    for y in 1..=years {
        let target = today.checked_add_months(Months::new(12 * y)).unwrap_or(today);
        if let Some(p) = pts.iter().min_by_key(|p| (p.date - target).num_days().abs()) {
            rows.push(vec![
                Cell::text(format!("{} ({})", y, p.date.year())),
                Cell::Money(p.contributed),
                Cell::Money(p.p10),
                Cell::Money(p.p50),
                Cell::Money(p.p90),
                Cell::Money(p.expected),
                Cell::opt_money(infl.map(|i| p.p50 / (1.0 + i).powf(y as f64))),
            ]);
        }
    }
    rows
}

fn scenario_table(rows: Vec<Vec<Cell>>) -> Table {
    Table::new(
        &["Year", "Contributed", "Adverse P10", "Median P50", "Favourable P90", "Mean", TODAY_EUR],
        &[10.0, 15.0, 15.0, 15.0, 15.0, 15.0, 17.0],
        rows,
    )
}

/// Builds the whole report.
pub fn build(input: &ReportInput) -> Report {
    let mut r = Report {
        title: crate::APP_NAME.to_string(),
        subtitle: "Performance, portfolio analysis and outlook".into(),
        generated: Local::now().format("%Y-%m-%d %H:%M").to_string(),
        blocks: vec![],
    };
    let today = calc::today();
    let s = &input.settings;

    // ---------- overall figures
    let funds_value: f64 = input.positions.iter().map(|p| p.value).sum();
    let invested: f64 = input.positions.iter().map(|p| p.invested).sum();
    let custody: f64 = input.positions.iter().map(|p| p.custody_accrued).sum();
    let buy_fees: f64 = input.positions.iter().map(|p| p.buy_fees).sum();
    let pnl: f64 = input.positions.iter().map(|p| p.pnl).sum();
    let pnl_pct = if invested > 0.0 { pnl / invested } else { 0.0 };
    let deps: Vec<(&Deposit, DepositCalc)> = input.deposits.iter().map(|x| (x, calc::deposit_status(x, s))).collect();
    let dep_now = |c: &DepositCalc| if c.matured { c.final_net } else { c.current_value };
    let dep_value: f64 = deps.iter().map(|(_, c)| dep_now(c)).sum();
    let dep_principal: f64 = deps.iter().map(|(x, _)| x.amount).sum();
    let cash = s.cash;
    let total = funds_value + dep_value + cash;
    let share = |v: f64| Cell::Pct(if total > 0.0 { v / total } else { 0.0 });
    let mut flows: Vec<(NaiveDate, f64)> = input.purchases.iter().map(|p| (p.date, -(p.shares * p.price + p.fees))).collect();
    flows.push((today, funds_value - custody));
    let xirr = calc::xirr(&flows);
    let tax = calc::spanish_savings_tax(pnl.max(0.0));
    let ecb_pct = |f: fn(&EcbData) -> &Option<(String, f64)>| input.ecb.as_ref().and_then(|e| f(e).as_ref()).map(|x| x.1 / 100.0);
    let infl = ecb_pct(|e| &e.inflation_lt);
    let dfr = deposit_facility(input).map(|x| x.0);
    let gdp = ecb_pct(|e| &e.gdp_lt);

    // ---------- 1. summary
    r.h2("summary", "1. Executive summary");
    r.kpis(vec![
        kpi("Total net worth", Cell::Money(total)),
        kpi("Funds, ETFs and plans", Cell::Money(funds_value)),
        kpi("Deposits", Cell::Money(dep_value)),
        kpi("Cash", Cell::Money(cash)),
        kpi("Invested capital (funds)", Cell::Money(invested)),
        kpi_t("Unrealised gain", Cell::SignedMoney(pnl), Tone::sign(pnl)),
        kpi_t("Cumulative return", Cell::SignedPct(pnl_pct), Tone::sign(pnl)),
        kpi_t("Annual IRR (XIRR)", Cell::opt_signed_pct(xirr), xirr.map(Tone::sign).unwrap_or(Tone::Normal)),
        kpi("Purchase fees", Cell::Money(buy_fees)),
        kpi("Estimated custody fees", Cell::Money(custody)),
        kpi("Spanish tax (IRPF) if sold today", Cell::Money(tax)),
        kpi_t("Net gain after IRPF", Cell::SignedMoney(pnl - tax), Tone::sign(pnl - tax)),
    ]);
    r.h3("Key points");
    for (txt, tone) in insights(input, total, funds_value, dep_value, cash, invested, pnl, xirr, infl, dfr) {
        r.bullet(txt, tone);
    }

    // ---------- 2. treasury
    r.h2("treasury", "2. Treasury");
    let mut parts: Vec<(String, f64)> = input.positions.iter().map(|p| (short(&p.name, 30), p.value)).collect();
    if dep_value > 0.0 {
        parts.push(("Deposits".into(), dep_value));
    }
    if cash > 0.0 {
        parts.push(("Cash".into(), cash));
    }
    if parts.iter().map(|p| p.1.max(0.0)).sum::<f64>() > 0.0 {
        r.blocks.push(Block::StackedBar(parts));
    }
    let mut rows: Vec<Vec<Cell>> = input
        .positions
        .iter()
        .map(|p| vec![Cell::text(format!("{} ({})", p.name, p.isin)), Cell::text(kind_of(&p.isin)), Cell::Money(p.value), share(p.value)])
        .collect();
    for (x, c) in &deps {
        rows.push(vec![
            Cell::text(format!("Deposit \"{}\" ({} months, APY {}%)", x.name, x.months, num(x.tae, 2))),
            Cell::text(if c.matured { "Matured".into() } else { format!("Matures {}", date_str(c.maturity)) }),
            Cell::Money(dep_now(c)),
            share(dep_now(c)),
        ]);
    }
    rows.push(vec![Cell::text("Cash"), Cell::text("Liquidity"), Cell::Money(cash), share(cash)]);
    rows.push(vec![Cell::text("TOTAL"), Cell::Empty, Cell::Money(total), Cell::Pct(1.0)]);
    r.table(Table::new(&["Asset", "Type", "Current value", "Weight"], &[58.0, 20.0, 14.0, 10.0], rows).titled("Net worth by asset").total());

    // ---------- 3. holdings
    r.h2("holdings", "3. Performance by holding");
    if input.positions.is_empty() {
        r.para("No purchases recorded.", ParaStyle::Muted);
    } else {
        let mut rows: Vec<Vec<Cell>> = input
            .positions
            .iter()
            .map(|p| {
                vec![
                    Cell::text(format!("{} · {}", p.isin, p.name)),
                    Cell::Num(p.shares, 3),
                    Cell::Num(p.avg_price, 4),
                    Cell::opt_num(p.last_price, 4),
                    Cell::Money(p.invested),
                    Cell::Money(p.value),
                    Cell::SignedMoney(p.pnl),
                    Cell::SignedPct(p.pnl_pct),
                    Cell::opt_signed_pct(p.xirr),
                ]
            })
            .collect();
        rows.push(vec![
            Cell::text("TOTAL"),
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Money(invested),
            Cell::Money(funds_value),
            Cell::SignedMoney(pnl),
            Cell::SignedPct(pnl_pct),
            Cell::opt_signed_pct(xirr),
        ]);
        r.table(
            Table::new(
                &["Fund", "Units", "Avg. price", "Price", "Invested", "Value", "Gain", "Return", "IRR"],
                &[34.0, 11.0, 13.0, 11.0, 15.0, 15.0, 16.0, 12.0, 11.0],
                rows,
            )
            .titled("Holdings")
            .total(),
        );
        r.para(
            "Gain = current value − invested capital (including purchase fees) − estimated custody fees. IRR: annualised internal rate of return based on the date of each purchase (requires more than 30 days of history).",
            ParaStyle::Note,
        );
        let (value, inv) = portfolio_evolution(input);
        if value.len() > 2 {
            r.chart(
                "Fund portfolio value vs invested capital",
                vec![
                    Series { name: "Market value".into(), color: ACCENT, points: value },
                    Series { name: "Invested capital".into(), color: PALETTE[1], points: inv },
                ],
                55.0,
                AxisFmt::Money,
            );
        }
    }

    // ---------- 4. history per fund
    r.h2("history", "4. Historical performance of each fund");
    let ids = tracked_ids(input);
    let with_hist: Vec<(&String, &Vec<(NaiveDate, f64)>)> =
        ids.iter().filter_map(|id| input.histories.get(id).filter(|h| h.len() > 1).map(|h| (id, h))).collect();
    if with_hist.is_empty() {
        r.para("No price history downloaded yet (press Refresh in the app).", ParaStyle::Muted);
    } else {
        let rows: Vec<Vec<Cell>> = with_hist
            .iter()
            .map(|(id, h)| {
                let rr = |rg: Range| calc::range_return(rg.slice(h));
                let tot = |rg: Range| rr(rg).map(|x| x.0);
                let ann = |rg: Range| rr(rg).and_then(|x| x.1);
                vec![
                    Cell::text(short(&format!("{} · {}", id, name_of(input, id)), 60)),
                    Cell::opt_signed_pct(tot(Range::M1)),
                    Cell::opt_signed_pct(tot(Range::M6)),
                    Cell::opt_signed_pct(tot(Range::Y1)),
                    Cell::opt_signed_pct(ann(Range::Y3)),
                    Cell::opt_signed_pct(ann(Range::Y5)),
                    Cell::opt_signed_pct(ann(Range::Y10)),
                    Cell::opt_signed_pct(ann(Range::All)),
                    Cell::opt_pct(calc::fund_stats(h, 5).map(|s| s.vol)),
                    Cell::opt_signed_pct(max_drawdown(Range::Y5.slice(h))),
                ]
            })
            .collect();
        r.table(
            Table::new(
                &["Fund", "1 m", "6 m", "1 y", "3 y*", "5 y*", "10 y*", "All*", "Volat.", "Max DD"],
                &[32.0, 10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 9.0, 11.0],
                rows,
            )
            .titled("Returns by period"),
        );
        let series: Vec<Series> = with_hist
            .iter()
            .enumerate()
            .map(|(i, (id, h))| {
                let sl = Range::Y5.slice(h);
                let base = sl[0].1;
                Series {
                    name: short(&name_of(input, id), 34),
                    color: PALETTE[i % PALETTE.len()],
                    points: sl.iter().map(|(dt, v)| (*dt, v / base * 100.0)).collect(),
                }
            })
            .collect();
        r.chart("5-year comparison (base 100)", series, 55.0, AxisFmt::Number);
        r.para(
            "m = months, y = years. * Annualised return; periods of up to one year are not annualised. Volatility (5 years): annualised standard deviation of monthly returns. Max DD (max drawdown): largest decline from a peak over the last 5 years.",
            ParaStyle::Note,
        );
    }

    // ---------- 5. factsheets
    factsheets(&mut r, input, &ids);

    // ---------- 6. purchases
    r.h2("purchases", "6. Purchase history");
    if input.purchases.is_empty() {
        r.para("No purchases recorded.", ParaStyle::Muted);
    } else {
        let mut ps = input.purchases.clone();
        ps.sort_by_key(|p| p.date);
        let rows: Vec<Vec<Cell>> = ps
            .iter()
            .map(|p| {
                let now = input.histories.get(&p.isin).and_then(|h| calc::last_price(h)).map(|x| x.1);
                let cost = p.shares * p.price + p.fees;
                vec![
                    Cell::Date(p.date),
                    Cell::text(short(&format!("{} · {}", p.isin, name_of(input, &p.isin)), 48)),
                    Cell::Num(p.shares, 3),
                    Cell::Num(p.price, 4),
                    Cell::Money(p.fees),
                    Cell::Money(cost),
                    now.map(|n| Cell::SignedMoney(p.shares * n - cost)).unwrap_or(Cell::Missing),
                    Cell::text(if p.plan_id.is_some() { "Recurring" } else { "Manual" }),
                ]
            })
            .collect();
        r.table(
            Table::new(
                &["Date", "Fund", "Units", "Price", "Fee", "Amount", "Gain/loss", "Source"],
                &[11.0, 40.0, 11.0, 11.0, 10.0, 13.0, 13.0, 10.0],
                rows,
            )
            .titled("Purchases"),
        );
    }

    // ---------- 7. deposits
    r.h2("deposits", "7. Deposits");
    if deps.is_empty() {
        r.para("No deposits recorded.", ParaStyle::Muted);
    } else {
        let rows: Vec<Vec<Cell>> = deps
            .iter()
            .map(|(x, c)| {
                vec![
                    Cell::text(x.name.clone()),
                    Cell::Money(x.amount),
                    Cell::PctDec(x.tae / 100.0, 2),
                    Cell::PctDec(c.tin, 3),
                    Cell::text(format!("{} → {}", date_str(x.start), date_str(c.maturity))),
                    Cell::Money(c.gross_interest),
                    Cell::Money(c.net_interest),
                    Cell::Money(dep_now(c)),
                ]
            })
            .collect();
        r.table(
            Table::new(
                &["Deposit", "Principal", "APY", "Nominal", "Period", "Gross interest", "Net interest", "Value today"],
                &[18.0, 13.0, 8.0, 8.0, 22.0, 12.0, 12.0, 13.0],
                rows,
            )
            .titled("Deposits"),
        );
        let net_total: f64 = deps.iter().map(|(_, c)| c.net_interest).sum();
        r.para(
            format!(
                "Principal in deposits: {}. Total net interest at maturity: {} ({}% withholding tax). APY = annual percentage yield; Nominal = nominal annual rate.",
                eur(dep_principal),
                eur(net_total),
                num(s.deposit_withholding_pct, 0)
            ),
            ParaStyle::Body,
        );
    }

    // ---------- 8. allocation and contributions
    r.h2("allocation", "8. Target allocation and recurring contributions");
    let total_pct: f64 = input.allocations.iter().map(|a| a.pct).sum();
    let current: BTreeMap<String, f64> = input.positions.iter().map(|p| (p.isin.clone(), p.value)).collect();
    let year = today.year();
    let room_now: BTreeMap<String, f64> = input
        .allocations
        .iter()
        .filter_map(|a| {
            calc::annual_cap(&a.isin, &input.allocations)
                .map(|c| (a.isin.clone(), (c - calc::contributed_in_year(&input.purchases, &a.isin, year, today)).max(0.0)))
        })
        .collect();
    if input.allocations.is_empty() || total_pct <= 0.0 {
        r.para("No target allocation defined (\"Contributions & allocation\" tab).", ParaStyle::Muted);
    } else {
        let cur_total: f64 = input.allocations.iter().map(|a| current.get(&a.isin).copied().unwrap_or(0.0)).sum();
        let bars: Vec<(String, f64, f64)> = input
            .allocations
            .iter()
            .map(|a| {
                let act = if cur_total > 0.0 { current.get(&a.isin).copied().unwrap_or(0.0) / cur_total } else { 0.0 };
                (format!("{} · {}", a.isin, name_of(input, &a.isin)), act, a.pct / total_pct)
            })
            .collect();
        r.blocks.push(Block::AllocBars(bars.clone()));
        let rows: Vec<Vec<Cell>> = bars
            .iter()
            .zip(&input.allocations)
            .map(|((n, act, tgt), a)| {
                let cap = match calc::annual_cap(&a.isin, &input.allocations) {
                    Some(c) => Cell::text(format!("{} ({} left)", eur(c), eur(room_now.get(&a.isin).copied().unwrap_or(0.0)))),
                    None => Cell::Missing,
                };
                vec![Cell::text(n.clone()), Cell::Pct(*tgt), Cell::Pct(*act), Cell::SignedPct(act - tgt), cap]
            })
            .collect();
        r.table(
            Table::new(&["Fund / plan", "Target", "Current", "Deviation", &format!("Annual cap {year}")], &[48.0, 11.0, 11.0, 12.0, 22.0], rows)
                .titled("Target vs current allocation")
                .align(4, Align::R),
        );
    }
    let active: Vec<&Plan> = input.plans.iter().filter(|p| p.end.is_none_or(|e| e >= today)).collect();
    if active.is_empty() {
        r.para("No recurring contributions scheduled.", ParaStyle::Muted);
    } else {
        let rows: Vec<Vec<Cell>> = active
            .iter()
            .map(|p| {
                vec![
                    Cell::text(if p.target == calc::PORTFOLIO {
                        "Portfolio (per target allocation)".into()
                    } else {
                        format!("{} · {}", p.target, name_of(input, &p.target))
                    }),
                    Cell::Money(p.amount),
                    Cell::text(freq(p.every_months)),
                    calc::next_plan_date(p, today).map(Cell::Date).unwrap_or(Cell::Missing),
                    p.end.map(Cell::Date).unwrap_or(Cell::text("Open-ended")),
                    Cell::Money(p.amount * 12.0 / p.every_months.max(1) as f64),
                ]
            })
            .collect();
        r.h3("Scheduled contributions");
        r.table(
            Table::new(&["Target", "Amount", "Frequency", "Next", "End", "Per year"], &[40.0, 12.0, 13.0, 12.0, 12.0, 12.0], rows)
                .titled("Scheduled contributions"),
        );
        let to_portfolio: f64 = active.iter().filter(|p| p.target == calc::PORTFOLIO).map(|p| p.amount).sum();
        if to_portfolio > 0.0 && !input.allocations.is_empty() {
            let (split, left) = calc::capped_split(&current, &input.allocations, to_portfolio, &room_now);
            let mut rows: Vec<Vec<Cell>> = split
                .iter()
                .map(|(id, a)| vec![Cell::text(format!("{} · {}", id, name_of(input, id))), Cell::Money(*a), Cell::Pct(a / to_portfolio)])
                .collect();
            if left > 0.005 {
                rows.push(vec![Cell::text("Unallocated (annual caps reached) → cash"), Cell::Money(left), Cell::Pct(left / to_portfolio)]);
            }
            r.h3(format!("Split of the next {} contribution to keep the target allocation", eur(to_portfolio)));
            r.table(Table::new(&["Fund", "Amount", "% of contribution"], &[60.0, 20.0, 20.0], rows).titled("Split of the next contribution"));
        }
    }

    // ---------- 9. interest rates
    rates_outlook(&mut r, input, &deps);

    // ---------- 10. outlook
    r.h2("outlook", "10. Outlook and simulation");
    r.para(
        "There is no public database of return forecasts per fund. The outlook combines the official forecasts of the European Central Bank (ECB Survey of Professional Forecasters, SPF, and the deposit facility rate) with the historical return and volatility of each fund.",
        ParaStyle::Body,
    );
    r.kpis(vec![
        kpi("ECB deposit facility rate", Cell::opt_pct(dfr)),
        kpi("Expected inflation (long term)", Cell::opt_pct(infl)),
        kpi("Expected real GDP (long term)", Cell::opt_pct(gdp)),
        kpi("Simulation horizon", Cell::text(format!("{} years", input.horizon_years))),
    ]);
    if !input.fund_proj.is_empty() {
        let rows: Vec<Vec<Cell>> = input
            .fund_proj
            .iter()
            .map(|(f, st)| {
                vec![
                    Cell::text(format!("{} · {}", f.isin, name_of(input, &f.isin))),
                    Cell::Money(f.value0),
                    Cell::Pct(f.mu),
                    Cell::Pct(f.sigma),
                    st.map(|x| Cell::text(format!("{} years", num(x.years, 1)))).unwrap_or(Cell::Missing),
                    Cell::opt_signed_pct(infl.map(|i| (1.0 + f.mu) / (1.0 + i) - 1.0)),
                ]
            })
            .collect();
        r.h3("Assumptions per fund");
        r.table(
            Table::new(
                &["Fund", "Current value", "Exp. return", "Volatility", "History used", "Exp. real return"],
                &[42.0, 13.0, 12.0, 11.0, 12.0, 14.0],
                rows,
            )
            .titled("Assumptions per fund")
            .align(4, Align::R),
        );
    }
    let views: [(bool, &str); 2] = if input.proj_ex_deposits {
        [(true, "Everything except deposits and cash"), (false, "Everything")]
    } else {
        [(false, "Everything"), (true, "Everything except deposits and cash")]
    };
    for (k, (ex, label)) in views.iter().enumerate() {
        let pts = input.projection.view(*ex);
        if pts.len() < 2 {
            continue;
        }
        let what = if *ex { "funds and pension plans only" } else { "funds + plans + deposits + cash" };
        if k == 0 {
            let series = vec![
                Series { name: "Favourable (P90)".into(), color: GREEN, points: pts.iter().map(|p| (p.date, p.p90)).collect() },
                Series { name: "Median (P50)".into(), color: ACCENT, points: pts.iter().map(|p| (p.date, p.p50)).collect() },
                Series { name: "Adverse (P10)".into(), color: RED, points: pts.iter().map(|p| (p.date, p.p10)).collect() },
                Series { name: "Capital contributed".into(), color: MUTED, points: pts.iter().map(|p| (p.date, p.contributed)).collect() },
            ];
            r.chart(format!("Monte Carlo simulation — {label} ({what}); 1,000 scenarios"), series, 60.0, AxisFmt::Money);
        }
        r.h3(format!("Year-by-year scenarios — {label} ({what})"));
        r.table(scenario_table(scenario_rows(pts, input.horizon_years, infl)).titled(format!("Scenarios — {label}")));
        if let Some(last) = pts.last() {
            let real = infl
                .map(|i| {
                    format!(
                        " Discounting inflation of {} a year, the median equals {} in today's euros.",
                        pct(i),
                        eur(last.p50 / (1.0 + i).powf(input.horizon_years as f64))
                    )
                })
                .unwrap_or_default();
            r.para(
                format!(
                    "{label}: with the scheduled contributions, by {} the simulated median value would be {} (contributed: {}; gain: {}). With 80% probability it would be between {} and {}.{}",
                    last.date.year(),
                    eur(last.p50),
                    eur(last.contributed),
                    signed_eur(last.p50 - last.contributed),
                    eur(last.p10),
                    eur(last.p90),
                    real
                ),
                ParaStyle::Body,
            );
        }
    }

    // ---------- 10b. detail per fund / plan (excluding deposits and cash)
    let funds_detail: Vec<&(String, Vec<calc::ProjectionPoint>)> = input
        .projection
        .per_fund
        .iter()
        .filter(|(_, pts)| pts.len() > 1 && pts.last().is_some_and(|l| l.p50 > 0.005 || l.contributed > 0.005))
        .collect();
    if !funds_detail.is_empty() {
        r.h2("scenarios", "10b. Scenarios by fund and plan (excluding deposits and cash)");
        r.para(
            "Detail of each fund and pension plan with the scheduled contributions: contributions to the portfolio are split month by month according to the target allocation (with rebalancing), and those aimed at a specific fund or plan go to it, respecting the plans' annual caps. \"Contributed\" is the fund's current value plus what it receives (median across scenarios). Percentiles are not additive: the sum of the per-fund medians does not exactly match the median of the total.",
            ParaStyle::Note,
        );
        let series: Vec<Series> = funds_detail
            .iter()
            .enumerate()
            .map(|(i, (id, pts))| Series {
                name: short(&name_of(input, id), 34),
                color: PALETTE[i % PALETTE.len()],
                points: pts.iter().map(|p| (p.date, p.p50)).collect(),
            })
            .collect();
        r.chart("Projected median value (P50) of each fund and plan", series, 55.0, AxisFmt::Money);
        for (id, pts) in funds_detail {
            let kind = if data::is_dgs(id) { "pension plan" } else { "fund" };
            r.h3(format!("{} · {} ({kind})", id, short(&name_of(input, id), 60)));
            r.table(scenario_table(scenario_rows(pts, input.horizon_years, infl)).titled(format!("{id} scenarios")));
            if let (Some(first), Some(last)) = (pts.first(), pts.last()) {
                r.para(
                    format!(
                        "Current value {} → by {} median {} (contributed {}; gain {}). 80% range: {} – {}.",
                        eur(first.p50),
                        last.date.year(),
                        eur(last.p50),
                        eur(last.contributed),
                        signed_eur(last.p50 - last.contributed),
                        eur(last.p10),
                        eur(last.p90)
                    ),
                    ParaStyle::Small,
                );
            }
        }
    }

    // ---------- 11. methodology
    r.h2("methodology", "11. Methodology and disclaimer");
    for t in [
        "Prices: Financial Times (funds and ETFs, by ISIN), justETF (fallback for ETFs) and comparadorfondos.com (Spanish pension plans, by DGS code). The latest net asset value stored in the local cache is used.",
        "Factsheets: key facts, ongoing charges and Morningstar risk measures (alpha, beta, information ratio, R², Sharpe ratio, standard deviation) from the Financial Times fund pages; plan type, management company, depositary and fees of Spanish pension plans from comparadorfondos.com. They are the last downloaded copy (date shown in each factsheet).",
        "Ratios computed by the app: annualised return (CAGR), volatility (annualised standard deviation of month-end returns), Sharpe ratio ((return − risk-free) / volatility), Sortino ratio ((return − risk-free) / downside deviation of monthly returns below the monthly risk-free rate) and maximum drawdown; the risk-free rate is the ECB deposit facility rate. Calendar-year returns use the last price of each year; the current year is year-to-date (YTD).",
        "Interest rates: ECB Data Portal (FM dataset: key ECB interest rates; MPD dataset: Eurosystem/ECB staff macroeconomic projections, whose EURIBOR and 10-year yield figures are market-based technical assumptions) and FRED, Federal Reserve Bank of St. Louis (fed funds target range DFEDTARL/DFEDTARU and the FOMC Summary of Economic Projections series FEDTARMD, FEDTARRL, FEDTARRH, PCECTPIMD, GDPC1MD, UNRATEMD and FEDTARMDLR).",
        "Tax: Spanish savings income tax (IRPF) brackets under Spanish rules (19% up to €6,000, 21% up to €50,000, 23% up to €200,000, 27% up to €300,000 and 30% above). Spanish pension plans are taxed as employment income when withdrawn, so the report's tax estimate is only indicative.",
        "Simulation: monthly Monte Carlo using each fund's historical compound annual growth rate (CAGR) and volatility (up to 10 years), a 0.8 correlation between funds, and the purchase fees, custody fees and other costs from the settings. In each scenario every contribution to the portfolio is split according to the target allocation, rebalancing on the simulated values and respecting the pension plans' annual caps; whatever does not fit stays in cash. Deposits grow to their net value at maturity and then turn into cash, which earns the cash rate from the settings. \"Everything except deposits and cash\" shows funds and pension plans only; its contributed capital is what is invested in them.",
        "This report is a personal tracking tool, not investment advice. Past performance does not guarantee future returns.",
    ] {
        r.bullet(t, Tone::Muted);
    }
    r
}

// ------------------------------------------------------------- 5. factsheets
fn factsheets(r: &mut Report, input: &ReportInput, ids: &[String]) {
    r.h2("factsheets", "5. Fund and plan factsheets");
    if ids.is_empty() {
        r.para("No funds or plans tracked yet.", ParaStyle::Muted);
        return;
    }
    let (rf, rf_txt) = risk_free(input);
    r.para(
        format!(
            "Key facts and published risk measures of every fund, ETF and pension plan tracked (holdings, target allocation and recurring contributions), plus ratios computed by the app from the price history. Risk-free rate used for the Sharpe and Sortino ratios: {rf_txt}."
        ),
        ParaStyle::Small,
    );

    // costs overview
    let value_of = |id: &str| input.positions.iter().find(|p| p.isin == id).map(|p| p.value).unwrap_or(0.0);
    let rows: Vec<Vec<Cell>> = ids
        .iter()
        .map(|id| {
            let ocf = input.fund_info.get(id).and_then(|f| f.ongoing_charge_pct);
            let v = value_of(id);
            vec![
                Cell::text(short(&format!("{} · {}", id, name_of(input, id)), 60)),
                Cell::text(kind_of(id)),
                ocf.map(|x| Cell::Pct(x / 100.0)).unwrap_or(Cell::Missing),
                Cell::Money(v),
                ocf.map(|x| Cell::Money(v * x / 100.0)).unwrap_or(Cell::Missing),
            ]
        })
        .collect();
    r.h3("Costs overview");
    r.table(
        Table::new(&["Fund / plan", "Type", "Ongoing charge", "Value held", "Cost per year"], &[42.0, 17.0, 15.0, 13.0, 14.0], rows)
            .titled("Costs overview"),
    );
    let with_ocf: Vec<(&String, f64)> =
        ids.iter().filter_map(|id| input.fund_info.get(id).and_then(|f| f.ongoing_charge_pct).map(|x| (id, x))).collect();
    if let (Some(lo), Some(hi)) = (
        with_ocf.iter().min_by(|a, b| a.1.total_cmp(&b.1)),
        with_ocf.iter().max_by(|a, b| a.1.total_cmp(&b.1)),
    ) {
        let held: f64 = with_ocf.iter().map(|(id, _)| value_of(id)).sum();
        let cost: f64 = with_ocf.iter().map(|(id, x)| value_of(id) * x / 100.0).sum();
        let mut t = if with_ocf.len() > 1 {
            format!(
                "Ongoing charges range from {} ({}) to {} ({}).",
                pct(lo.1 / 100.0),
                short(&name_of(input, lo.0), 40),
                pct(hi.1 / 100.0),
                short(&name_of(input, hi.0), 40)
            )
        } else {
            format!("Ongoing charge of {}: {}.", short(&name_of(input, lo.0), 40), pct(lo.1 / 100.0))
        };
        if held > 0.0 {
            t.push_str(&format!(
                " Weighted by current value, the holdings cost {} a year (about {} on {}), deducted inside the fund price.",
                pct(cost / held),
                eur(cost),
                eur(held)
            ));
        }
        r.para(t, ParaStyle::Small);
    } else {
        r.para("No ongoing charges downloaded yet — press Refresh in the app.", ParaStyle::Muted);
    }

    for id in ids {
        let info = input.fund_info.get(id);
        let pension = data::is_dgs(id);
        r.h3(format!("{} · {} ({})", short(&name_of(input, id), 70), id, kind_of(id)));
        match info {
            Some(f) => {
                let mut rows: Vec<Vec<Cell>> = f.facts.iter().map(|(k, v)| vec![Cell::text(k.clone()), Cell::text(v.clone())]).collect();
                rows.push(vec![Cell::text("Source"), Cell::text(f.source.clone())]);
                rows.push(vec![Cell::text("Downloaded"), Cell::text(f.fetched.clone())]);
                r.table(Table::new(&["Key fact", "Value"], &[32.0, 68.0], rows).titled(format!("{id} key facts")));
            }
            None => r.para("No factsheet downloaded yet — press Refresh in the app.", ParaStyle::Muted),
        }

        // ratios computed locally
        if let Some(fr) = input.histories.get(id).and_then(|h| calc::fund_ratios(h, rf)) {
            let rows: Vec<Vec<Cell>> = fr
                .periods
                .iter()
                .map(|p| {
                    vec![
                        Cell::text(p.label.clone()),
                        Cell::SignedPct(p.annual_return),
                        Cell::Pct(p.volatility),
                        Cell::opt_num(p.sharpe, 2),
                        Cell::opt_num(p.sortino, 2),
                        Cell::SignedPct(p.max_drawdown),
                    ]
                })
                .collect();
            r.table(
                Table::new(
                    &["Period", "Annualised return", "Volatility", "Sharpe", "Sortino", "Max drawdown"],
                    &[22.0, 17.0, 14.0, 12.0, 12.0, 15.0],
                    rows,
                )
                .titled(format!("{id} ratios")),
            );
            if !fr.calendar.is_empty() {
                let this_year = fr.last.map(|l| l.0.year()).unwrap_or(0);
                let mut headers = vec!["Year".to_string()];
                let mut row = vec![Cell::text("Return")];
                for (y, v) in &fr.calendar {
                    headers.push(if *y == this_year { format!("{y} YTD") } else { y.to_string() });
                    row.push(Cell::SignedPct(*v));
                }
                let mut widths = vec![12.0];
                widths.extend(std::iter::repeat_n(10.0, fr.calendar.len()));
                // keep year columns narrow when there are only a few years
                if fr.calendar.len() < 8 {
                    headers.push(String::new());
                    row.push(Cell::Empty);
                    widths.push(10.0 * (8 - fr.calendar.len()) as f32);
                }
                r.table(Table::new(&headers, &widths, vec![row]).titled(format!("{id} calendar years")));
            }
            let month = |m: Option<(NaiveDate, f64)>| {
                m.map(|(d, v)| format!("{} ({})", signed_pct(v), d.format("%Y-%m"))).unwrap_or_else(|| "—".into())
            };
            r.para(
                format!(
                    "Best month: {}; worst month: {}; positive months: {}; current drawdown from the all-time high: {}; history since {}{}. Risk-free rate: {}.",
                    month(fr.best_month),
                    month(fr.worst_month),
                    fr.positive_months.map(pct).unwrap_or_else(|| "—".into()),
                    fr.current_drawdown.map(signed_pct).unwrap_or_else(|| "—".into()),
                    fr.first_date.map(date_str).unwrap_or_else(|| "—".into()),
                    fr.last.map(|(d, p)| format!(" (last price {} on {})", num(p, 4), date_str(d))).unwrap_or_default(),
                    pct(fr.risk_free)
                ),
                ParaStyle::Note,
            );
        } else {
            r.para("Not enough price history to compute ratios.", ParaStyle::Muted);
        }

        // published risk measures
        if let Some(f) = info.filter(|f| !f.risk.is_empty()) {
            let rows: Vec<Vec<Cell>> = f
                .risk
                .iter()
                .map(|m| {
                    vec![
                        Cell::text(m.period.clone()),
                        Cell::opt_num(m.alpha, 2),
                        Cell::opt_num(m.beta, 2),
                        Cell::opt_num(m.information_ratio, 2),
                        Cell::opt_num(m.r_squared, 2),
                        Cell::opt_num(m.sharpe, 2),
                        m.std_dev.map(|x| Cell::Pct(x / 100.0)).unwrap_or(Cell::Missing),
                    ]
                })
                .collect();
            r.table(
                Table::new(
                    &["Period", "Alpha", "Beta", "Information ratio", "R²", "Sharpe", "Std. dev."],
                    &[18.0, 12.0, 12.0, 16.0, 12.0, 12.0, 14.0],
                    rows,
                )
                .titled(format!("{id} published risk")),
            );
            r.para(
                format!(
                    "Published risk measures (Morningstar){}{}. Alpha, beta, information ratio and R² are relative to that benchmark.",
                    f.benchmark.as_ref().map(|b| format!(" relative to {b}")).unwrap_or_default(),
                    f.risk_as_of.as_ref().map(|d| format!(", as of {d}")).unwrap_or_default()
                ),
                ParaStyle::Note,
            );
        } else if info.is_some() && !pension {
            r.para("No published risk measures available for this fund.", ParaStyle::Note);
        }
        if pension {
            r.para(
                "Spanish pension plan: withdrawals are taxed as employment income (work income) in the Spanish IRPF, and the money is illiquid until one of the legal liquidity events (retirement, disability, death, long-term unemployment, serious illness, or contributions older than 10 years).",
                ParaStyle::Note,
            );
        }
    }
}

// ---------------------------------------------------------- 9. rate outlook
fn bp(v: f64) -> String {
    format!("{} bp", num(v.abs() * 100.0, 0))
}

fn rates_outlook(r: &mut Report, input: &ReportInput, deps: &[(&Deposit, DepositCalc)]) {
    r.h2("rates", "9. Interest-rate outlook: ECB and Federal Reserve");
    let Some(rt) = input.rates.as_ref() else {
        r.para("No interest-rate outlook downloaded yet — press Refresh in the app.", ParaStyle::Muted);
        return;
    };
    let today = calc::today();
    let next_year = today.year() + 1;
    let parse_d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
    let date_cell = |s: &str| parse_d(s).map(Cell::Date).unwrap_or_else(|| Cell::text(s));

    // current policy rates
    let mut rows: Vec<Vec<Cell>> =
        rt.ecb_rates.iter().map(|(n, v, d)| vec![Cell::text(format!("ECB {}", n.to_lowercase())), Cell::Pct(v / 100.0), date_cell(d)]).collect();
    let fed_mid = rt.fed_target.as_ref().map(|(l, u, _)| (l + u) / 2.0);
    if let Some((l, u, d)) = &rt.fed_target {
        rows.push(vec![Cell::text(format!("Fed funds target range ({} – {})", pct(l / 100.0), pct(u / 100.0))), Cell::Pct((l + u) / 200.0), date_cell(d)]);
    }
    r.h3("Current policy rates");
    if rows.is_empty() {
        r.para("Policy rates not available.", ParaStyle::Muted);
    } else {
        r.table(Table::new(&["Rate", "Level", "As of"], &[60.0, 16.0, 24.0], rows).titled("Policy rates").align(2, Align::R));
        r.para("For the Fed the level shown is the midpoint of the target range.", ParaStyle::Note);
    }

    // ECB staff projections
    let ecb_dfr = rt.ecb_rates.iter().find(|x| x.0.starts_with("Deposit")).map(|x| x.1);
    r.h3(format!("ECB/Eurosystem staff macroeconomic projections{}", rt.ecb_exercise.as_ref().map(|e| format!(" — {e}")).unwrap_or_default()));
    if rt.ecb_proj.is_empty() {
        r.para("ECB staff projections not available.", ParaStyle::Muted);
    } else {
        let p = |v: Option<f64>| v.map(|x| Cell::Pct(x / 100.0)).unwrap_or(Cell::Missing);
        let rows: Vec<Vec<Cell>> = rt
            .ecb_proj
            .iter()
            .map(|y| vec![Cell::text(y.year.to_string()), p(y.euribor_3m), p(y.yield_10y), p(y.inflation), p(y.gdp), p(y.unemployment)])
            .collect();
        r.table(
            Table::new(
                &["Year", "3M EURIBOR (assumption)", "10-year yield (assumption)", "HICP inflation", "Real GDP growth", "Unemployment"],
                &[10.0, 20.0, 20.0, 15.0, 15.0, 15.0],
                rows,
            )
            .titled("ECB staff projections"),
        );
        r.para(
            "EURIBOR and 10-year government bond yields are the market-based technical assumptions used by ECB/Eurosystem staff (derived from futures and forward rates; annual averages) — they are not a forecast of ECB policy decisions. Inflation, GDP and unemployment are the staff projections (annual averages).",
            ParaStyle::Note,
        );
    }

    // FOMC SEP
    r.h3("Federal Reserve: FOMC Summary of Economic Projections");
    if rt.fed_proj.is_empty() && rt.fed_longer_run.is_none() {
        r.para("FOMC projections not available.", ParaStyle::Muted);
    } else {
        let p = |v: Option<f64>| v.map(|x| Cell::Pct(x / 100.0)).unwrap_or(Cell::Missing);
        let mut rows: Vec<Vec<Cell>> = rt
            .fed_proj
            .iter()
            .map(|y| {
                let range = match (y.low, y.high) {
                    (Some(l), Some(h)) => Cell::text(format!("{} – {}", pct(l / 100.0), pct(h / 100.0))),
                    _ => Cell::Missing,
                };
                vec![Cell::text(y.year.to_string()), p(y.median), range, p(y.pce_inflation), p(y.gdp), p(y.unemployment)]
            })
            .collect();
        if let Some((v, d)) = &rt.fed_longer_run {
            rows.push(vec![Cell::text(format!("Longer run (SEP {d})")), Cell::Pct(v / 100.0), Cell::Missing, Cell::Missing, Cell::Missing, Cell::Missing]);
        }
        r.table(
            Table::new(
                &["Year", "Median fed funds", "Range (low – high)", "PCE inflation", "Real GDP growth", "Unemployment"],
                &[24.0, 17.0, 19.0, 14.0, 15.0, 14.0],
                rows,
            )
            .titled("FOMC projections")
            .align(2, Align::R),
        );
        r.para(
            "Median and range of the FOMC participants' projections of the appropriate fed funds rate at the end of each year (the \"dot plot\"); inflation (PCE), GDP growth and unemployment are fourth-quarter medians. They are projections, not commitments.",
            ParaStyle::Note,
        );
    }

    // chart: current level + yearly path
    let mut series = vec![];
    let mut ecb_pts: Vec<(NaiveDate, f64)> = ecb_dfr.map(|v| vec![(today, v)]).unwrap_or_default();
    for y in rt.ecb_proj.iter().filter(|y| y.year > today.year()) {
        if let (Some(v), Some(d)) = (y.euribor_3m, NaiveDate::from_ymd_opt(y.year, 12, 31)) {
            ecb_pts.push((d, v));
        }
    }
    if ecb_pts.len() > 1 {
        series.push(Series { name: "ECB: 3M EURIBOR assumption".into(), color: ACCENT, points: ecb_pts });
    }
    let mut fed_pts: Vec<(NaiveDate, f64)> = fed_mid.map(|v| vec![(today, v)]).unwrap_or_default();
    for y in rt.fed_proj.iter().filter(|y| y.year > today.year()) {
        if let (Some(v), Some(d)) = (y.median, NaiveDate::from_ymd_opt(y.year, 12, 31)) {
            fed_pts.push((d, v));
        }
    }
    if fed_pts.len() > 1 {
        series.push(Series { name: "Fed: fed funds median projection".into(), color: PALETTE[1], points: fed_pts });
    }
    if !series.is_empty() {
        r.blocks.push(Block::LineChart(LineChart {
            title: "Expected path of short-term rates (%)".into(),
            series,
            height: 45.0,
            fmt: AxisFmt::Percent,
            markers: true,
        }));
        r.para(
            "The first point of each line is today's level (ECB deposit facility rate; Fed target-range midpoint); the following points are plotted at the end of each year (ECB: annual-average EURIBOR assumption; Fed: end-of-year median).",
            ParaStyle::Note,
        );
    }

    // key points
    r.h3("What it means");
    let mut points: Vec<(String, Tone)> = vec![];
    if let (Some(mid), Some(y)) = (fed_mid, rt.fed_proj.iter().find(|y| y.year == next_year).or_else(|| rt.fed_proj.iter().find(|y| y.year > today.year())))
    {
        if let Some(m) = y.median {
            let d = m - mid;
            let what = if d < -0.06 {
                format!("about {} of cuts (≈ {} quarter-point moves)", bp(d), num((d.abs() / 0.25).round(), 0))
            } else if d > 0.06 {
                format!("about {} of hikes (≈ {} quarter-point moves)", bp(d), num((d / 0.25).round(), 0))
            } else {
                "no change".into()
            };
            let lr = rt.fed_longer_run.as_ref().map(|(v, _)| format!(" The longer-run (neutral) median is {}.", pct(v / 100.0))).unwrap_or_default();
            points.push((
                format!(
                    "Fed: the FOMC median projects {} at the end of {}, against a current target midpoint of {} — {}.{}",
                    pct(m / 100.0),
                    y.year,
                    pct(mid / 100.0),
                    what,
                    lr
                ),
                Tone::Accent,
            ));
        }
    }
    let euribor_at = |year: i32| -> Option<(i32, f64)> {
        rt.ecb_proj
            .iter()
            .filter(|p| p.euribor_3m.is_some())
            .min_by_key(|p| (p.year - year).abs())
            .and_then(|p| p.euribor_3m.map(|v| (p.year, v)))
    };
    if let Some((yr, e)) = euribor_at(next_year) {
        let path: Vec<String> =
            rt.ecb_proj.iter().filter_map(|p| p.euribor_3m.map(|v| format!("{} in {}", pct(v / 100.0), p.year))).collect();
        let vs = ecb_dfr
            .map(|d| {
                let diff = e - d;
                let dir = if diff < -0.06 {
                    format!("{} below", bp(diff))
                } else if diff > 0.06 {
                    format!("{} above", bp(diff))
                } else {
                    "in line with".into()
                };
                format!(" — {dir} the current deposit facility rate of {}", pct(d / 100.0))
            })
            .unwrap_or_default();
        points.push((
            format!(
                "ECB: markets price a 3-month EURIBOR averaging {} in {}{} (path: {}). This is the market assumption used by ECB staff, not an ECB forecast of its own rates.",
                pct(e / 100.0),
                yr,
                vs,
                path.join(", ")
            ),
            Tone::Accent,
        ));
    }
    let infl: Vec<(i32, f64)> = rt.ecb_proj.iter().filter_map(|p| p.inflation.map(|v| (p.year, v))).collect();
    if let Some(&(ly, lv)) = infl.last() {
        let path: Vec<String> = infl.iter().map(|(y, v)| format!("{} in {y}", pct(v / 100.0))).collect();
        let verdict = if (lv - 2.0).abs() <= 0.2 {
            "close to the ECB's 2% target"
        } else if lv < 2.0 {
            "below the ECB's 2% target"
        } else {
            "above the ECB's 2% target"
        };
        points.push((format!("Euro-area inflation (HICP) is projected at {} — {verdict} by {ly}.", path.join(", ")), Tone::Normal));
    }
    if let Some((yr, e)) = euribor_at(next_year) {
        let c = input.settings.cash_rate_pct;
        let (t, tone) = if c > e + 0.25 {
            (
                format!(
                    "Your cash return setting ({}) is above the market path for short-term rates ({} in {yr}); savings accounts usually pay less than EURIBOR, so the simulation may overstate the return on cash — consider lowering it.",
                    pct(c / 100.0),
                    pct(e / 100.0)
                ),
                Tone::Warning,
            )
        } else if c < e - 1.0 {
            (
                format!(
                    "Your cash return setting ({}) is well below the market path for short-term rates ({} in {yr}): the simulation is conservative, and competitive savings accounts or deposits may pay more.",
                    pct(c / 100.0),
                    pct(e / 100.0)
                ),
                Tone::Normal,
            )
        } else {
            (
                format!(
                    "Your cash return setting ({}) is consistent with the market path for short-term rates ({} in {yr}).",
                    pct(c / 100.0),
                    pct(e / 100.0)
                ),
                Tone::Positive,
            )
        };
        points.push((t, tone));
        for (x, dc) in deps.iter().filter(|(_, c)| !c.matured) {
            if let Some((my, me)) = euribor_at(dc.maturity.year()) {
                let (t, tone) = if x.tae > me + 0.25 {
                    (
                        format!(
                            "Deposit \"{}\" (APY {}%) matures on {}: with the 3-month EURIBOR assumed at {} in {my}, renewing at a similar rate is unlikely (renewal risk).",
                            x.name,
                            num(x.tae, 2),
                            date_str(dc.maturity),
                            pct(me / 100.0)
                        ),
                        Tone::Warning,
                    )
                } else {
                    (
                        format!(
                            "Deposit \"{}\" (APY {}%) matures on {}: its rate is in line with or below the EURIBOR assumption for {my} ({}), so renewal at a similar rate looks feasible.",
                            x.name,
                            num(x.tae, 2),
                            date_str(dc.maturity),
                            pct(me / 100.0)
                        ),
                        Tone::Normal,
                    )
                };
                points.push((t, tone));
            }
        }
    }
    if points.is_empty() {
        r.para("Not enough data to compare the rate paths.", ParaStyle::Muted);
    }
    for (t, tone) in points {
        r.bullet(t, tone);
    }
    r.para(
        format!(
            "Sources: ECB Data Portal — FM dataset (key ECB interest rates) and MPD dataset (Eurosystem/ECB staff macroeconomic projections); FRED, Federal Reserve Bank of St. Louis / Federal Reserve Board — DFEDTARL and DFEDTARU (target range) and the Summary of Economic Projections series FEDTARMD, FEDTARRL, FEDTARRH, PCECTPIMD, GDPC1MD, UNRATEMD and FEDTARMDLR. Downloaded on {}.",
            rt.fetched
        ),
        ParaStyle::Note,
    );
    if !rt.errors.is_empty() {
        r.para("Some sources could not be downloaded:", ParaStyle::Note);
        for e in &rt.errors {
            r.bullet(e.clone(), Tone::Muted);
        }
    }
}

// ------------------------------------------------------------------- insights
/// Automatic observations about the portfolio.
#[allow(clippy::too_many_arguments)]
fn insights(
    input: &ReportInput,
    total: f64,
    funds: f64,
    deps: f64,
    cash: f64,
    invested: f64,
    pnl: f64,
    xirr: Option<f64>,
    infl: Option<f64>,
    dfr: Option<f64>,
) -> Vec<(String, Tone)> {
    let mut out: Vec<(String, Tone)> = vec![];
    if total <= 0.0 {
        out.push(("No assets recorded yet: add purchases, deposits or cash in the app.".into(), Tone::Muted));
        return out;
    }
    out.push((
        format!(
            "Total net worth is {}: {} in funds and plans, {} in deposits and {} in cash.",
            eur(total),
            pct(funds / total),
            pct(deps / total),
            pct(cash / total)
        ),
        Tone::Accent,
    ));
    if invested > 0.0 {
        let mut t = format!(
            "The fund portfolio shows a cumulative result of {} ({}) on {} invested.",
            signed_eur(pnl),
            signed_pct(pnl / invested),
            eur(invested)
        );
        if let Some(x) = xirr {
            t.push_str(&format!(" The annualised return based on purchase dates (IRR) is {}.", signed_pct(x)));
            if let Some(i) = infl {
                t.push_str(&format!(
                    " In real terms (net of expected inflation of {}) it would be {}.",
                    pct(i),
                    signed_pct((1.0 + x) / (1.0 + i) - 1.0)
                ));
            }
        }
        out.push((t, Tone::sign(pnl)));
    }
    // concentration
    if funds > 0.0 {
        if let Some(top) = input.positions.iter().max_by(|a, b| a.value.total_cmp(&b.value)) {
            let w = top.value / funds;
            let hhi: f64 = input.positions.iter().map(|p| (p.value / funds).powi(2)).sum();
            let eff = if hhi > 0.0 { 1.0 / hhi } else { 0.0 };
            out.push((
                format!(
                    "The largest holding is \"{}\", at {} of the fund portfolio. Effective number of holdings: {} (1 = fully concentrated).{}",
                    top.name,
                    pct(w),
                    num(eff, 1),
                    if w > 0.6 { " That fund should itself be well diversified (e.g. a global index fund)." } else { "" }
                ),
                if w > 0.6 { Tone::Warning } else { Tone::Accent },
            ));
        }
    }
    // allocation
    let total_pct: f64 = input.allocations.iter().map(|a| a.pct).sum();
    let value_of = |id: &str| input.positions.iter().find(|p| p.isin == id).map(|p| p.value).unwrap_or(0.0);
    if total_pct > 0.0 {
        let cur_total: f64 = input.allocations.iter().map(|a| value_of(&a.isin)).sum();
        if cur_total > 0.0 {
            let worst = input
                .allocations
                .iter()
                .map(|a| (a, value_of(&a.isin) / cur_total - a.pct / total_pct))
                .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
            if let Some((a, dev)) = worst {
                if dev.abs() > 0.05 {
                    out.push((
                        format!(
                            "\"{}\" deviates {} points from its target weight. Upcoming contributions can be directed to underweight funds to correct this without selling.",
                            name_of(input, &a.isin),
                            num(dev * 100.0, 1)
                        ),
                        Tone::Warning,
                    ));
                } else {
                    out.push(("The portfolio is in line with the target allocation (deviations below 5 points).".into(), Tone::Positive));
                }
            }
        }
    }
    // liquidity
    let liq = (cash + deps) / total;
    if let Some(i) = infl {
        if cash > 0.0 && liq > 0.3 {
            out.push((
                format!(
                    "Liquidity (cash + deposits) makes up {} of net worth. Uninvested cash loses roughly {} of purchasing power per year to expected inflation; {}",
                    pct(liq),
                    pct(i),
                    dfr.map(|r| format!("an interest-bearing account or a deposit close to the ECB rate ({}) would partly offset this.", pct(r)))
                        .unwrap_or_else(|| "consider an interest-bearing account or a deposit.".into())
                ),
                Tone::Warning,
            ));
        }
    }
    // deposits
    let today = calc::today();
    for x in &input.deposits {
        let c = calc::deposit_status(x, &input.settings);
        let days = (c.maturity - today).num_days();
        if (0..=45).contains(&days) {
            out.push((
                format!(
                    "Deposit \"{}\" matures on {} (in {} days) with {} net: decide whether to renew or invest it.",
                    x.name,
                    date_str(c.maturity),
                    days,
                    eur(c.final_net)
                ),
                Tone::Accent,
            ));
        } else if c.matured {
            out.push((
                format!("Deposit \"{}\" matured on {}: the amount should now be in cash or reinvested.", x.name, date_str(c.maturity)),
                Tone::Warning,
            ));
        }
    }
    // risk
    if funds > 0.0 {
        let vol_w: f64 = input
            .positions
            .iter()
            .filter_map(|p| input.histories.get(&p.isin).and_then(|h| calc::fund_stats(h, 5)).map(|s| s.vol * p.value))
            .sum::<f64>()
            / funds;
        if vol_w > 0.0 {
            out.push((
                format!(
                    "Weighted average volatility of the funds: {}. A 20% market fall would mean a temporary loss of about {}; a 35% fall (as in 2008 or 2020), about {}.",
                    pct(vol_w),
                    eur(funds * 0.20),
                    eur(funds * 0.35)
                ),
                Tone::Muted,
            ));
        }
    }
    // costs
    let fees: f64 = input.positions.iter().map(|p| p.buy_fees + p.custody_accrued).sum();
    if invested > 0.0 && fees > 0.0 {
        out.push((
            format!(
                "Cumulative explicit costs (purchase fees and custody fees): {} ({} of invested capital).",
                eur(fees),
                pct(fees / invested)
            ),
            Tone::Muted,
        ));
    }
    // contributions
    let yearly: f64 = input
        .plans
        .iter()
        .filter(|p| p.end.is_none_or(|e| e >= today))
        .map(|p| p.amount * 12.0 / p.every_months.max(1) as f64)
        .sum();
    if yearly > 0.0 {
        out.push((format!("Recurring contributions of {} per year are scheduled.", eur(yearly)), Tone::Accent));
    }
    if input.positions.iter().any(|p| data::is_dgs(&p.isin)) {
        out.push((
            "The portfolio includes Spanish pension plans (DGS code): withdrawals are taxed as employment income and are only possible in the contingencies or liquidity cases provided for by Spanish law.".into(),
            Tone::Muted,
        ));
    }
    out
}
