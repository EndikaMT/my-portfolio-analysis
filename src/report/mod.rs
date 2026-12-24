//! Portfolio report: full summary of performance, portfolio analysis and outlook.
//!
//! The content is built once into a format-neutral [`model::Report`] (`build.rs`) and laid
//! out by one renderer per output format: PDF (`pdf.rs`), HTML (`html.rs`), Word
//! (`docx.rs`) and Excel (`xlsx.rs`). Charts for HTML and Word come from `svg.rs`.

mod build;
mod docx;
mod html;
pub mod model;
mod pdf;
mod svg;
mod xlsx;

use crate::calc::{FundProjection, FundStats, Position, Projection};
use crate::data::{self, EcbData};
use crate::db::{Allocation, Deposit, Plan, Purchase, Settings};
use anyhow::{Context, Result};
use chrono::{Local, NaiveDate};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use build::build;

/// Snapshot of the application data needed for the report (generated in the background).
#[derive(Clone)]
pub struct ReportInput {
    pub positions: Vec<Position>,
    pub purchases: Vec<Purchase>,
    pub deposits: Vec<Deposit>,
    pub plans: Vec<Plan>,
    pub allocations: Vec<Allocation>,
    pub settings: Settings,
    pub histories: BTreeMap<String, Vec<(NaiveDate, f64)>>,
    pub names: BTreeMap<String, String>,
    pub ecb: Option<EcbData>,
    pub projection: Projection,
    /// View selected in the Forecast tab (shown first)
    pub proj_ex_deposits: bool,
    pub fund_proj: Vec<(FundProjection, Option<FundStats>)>,
    pub horizon_years: u32,
    /// Factsheets by ISIN/DGS (key facts, fees, published risk measures)
    pub fund_info: BTreeMap<String, data::FundInfo>,
    /// ECB and Fed policy rates and latest projections
    pub rates: Option<data::RatesOutlook>,
    /// Language of the report (the app passes the language chosen in Fees & settings)
    pub lang: crate::i18n::Lang,
}

/// Output format of the report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportFormat {
    Pdf,
    Docx,
    Html,
    Xlsx,
}

impl ReportFormat {
    pub const ALL: [ReportFormat; 4] = [ReportFormat::Pdf, ReportFormat::Docx, ReportFormat::Html, ReportFormat::Xlsx];
    pub fn label(self) -> &'static str {
        match self {
            ReportFormat::Pdf => "PDF",
            ReportFormat::Docx => "Word (DOCX)",
            ReportFormat::Html => "HTML",
            ReportFormat::Xlsx => "Excel (XLSX)",
        }
    }
    pub fn menu_label(self) -> &'static str {
        match self {
            ReportFormat::Pdf => "PDF (.pdf)",
            ReportFormat::Docx => "Word (.docx)",
            ReportFormat::Html => "Web page (.html)",
            ReportFormat::Xlsx => "Excel workbook (.xlsx)",
        }
    }
    pub fn ext(self) -> &'static str {
        match self {
            ReportFormat::Pdf => "pdf",
            ReportFormat::Docx => "docx",
            ReportFormat::Html => "html",
            ReportFormat::Xlsx => "xlsx",
        }
    }
}

/// Folder where reports are saved (next to the database).
pub fn reports_dir() -> PathBuf {
    crate::db::app_dir().join("reports")
}

/// Generates the report in the chosen format and returns its path.
pub fn generate(input: &ReportInput, format: ReportFormat) -> Result<PathBuf> {
    let dir = reports_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    let stem = crate::i18n::with_lang(input.lang, || t!("Portfolio-report", "Informe-cartera"));
    let path = dir.join(format!("{stem}-{}.{}", Local::now().format("%Y-%m-%d_%H%M"), format.ext()));
    write(input, format, &path)?;
    Ok(path)
}

/// Builds the report and writes it to `path` in the given format.
pub fn write(input: &ReportInput, format: ReportFormat, path: &Path) -> Result<()> {
    crate::i18n::with_lang(input.lang, || write_report(&build(input), format, path))
}

/// Writes an already built report.
pub fn write_report(report: &model::Report, format: ReportFormat, path: &Path) -> Result<()> {
    match format {
        ReportFormat::Pdf => pdf::render(report, path),
        ReportFormat::Html => html::render(report, path),
        ReportFormat::Docx => docx::render(report, path),
        ReportFormat::Xlsx => xlsx::render(report, path),
    }
    .with_context(|| format!("{} report", format.label()))
}

