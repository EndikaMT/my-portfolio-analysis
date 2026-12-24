//! Report content: builds the format-neutral [`Report`] from a [`ReportInput`] snapshot.
//! Written once; the renderers only lay the blocks out.

use super::ReportInput;
use super::model::*;
use crate::calc::{self, DepositCalc, Range, eur, num, pct};
use crate::data::{self, EcbData};
use crate::db::{Deposit, Plan};
use chrono::{Datelike, Local, Months, NaiveDate};
use std::collections::BTreeMap;

fn today_eur() -> &'static str {
    t!("Median in today's €", "Mediana en € de hoy")
}

fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>().trim_end())
    }
}

fn freq(every: u32) -> String {
    match every {
        1 => t!("Monthly", "Mensual").into(),
        2 => t!("Every 2 months", "Cada 2 meses").into(),
        3 => t!("Quarterly", "Trimestral").into(),
        6 => t!("Half-yearly", "Semestral").into(),
        12 => t!("Yearly", "Anual").into(),
        n => tf!("Every {n} months", "Cada {n} meses"),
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
    if data::is_dgs(id) { t!("Spanish pension plan", "Plan de pensiones") } else { t!("Fund / ETF", "Fondo / ETF") }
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
        Some((v, d)) => (
            v,
            tf!("the ECB deposit facility rate, {} (as of {})", "el tipo de la facilidad de depósito del BCE, {} (a {})", pct(v), local_date(&d)),
        ),
        None => (
            0.0,
            tf!(
                "{} (no ECB deposit facility rate downloaded yet)",
                "{} (aún no se ha descargado el tipo de la facilidad de depósito del BCE)",
                calc::pct_body("0")
            ),
        ),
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
        &[
            t!("Year", "Año"),
            t!("Contributed", "Aportado"),
            t!("Adverse P10", "Pesimista P10"),
            t!("Median P50", "Mediana P50"),
            t!("Favourable P90", "Optimista P90"),
            t!("Mean", "Media"),
            today_eur(),
        ],
        &[10.0, 15.0, 15.0, 15.0, 15.0, 15.0, 17.0],
        rows,
    )
}