/// Opens a file with the system's default application.
pub fn open_file(path: &Path) {
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("cmd").args(["/C", "start", ""]).arg(path).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Err(e) = r {
        eprintln!("Could not open {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calc;
    use chrono::Datelike;

    /// Writes the report in every format to `<temp>/<stem>.<ext>` and checks the magic bytes.
    fn write_all(input: &ReportInput, stem: &str) -> Vec<PathBuf> {
        let report = build(input);
        let mut out = vec![];
        for f in ReportFormat::ALL {
            let p = std::env::temp_dir().join(format!("{stem}.{}", f.ext()));
            write_report(&report, f, &p).unwrap();
            let bytes = std::fs::read(&p).unwrap();
            assert!(!bytes.is_empty(), "{}", p.display());
            let magic: &[u8] = match f {
                ReportFormat::Pdf => b"%PDF",
                ReportFormat::Docx | ReportFormat::Xlsx => b"PK",
                ReportFormat::Html => b"<!DOCTYPE html",
            };
            assert!(bytes.starts_with(magic), "{} has the wrong signature", p.display());
            out.push(p);
        }
        out
    }

    /// Fills the download cache of a database COPY with factsheets and the rate outlook
    /// (network): `MPA_REPORT_FETCH=1` together with `MPA_REPORT_DB`.
    fn fetch_into(db: &crate::db::Db, ids: &[String]) {
        for id in ids {
            match data::fetch_fund_info(id) {
                Ok(info) => {
                    db.save_cache(&format!("fundinfo:{id}"), &info).unwrap();
                    println!("factsheet {id}: {} facts, {} risk rows", info.facts.len(), info.risk.len());
                }
                Err(e) => println!("factsheet {id}: {e:#}"),
            }
        }
        let mut r = data::fetch_rates_outlook();
        // keep sections of a previous download that failed this time
        if let Some(old) = db.load_cache::<data::RatesOutlook>("rates") {
            if r.ecb_proj.is_empty() && !old.ecb_proj.is_empty() {
                r.ecb_proj = old.ecb_proj;
                r.ecb_exercise = old.ecb_exercise;
                r.errors.retain(|e| !e.starts_with("ECB staff projections"));
            }
            for x in old.ecb_rates {
                if !r.ecb_rates.iter().any(|n| n.0 == x.0) {
                    r.errors.retain(|e| !e.starts_with(&format!("ECB {}", x.0)));
                    r.ecb_rates.push(x);
                }
            }
            r.ecb_rates.sort_by_key(|x| ["Deposit", "Main", "Marginal"].iter().position(|p| x.0.starts_with(p)).unwrap_or(9));
            if r.fed_target.is_none() {
                r.fed_target = old.fed_target;
            }
            if r.fed_proj.is_empty() && !old.fed_proj.is_empty() {
                r.fed_proj = old.fed_proj;
                r.fed_longer_run = old.fed_longer_run;
            }
        }
        println!("rates: {} ECB rates, {} ECB years, {} Fed years, errors {:?}", r.ecb_rates.len(), r.ecb_proj.len(), r.fed_proj.len(), r.errors);
        db.save_cache("rates", &r).unwrap();
    }

    /// Generates the reports from a real database (use a copy):
    /// `MPA_REPORT_DB=/path/copy.db cargo test --release -- --ignored --nocapture report_from_db`
    /// Add `MPA_REPORT_FETCH=1` to download factsheets, rates and ECB data first (stored in
    /// that copy's cache).
    #[test]
    #[ignore]
    fn report_from_db() {
        let path = std::env::var("MPA_REPORT_DB").expect("MPA_REPORT_DB");
        let fetch = std::env::var("MPA_REPORT_FETCH").is_ok_and(|v| v == "1");
        let db = crate::db::Db::open(Path::new(&path)).unwrap();
        let purchases = db.purchases().unwrap();
        let allocations = db.allocations().unwrap();
        let plans = db.plans().unwrap();
        let settings = db.settings();
        let mut ids: Vec<String> = purchases.iter().map(|p| p.isin.clone()).collect();
        ids.extend(allocations.iter().map(|a| a.isin.clone()));
        ids.extend(plans.iter().filter(|p| p.target != calc::PORTFOLIO).map(|p| p.target.clone()));
        ids.sort();
        ids.dedup();
        let ecb = if fetch {
            fetch_into(&db, &ids);
            let e = data::fetch_ecb();
            println!("ECB: {e:?}");
            Some(e)
        } else {
            None
        };
        let (mut histories, mut names) = (BTreeMap::new(), BTreeMap::new());
        for id in &ids {
            if let Ok(Some(h)) = db.load_history(id) {
                names.insert(id.clone(), h.info.name.clone());
                histories.insert(id.clone(), h.prices);
            }
        }
        let positions = calc::positions(&purchases, &histories, &names, &settings);
        let fund_proj: Vec<(FundProjection, Option<FundStats>)> = ids
            .iter()
            .map(|id| {
                let st = histories.get(id).and_then(|h| calc::fund_stats(h, 10));
                let value0 = positions.iter().find(|p| &p.isin == id).map(|p| p.value).unwrap_or(0.0);
                (
                    FundProjection { isin: id.clone(), value0, mu: st.map(|s| s.cagr).unwrap_or(0.05), sigma: st.map(|s| s.vol).unwrap_or(0.15) },
                    st,
                )
            })
            .collect();
        let deposits = db.deposits().unwrap();
        let today = calc::today();
        let mut caps = BTreeMap::new();
        let mut used = BTreeMap::new();
        for (f, _) in &fund_proj {
            if let Some(c) = calc::annual_cap(&f.isin, &allocations) {
                caps.insert(f.isin.clone(), c);
                used.insert(f.isin.clone(), calc::contributed_in_year(&purchases, &f.isin, today.year(), today));
            }
        }
        let projection = calc::project(&calc::ProjectionInput {
            funds: fund_proj.iter().map(|f| f.0.clone()).collect(),
            deposits: deposits
                .iter()
                .map(|d| {
                    let c = calc::deposit_status(d, &settings);
                    (c.final_net, c.maturity, if c.matured { c.final_net } else { c.current_value })
                })
                .collect(),
            cash: settings.cash,
            cash_rate: settings.cash_rate_pct / 100.0,
            plans: plans.clone(),
            targets: allocations.clone(),
            caps,
            used_this_year: used,
            settings: settings.clone(),
            months: 120,
            paths: 1000,
        });
        let input = ReportInput {
            positions,
            purchases,
            deposits,
            plans,
            allocations,
            settings,
            histories,
            names,
            ecb,
            projection,
            fund_proj,
            horizon_years: 10,
            proj_ex_deposits: true,
            fund_info: db.load_cache_prefix("fundinfo:").into_iter().collect(),
            rates: db.load_cache("rates"),
            lang: Default::default(),
        };
        for p in write_all(&input, "mpa-report-real") {
            println!("report: {}", p.display());
        }
    }

    fn synthetic_info() -> (BTreeMap<String, data::FundInfo>, data::RatesOutlook) {
        let mut infos = BTreeMap::new();
        infos.insert(
            "IE00B4L5Y983".to_string(),
            data::FundInfo {
                id: "IE00B4L5Y983".into(),
                name: "iShares Core MSCI World".into(),
                source: "Financial Times (IE00B4L5Y983:EUR)".into(),
                facts: vec![
                    ("Fund type".into(), "ETF".into()),
                    ("Morningstar category".into(), "Global Large-Cap Blend Equity".into()),
                    ("Launch date".into(), "2009-09-25".into()),
                    ("Domicile".into(), "Ireland".into()),
                    ("Ongoing charge".into(), "0.20%".into()),
                ],
                risk: vec![
                    data::RiskMeasures {
                        period: "1 year".into(),
                        alpha: Some(-0.12),
                        beta: Some(1.01),
                        information_ratio: Some(-0.5),
                        r_squared: Some(99.1),
                        sharpe: Some(0.9),
                        std_dev: Some(12.4),
                    },
                    data::RiskMeasures { period: "3 years".into(), alpha: None, beta: Some(0.99), ..Default::default() },
                ],
                benchmark: Some("MSCI World NR USD".into()),
                risk_as_of: Some("2026-11-30".into()),
                ongoing_charge_pct: Some(0.20),
                fetched: "2026-12-20".into(),
            },
        );
        infos.insert(
            "N5138".to_string(),
            data::FundInfo {
                id: "N5138".into(),
                name: "Plan de Pensiones Example".into(),
                source: "comparadorfondos.com (N5138)".into(),
                facts: vec![("Plan type".into(), "Individual".into()), ("Management fee".into(), "0.85%".into())],
                ongoing_charge_pct: Some(0.85),
                fetched: "2026-12-20".into(),
                ..Default::default()
            },
        );
        let rates = data::RatesOutlook {
            ecb_rates: vec![
                ("Deposit facility rate".into(), 2.0, "2025-06-11".into()),
                ("Main refinancing operations rate".into(), 2.15, "2025-06-11".into()),
                ("Marginal lending facility rate".into(), 2.40, "2025-06-11".into()),
            ],
            ecb_exercise: Some("December 2026".into()),
            ecb_proj: (0..4)
                .map(|i| data::EcbProjectionYear {
                    year: calc::today().year() + i,
                    euribor_3m: Some(2.0 + 0.1 * i as f64),
                    yield_10y: Some(2.9),
                    inflation: Some(2.2 - 0.1 * i as f64),
                    gdp: Some(1.2),
                    unemployment: Some(6.3),
                })
                .collect(),
            fed_target: Some((3.5, 3.75, "2026-12-10".into())),
            fed_proj: (0..4)
                .map(|i| data::FedProjectionYear {
                    year: calc::today().year() + i,
                    median: Some(3.6 - 0.25 * i as f64),
                    low: Some(2.9),
                    high: Some(4.1),
                    pce_inflation: Some(2.5),
                    gdp: Some(1.8),
                    unemployment: Some(4.4),
                })
                .collect(),
            fed_longer_run: Some((3.0, "2026-12-10".into())),
            fetched: "2026-12-20".into(),
            errors: vec!["FOMC projections GDPC1MD: timeout".into()],
        };
        (infos, rates)
    }

    #[test]
    fn writes_pdf_empty_and_with_data() {
        let d0 = NaiveDate::from_ymd_opt(2021, 1, 4).unwrap();
        let hist: Vec<(NaiveDate, f64)> =
            (0..1500).map(|i| (d0 + chrono::Duration::days(i), 10.0 * (1.0 + 0.0003 * i as f64))).collect();
        let mut histories = BTreeMap::new();
        histories.insert("IE00B4L5Y983".to_string(), hist);
        let purchases = vec![Purchase {
            id: 1,
            isin: "IE00B4L5Y983".into(),
            date: NaiveDate::from_ymd_opt(2022, 3, 1).unwrap(),
            shares: 100.0,
            price: 12.0,
            fees: 1.5,
            plan_id: None,
        }];
        let mut names = BTreeMap::new();
        names.insert("IE00B4L5Y983".to_string(), "iShares Core MSCI World".to_string());
        let settings = Settings::default();
        let positions = calc::positions(&purchases, &histories, &names, &settings);
        let (fund_info, rates) = synthetic_info();
        let deposits = vec![Deposit {
            id: 1,
            name: "Bank 12m".into(),
            amount: 10_000.0,
            tae: 2.75,
            months: 12,
            start: calc::today() - chrono::Duration::days(100),
        }];
        let plans = vec![Plan {
            id: 1,
            target: "N5138".into(),
            amount: 100.0,
            every_months: 1,
            start: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            end: None,
            auto_register: false,
        }];
        let input = ReportInput {
            positions,
            purchases,
            deposits,
            plans,
            allocations: vec![Allocation { isin: "IE00B4L5Y983".into(), pct: 100.0, cap: None }],
            settings,
            histories,
            names,
            ecb: None,
            projection: Projection::default(),
            proj_ex_deposits: false,
            fund_info,
            rates: Some(rates),
            lang: Default::default(),
            fund_proj: vec![],
            horizon_years: 10,
        };
        let report = build(&input);
        let titles: Vec<String> = report.sections().into_iter().map(|s| s.1).collect();
        for t in ["5. Fund and plan factsheets", "9. Interest-rate outlook: ECB and Federal Reserve", "11. Methodology and disclaimer"] {
            assert!(titles.iter().any(|x| x == t), "missing section {t}: {titles:?}");
        }
        let files = write_all(&input, "mpa-test-report");
        assert!(std::fs::metadata(&files[0]).unwrap().len() > 10_000);
        let html = std::fs::read_to_string(std::env::temp_dir().join("mpa-test-report.html")).unwrap();
        assert!(html.contains("<svg") && html.contains("id=\"rates\"") && html.contains("Sortino"));
        let empty = ReportInput {
            positions: vec![],
            purchases: vec![],
            deposits: vec![],
            plans: vec![],
            allocations: vec![],
            histories: BTreeMap::new(),
            fund_info: BTreeMap::new(),
            rates: None,
            lang: Default::default(),
            ..input
        };
        write_all(&empty, "mpa-test-empty");
    }

    #[test]
    fn typed_cells_format_and_tone() {
        use model::{Cell, Tone};
        assert_eq!(Cell::SignedMoney(1234.5).display(), "+€1,234.50");
        assert_eq!(Cell::SignedMoney(-2.0).tone(), Tone::Negative);
        assert_eq!(Cell::SignedPct(0.1234).display(), "+12.34%");
        assert_eq!(Cell::PctDec(0.02755, 3).display(), "2.755%");
        assert_eq!(Cell::Money(-12.5).display(), "-€12.50");
        assert_eq!(Cell::Missing.display(), "—");
        assert_eq!(Cell::Pct(0.5).number(), Some(0.5));
        assert_eq!(svg::esc("<a & \"b\">"), "&lt;a &amp; &quot;b&quot;&gt;");
    }
}