/// Builds the whole report.
pub fn build(input: &ReportInput) -> Report {
    let mut r = Report {
        title: crate::APP_NAME.to_string(),
        subtitle: t!("Performance, portfolio analysis and outlook", "Rentabilidad, análisis de la cartera y previsiones").into(),
        generated: Local::now().format(t!("%Y-%m-%d %H:%M", "%d/%m/%Y %H:%M")).to_string(),
        blocks: vec![],
        lang: crate::i18n::lang(),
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
    r.h2("summary", t!("1. Executive summary", "1. Resumen ejecutivo"));
    r.kpis(vec![
        kpi(t!("Total net worth", "Patrimonio total"), Cell::Money(total)),
        kpi(t!("Funds, ETFs and plans", "Fondos, ETF y planes"), Cell::Money(funds_value)),
        kpi(t!("Deposits", "Depósitos"), Cell::Money(dep_value)),
        kpi(t!("Cash", "Efectivo"), Cell::Money(cash)),
        kpi(t!("Invested capital (funds)", "Capital invertido (fondos)"), Cell::Money(invested)),
        kpi_t(t!("Unrealised gain", "Ganancia latente"), Cell::SignedMoney(pnl), Tone::sign(pnl)),
        kpi_t(t!("Cumulative return", "Rentabilidad acumulada"), Cell::SignedPct(pnl_pct), Tone::sign(pnl)),
        kpi_t(t!("Annual IRR (XIRR)", "TIR anual (XIRR)"), Cell::opt_signed_pct(xirr), xirr.map(Tone::sign).unwrap_or(Tone::Normal)),
        kpi(t!("Purchase fees", "Comisiones de compra"), Cell::Money(buy_fees)),
        kpi(t!("Estimated custody fees", "Custodia estimada"), Cell::Money(custody)),
        kpi(t!("Spanish tax (IRPF) if sold today", "IRPF si se vendiera hoy"), Cell::Money(tax)),
        kpi_t(t!("Net gain after IRPF", "Ganancia neta tras IRPF"), Cell::SignedMoney(pnl - tax), Tone::sign(pnl - tax)),
    ]);
    r.h3(t!("Key points", "Puntos clave"));
    for (txt, tone) in insights(input, total, funds_value, dep_value, cash, invested, pnl, xirr, infl, dfr) {
        r.bullet(txt, tone);
    }

    // ---------- 2. treasury
    r.h2("treasury", t!("2. Treasury", "2. Tesorería"));
    let mut parts: Vec<(String, f64)> = input.positions.iter().map(|p| (short(&p.name, 30), p.value)).collect();
    if dep_value > 0.0 {
        parts.push((t!("Deposits", "Depósitos").into(), dep_value));
    }
    if cash > 0.0 {
        parts.push((t!("Cash", "Efectivo").into(), cash));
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
            Cell::text(tf!(
                "Deposit \"{}\" ({} months, APY {})",
                "Depósito «{}» ({} meses, TAE {})",
                x.name,
                x.months,
                calc::pct_body(&num(x.tae, 2))
            )),
            Cell::text(if c.matured { t!("Matured", "Vencido").into() } else { tf!("Matures {}", "Vence el {}", date_str(c.maturity)) }),
            Cell::Money(dep_now(c)),
            share(dep_now(c)),
        ]);
    }
    rows.push(vec![Cell::text(t!("Cash", "Efectivo")), Cell::text(t!("Liquidity", "Liquidez")), Cell::Money(cash), share(cash)]);
    rows.push(vec![Cell::text("TOTAL"), Cell::Empty, Cell::Money(total), Cell::Pct(1.0)]);
    r.table(
        Table::new(
            &[t!("Asset", "Activo"), t!("Type", "Tipo"), t!("Current value", "Valor actual"), t!("Weight", "Peso")],
            &[58.0, 20.0, 14.0, 10.0],
            rows,
        )
        .titled(t!("Net worth by asset", "Patrimonio por activo"))
        .total(),
    );

    // ---------- 3. holdings
    r.h2("holdings", t!("3. Performance by holding", "3. Rentabilidad por posición"));
    if input.positions.is_empty() {
        r.para(t!("No purchases recorded.", "No hay compras registradas."), ParaStyle::Muted);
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
                &[
                    t!("Fund", "Fondo"),
                    t!("Units", "Particip."),
                    t!("Avg. price", "P. medio"),
                    t!("Price", "Precio"),
                    t!("Invested", "Invertido"),
                    t!("Value", "Valor"),
                    t!("Gain", "Ganancia"),
                    t!("Return", "Rentab."),
                    t!("IRR", "TIR"),
                ],
                &[34.0, 11.0, 13.0, 11.0, 15.0, 15.0, 16.0, 12.0, 11.0],
                rows,
            )
            .titled(t!("Holdings", "Posiciones"))
            .total(),
        );
        r.para(
            t!(
                "Gain = current value − invested capital (including purchase fees) − estimated custody fees. IRR: annualised internal rate of return based on the date of each purchase (requires more than 30 days of history).",
                "Ganancia = valor actual − capital invertido (incluidas las comisiones de compra) − comisiones de custodia estimadas. TIR: tasa interna de rentabilidad anualizada según la fecha de cada compra (requiere más de 30 días de historial)."
            ),
            ParaStyle::Note,
        );
        let (value, inv) = portfolio_evolution(input);
        if value.len() > 2 {
            r.chart(
                t!("Fund portfolio value vs invested capital", "Valor de la cartera de fondos frente al capital invertido"),
                vec![
                    Series { name: t!("Market value", "Valor de mercado").into(), color: ACCENT, points: value },
                    Series { name: t!("Invested capital", "Capital invertido").into(), color: PALETTE[1], points: inv },
                ],
                55.0,
                AxisFmt::Money,
            );
        }
    }

    // ---------- 4. history per fund
    r.h2("history", t!("4. Historical performance of each fund", "4. Evolución histórica de cada fondo"));
    let ids = tracked_ids(input);
    let with_hist: Vec<(&String, &Vec<(NaiveDate, f64)>)> =
        ids.iter().filter_map(|id| input.histories.get(id).filter(|h| h.len() > 1).map(|h| (id, h))).collect();
    if with_hist.is_empty() {
        r.para(
            t!(
                "No price history downloaded yet (press Refresh in the app).",
                "Aún no se ha descargado el historial de precios (pulsa Actualizar en la app)."
            ),
            ParaStyle::Muted,
        );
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
                &[
                    t!("Fund", "Fondo"),
                    "1 m",
                    "6 m",
                    t!("1 y", "1 a"),
                    t!("3 y*", "3 a*"),
                    t!("5 y*", "5 a*"),
                    t!("10 y*", "10 a*"),
                    t!("All*", "Todo*"),
                    "Volat.",
                    t!("Max DD", "Caída máx."),
                ],
                // Spanish "Caída máx." needs a wider last column
                t!(
                    &[32.0, 10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 9.0, 11.0],
                    &[30.0, 10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 9.0, 13.0]
                ),
                rows,
            )
            .titled(t!("Returns by period", "Rentabilidad por periodo")),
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
        r.chart(t!("5-year comparison (base 100)", "Comparativa a 5 años (base 100)"), series, 55.0, AxisFmt::Number);
        r.para(
            t!(
                "m = months, y = years. * Annualised return; periods of up to one year are not annualised. Volatility (5 years): annualised standard deviation of monthly returns. Max DD (max drawdown): largest decline from a peak over the last 5 years.",
                "m = meses, a = años. * Rentabilidad anualizada; los periodos de hasta un año no se anualizan. Volatilidad (5 años): desviación típica anualizada de las rentabilidades mensuales. Caída máx. (caída máxima): mayor descenso desde un máximo en los últimos 5 años."
            ),
            ParaStyle::Note,
        );
    }

    // ---------- 5. factsheets
    factsheets(&mut r, input, &ids);

    // ---------- 6. purchases
    r.h2("purchases", t!("6. Purchase history", "6. Historial de compras"));
    if input.purchases.is_empty() {
        r.para(t!("No purchases recorded.", "No hay compras registradas."), ParaStyle::Muted);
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
                    Cell::text(if p.plan_id.is_some() { t!("Recurring", "Periódica") } else { "Manual" }),
                ]
            })
            .collect();
        r.table(
            Table::new(
                &[
                    t!("Date", "Fecha"),
                    t!("Fund", "Fondo"),
                    t!("Units", "Particip."),
                    t!("Price", "Precio"),
                    t!("Fee", "Comisión"),
                    t!("Amount", "Importe"),
                    t!("Gain/loss", "Gan./pérd."),
                    t!("Source", "Origen"),
                ],
                &[11.0, 40.0, 11.0, 11.0, 10.0, 13.0, 13.0, 10.0],
                rows,
            )
            .titled(t!("Purchases", "Compras")),
        );
    }

    // ---------- 7. deposits
    r.h2("deposits", t!("7. Deposits", "7. Depósitos"));
    if deps.is_empty() {
        r.para(t!("No deposits recorded.", "No hay depósitos registrados."), ParaStyle::Muted);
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
                &[
                    t!("Deposit", "Depósito"),
                    t!("Principal", "Capital"),
                    t!("APY", "TAE"),
                    t!("Nominal", "TIN"),
                    t!("Period", "Periodo"),
                    t!("Gross interest", "Interés bruto"),
                    t!("Net interest", "Interés neto"),
                    t!("Value today", "Valor hoy"),
                ],
                &[18.0, 13.0, 8.0, 8.0, 22.0, 12.0, 12.0, 13.0],
                rows,
            )
            .titled(t!("Deposits", "Depósitos")),
        );
        let net_total: f64 = deps.iter().map(|(_, c)| c.net_interest).sum();
        r.para(
            tf!(
                "Principal in deposits: {}. Total net interest at maturity: {} ({} withholding tax). APY = annual percentage yield; Nominal = nominal annual rate.",
                "Capital en depósitos: {}. Intereses netos totales al vencimiento: {} (retención del {}). TAE = tasa anual equivalente; TIN = tipo de interés nominal anual.",
                eur(dep_principal),
                eur(net_total),
                calc::pct_body(&num(s.deposit_withholding_pct, 0))
            ),
            ParaStyle::Body,
        );
    }

    // ---------- 8. allocation and contributions
    r.h2("allocation", t!("8. Target allocation and recurring contributions", "8. Reparto objetivo y aportaciones periódicas"));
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
        r.para(
            t!(
                "No target allocation defined (\"Contributions & allocation\" tab).",
                "No se ha definido un reparto objetivo (pestaña «Aportaciones y reparto»)."
            ),
            ParaStyle::Muted,
        );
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
                    Some(c) => Cell::text(tf!("{} ({} left)", "{} (quedan {})", eur(c), eur(room_now.get(&a.isin).copied().unwrap_or(0.0)))),
                    None => Cell::Missing,
                };
                vec![Cell::text(n.clone()), Cell::Pct(*tgt), Cell::Pct(*act), Cell::SignedPct(act - tgt), cap]
            })
            .collect();
        r.table(
            Table::new(
                &[
                    t!("Fund / plan", "Fondo / plan").to_string(),
                    t!("Target", "Objetivo").into(),
                    t!("Current", "Actual").into(),
                    t!("Deviation", "Desviación").into(),
                    tf!("Annual cap {year}", "Límite anual {year}"),
                ],
                &[48.0, 11.0, 11.0, 12.0, 22.0],
                rows,
            )
            .titled(t!("Target vs current allocation", "Reparto objetivo frente al actual"))
            .align(4, Align::R),
        );
    }
    let active: Vec<&Plan> = input.plans.iter().filter(|p| p.end.is_none_or(|e| e >= today)).collect();
    if active.is_empty() {
        r.para(t!("No recurring contributions scheduled.", "No hay aportaciones periódicas programadas."), ParaStyle::Muted);
    } else {
        let rows: Vec<Vec<Cell>> = active
            .iter()
            .map(|p| {
                vec![
                    Cell::text(if p.target == calc::PORTFOLIO {
                        t!("Portfolio (per target allocation)", "Cartera (según el reparto objetivo)").into()
                    } else {
                        format!("{} · {}", p.target, name_of(input, &p.target))
                    }),
                    Cell::Money(p.amount),
                    Cell::text(freq(p.every_months)),
                    calc::next_plan_date(p, today).map(Cell::Date).unwrap_or(Cell::Missing),
                    p.end.map(Cell::Date).unwrap_or(Cell::text(t!("Open-ended", "Sin fecha de fin"))),
                    Cell::Money(p.amount * 12.0 / p.every_months.max(1) as f64),
                ]
            })
            .collect();
        r.h3(t!("Scheduled contributions", "Aportaciones programadas"));
        r.table(
            Table::new(
                &[
                    t!("Target", "Destino"),
                    t!("Amount", "Importe"),
                    t!("Frequency", "Frecuencia"),
                    t!("Next", "Próxima"),
                    t!("End", "Fin"),
                    t!("Per year", "Al año"),
                ],
                &[40.0, 12.0, 13.0, 12.0, 12.0, 12.0],
                rows,
            )
            .titled(t!("Scheduled contributions", "Aportaciones programadas")),
        );
        let to_portfolio: f64 = active.iter().filter(|p| p.target == calc::PORTFOLIO).map(|p| p.amount).sum();
        if to_portfolio > 0.0 && !input.allocations.is_empty() {
            let (split, left) = calc::capped_split(&current, &input.allocations, to_portfolio, &room_now);
            let mut rows: Vec<Vec<Cell>> = split
                .iter()
                .map(|(id, a)| vec![Cell::text(format!("{} · {}", id, name_of(input, id))), Cell::Money(*a), Cell::Pct(a / to_portfolio)])
                .collect();
            if left > 0.005 {
                rows.push(vec![
                    Cell::text(t!("Unallocated (annual caps reached) → cash", "Sin asignar (límites anuales alcanzados) → efectivo")),
                    Cell::Money(left),
                    Cell::Pct(left / to_portfolio),
                ]);
            }
            r.h3(tf!(
                "Split of the next {} contribution to keep the target allocation",
                "Reparto de la próxima aportación de {} para mantener el reparto objetivo",
                eur(to_portfolio)
            ));
            r.table(
                Table::new(&[t!("Fund", "Fondo"), t!("Amount", "Importe"), t!("% of contribution", "% de la aportación")], &[60.0, 20.0, 20.0], rows)
                    .titled(t!("Split of the next contribution", "Reparto de la próxima aportación")),
            );
        }
    }

    // ---------- 9. interest rates
    rates_outlook(&mut r, input, &deps);

    // ---------- 10. outlook
    r.h2("outlook", t!("10. Outlook and simulation", "10. Previsión y simulación"));
    r.para(
        t!(
            "There is no public database of return forecasts per fund. The outlook combines the official forecasts of the European Central Bank (ECB Survey of Professional Forecasters, SPF, and the deposit facility rate) with the historical return and volatility of each fund.",
            "No existe una base de datos pública de previsiones de rentabilidad por fondo. La previsión combina las previsiones oficiales del Banco Central Europeo (encuesta a expertos en previsión económica del BCE, SPF, y el tipo de la facilidad de depósito) con la rentabilidad y la volatilidad históricas de cada fondo."
        ),
        ParaStyle::Body,
    );
    r.kpis(vec![
        kpi(t!("ECB deposit facility rate", "Facilidad de depósito del BCE"), Cell::opt_pct(dfr)),
        kpi(t!("Expected inflation (long term)", "Inflación esperada (largo plazo)"), Cell::opt_pct(infl)),
        kpi(t!("Expected real GDP (long term)", "PIB real esperado (largo plazo)"), Cell::opt_pct(gdp)),
        kpi(t!("Simulation horizon", "Horizonte de simulación"), Cell::text(tf!("{} years", "{} años", input.horizon_years))),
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
                    st.map(|x| Cell::text(tf!("{} years", "{} años", num(x.years, 1)))).unwrap_or(Cell::Missing),
                    Cell::opt_signed_pct(infl.map(|i| (1.0 + f.mu) / (1.0 + i) - 1.0)),
                ]
            })
            .collect();
        r.h3(t!("Assumptions per fund", "Hipótesis por fondo"));
        r.table(
            Table::new(
                &[
                    t!("Fund", "Fondo"),
                    t!("Current value", "Valor actual"),
                    t!("Exp. return", "Rent. esp."),
                    t!("Volatility", "Volatilidad"),
                    t!("History used", "Historial"),
                    t!("Exp. real return", "Rent. real esper."),
                ],
                &[42.0, 13.0, 12.0, 11.0, 12.0, 14.0],
                rows,
            )
            .titled(t!("Assumptions per fund", "Hipótesis por fondo"))
            .align(4, Align::R),
        );
    }
    let (all, ex_dep) = (t!("Everything", "Todo"), t!("Everything except deposits and cash", "Todo menos depósitos y efectivo"));
    let views: [(bool, &str); 2] = if input.proj_ex_deposits { [(true, ex_dep), (false, all)] } else { [(false, all), (true, ex_dep)] };
    for (k, (ex, label)) in views.iter().enumerate() {
        let pts = input.projection.view(*ex);
        if pts.len() < 2 {
            continue;
        }
        let what = if *ex {
            t!("funds and pension plans only", "solo fondos y planes de pensiones")
        } else {
            t!("funds + plans + deposits + cash", "fondos + planes + depósitos + efectivo")
        };
        if k == 0 {
            let series = vec![
                Series { name: t!("Favourable (P90)", "Optimista (P90)").into(), color: GREEN, points: pts.iter().map(|p| (p.date, p.p90)).collect() },
                Series { name: t!("Median (P50)", "Mediana (P50)").into(), color: ACCENT, points: pts.iter().map(|p| (p.date, p.p50)).collect() },
                Series { name: t!("Adverse (P10)", "Pesimista (P10)").into(), color: RED, points: pts.iter().map(|p| (p.date, p.p10)).collect() },
                Series {
                    name: t!("Capital contributed", "Capital aportado").into(),
                    color: MUTED,
                    points: pts.iter().map(|p| (p.date, p.contributed)).collect(),
                },
            ];
            r.chart(
                tf!("Monte Carlo simulation — {label} ({what}); 1,000 scenarios", "Simulación de Montecarlo — {label} ({what}); 1.000 escenarios"),
                series,
                60.0,
                AxisFmt::Money,
            );
        }
        r.h3(tf!("Year-by-year scenarios — {label} ({what})", "Escenarios año a año — {label} ({what})"));
        r.table(scenario_table(scenario_rows(pts, input.horizon_years, infl)).titled(tf!("Scenarios — {label}", "Escenarios — {label}")));
        if let Some(last) = pts.last() {
            let real = infl
                .map(|i| {
                    tf!(
                        " Discounting inflation of {} a year, the median equals {} in today's euros.",
                        " Descontando una inflación del {} anual, la mediana equivale a {} en euros de hoy.",
                        pct(i),
                        eur(last.p50 / (1.0 + i).powf(input.horizon_years as f64))
                    )
                })
                .unwrap_or_default();
            r.para(
                tf!(
                    "{label}: with the scheduled contributions, by {} the simulated median value would be {} (contributed: {}; gain: {}). With 80% probability it would be between {} and {}.{}",
                    "{label}: con las aportaciones programadas, en {} el valor mediano simulado sería de {} (aportado: {}; ganancia: {}). Con un 80 % de probabilidad estaría entre {} y {}.{}",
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
        r.h2("scenarios", t!("10b. Scenarios by fund and plan (excluding deposits and cash)", "10b. Escenarios por fondo y plan (sin depósitos ni efectivo)"));
        r.para(
            t!(
                "Detail of each fund and pension plan with the scheduled contributions: contributions to the portfolio are split month by month according to the target allocation (with rebalancing), and those aimed at a specific fund or plan go to it, respecting the plans' annual caps. \"Contributed\" is the fund's current value plus what it receives (median across scenarios). Percentiles are not additive: the sum of the per-fund medians does not exactly match the median of the total.",
                "Detalle de cada fondo y plan de pensiones con las aportaciones programadas: las aportaciones a la cartera se reparten mes a mes según el reparto objetivo (con rebalanceo) y las destinadas a un fondo o plan concreto van a él, respetando los límites anuales de los planes. «Aportado» es el valor actual del fondo más lo que recibe (mediana de los escenarios). Los percentiles no son aditivos: la suma de las medianas de cada fondo no coincide exactamente con la mediana del total."
            ),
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
        r.chart(t!("Projected median value (P50) of each fund and plan", "Valor mediano proyectado (P50) de cada fondo y plan"), series, 55.0, AxisFmt::Money);
        for (id, pts) in funds_detail {
            let kind = if data::is_dgs(id) { t!("pension plan", "plan de pensiones") } else { t!("fund", "fondo") };
            r.h3(format!("{} · {} ({kind})", id, short(&name_of(input, id), 60)));
            r.table(scenario_table(scenario_rows(pts, input.horizon_years, infl)).titled(tf!("{id} scenarios", "Escenarios {id}")));
            if let (Some(first), Some(last)) = (pts.first(), pts.last()) {
                r.para(
                    tf!(
                        "Current value {} → by {} median {} (contributed {}; gain {}). 80% range: {} – {}.",
                        "Valor actual {} → en {} mediana {} (aportado {}; ganancia {}). Rango del 80 %: {} – {}.",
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
    r.h2("methodology", t!("11. Methodology and disclaimer", "11. Metodología y aviso legal"));
    let methodology_es = [
        "Precios: Financial Times (fondos y ETF, por ISIN), justETF (alternativa para ETF) y comparadorfondos.com (planes de pensiones, por código DGS). Se usa el último valor liquidativo guardado en la caché local.",
        "Fichas: datos clave, gastos corrientes y medidas de riesgo de Morningstar (alfa, beta, ratio de información, R², ratio de Sharpe, desviación típica) de las páginas de fondos del Financial Times; tipo de plan, gestora, depositario y comisiones de los planes de pensiones de comparadorfondos.com. Son la última copia descargada (la fecha figura en cada ficha).",
        "Ratios calculados por la app: rentabilidad anualizada (TAC), volatilidad (desviación típica anualizada de las rentabilidades de fin de mes), ratio de Sharpe ((rentabilidad − tipo sin riesgo) / volatilidad), ratio de Sortino ((rentabilidad − tipo sin riesgo) / desviación a la baja de las rentabilidades mensuales inferiores al tipo sin riesgo mensual) y caída máxima; el tipo sin riesgo es el de la facilidad de depósito del BCE. Las rentabilidades por año natural usan el último precio de cada año; el del año en curso («acum.») recoge lo que va de año.",
        "Tipos de interés: ECB Data Portal (conjunto FM: tipos de interés oficiales del BCE; conjunto MPD: proyecciones macroeconómicas de los expertos del Eurosistema/BCE, cuyas cifras de Euríbor y de rentabilidad del bono a 10 años son hipótesis técnicas basadas en el mercado) y FRED, Federal Reserve Bank of St. Louis (rango objetivo de los fondos federales DFEDTARL/DFEDTARU y las series de las proyecciones económicas del FOMC FEDTARMD, FEDTARRL, FEDTARRH, PCECTPIMD, GDPC1MD, UNRATEMD y FEDTARMDLR).",
        "Impuestos: tramos del IRPF (base del ahorro) según la normativa española (19 % hasta 6.000 €, 21 % hasta 50.000 €, 23 % hasta 200.000 €, 27 % hasta 300.000 € y 30 % a partir de ahí). Los planes de pensiones tributan como rendimientos del trabajo al rescatarlos, por lo que la estimación fiscal del informe es solo orientativa.",
        "Simulación: Montecarlo mensual con la tasa de crecimiento anual compuesta (TAC) y la volatilidad históricas de cada fondo (hasta 10 años), una correlación de 0,8 entre fondos y las comisiones de compra, de custodia y demás costes de la configuración. En cada escenario, cada aportación a la cartera se reparte según el reparto objetivo, rebalanceando sobre los valores simulados y respetando los límites anuales de los planes de pensiones; lo que no cabe queda en efectivo. Los depósitos crecen hasta su valor neto al vencimiento y después pasan a efectivo, que rinde el tipo del efectivo de la configuración. «Todo menos depósitos y efectivo» muestra solo fondos y planes de pensiones; su capital aportado es lo invertido en ellos.",
        "Este informe es una herramienta de seguimiento personal, no una recomendación de inversión. Las rentabilidades pasadas no garantizan rentabilidades futuras.",
    ];
    let methodology_en = [
        "Prices: Financial Times (funds and ETFs, by ISIN), justETF (fallback for ETFs) and comparadorfondos.com (Spanish pension plans, by DGS code). The latest net asset value stored in the local cache is used.",
        "Factsheets: key facts, ongoing charges and Morningstar risk measures (alpha, beta, information ratio, R², Sharpe ratio, standard deviation) from the Financial Times fund pages; plan type, management company, depositary and fees of Spanish pension plans from comparadorfondos.com. They are the last downloaded copy (date shown in each factsheet).",
        "Ratios computed by the app: annualised return (CAGR), volatility (annualised standard deviation of month-end returns), Sharpe ratio ((return − risk-free) / volatility), Sortino ratio ((return − risk-free) / downside deviation of monthly returns below the monthly risk-free rate) and maximum drawdown; the risk-free rate is the ECB deposit facility rate. Calendar-year returns use the last price of each year; the current year is year-to-date (YTD).",
        "Interest rates: ECB Data Portal (FM dataset: key ECB interest rates; MPD dataset: Eurosystem/ECB staff macroeconomic projections, whose EURIBOR and 10-year yield figures are market-based technical assumptions) and FRED, Federal Reserve Bank of St. Louis (fed funds target range DFEDTARL/DFEDTARU and the FOMC Summary of Economic Projections series FEDTARMD, FEDTARRL, FEDTARRH, PCECTPIMD, GDPC1MD, UNRATEMD and FEDTARMDLR).",
        "Tax: Spanish savings income tax (IRPF) brackets under Spanish rules (19% up to €6,000, 21% up to €50,000, 23% up to €200,000, 27% up to €300,000 and 30% above). Spanish pension plans are taxed as employment income when withdrawn, so the report's tax estimate is only indicative.",
        "Simulation: monthly Monte Carlo using each fund's historical compound annual growth rate (CAGR) and volatility (up to 10 years), a 0.8 correlation between funds, and the purchase fees, custody fees and other costs from the settings. In each scenario every contribution to the portfolio is split according to the target allocation, rebalancing on the simulated values and respecting the pension plans' annual caps; whatever does not fit stays in cash. Deposits grow to their net value at maturity and then turn into cash, which earns the cash rate from the settings. \"Everything except deposits and cash\" shows funds and pension plans only; its contributed capital is what is invested in them.",
        "This report is a personal tracking tool, not investment advice. Past performance does not guarantee future returns.",
    ];
    for t in t!(methodology_en, methodology_es) {
        r.bullet(t, Tone::Muted);
    }
    r
}

// ------------------------------------------------------------- 5. factsheets
fn factsheets(r: &mut Report, input: &ReportInput, ids: &[String]) {
    r.h2("factsheets", t!("5. Fund and plan factsheets", "5. Fichas de fondos y planes"));
    if ids.is_empty() {
        r.para(t!("No funds or plans tracked yet.", "Aún no se sigue ningún fondo ni plan."), ParaStyle::Muted);
        return;
    }
    let (rf, rf_txt) = risk_free(input);
    r.para(
        tf!(
            "Key facts and published risk measures of every fund, ETF and pension plan tracked (holdings, target allocation and recurring contributions), plus ratios computed by the app from the price history. Risk-free rate used for the Sharpe and Sortino ratios: {rf_txt}.",
            "Datos clave y medidas de riesgo publicadas de cada fondo, ETF y plan de pensiones seguido (posiciones, reparto objetivo y aportaciones periódicas), más los ratios que calcula la app a partir del historial de precios. Tipo sin riesgo usado para los ratios de Sharpe y Sortino: {rf_txt}."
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
    r.h3(t!("Costs overview", "Resumen de costes"));
    r.table(
        Table::new(
            &[
                t!("Fund / plan", "Fondo / plan"),
                t!("Type", "Tipo"),
                t!("Ongoing charge", "Gastos corrientes"),
                t!("Value held", "En cartera"),
                t!("Cost per year", "Coste anual"),
            ],
            &[42.0, 17.0, 15.0, 13.0, 14.0],
            rows,
        )
        .titled(t!("Costs overview", "Resumen de costes")),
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
            tf!(
                "Ongoing charges range from {} ({}) to {} ({}).",
                "Los gastos corrientes van del {} ({}) al {} ({}).",
                pct(lo.1 / 100.0),
                short(&name_of(input, lo.0), 40),
                pct(hi.1 / 100.0),
                short(&name_of(input, hi.0), 40)
            )
        } else {
            tf!("Ongoing charge of {}: {}.", "Gastos corrientes de {}: {}.", short(&name_of(input, lo.0), 40), pct(lo.1 / 100.0))
        };
        if held > 0.0 {
            t.push_str(&tf!(
                " Weighted by current value, the holdings cost {} a year (about {} on {}), deducted inside the fund price.",
                " Ponderadas por su valor actual, las posiciones cuestan un {} al año (unos {} sobre {}), que se descuentan dentro del precio del fondo.",
                pct(cost / held),
                eur(cost),
                eur(held)
            ));
        }
        r.para(t, ParaStyle::Small);
    } else {
        r.para(
            t!(
                "No ongoing charges downloaded yet — press Refresh in the app.",
                "Aún no se han descargado los gastos corrientes: pulsa Actualizar en la app."
            ),
            ParaStyle::Muted,
        );
    }

    for id in ids {
        let info = input.fund_info.get(id);
        let pension = data::is_dgs(id);
        r.h3(format!("{} · {} ({})", short(&name_of(input, id), 70), id, kind_of(id)));
        match info {
            Some(f) => {
                let mut rows: Vec<Vec<Cell>> =
                    f.facts.iter().map(|(k, v)| vec![Cell::text(fact_label(k)), Cell::text(fact_value(k, v))]).collect();
                rows.push(vec![Cell::text(t!("Source", "Fuente")), Cell::text(source_text(&f.source))]);
                rows.push(vec![Cell::text(t!("Downloaded", "Descargado")), Cell::text(local_date(&f.fetched))]);
                r.table(
                    Table::new(&[t!("Key fact", "Dato"), t!("Value", "Valor")], &[32.0, 68.0], rows)
                        .titled(tf!("{id} key facts", "Datos clave {id}")),
                );
            }
            None => r.para(
                t!(
                    "No factsheet downloaded yet — press Refresh in the app.",
                    "Aún no se ha descargado la ficha: pulsa Actualizar en la app."
                ),
                ParaStyle::Muted,
            ),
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
                    &[
                        t!("Period", "Periodo"),
                        t!("Annualised return", "Rentab. anualizada"),
                        t!("Volatility", "Volatilidad"),
                        "Sharpe",
                        "Sortino",
                        t!("Max drawdown", "Caída máxima"),
                    ],
                    &[22.0, 17.0, 14.0, 12.0, 12.0, 15.0],
                    rows,
                )
                .titled(tf!("{id} ratios", "Ratios {id}")),
            );
            if !fr.calendar.is_empty() {
                let this_year = fr.last.map(|l| l.0.year()).unwrap_or(0);
                let mut headers = vec![t!("Year", "Año").to_string()];
                let mut row = vec![Cell::text(t!("Return", "Rentab."))];
                for (y, v) in &fr.calendar {
                    headers.push(if *y == this_year { tf!("{y} YTD", "{y} acum.") } else { y.to_string() });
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
                r.table(Table::new(&headers, &widths, vec![row]).titled(tf!("{id} calendar years", "Años naturales {id}")));
            }
            let month = |m: Option<(NaiveDate, f64)>| {
                m.map(|(d, v)| format!("{} ({})", signed_pct(v), crate::i18n::month_short(d))).unwrap_or_else(|| "—".into())
            };
            r.para(
                tf!(
                    "Best month: {}; worst month: {}; positive months: {}; current drawdown from the all-time high: {}; history since {}{}. Risk-free rate: {}.",
                    "Mejor mes: {}; peor mes: {}; meses positivos: {}; caída actual desde máximos históricos: {}; historial desde el {}{}. Tipo sin riesgo: {}.",
                    month(fr.best_month),
                    month(fr.worst_month),
                    fr.positive_months.map(pct).unwrap_or_else(|| "—".into()),
                    fr.current_drawdown.map(signed_pct).unwrap_or_else(|| "—".into()),
                    fr.first_date.map(date_str).unwrap_or_else(|| "—".into()),
                    fr.last.map(|(d, p)| tf!(" (last price {} on {})", " (último precio {} el {})", num(p, 4), date_str(d))).unwrap_or_default(),
                    pct(fr.risk_free)
                ),
                ParaStyle::Note,
            );
        } else {
            r.para(t!("Not enough price history to compute ratios.", "No hay suficiente historial de precios para calcular los ratios."), ParaStyle::Muted);
        }

        // published risk measures
        if let Some(f) = info.filter(|f| !f.risk.is_empty()) {
            let rows: Vec<Vec<Cell>> = f
                .risk
                .iter()
                .map(|m| {
                    vec![
                        Cell::text(period_label(&m.period)),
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
                    &[
                        t!("Period", "Periodo"),
                        t!("Alpha", "Alfa"),
                        "Beta",
                        t!("Information ratio", "Ratio de información"),
                        "R²",
                        "Sharpe",
                        t!("Std. dev.", "Desv. típica"),
                    ],
                    &[18.0, 12.0, 12.0, 16.0, 12.0, 12.0, 14.0],
                    rows,
                )
                .titled(tf!("{id} published risk", "Riesgo publicado {id}")),
            );
            r.para(
                tf!(
                    "Published risk measures (Morningstar){}{}. Alpha, beta, information ratio and R² are relative to that benchmark.",
                    "Medidas de riesgo publicadas (Morningstar){}{}. Alfa, beta, ratio de información y R² se miden frente a ese índice de referencia.",
                    f.benchmark.as_ref().map(|b| tf!(" relative to {b}", " frente al índice {b}")).unwrap_or_default(),
                    f.risk_as_of.as_ref().map(|d| tf!(", as of {}", ", a {}", local_date(d))).unwrap_or_default()
                ),
                ParaStyle::Note,
            );
        } else if info.is_some() && !pension {
            r.para(t!("No published risk measures available for this fund.", "No hay medidas de riesgo publicadas para este fondo."), ParaStyle::Note);
        }
        if pension {
            r.para(
                t!(
                    "Spanish pension plan: withdrawals are taxed as employment income (work income) in the Spanish IRPF, and the money is illiquid until one of the legal liquidity events (retirement, disability, death, long-term unemployment, serious illness, or contributions older than 10 years).",
                    "Plan de pensiones: los rescates tributan como rendimientos del trabajo en el IRPF y el dinero no está disponible hasta que se produce uno de los supuestos legales de liquidez (jubilación, incapacidad, fallecimiento, desempleo de larga duración, enfermedad grave o aportaciones con más de 10 años de antigüedad)."
                ),
                ParaStyle::Note,
            );
        }
    }
}

// ---------------------------------------------------------- 9. rate outlook
fn bp(v: f64) -> String {
    tf!("{} bp", "{} pb", num(v.abs() * 100.0, 0))
}

fn rates_outlook(r: &mut Report, input: &ReportInput, deps: &[(&Deposit, DepositCalc)]) {
    r.h2("rates", t!("9. Interest-rate outlook: ECB and Federal Reserve", "9. Previsión de tipos de interés: BCE y Reserva Federal"));
    let Some(rt) = input.rates.as_ref() else {
        r.para(
            t!(
                "No interest-rate outlook downloaded yet — press Refresh in the app.",
                "Aún no se ha descargado la previsión de tipos de interés: pulsa Actualizar en la app."
            ),
            ParaStyle::Muted,
        );
        return;
    };
    let today = calc::today();
    let next_year = today.year() + 1;
    let parse_d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
    let date_cell = |s: &str| parse_d(s).map(Cell::Date).unwrap_or_else(|| Cell::text(s));

    // current policy rates
    let mut rows: Vec<Vec<Cell>> =
        rt.ecb_rates.iter().map(|(n, v, d)| vec![Cell::text(ecb_rate_name(n)), Cell::Pct(v / 100.0), date_cell(d)]).collect();
    let fed_mid = rt.fed_target.as_ref().map(|(l, u, _)| (l + u) / 2.0);
    if let Some((l, u, d)) = &rt.fed_target {
        rows.push(vec![
            Cell::text(tf!(
                "Fed funds target range ({} – {})",
                "Rango objetivo de fondos federales ({} – {})",
                pct(l / 100.0),
                pct(u / 100.0)
            )),
            Cell::Pct((l + u) / 200.0),
            date_cell(d),
        ]);
    }
    r.h3(t!("Current policy rates", "Tipos oficiales actuales"));
    if rows.is_empty() {
        r.para(t!("Policy rates not available.", "Tipos oficiales no disponibles."), ParaStyle::Muted);
    } else {
        r.table(
            Table::new(&[t!("Rate", "Tipo"), t!("Level", "Nivel"), t!("As of", "Fecha")], &[60.0, 16.0, 24.0], rows)
                .titled(t!("Policy rates", "Tipos oficiales"))
                .align(2, Align::R),
        );
        r.para(t!("For the Fed the level shown is the midpoint of the target range.", "Para la Fed se muestra el punto medio del rango objetivo."), ParaStyle::Note);
    }

    // ECB staff projections
    let ecb_dfr = rt.ecb_rates.iter().find(|x| x.0.starts_with("Deposit")).map(|x| x.1);
    let exercise = rt.ecb_exercise.as_ref().map(|e| format!(" — {}", exercise_label(e))).unwrap_or_default();
    r.h3(tf!(
        "ECB/Eurosystem staff macroeconomic projections{}",
        "Proyecciones macroeconómicas de los expertos del BCE/Eurosistema{}",
        exercise
    ));
    if rt.ecb_proj.is_empty() {
        r.para(t!("ECB staff projections not available.", "Proyecciones de los expertos del BCE no disponibles."), ParaStyle::Muted);
    } else {
        let p = |v: Option<f64>| v.map(|x| Cell::Pct(x / 100.0)).unwrap_or(Cell::Missing);
        let rows: Vec<Vec<Cell>> = rt
            .ecb_proj
            .iter()
            .map(|y| vec![Cell::text(y.year.to_string()), p(y.euribor_3m), p(y.yield_10y), p(y.inflation), p(y.gdp), p(y.unemployment)])
            .collect();
        r.table(
            Table::new(
                &[
                    t!("Year", "Año"),
                    t!("3M EURIBOR (assumption)", "Euríbor 3m (hipótesis)"),
                    t!("10-year yield (assumption)", "Bono 10 años (hipótesis)"),
                    t!("HICP inflation", "Inflación (IAPC)"),
                    t!("Real GDP growth", "Crec. PIB real"),
                    t!("Unemployment", "Paro"),
                ],
                &[10.0, 20.0, 20.0, 15.0, 15.0, 15.0],
                rows,
            )
            .titled(t!("ECB staff projections", "Proyecciones del BCE")),
        );
        r.para(
            t!(
                "EURIBOR and 10-year government bond yields are the market-based technical assumptions used by ECB/Eurosystem staff (derived from futures and forward rates; annual averages) — they are not a forecast of ECB policy decisions. Inflation, GDP and unemployment are the staff projections (annual averages).",
                "El Euríbor y la rentabilidad de la deuda pública a 10 años son las hipótesis técnicas basadas en el mercado que usan los expertos del BCE/Eurosistema (derivadas de futuros y tipos a plazo; medias anuales): no son una previsión de las decisiones de política monetaria del BCE. La inflación, el PIB y el paro son las proyecciones de los expertos (medias anuales)."
            ),
            ParaStyle::Note,
        );
    }

    // FOMC SEP
    r.h3(t!("Federal Reserve: FOMC Summary of Economic Projections", "Reserva Federal: proyecciones económicas del FOMC (SEP)"));
    if rt.fed_proj.is_empty() && rt.fed_longer_run.is_none() {
        r.para(t!("FOMC projections not available.", "Proyecciones del FOMC no disponibles."), ParaStyle::Muted);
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
            rows.push(vec![
                Cell::text(tf!("Longer run (SEP {})", "Largo plazo (SEP {})", local_date(d))),
                Cell::Pct(v / 100.0),
                Cell::Missing,
                Cell::Missing,
                Cell::Missing,
                Cell::Missing,
            ]);
        }
        r.table(
            Table::new(
                &[
                    t!("Year", "Año"),
                    t!("Median fed funds", "Mediana fondos fed."),
                    t!("Range (low – high)", "Rango (mín. – máx.)"),
                    t!("PCE inflation", "Inflación PCE"),
                    t!("Real GDP growth", "Crec. PIB real"),
                    t!("Unemployment", "Paro"),
                ],
                &[24.0, 17.0, 19.0, 14.0, 15.0, 14.0],
                rows,
            )
            .titled(t!("FOMC projections", "Proyecciones del FOMC"))
            .align(2, Align::R),
        );
        r.para(
            t!(
                "Median and range of the FOMC participants' projections of the appropriate fed funds rate at the end of each year (the \"dot plot\"); inflation (PCE), GDP growth and unemployment are fourth-quarter medians. They are projections, not commitments.",
                "Mediana y rango de las proyecciones de los participantes del FOMC sobre el tipo adecuado de los fondos federales a final de cada año (el «gráfico de puntos»); la inflación (PCE), el crecimiento del PIB y el paro son medianas del cuarto trimestre. Son proyecciones, no compromisos."
            ),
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
        series.push(Series { name: t!("ECB: 3M EURIBOR assumption", "BCE: hipótesis de Euríbor a 3 meses").into(), color: ACCENT, points: ecb_pts });
    }
    let mut fed_pts: Vec<(NaiveDate, f64)> = fed_mid.map(|v| vec![(today, v)]).unwrap_or_default();
    for y in rt.fed_proj.iter().filter(|y| y.year > today.year()) {
        if let (Some(v), Some(d)) = (y.median, NaiveDate::from_ymd_opt(y.year, 12, 31)) {
            fed_pts.push((d, v));
        }
    }
    if fed_pts.len() > 1 {
        series.push(Series {
            name: t!("Fed: fed funds median projection", "Fed: proyección mediana de los fondos federales").into(),
            color: PALETTE[1],
            points: fed_pts,
        });
    }
    if !series.is_empty() {
        r.blocks.push(Block::LineChart(LineChart {
            title: t!("Expected path of short-term rates (%)", "Trayectoria esperada de los tipos a corto plazo (%)").into(),
            series,
            height: 45.0,
            fmt: AxisFmt::Percent,
            markers: true,
        }));
        r.para(
            t!(
                "The first point of each line is today's level (ECB deposit facility rate; Fed target-range midpoint); the following points are plotted at the end of each year (ECB: annual-average EURIBOR assumption; Fed: end-of-year median).",
                "El primer punto de cada línea es el nivel actual (facilidad de depósito del BCE; punto medio del rango objetivo de la Fed); los siguientes se sitúan a final de cada año (BCE: hipótesis de Euríbor en media anual; Fed: mediana a final de año)."
            ),
            ParaStyle::Note,
        );
    }

    // key points
    r.h3(t!("What it means", "Qué significa"));
    let mut points: Vec<(String, Tone)> = vec![];
    if let (Some(mid), Some(y)) = (fed_mid, rt.fed_proj.iter().find(|y| y.year == next_year).or_else(|| rt.fed_proj.iter().find(|y| y.year > today.year())))
    {
        if let Some(m) = y.median {
            let d = m - mid;
            let what = if d < -0.06 {
                tf!(
                    "about {} of cuts (≈ {} quarter-point moves)",
                    "unos {} de bajadas (≈ {} movimientos de un cuarto de punto)",
                    bp(d),
                    num((d.abs() / 0.25).round(), 0)
                )
            } else if d > 0.06 {
                tf!("about {} of hikes (≈ {} quarter-point moves)", "unos {} de subidas (≈ {} movimientos de un cuarto de punto)", bp(d), num((d / 0.25).round(), 0))
            } else {
                t!("no change", "sin cambios").into()
            };
            let lr = rt
                .fed_longer_run
                .as_ref()
                .map(|(v, _)| tf!(" The longer-run (neutral) median is {}.", " La mediana a largo plazo (neutral) es del {}.", pct(v / 100.0)))
                .unwrap_or_default();
            points.push((
                tf!(
                    "Fed: the FOMC median projects {} at the end of {}, against a current target midpoint of {} — {}.{}",
                    "Fed: la mediana del FOMC proyecta un {} a final de {}, frente a un punto medio del rango objetivo actual del {}: {}.{}",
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
            rt.ecb_proj.iter().filter_map(|p| p.euribor_3m.map(|v| tf!("{} in {}", "{} en {}", pct(v / 100.0), p.year))).collect();
        let vs = ecb_dfr
            .map(|d| {
                let diff = e - d;
                let dir = if diff < -0.06 {
                    tf!("{} below", "{} por debajo del", bp(diff))
                } else if diff > 0.06 {
                    tf!("{} above", "{} por encima del", bp(diff))
                } else {
                    t!("in line with", "en línea con el").into()
                };
                tf!(" — {dir} the current deposit facility rate of {}", " — {dir} tipo actual de la facilidad de depósito ({})", pct(d / 100.0))
            })
            .unwrap_or_default();
        points.push((
            tf!(
                "ECB: markets price a 3-month EURIBOR averaging {} in {}{} (path: {}). This is the market assumption used by ECB staff, not an ECB forecast of its own rates.",
                "BCE: los mercados descuentan un Euríbor a 3 meses con una media del {} en {}{} (trayectoria: {}). Es la hipótesis de mercado que usan los expertos del BCE, no una previsión del BCE sobre sus propios tipos.",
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
        let path: Vec<String> = infl.iter().map(|(y, v)| tf!("{} in {y}", "{} en {y}", pct(v / 100.0))).collect();
        let verdict = if (lv - 2.0).abs() <= 0.2 {
            t!("close to the ECB's 2% target", "cerca del objetivo del 2 % del BCE")
        } else if lv < 2.0 {
            t!("below the ECB's 2% target", "por debajo del objetivo del 2 % del BCE")
        } else {
            t!("above the ECB's 2% target", "por encima del objetivo del 2 % del BCE")
        };
        points.push((
            tf!(
                "Euro-area inflation (HICP) is projected at {} — {verdict} by {ly}.",
                "Se proyecta una inflación de la zona del euro (IAPC) del {}: {verdict} en {ly}.",
                path.join(", ")
            ),
            Tone::Normal,
        ));
    }
    if let Some((yr, e)) = euribor_at(next_year) {
        let c = input.settings.cash_rate_pct;
        let (t, tone) = if c > e + 0.25 {
            (
                tf!(
                    "Your cash return setting ({}) is above the market path for short-term rates ({} in {yr}); savings accounts usually pay less than EURIBOR, so the simulation may overstate the return on cash — consider lowering it.",
                    "La rentabilidad del efectivo configurada ({}) está por encima de la trayectoria de mercado de los tipos a corto plazo ({} en {yr}); las cuentas de ahorro suelen pagar menos que el Euríbor, así que la simulación puede sobrestimar la rentabilidad del efectivo: plantéate reducirla.",
                    pct(c / 100.0),
                    pct(e / 100.0)
                ),
                Tone::Warning,
            )
        } else if c < e - 1.0 {
            (
                tf!(
                    "Your cash return setting ({}) is well below the market path for short-term rates ({} in {yr}): the simulation is conservative, and competitive savings accounts or deposits may pay more.",
                    "La rentabilidad del efectivo configurada ({}) está muy por debajo de la trayectoria de mercado de los tipos a corto plazo ({} en {yr}): la simulación es conservadora y las cuentas remuneradas o los depósitos competitivos pueden pagar más.",
                    pct(c / 100.0),
                    pct(e / 100.0)
                ),
                Tone::Normal,
            )
        } else {
            (
                tf!(
                    "Your cash return setting ({}) is consistent with the market path for short-term rates ({} in {yr}).",
                    "La rentabilidad del efectivo configurada ({}) es coherente con la trayectoria de mercado de los tipos a corto plazo ({} en {yr}).",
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
                        tf!(
                            "Deposit \"{}\" (APY {}) matures on {}: with the 3-month EURIBOR assumed at {} in {my}, renewing at a similar rate is unlikely (renewal risk).",
                            "El depósito «{}» (TAE {}) vence el {}: con un Euríbor a 3 meses previsto del {} en {my}, es poco probable renovarlo a un tipo similar (riesgo de renovación).",
                            x.name,
                            calc::pct_body(&num(x.tae, 2)),
                            date_str(dc.maturity),
                            pct(me / 100.0)
                        ),
                        Tone::Warning,
                    )
                } else {
                    (
                        tf!(
                            "Deposit \"{}\" (APY {}) matures on {}: its rate is in line with or below the EURIBOR assumption for {my} ({}), so renewal at a similar rate looks feasible.",
                            "El depósito «{}» (TAE {}) vence el {}: su tipo está en línea con la hipótesis de Euríbor para {my} ({}) o por debajo, así que renovarlo a un tipo similar parece viable.",
                            x.name,
                            calc::pct_body(&num(x.tae, 2)),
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
        r.para(t!("Not enough data to compare the rate paths.", "No hay datos suficientes para comparar las trayectorias de tipos."), ParaStyle::Muted);
    }
    for (t, tone) in points {
        r.bullet(t, tone);
    }
    r.para(
        tf!(
            "Sources: ECB Data Portal — FM dataset (key ECB interest rates) and MPD dataset (Eurosystem/ECB staff macroeconomic projections); FRED, Federal Reserve Bank of St. Louis / Federal Reserve Board — DFEDTARL and DFEDTARU (target range) and the Summary of Economic Projections series FEDTARMD, FEDTARRL, FEDTARRH, PCECTPIMD, GDPC1MD, UNRATEMD and FEDTARMDLR. Downloaded on {}.",
            "Fuentes: ECB Data Portal — conjunto FM (tipos de interés oficiales del BCE) y conjunto MPD (proyecciones macroeconómicas de los expertos del Eurosistema/BCE); FRED, Federal Reserve Bank of St. Louis / Federal Reserve Board — DFEDTARL y DFEDTARU (rango objetivo) y las series de las proyecciones económicas (SEP) FEDTARMD, FEDTARRL, FEDTARRH, PCECTPIMD, GDPC1MD, UNRATEMD y FEDTARMDLR. Descargado el {}.",
            local_date(&rt.fetched)
        ),
        ParaStyle::Note,
    );
    if !rt.errors.is_empty() {
        r.para(t!("Some sources could not be downloaded:", "No se pudieron descargar algunas fuentes:"), ParaStyle::Note);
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
        out.push((t!("No assets recorded yet: add purchases, deposits or cash in the app.", "Aún no hay activos registrados: añade compras, depósitos o efectivo en la app.").into(), Tone::Muted));
        return out;
    }
    out.push((
        tf!(
            "Total net worth is {}: {} in funds and plans, {} in deposits and {} in cash.",
            "El patrimonio total es de {}: un {} en fondos y planes, un {} en depósitos y un {} en efectivo.",
            eur(total),
            pct(funds / total),
            pct(deps / total),
            pct(cash / total)
        ),
        Tone::Accent,
    ));
    if invested > 0.0 {
        let mut t = tf!(
            "The fund portfolio shows a cumulative result of {} ({}) on {} invested.",
            "La cartera de fondos muestra un resultado acumulado de {} ({}) sobre {} invertidos.",
            signed_eur(pnl),
            signed_pct(pnl / invested),
            eur(invested)
        );
        if let Some(x) = xirr {
            t.push_str(&tf!(
                " The annualised return based on purchase dates (IRR) is {}.",
                " La rentabilidad anualizada según las fechas de compra (TIR) es del {}.",
                signed_pct(x)
            ));
            if let Some(i) = infl {
                t.push_str(&tf!(
                    " In real terms (net of expected inflation of {}) it would be {}.",
                    " En términos reales (descontada una inflación esperada del {}) sería del {}.",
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
                tf!(
                    "The largest holding is \"{}\", at {} of the fund portfolio. Effective number of holdings: {} (1 = fully concentrated).{}",
                    "La mayor posición es «{}», con un {} de la cartera de fondos. Número efectivo de posiciones: {} (1 = totalmente concentrada).{}",
                    top.name,
                    pct(w),
                    num(eff, 1),
                    if w > 0.6 {
                        t!(
                            " That fund should itself be well diversified (e.g. a global index fund).",
                            " Ese fondo debería estar bien diversificado por sí mismo (p. ej., un fondo indexado global)."
                        )
                    } else {
                        ""
                    }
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
                        tf!(
                            "\"{}\" deviates {} points from its target weight. Upcoming contributions can be directed to underweight funds to correct this without selling.",
                            "«{}» se desvía {} puntos de su peso objetivo. Las próximas aportaciones pueden dirigirse a los fondos infraponderados para corregirlo sin vender.",
                            name_of(input, &a.isin),
                            num(dev * 100.0, 1)
                        ),
                        Tone::Warning,
                    ));
                } else {
                    out.push((
                        t!(
                            "The portfolio is in line with the target allocation (deviations below 5 points).",
                            "La cartera está en línea con el reparto objetivo (desviaciones inferiores a 5 puntos)."
                        )
                        .into(),
                        Tone::Positive,
                    ));
                }
            }
        }
    }
    // liquidity
    let liq = (cash + deps) / total;
    if let Some(i) = infl {
        if cash > 0.0 && liq > 0.3 {
            out.push((
                tf!(
                    "Liquidity (cash + deposits) makes up {} of net worth. Uninvested cash loses roughly {} of purchasing power per year to expected inflation; {}",
                    "La liquidez (efectivo + depósitos) supone el {} del patrimonio. El efectivo no invertido pierde aproximadamente un {} de poder adquisitivo al año por la inflación esperada; {}",
                    pct(liq),
                    pct(i),
                    dfr.map(|r| tf!(
                        "an interest-bearing account or a deposit close to the ECB rate ({}) would partly offset this.",
                        "una cuenta remunerada o un depósito cercano al tipo del BCE ({}) lo compensaría en parte.",
                        pct(r)
                    ))
                    .unwrap_or_else(|| t!("consider an interest-bearing account or a deposit.", "plantéate una cuenta remunerada o un depósito.").into())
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
                tf!(
                    "Deposit \"{}\" matures on {} (in {} days) with {} net: decide whether to renew or invest it.",
                    "El depósito «{}» vence el {} (dentro de {} días) con {} netos: decide si renovarlo o invertirlo.",
                    x.name,
                    date_str(c.maturity),
                    days,
                    eur(c.final_net)
                ),
                Tone::Accent,
            ));
        } else if c.matured {
            out.push((
                tf!(
                    "Deposit \"{}\" matured on {}: the amount should now be in cash or reinvested.",
                    "El depósito «{}» venció el {}: el importe debería estar ya en efectivo o reinvertido.",
                    x.name,
                    date_str(c.maturity)
                ),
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
                tf!(
                    "Weighted average volatility of the funds: {}. A 20% market fall would mean a temporary loss of about {}; a 35% fall (as in 2008 or 2020), about {}.",
                    "Volatilidad media ponderada de los fondos: {}. Una caída del mercado del 20 % supondría una pérdida temporal de unos {}; una caída del 35 % (como en 2008 o 2020), de unos {}.",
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
            tf!(
                "Cumulative explicit costs (purchase fees and custody fees): {} ({} of invested capital).",
                "Costes explícitos acumulados (comisiones de compra y de custodia): {} ({} del capital invertido).",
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
        out.push((
            tf!("Recurring contributions of {} per year are scheduled.", "Hay programadas aportaciones periódicas de {} al año.", eur(yearly)),
            Tone::Accent,
        ));
    }
    if input.positions.iter().any(|p| data::is_dgs(&p.isin)) {
        out.push((
            t!(
                "The portfolio includes Spanish pension plans (DGS code): withdrawals are taxed as employment income and are only possible in the contingencies or liquidity cases provided for by Spanish law.",
                "La cartera incluye planes de pensiones (código DGS): los rescates tributan como rendimientos del trabajo y solo son posibles en las contingencias o supuestos de liquidez previstos por la ley."
            )
            .into(),
            Tone::Muted,
        ));
    }
    out
}

// ------------------------------------------------- translation of downloaded data
// Factsheets and the rate outlook are cached with English labels and values; in Spanish
// the known ones are translated here and anything unknown passes through unchanged.

const MONTHS_EN: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// Parses `2026-11-30`, `Nov 30 2026` or `30 Nov 2026`.
fn parse_any_date(s: &str) -> Option<NaiveDate> {
    let s = s.trim().trim_end_matches('.');
    ["%Y-%m-%d", "%b %d %Y", "%d %b %Y", "%B %d %Y", "%d %B %Y"].iter().find_map(|f| NaiveDate::parse_from_str(s, f).ok())
}

/// A downloaded date in the report's format (Spanish only; English keeps it as stored).
fn local_date(s: &str) -> String {
    if !crate::i18n::is_es() {
        return s.to_string();
    }
    parse_any_date(s).map(date_str).unwrap_or_else(|| s.to_string())
}

/// ECB projection exercise such as `December 2026` → `diciembre de 2026`.
fn exercise_label(e: &str) -> String {
    if !crate::i18n::is_es() {
        return e.to_string();
    }
    let mut w = e.split_whitespace();
    match (w.next(), w.next().and_then(|y| y.parse::<i32>().ok()), w.next()) {
        (Some(m), Some(y), None) => match MONTHS_EN.iter().position(|x| x.eq_ignore_ascii_case(m)) {
            Some(i) => format!("{} de {y}", crate::i18n::month_name(i as u32 + 1)),
            None => e.to_string(),
        },
        _ => e.to_string(),
    }
}

/// Name of an ECB key rate as stored (`Deposit facility rate`, …).
fn ecb_rate_name(n: &str) -> String {
    if !crate::i18n::is_es() {
        return format!("ECB {}", n.to_lowercase());
    }
    let l = n.to_lowercase();
    let es = if l.starts_with("deposit") {
        "facilidad de depósito"
    } else if l.starts_with("main") {
        "operaciones principales de financiación"
    } else if l.starts_with("marginal") {
        "facilidad marginal de crédito"
    } else {
        return format!("BCE: {n}");
    };
    format!("BCE: {es}")
}

/// Period of the published risk measures (`1 year`, `3 years`, …).
fn period_label(p: &str) -> String {
    if !crate::i18n::is_es() {
        return p.to_string();
    }
    let mut w = p.split_whitespace();
    match (w.next().and_then(|n| n.parse::<u32>().ok()), w.next(), w.next()) {
        (Some(1), Some("year"), None) => "1 año".into(),
        (Some(n), Some("years"), None) => format!("{n} años"),
        (Some(1), Some("month"), None) => "1 mes".into(),
        (Some(n), Some("months"), None) => format!("{n} meses"),
        _ => p.to_string(),
    }
}

/// Source line of a factsheet.
fn source_text(s: &str) -> String {
    if !crate::i18n::is_es() {
        return s.to_string();
    }
    s.replace("(DGS register data)", "(datos del registro de la DGS)")
}

/// Label of a factsheet key fact.
fn fact_label(k: &str) -> String {
    if !crate::i18n::is_es() {
        return k.to_string();
    }
    let es = match k {
        "Fund type" => "Tipo de fondo",
        "Investment style (stocks)" => "Estilo de inversión (acciones)",
        "Income treatment" => "Tratamiento de los rendimientos",
        "Morningstar category" => "Categoría Morningstar",
        "Launch date" => "Fecha de lanzamiento",
        "Domicile" => "Domicilio",
        "Manager" => "Gestor",
        "Manager & start date" => "Gestor y fecha de inicio",
        "Pricing frequency" => "Frecuencia de valoración",
        "Fund size" => "Patrimonio del fondo",
        "Share class size" => "Patrimonio de la clase",
        "Ongoing charge" => "Gastos corrientes",
        "Max annual charge" => "Comisión anual máxima",
        "Initial charge" => "Comisión de suscripción",
        "Exit charge" => "Comisión de reembolso",
        "Min. initial investment" => "Inversión inicial mínima",
        "Base currency" => "Divisa base",
        "Price currency" => "Divisa de cotización",
        "Asset class" => "Clase de activo",
        "Category" => "Categoría",
        "Benchmark" => "Índice de referencia",
        "Replication method" => "Método de réplica",
        "Total expense ratio" => "Gastos totales (TER)",
        "Net assets" => "Patrimonio neto",
        "Exchange" => "Bolsa",
        "Identifier" => "Identificador",
        "Plan type" => "Tipo de plan",
        "Modality" => "Modalidad",
        "Status" => "Estado",
        "Management company" => "Gestora",
        "Depositary" => "Depositario",
        "Approval date" => "Fecha de aprobación",
        "Currency" => "Divisa",
        "Minimum investment" => "Inversión mínima",
        "Management fee" => "Comisión de gestión",
        "Depositary fee" => "Comisión de depósito",
        "Custody fee" => "Comisión de custodia",
        "Subscription fee" => "Comisión de suscripción",
        "Redemption fee" => "Comisión de reembolso",
        "Last NAV date" => "Fecha del último valor liquidativo",
        _ => return k.to_string(),
    };
    es.to_string()
}

/// Number written with English separators (`166,961,459.00`) and its decimals.
fn parse_en_number(s: &str) -> Option<(f64, usize)> {
    let t = s.trim();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | '-' | '+')) {
        return None;
    }
    let plain = t.replace(',', "");
    let dec = plain.split_once('.').map(|(_, d)| d.len()).unwrap_or(0);
    plain.parse::<f64>().ok().map(|v| (v, dec))
}

/// `6.56bn GBP` → `6,56 mil millones GBP`; `682.04m GBP` → `682,04 millones GBP`;
/// `166,961,459.00 GBP` → `166.961.459,00 GBP`; `€10` → `10,00 €`.
fn amount_es(s: &str) -> Option<String> {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('€') {
        return parse_en_number(rest).map(|(v, _)| eur(v));
    }
    let (n, cur) = s.split_once(' ').unwrap_or((s, ""));
    if !cur.is_empty() && !(cur.len() == 3 && cur.chars().all(|c| c.is_ascii_uppercase())) {
        return None;
    }
    let (body, unit) = if let Some(b) = n.strip_suffix("bn") {
        (b, " mil millones")
    } else if let Some(b) = n.strip_suffix('m') {
        (b, " millones")
    } else if let Some(b) = n.strip_suffix('k') {
        (b, " mil")
    } else {
        (n, "")
    };
    let (v, dec) = parse_en_number(body)?;
    Some(format!("{}{unit}{}{cur}", num(v, dec), if cur.is_empty() { "" } else { " " }))
}

/// Value of a factsheet key fact.
fn fact_value(k: &str, v: &str) -> String {
    if !crate::i18n::is_es() {
        return v.to_string();
    }
    let known = [
        ("Unit Trust", "Fondo de inversión (unit trust)"),
        ("Open Ended Investment Company", "Sociedad de inversión abierta (OEIC)"),
        ("Accumulation", "Acumulación"),
        ("Income", "Distribución"),
        ("Distribution", "Distribución"),
        ("Daily", "Diaria"),
        ("Weekly", "Semanal"),
        ("Monthly", "Mensual"),
        ("Ireland", "Irlanda"),
        ("Luxembourg", "Luxemburgo"),
        ("France", "Francia"),
        ("Germany", "Alemania"),
        ("Spain", "España"),
        ("United Kingdom", "Reino Unido"),
        ("Netherlands", "Países Bajos"),
        ("United States", "Estados Unidos"),
        ("Individual", "Individual"),
        ("Individual, defined contribution", "Individual, de aportación definida"),
        ("Occupational, defined contribution", "De empleo, de aportación definida"),
        ("Associated, defined contribution", "Asociado, de aportación definida"),
        ("Active / authorised", "Activo / autorizado"),
        ("International equity", "Renta variable internacional"),
        ("Equity", "Renta variable"),
        ("Mixed equity", "Renta variable mixta"),
        ("Mixed fixed income", "Renta fija mixta"),
        ("Long-term fixed income", "Renta fija a largo plazo"),
        ("Short-term fixed income", "Renta fija a corto plazo"),
        ("Fixed income", "Renta fija"),
        ("Guaranteed", "Garantizado"),
        ("Money market", "Monetario"),
        ("Physical", "Física"),
        ("Synthetic", "Sintética"),
    ];
    if let Some((_, es)) = known.iter().find(|(en, _)| en.eq_ignore_ascii_case(v.trim())) {
        return es.to_string();
    }
    let v = v.trim();
    // identifier of a pension plan
    if v.contains("(DGS code, Spanish pension plan)") {
        return v.replace("(DGS code, Spanish pension plan)", "(código DGS, plan de pensiones)");
    }
    // investment style
    if k == "Investment style (stocks)" {
        let mut out = v.replace("Market Cap:", "Capitalización:").replace(" Investment Style:", " · Estilo:");
        for (en, es) in [("Large", "grande"), ("Mid", "mediana"), ("Small", "pequeña"), ("Blend", "mixto"), ("Value", "valor"), ("Growth", "crecimiento")] {
            out = out.split(' ').map(|w| if w == en { es } else { w }).collect::<Vec<_>>().join(" ");
        }
        return out;
    }
    // percentages
    if let Some(n) = v.strip_suffix('%') {
        if let Some((x, dec)) = parse_en_number(n) {
            return calc::pct_body(&num(x, dec));
        }
    }
    // dates
    if let Some(d) = parse_any_date(v) {
        return date_str(d);
    }
    // "<amount> As of <date>"
    if let Some((a, d)) = v.split_once(" As of ") {
        let a = amount_es(a).unwrap_or_else(|| a.to_string());
        return format!("{a} a {}", local_date(d));
    }
    if let Some(a) = amount_es(v) {
        return a;
    }
    // "<name> <date>" (manager and start date)
    let words: Vec<&str> = v.split_whitespace().collect();
    if words.len() > 3 {
        if let Some(d) = parse_any_date(&words[words.len() - 3..].join(" ")) {
            return format!("{} (desde el {})", words[..words.len() - 3].join(" "), date_str(d));
        }
    }
    v.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, with_lang};

    #[test]
    fn translates_downloaded_facts() {
        with_lang(Lang::Es, || {
            assert_eq!(fact_label("Ongoing charge"), "Gastos corrientes");
            assert_eq!(fact_label("Something new"), "Something new");
            assert_eq!(fact_value("Ongoing charge", "0.16%"), "0,16 %");
            assert_eq!(fact_value("Launch date", "21 Aug 2025"), "21/08/2025");
            assert_eq!(fact_value("Fund size", "6.56bn GBP As of Nov 30 2026"), "6,56 mil millones GBP a 30/11/2026");
            assert_eq!(fact_value("Share class size", "682.04m GBP As of Nov 30 2026"), "682,04 millones GBP a 30/11/2026");
            assert_eq!(fact_value("Min. initial investment", "166,961,459.00 GBP"), "166.961.459,00 GBP");
            assert_eq!(fact_value("Minimum investment", "€10"), "10,00 €");
            assert_eq!(fact_value("Manager & start date", "Kieran Doyle 21 Feb 2013"), "Kieran Doyle (desde el 21/02/2013)");
            assert_eq!(fact_value("Domicile", "Ireland"), "Irlanda");
            assert_eq!(fact_value("Category", "International equity"), "Renta variable internacional");
            assert_eq!(fact_value("Approval date", "18/11/2020"), "18/11/2020");
            assert_eq!(
                fact_value("Investment style (stocks)", "Market Cap: Large Investment Style: Blend"),
                "Capitalización: grande · Estilo: mixto"
            );
            assert_eq!(fact_value("Management company", "MERCHBANC S.A., E.G.F.P."), "MERCHBANC S.A., E.G.F.P.");
            assert_eq!(exercise_label("December 2026"), "diciembre de 2026");
            assert_eq!(ecb_rate_name("Main refinancing operations rate"), "BCE: operaciones principales de financiación");
            assert_eq!(period_label("3 years"), "3 años");
            assert_eq!(local_date("Nov 30 2026"), "30/11/2026");
        });
        with_lang(Lang::En, || {
            assert_eq!(fact_value("Ongoing charge", "0.16%"), "0.16%");
            assert_eq!(ecb_rate_name("Deposit facility rate"), "ECB deposit facility rate");
            assert_eq!(exercise_label("December 2026"), "December 2026");
        });
    }
}
