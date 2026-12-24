//! User interface (GPUI + gpui-component).

use crate::calc::{self, Range, eur, num, pct};
use crate::data::{self, EcbData, History};
use crate::db::{Allocation, Db, Deposit, Plan, Purchase, Settings};
use chrono::{Datelike, NaiveDate};
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants, DropdownButton};
use gpui_component::menu::PopupMenuItem;
use gpui_component::chart::{AreaChart, LineChart};
use gpui_component::checkbox::Checkbox;
use gpui_component::radio::{Radio, RadioGroup};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::sidebar::{Sidebar, SidebarHeader, SidebarMenu, SidebarMenuItem, SidebarToggleButton};
use gpui_component::{ActiveTheme, Sizable, Theme, ThemeMode, TitleBar, h_flex, v_flex};
use gpui_kit_assets::IconName;
use std::collections::{BTreeMap, BTreeSet};

/// Tab names in the current language.
fn tab_names() -> [&'static str; 7] {
    [
        t!("Chart", "Gráfico"),
        t!("Portfolio", "Cartera"),
        t!("Deposits", "Depósitos"),
        t!("Treasury", "Tesorería"),
        t!("Contributions & allocation", "Aportaciones y reparto"),
        t!("Forecast", "Previsión"),
        t!("Fees & settings", "Comisiones y ajustes"),
    ]
}

/// Icon of each section in the sidebar (same order as `tab_names`).
fn tab_icons() -> [gpui_kit_assets::IconName; 7] {
    use gpui_kit_assets::IconName as I;
    [I::ChartLine, I::Briefcase, I::PiggyBank, I::Wallet, I::ChartPie, I::TrendingUp, I::Settings]
}

/// A number that is already a percentage (`2.5` → `2.50%` / `2,50 %`).
fn pctn(v: f64, dec: usize) -> String {
    calc::pct_body(&num(v, dec))
}

/// Months as a term: `1 month`, `3 months`, `1 year` (12).
fn term_label(m: u32) -> String {
    match m {
        1 => t!("1 month", "1 mes").to_string(),
        12 => t!("1 year", "1 año").to_string(),
        _ => tf!("{m} months", "{m} meses"),
    }
}

pub struct PortfolioApp {
    db: Db,
    tab: usize,
    /// Sidebar collapsed to its icons (saved in settings as `sidebar_collapsed`)
    sidebar_collapsed: bool,
    status: SharedString,
    /// Notice shown under the tabs: (is_ok, message)
    notice: Option<(bool, SharedString)>,
    scroll: ScrollHandle,
    pending: usize,
    report_busy: bool,

    // data
    purchases: Vec<Purchase>,
    deposits: Vec<Deposit>,
    plans: Vec<Plan>,
    allocations: Vec<Allocation>,
    settings: Settings,
    histories: BTreeMap<String, Vec<(NaiveDate, f64)>>,
    names: BTreeMap<String, String>,
    positions: Vec<calc::Position>,
    ecb: Option<EcbData>,
    /// Factsheets (key facts, fees, risk measures) by ISIN/DGS, cached in the database
    fund_info: BTreeMap<String, data::FundInfo>,
    /// ECB and Fed policy rates and projections, cached in the database
    rates: Option<data::RatesOutlook>,
    /// Database currently open
    db_file: std::path::PathBuf,
    projection: calc::Projection,
    /// Forecast view: false = Everything, true = Everything except deposits and cash
    proj_ex_deposits: bool,
    fund_proj: Vec<(calc::FundProjection, Option<calc::FundStats>)>,

    // chart
    chart_isin: Entity<InputState>,
    chart: Option<History>,
    chart_range: Range,
    chart_loading: bool,

    // purchase
    buy_isin: Entity<InputState>,
    buy_date: Entity<InputState>,
    buy_shares: Entity<InputState>,
    buy_price: Entity<InputState>,
    buy_amount: Entity<InputState>,

    // deposit
    dep_name: Entity<InputState>,
    dep_amount: Entity<InputState>,
    dep_tae: Entity<InputState>,
    dep_start: Entity<InputState>,
    dep_months: u32,

    // treasury
    cash_input: Entity<InputState>,

    // settings
    set_fee_pct: Entity<InputState>,
    set_fee_fixed: Entity<InputState>,
    set_custody: Entity<InputState>,
    set_other: Entity<InputState>,
    set_wh: Entity<InputState>,
    set_cash_rate: Entity<InputState>,

    // plans and allocation
    plan_target: Entity<InputState>,
    plan_amount: Entity<InputState>,
    plan_start: Entity<InputState>,
    plan_end: Entity<InputState>,
    plan_every: u32,
    plan_auto: bool,
    alloc_isin: Entity<InputState>,
    alloc_pct: Entity<InputState>,
    alloc_cap: Entity<InputState>,
    sim_amount: Entity<InputState>,

    // forecast
    horizon_years: u32,
    mu_override: Entity<InputState>,
    mu_value: Option<f64>,

    _subs: Vec<Subscription>,
}

/// New text input with a default value; its placeholder is set by
/// [`PortfolioApp::apply_language`] so it follows the interface language.
fn new_input(window: &mut Window, cx: &mut Context<PortfolioApp>, val: &str) -> Entity<InputState> {
    let val = val.to_string();
    cx.new(|cx| InputState::new(window, cx).default_value(val))
}

impl PortfolioApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut db_file = crate::db::db_path();
        let db = match Db::open(&db_file) {
            Ok(db) => db,
            Err(e) => {
                // a database chosen by the user that can no longer be opened: use the default one
                eprintln!("Could not open {}: {e:#}. Using the default database.", db_file.display());
                db_file = crate::db::default_db_path();
                Db::open(&db_file).expect("could not open the SQLite database")
            }
        };
        // Interface language: the one saved in settings, else the operating system's
        let lang = db.get("language").and_then(|c| crate::i18n::Lang::from_code(&c)).unwrap_or_else(crate::i18n::system_lang);
        crate::i18n::set_lang(lang);
        let settings = db.settings();
        let today = calc::today().to_string();

        let chart_isin = new_input(window, cx, "");
        let buy_isin = new_input(window, cx, "");
        let buy_date = new_input(window, cx, &today);
        let buy_shares = new_input(window, cx, "");
        let buy_price = new_input(window, cx, "");
        let buy_amount = new_input(window, cx, "");
        let dep_name = new_input(window, cx, "");
        let dep_amount = new_input(window, cx, "10000");
        let dep_tae = new_input(window, cx, &num(2.5, 1));
        let dep_start = new_input(window, cx, &today);
        let cash_input = new_input(window, cx, &num(settings.cash, 2));
        let set_fee_pct = new_input(window, cx, &num(settings.buy_fee_pct, 3));
        let set_fee_fixed = new_input(window, cx, &num(settings.buy_fee_fixed, 2));
        let set_custody = new_input(window, cx, &num(settings.custody_fee_pct, 3));
        let set_other = new_input(window, cx, &num(settings.other_fees_year, 2));
        let set_wh = new_input(window, cx, &num(settings.deposit_withholding_pct, 2));
        let set_cash_rate = new_input(window, cx, &num(settings.cash_rate_pct, 2));
        let plan_target = new_input(window, cx, calc::PORTFOLIO);
        let plan_amount = new_input(window, cx, "300");
        let plan_start = new_input(window, cx, &calc::add_months(calc::today(), 1).to_string());
        let plan_end = new_input(window, cx, "");
        let alloc_isin = new_input(window, cx, "");
        let alloc_pct = new_input(window, cx, "");
        let alloc_cap = new_input(window, cx, &num(calc::DEFAULT_PENSION_CAP, 0));
        let sim_amount = new_input(window, cx, "500");
        let mu_override = new_input(window, cx, "");

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(&chart_isin, window, |this, _, ev: &InputEvent, _w, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.load_chart(cx);
            }
        }));
        subs.push(cx.subscribe_in(&sim_amount, window, |_, _, ev: &InputEvent, _w, cx| {
            if let InputEvent::Change = ev {
                cx.notify();
            }
        }));
        subs.push(cx.subscribe_in(&mu_override, window, |this, st, ev: &InputEvent, _w, cx| {
            if let InputEvent::PressEnter { .. } | InputEvent::Blur = ev {
                this.mu_value = calc::parse_num(&st.read(cx).value()).map(|v| v / 100.0);
                this.recompute_projection();
                cx.notify();
            }
        }));
        for inp in [&buy_isin, &buy_date, &buy_shares, &buy_price, &buy_amount] {
            subs.push(cx.subscribe_in(inp, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.add_purchase(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }));
        }
        for inp in [&dep_amount, &dep_tae, &dep_start] {
            subs.push(cx.subscribe_in(inp, window, |_, _, ev: &InputEvent, _w, cx| {
                if let InputEvent::Change = ev {
                    cx.notify();
                }
            }));
        }

        let mut this = Self {
            db,
            tab: 0,
            sidebar_collapsed: false,
            status: t!("Ready", "Listo").into(),
            notice: None,
            scroll: ScrollHandle::new(),
            pending: 0,
            report_busy: false,
            purchases: vec![],
            deposits: vec![],
            plans: vec![],
            allocations: vec![],
            settings,
            histories: BTreeMap::new(),
            names: BTreeMap::new(),
            positions: vec![],
            ecb: None,
            fund_info: BTreeMap::new(),
            rates: None,
            db_file,
            projection: Default::default(),
            proj_ex_deposits: false,
            fund_proj: vec![],
            chart_isin,
            chart: None,
            chart_range: Range::All,
            chart_loading: false,
            buy_isin,
            buy_date,
            buy_shares,
            buy_price,
            buy_amount,
            dep_name,
            dep_amount,
            dep_tae,
            dep_start,
            dep_months: 12,
            cash_input,
            set_fee_pct,
            set_fee_fixed,
            set_custody,
            set_other,
            set_wh,
            set_cash_rate,
            plan_target,
            plan_amount,
            plan_start,
            plan_end,
            plan_every: 1,
            plan_auto: true,
            alloc_isin,
            alloc_pct,
            alloc_cap,
            sim_amount,
            horizon_years: 10,
            mu_override,
            mu_value: None,
            _subs: subs,
        };
        this.reload_local();
        this.apply_language(window, cx);
        this.sidebar_collapsed = this.db.get("sidebar_collapsed").as_deref() == Some("1");
        // Saved theme (light / dark); if none, follow the system
        match this.db.get("theme").as_deref() {
            Some("dark") => Theme::change(ThemeMode::Dark, Some(window), cx),
            Some("light") => Theme::change(ThemeMode::Light, Some(window), cx),
            _ => Theme::sync_system_appearance(Some(window), cx),
        }
        // Debug variables: initial tab and chart ISIN
        if let Some(t) = std::env::var("MPA_TAB").ok().and_then(|v| v.parse().ok()) {
            this.tab = t;
        }
        if let Ok(isin) = std::env::var("MPA_CHART") {
            this.chart_isin.update(cx, |s, cx| s.set_value(isin, window, cx));
            this.load_chart(cx);
        }
        if let Some(r) = std::env::var("MPA_RANGE").ok().and_then(|v| v.parse::<usize>().ok()) {
            this.chart_range = Range::ALL[r.min(7)];
        }
        // On startup: refresh prices and ECB data
        this.refresh_remote(cx);
        this
    }

    // ------------------------------------------------------------ logic
    fn tracked_isins(&self) -> BTreeSet<String> {
        let mut s: BTreeSet<String> = self.purchases.iter().map(|p| p.isin.clone()).collect();
        s.extend(self.allocations.iter().map(|a| a.isin.clone()));
        s.extend(self.plans.iter().filter(|p| p.target != calc::PORTFOLIO).map(|p| p.target.clone()));
        s
    }

    fn reload_local(&mut self) {
        let db = &self.db;
        self.purchases = db.purchases().unwrap_or_default();
        self.deposits = db.deposits().unwrap_or_default();
        self.plans = db.plans().unwrap_or_default();
        self.allocations = db.allocations().unwrap_or_default();
        self.settings = db.settings();
        self.fund_info = db.load_cache_prefix("fundinfo:").into_iter().collect();
        self.rates = db.load_cache("rates");
        for isin in self.tracked_isins() {
            if let Ok(Some(h)) = self.db.load_history(&isin) {
                self.names.insert(isin.clone(), h.info.name.clone());
                self.histories.insert(isin, h.prices);
            }
        }
        let registered = self.run_due_plans();
        if registered > 0 {
            self.purchases = self.db.purchases().unwrap_or_default();
            self.status = tf!(
                "Registered {registered} purchases from due recurring contributions",
                "Registradas {registered} compras de aportaciones periódicas vencidas"
            )
            .into();
        }
        self.positions = calc::positions(&self.purchases, &self.histories, &self.names, &self.settings);
        self.recompute_projection();
    }

    /// Registers due recurring contributions as purchases (if the plan
    /// allows it and a price is available for that date).
    fn run_due_plans(&mut self) -> usize {
        let today = calc::today();
        let mut count = 0;
        let plans = self.plans.clone();
        for plan in plans.iter().filter(|p| p.auto_register) {
            for d in calc::plan_dates(plan, today) {
                if self.db.plan_ran(plan.id, d) {
                    continue;
                }
                let purchases = self.db.purchases().unwrap_or_default();
                // remaining annual room of pension plans in the contribution year
                let room_of = |isin: &str| {
                    calc::annual_cap(isin, &self.allocations)
                        .map(|c| (c - calc::contributed_in_year(&purchases, isin, d.year(), d)).max(0.0))
                };
                let parts: Vec<(String, f64)> = if plan.target == calc::PORTFOLIO {
                    let mut cur: BTreeMap<String, f64> = BTreeMap::new();
                    for p in purchases.iter().filter(|p| p.date <= d) {
                        let px = self
                            .histories
                            .get(&p.isin)
                            .and_then(|h| calc::price_at(h, d))
                            .unwrap_or(p.price);
                        *cur.entry(p.isin.clone()).or_default() += p.shares * px;
                    }
                    let room: BTreeMap<String, f64> = self
                        .allocations
                        .iter()
                        .filter_map(|a| room_of(&a.isin).map(|r| (a.isin.clone(), r)))
                        .collect();
                    calc::capped_split(&cur, &self.allocations, plan.amount, &room).0
                } else {
                    let a = room_of(&plan.target).map(|r| plan.amount.min(r)).unwrap_or(plan.amount);
                    vec![(plan.target.clone(), a)]
                };
                if parts.is_empty() {
                    continue;
                }
                // price of the day (or last before) — the history must cover the date
                let priced: Option<Vec<(String, f64, f64)>> = parts
                    .iter()
                    .map(|(isin, a)| {
                        let h = self.histories.get(isin)?;
                        if h.last()?.0 < d {
                            return None;
                        }
                        Some((isin.clone(), *a, calc::price_at(h, d)?))
                    })
                    .collect();
                let Some(priced) = priced else { continue };
                for (isin, a, px) in priced {
                    if a <= 0.0 {
                        continue;
                    }
                    let fee = calc::buy_fee(&self.settings, a).min(a);
                    let _ = self.db.add_purchase(&isin, d, (a - fee) / px, px, fee, Some(plan.id));
                    count += 1;
                }
                let _ = self.db.mark_plan_run(plan.id, d);
            }
        }
        count
    }

    fn recompute_projection(&mut self) {
        let mu_override = self.mu_value;
        let cash_rate = self.settings.cash_rate_pct / 100.0;
        let mut isins: BTreeSet<String> = self.positions.iter().map(|p| p.isin.clone()).collect();
        isins.extend(self.allocations.iter().map(|a| a.isin.clone()));
        isins.extend(self.plans.iter().filter(|p| p.target != calc::PORTFOLIO).map(|p| p.target.clone()));
        self.fund_proj = isins
            .into_iter()
            .map(|isin| {
                let stats = self.histories.get(&isin).and_then(|h| calc::fund_stats(h, 10));
                let value0 = self.positions.iter().find(|p| p.isin == isin).map(|p| p.value).unwrap_or(0.0);
                let mu = mu_override.or(stats.map(|s| s.cagr)).unwrap_or(0.05);
                let sigma = stats.map(|s| s.vol).unwrap_or(0.15);
                (calc::FundProjection { isin, value0, mu, sigma }, stats)
            })
            .collect();
        let deposits = self
            .deposits
            .iter()
            .map(|d| {
                let c = calc::deposit_status(d, &self.settings);
                (c.final_net, c.maturity, if c.matured { c.final_net } else { c.current_value })
            })
            .collect();
        let today = calc::today();
        let mut caps = BTreeMap::new();
        let mut used = BTreeMap::new();
        for (f, _) in &self.fund_proj {
            if let Some(c) = calc::annual_cap(&f.isin, &self.allocations) {
                caps.insert(f.isin.clone(), c);
                used.insert(f.isin.clone(), calc::contributed_in_year(&self.purchases, &f.isin, today.year(), today));
            }
        }
        let input = calc::ProjectionInput {
            funds: self.fund_proj.iter().map(|f| f.0.clone()).collect(),
            deposits,
            cash: self.settings.cash,
            cash_rate,
            plans: self.plans.clone(),
            targets: self.allocations.clone(),
            caps,
            used_this_year: used,
            settings: self.settings.clone(),
            months: self.horizon_years * 12,
            paths: 1000,
        };
        self.projection = calc::project(&input);
    }

    /// Downloads the factsheet of every tracked security and the ECB/Fed rate outlook
    /// (used by the reports). Runs separately so prices are not delayed.
    fn refresh_factsheets(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.tracked_isins().into_iter().collect();
        self.pending += 1;
        let task = cx.background_executor().spawn(async move {
            let infos: Vec<(String, anyhow::Result<data::FundInfo>)> = ids.into_iter().map(|id| {
                let r = data::fetch_fund_info(&id);
                (id, r)
            }).collect();
            (infos, data::fetch_rates_outlook())
        });
        cx.spawn(async move |this, cx| {
            let (infos, rates) = task.await;
            let _ = this.update(cx, |this, cx| {
                for (id, r) in infos {
                    match r {
                        Ok(info) => {
                            let _ = this.db.save_cache(&format!("fundinfo:{id}"), &info);
                            this.fund_info.insert(id, info);
                        }
                        Err(e) => eprintln!("Factsheet {id}: {e:#}"),
                    }
                }
                // keep the previous outlook if everything failed (e.g. offline)
                if !(rates.ecb_rates.is_empty() && rates.fed_target.is_none()) {
                    let _ = this.db.save_cache("rates", &rates);
                    this.rates = Some(rates);
                }
                this.pending -= 1;
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_remote(&mut self, cx: &mut Context<Self>) {
        self.refresh_factsheets(cx);
        let isins: Vec<String> = self.tracked_isins().into_iter().collect();
        self.pending += 1;
        let n = isins.len();
        self.status = tf!("Updating {n} securities and ECB data…", "Actualizando {n} valores y datos del BCE…").into();
        let task = cx.background_executor().spawn(async move {
            let mut out = Vec::new();
            for isin in isins {
                out.push((isin.clone(), data::fetch_history(&isin)));
            }
            (out, data::fetch_ecb())
        });
        cx.spawn(async move |this, cx| {
            let (results, ecb) = task.await;
            let _ = this.update(cx, |this, cx| {
                let mut errors = vec![];
                let mut ok = 0;
                for (isin, r) in results {
                    match r {
                        Ok(h) => {
                            let _ = this.db.save_history(&h);
                            ok += 1;
                        }
                        Err(e) => errors.push(format!("{isin}: {e}")),
                    }
                }
                this.ecb = Some(ecb);
                this.pending -= 1;
                this.reload_local();
                let now = chrono::Local::now().format("%H:%M:%S");
                this.status = if errors.is_empty() {
                    tf!("Updated at {now}: {ok} securities + ECB", "Actualizado a las {now}: {ok} valores + BCE").into()
                } else {
                    let errs = errors.join(" | ");
                    tf!("Updated at {now} with errors: {errs}", "Actualizado a las {now} con errores: {errs}").into()
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_chart(&mut self, cx: &mut Context<Self>) {
        let raw = self.chart_isin.read_value(cx);
        let isin = data::dgs_code(&raw).unwrap_or_else(|| data::normalize_id(&raw));
        if isin.is_empty() {
            return;
        }
        // show cached data immediately
        if let Ok(Some(h)) = self.db.load_history(&isin) {
            self.chart = Some(h);
        }
        self.chart_loading = true;
        let task = cx.background_executor().spawn({
            let isin = isin.clone();
            async move { data::fetch_history(&isin) }
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.chart_loading = false;
                match r {
                    Ok(h) => {
                        let _ = this.db.save_history(&h);
                        let (name, n, src) = (&h.info.name, h.prices.len(), &h.info.source);
                        this.status = tf!("{name}: {n} prices ({src})", "{name}: {n} precios ({src})").into();
                        this.names.insert(h.info.isin.clone(), h.info.name.clone());
                        this.histories.insert(h.info.isin.clone(), h.prices.clone());
                        this.chart = Some(h);
                    }
                    Err(e) => this.err(tf!("Could not load the price history: {e}", "No se ha podido cargar el histórico de precios: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn generate_report(&mut self, format: crate::report::ReportFormat, cx: &mut Context<Self>) {
        if self.report_busy {
            return;
        }
        let input = crate::report::ReportInput {
            positions: self.positions.clone(),
            purchases: self.purchases.clone(),
            deposits: self.deposits.clone(),
            plans: self.plans.clone(),
            allocations: self.allocations.clone(),
            settings: self.settings.clone(),
            histories: self.histories.clone(),
            names: self.names.clone(),
            ecb: self.ecb.clone(),
            projection: self.projection.clone(),
            proj_ex_deposits: self.proj_ex_deposits,
            fund_proj: self.fund_proj.clone(),
            horizon_years: self.horizon_years,
            fund_info: self.fund_info.clone(),
            rates: self.rates.clone(),
            lang: crate::i18n::lang(),
        };
        self.report_busy = true;
        let label = format.label();
        self.status = tf!("Generating the {label} report…", "Generando el informe {label}…").into();
        let task = cx.background_executor().spawn(async move { crate::report::generate(&input, format).map_err(|e| format!("{e:#}")) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.report_busy = false;
                match r {
                    Ok(path) => {
                        let (label, file) = (format.label(), path.display());
                        this.ok(tf!("{label} report saved to {file}", "Informe {label} guardado en {file}"));
                        crate::report::open_file(&path);
                    }
                    Err(e) => this.err(tf!("Could not generate the report: {e}", "No se ha podido generar el informe: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = !cx.theme().is_dark();
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        let _ = self.db.set("theme", if dark { "dark" } else { "light" }.to_string());
        window.refresh();
        cx.notify();
    }

    /// Asks for a database file: an existing one (`create == false`) or a new one.
    fn choose_db(&mut self, create: bool, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.db_file.parent().map(|p| p.to_path_buf()).unwrap_or_else(crate::db::app_dir);
        if create {
            let rx = cx.prompt_for_new_path(&dir, Some("portfolio.db"));
            cx.spawn_in(window, async move |this, cx| {
                if let Ok(Ok(Some(path))) = rx.await {
                    let _ = this.update_in(cx, |this, window, cx| this.switch_db(path, window, cx));
                }
            })
            .detach();
        } else {
            let rx = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(t!("Open database", "Abrir base de datos").into()),
            });
            cx.spawn_in(window, async move |this, cx| {
                if let Ok(Ok(Some(paths))) = rx.await {
                    if let Some(path) = paths.into_iter().next() {
                        let _ = this.update_in(cx, |this, window, cx| this.switch_db(path, window, cx));
                    }
                }
            })
            .detach();
        }
    }

    /// Opens another database, remembers it and reloads everything.
    fn switch_db(&mut self, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let existed = path.exists();
        let checked = if existed { crate::db::check_portfolio_db(&path) } else { Ok(()) };
        let db = match checked.and_then(|_| Db::open(&path)).and_then(|db| db.settings_check().map(|_| db)) {
            Ok(db) => db,
            Err(e) => {
                let file = path.display();
                self.err(tf!("Could not open {file} as a database: {e:#}", "No se ha podido abrir {file} como base de datos: {e:#}"));
                cx.notify();
                return;
            }
        };
        if let Err(e) = crate::db::set_custom_db_path(Some(&path)) {
            self.err(tf!("Opened, but could not remember the choice: {e:#}", "Abierta, pero no se ha podido recordar la elección: {e:#}"));
        }
        self.db = db;
        self.db_file = path.clone();
        self.histories.clear();
        self.names.clear();
        self.fund_info.clear();
        self.rates = None;
        self.chart = None;
        self.reload_local();
        let s = self.settings.clone();
        for (input, v) in [
            (&self.cash_input, num(s.cash, 2)),
            (&self.set_fee_pct, num(s.buy_fee_pct, 3)),
            (&self.set_fee_fixed, num(s.buy_fee_fixed, 2)),
            (&self.set_custody, num(s.custody_fee_pct, 3)),
            (&self.set_other, num(s.other_fees_year, 2)),
            (&self.set_wh, num(s.deposit_withholding_pct, 2)),
            (&self.set_cash_rate, num(s.cash_rate_pct, 2)),
        ] {
            input.update(cx, |st, cx| st.set_value(v, window, cx));
        }
        let file = path.display();
        self.ok(if existed {
            tf!("Now using the database: {file}", "Usando ahora la base de datos: {file}")
        } else {
            tf!("Created a new, empty database: {file}", "Creada una base de datos nueva y vacía: {file}")
        });
        self.refresh_remote(cx);
        cx.notify();
    }

    fn ok(&mut self, msg: impl Into<SharedString>) {
        let m = msg.into();
        self.status = m.clone();
        self.notice = Some((true, m));
    }

    fn err(&mut self, msg: impl Into<SharedString>) {
        let m = msg.into();
        self.status = m.clone();
        self.notice = Some((false, m));
    }

    fn add_purchase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.try_add_purchase(window, cx);
        cx.notify();
    }

    fn try_add_purchase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // ISIN or Morningstar code (0P...): spaces, dashes and dots are removed
        let isin = data::normalize_id(&self.buy_isin.read_value(cx));
        let date_txt = self.buy_date.read_value(cx);
        let shares_txt = self.buy_shares.read_value(cx);
        let price_txt = self.buy_price.read_value(cx);
        let amount_txt = self.buy_amount.read_value(cx);

        let mut errors: Vec<String> = vec![];
        if isin.is_empty() {
            errors.push(t!("the ISIN or DGS code is missing", "falta el ISIN o el código DGS").into());
        }
        let date = calc::parse_date(&date_txt);
        if date.is_none() {
            let d = date_txt.trim();
            errors.push(tf!("invalid date “{d}” (use YYYY-MM-DD or DD/MM/YYYY)", "fecha no válida «{d}» (usa AAAA-MM-DD o DD/MM/AAAA)"));
        } else if date.is_some_and(|d| d > calc::today()) {
            errors.push(
                t!(
                    "the purchase date cannot be in the future (use Contributions to schedule them)",
                    "la fecha de compra no puede ser futura (usa Aportaciones para programarlas)"
                )
                .into(),
            );
        }
        let shares = calc::parse_num(&shares_txt);
        match shares {
            None if shares_txt.trim().is_empty() => errors.push(t!("the units are missing", "faltan las participaciones").into()),
            None => {
                let v = shares_txt.trim();
                errors.push(tf!("units “{v}” is not a number", "las participaciones «{v}» no son un número"))
            }
            Some(v) if v <= 0.0 => errors.push(t!("units must be greater than 0", "las participaciones deben ser mayores que 0").into()),
            _ => {}
        }
        let price = calc::parse_num(&price_txt);
        match price {
            None if price_txt.trim().is_empty() => errors.push(t!("the price is missing", "falta el precio").into()),
            None => {
                let v = price_txt.trim();
                errors.push(tf!("price “{v}” is not a number", "el precio «{v}» no es un número"))
            }
            Some(v) if v <= 0.0 => errors.push(t!("the price must be greater than 0", "el precio debe ser mayor que 0").into()),
            _ => {}
        }
        let amount = calc::parse_num(&amount_txt);
        match amount {
            None if amount_txt.trim().is_empty() => errors.push(t!("the total amount paid is missing", "falta el importe total pagado").into()),
            None => {
                let v = amount_txt.trim();
                errors.push(tf!("amount “{v}” is not a number", "el importe «{v}» no es un número"))
            }
            Some(v) if v <= 0.0 => errors.push(t!("the amount must be greater than 0", "el importe debe ser mayor que 0").into()),
            _ => {}
        }
        // fee = amount − units × price (1 cent of rounding is tolerated)
        if let (Some(a), Some(sh), Some(px)) = (amount, shares, price) {
            if a < sh * px - 0.01 {
                let (a, b) = (eur(a), eur(sh * px));
                errors.push(tf!(
                    "the amount ({a}) is less than units × price ({b}); check the data",
                    "el importe ({a}) es menor que participaciones × precio ({b}); revisa los datos"
                ));
            }
        }
        if !errors.is_empty() {
            let errs = errors.join("; ");
            self.err(tf!("Purchase not saved: {errs}.", "Compra no guardada: {errs}."));
            return;
        }
        let (date, shares, price, amount) = (date.unwrap(), shares.unwrap(), price.unwrap(), amount.unwrap());
        let fees = ((amount - shares * price) * 100.0).round().max(0.0) / 100.0;
        self.resolve_id_then(isin, window, cx, move |this, isin, _name, window, cx| {
            this.save_purchase(isin, date, shares, price, fees, window, cx);
        });
    }

    fn save_purchase(
        &mut self,
        isin: String,
        date: NaiveDate,
        shares: f64,
        price: f64,
        fees: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let warn = if data::is_valid_id(&isin) {
            String::new()
        } else {
            t!(
                " (warning: the ISIN check digit does not match, please check it)",
                " (atención: el dígito de control del ISIN no cuadra, revísalo)"
            )
            .into()
        };
        match self.db.add_purchase(&isin, date, shares, price, fees, None) {
            Ok(_) => {
                let (sh, px, d, am, fee) =
                    (num(shares, 4), num(price, 4), crate::i18n::date(date), eur(shares * price + fees), eur(fees));
                self.ok(tf!(
                    "Purchase saved: {sh} units of {isin} at {px} on {d} · amount {am} · fee {fee}{warn}",
                    "Compra guardada: {sh} participaciones de {isin} a {px} el {d} · importe {am} · comisión {fee}{warn}"
                ));
                for i in [&self.buy_shares, &self.buy_price, &self.buy_amount] {
                    i.update(cx, |s, cx| s.set_value("", window, cx));
                }
                self.buy_isin.update(cx, |s, cx| s.set_value(isin.clone(), window, cx));
                let new_isin = !self.histories.contains_key(&isin);
                self.reload_local();
                if new_isin {
                    self.refresh_remote(cx);
                }
            }
            Err(e) => self.err(tf!("Error saving the purchase: {e}", "Error al guardar la compra: {e}")),
        }
        cx.notify();
    }

    /// If `raw` is a valid ISIN, calls `then` directly; otherwise (Morningstar
    /// code `0P...`, ticker, mistyped ISIN) looks it up on Financial Times in
    /// the background and calls `then` with the ISIN found.
    fn resolve_id_then(
        &mut self,
        raw: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, String, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let id = data::normalize_id(&raw);
        // Pension plan (DGS code): used as is, in canonical form
        if let Some(code) = data::dgs_code(&id) {
            then(self, code, String::new(), window, cx);
            return;
        }
        if data::looks_like_isin(&id) && data::is_valid_isin(&id) {
            then(self, id, String::new(), window, cx);
            return;
        }
        self.status = tf!("Looking up the ISIN for “{id}”…", "Buscando el ISIN de «{id}»…").into();
        self.notice = Some((true, tf!("Looking up the ISIN matching “{id}”…", "Buscando el ISIN que corresponde a «{id}»…").into()));
        let task = cx.background_executor().spawn({
            let id = id.clone();
            async move { data::resolve_isin(&id).map_err(|e| e.to_string()) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok((isin, name)) => {
                        if isin != id {
                            this.names.entry(isin.clone()).or_insert(name.clone());
                        }
                        then(this, isin, name, window, cx)
                    }
                    Err(e) => this.err(tf!("Could not identify “{id}”: {e}", "No se ha podido identificar «{id}»: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        let p = |e: &Entity<InputState>| calc::parse_num(&e.read_value(cx)).unwrap_or(0.0);
        let mut s = self.settings.clone();
        s.buy_fee_pct = p(&self.set_fee_pct);
        s.buy_fee_fixed = p(&self.set_fee_fixed);
        s.custody_fee_pct = p(&self.set_custody);
        s.other_fees_year = p(&self.set_other);
        s.deposit_withholding_pct = p(&self.set_wh);
        s.cash_rate_pct = p(&self.set_cash_rate);
        let _ = self.db.save_settings(&s);
        self.ok(t!("Settings saved", "Ajustes guardados"));
        self.reload_local();
        cx.notify();
    }

    /// Sets every input placeholder for the current language. Typed values are kept.
    fn apply_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let portfolio = calc::PORTFOLIO;
        let placeholders: Vec<(&Entity<InputState>, String)> = vec![
            (&self.chart_isin, t!("ISIN or DGS (e.g. IE00B03HCZ61, N5138)", "ISIN o DGS (p. ej. IE00B03HCZ61, N5138)").into()),
            (&self.buy_isin, t!("ISIN or DGS", "ISIN o DGS").into()),
            (&self.buy_date, t!("YYYY-MM-DD", "DD/MM/AAAA").into()),
            (&self.buy_shares, t!("Units", "Participaciones").into()),
            (&self.buy_price, t!("Price per unit", "Precio unitario").into()),
            (&self.buy_amount, calc::eur_body(t!("Total amount paid", "Importe pagado"))),
            (&self.dep_name, t!("Name / bank", "Nombre / banco").into()),
            (&self.dep_amount, calc::eur_body(t!("Amount", "Importe"))),
            (&self.dep_tae, calc::pct_body(t!("APY", "TAE"))),
            (&self.dep_start, t!("Start YYYY-MM-DD", "Inicio DD/MM/AAAA").into()),
            (&self.cash_input, calc::eur_body(t!("Cash", "Efectivo"))),
            (&self.set_fee_pct, "%".into()),
            (&self.set_fee_fixed, "€".into()),
            (&self.set_custody, t!("% per year", "% al año").into()),
            (&self.set_other, t!("€ / year", "€ / año").into()),
            (&self.set_wh, "%".into()),
            (&self.set_cash_rate, t!("% per year", "% al año").into()),
            (&self.plan_target, tf!("ISIN, DGS or {portfolio}", "ISIN, DGS o {portfolio}")),
            (&self.plan_amount, t!("€ per contribution", "€ por aportación").into()),
            (&self.plan_start, t!("Start YYYY-MM-DD", "Inicio DD/MM/AAAA").into()),
            (&self.plan_end, t!("End (optional)", "Fin (opcional)").into()),
            (&self.alloc_isin, t!("ISIN or DGS", "ISIN o DGS").into()),
            (&self.alloc_pct, t!("Target %", "% objetivo").into()),
            (&self.alloc_cap, t!("€ / year", "€ / año").into()),
            (&self.sim_amount, calc::eur_body(t!("Amount to contribute", "Importe a aportar"))),
            (&self.mu_override, t!("auto (historical)", "auto (histórico)").into()),
        ];
        for (input, ph) in placeholders {
            input.update(cx, |s, cx| s.set_placeholder(ph, window, cx));
        }
    }

    /// Changes the interface (and report) language, remembers it and refreshes every text.
    fn set_language(&mut self, lang: crate::i18n::Lang, window: &mut Window, cx: &mut Context<Self>) {
        crate::i18n::set_lang(lang);
        if let Err(e) = self.db.set("language", lang.code().to_string()) {
            eprintln!("Could not save the language: {e:#}");
        }
        self.apply_language(window, cx);
        // re-format the numbers of the settings inputs that still hold the saved value
        let s = self.settings.clone();
        for (input, v, dec) in [
            (&self.cash_input, s.cash, 2),
            (&self.set_fee_pct, s.buy_fee_pct, 3),
            (&self.set_fee_fixed, s.buy_fee_fixed, 2),
            (&self.set_custody, s.custody_fee_pct, 3),
            (&self.set_other, s.other_fees_year, 2),
            (&self.set_wh, s.deposit_withholding_pct, 2),
            (&self.set_cash_rate, s.cash_rate_pct, 2),
        ] {
            if calc::parse_num(&input.read_value(cx)).is_some_and(|x| (x - v).abs() < 1e-9) {
                input.update(cx, |st, cx| st.set_value(num(v, dec), window, cx));
            }
        }
        // texts computed earlier (status line, banner) were written in the previous language
        self.ok(t!("Interface language: English", "Idioma de la interfaz: español"));
        window.refresh();
        cx.notify();
    }

    // ------------------------------------------------------------ render helpers
    fn card(&self, title: &str, value: String, color: Option<Hsla>, cx: &App) -> Div {
        v_flex()
            .gap_1()
            .p_3()
            .min_w(px(170.))
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(title.to_string()))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color.unwrap_or(cx.theme().foreground))
                    .child(value),
            )
    }

    fn section(&self, title: &str, cx: &App) -> Div {
        v_flex().gap_2().p_4().rounded_lg().border_1().border_color(cx.theme().border).child(
            div().text_base().font_weight(FontWeight::BOLD).child(title.to_string()),
        )
    }

    fn pl_color(&self, v: f64, cx: &App) -> Hsla {
        if v >= 0.0 { cx.theme().success } else { cx.theme().danger }
    }

    fn labeled(label: &str, input: &Entity<InputState>, w: f32) -> Div {
        v_flex()
            .gap_1()
            .w(px(w))
            .child(div().text_xs().child(label.to_string()))
            .child(Input::new(input).small())
    }

    // ------------------------------------------------------------ tabs
    fn render_chart_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut root = v_flex().gap_3().child(
            h_flex()
                .gap_2()
                .items_end()
                .child(Self::labeled(t!("ISIN (fund / ETF) or DGS (pension plan)", "ISIN (fondo / ETF) o DGS (plan de pensiones)"), &self.chart_isin, 320.))
                .child(
                    Button::new("load-chart")
                        .primary()
                        .label(t!("Show history", "Ver histórico"))
                        .loading(self.chart_loading)
                        .on_click(cx.listener(|this, _, _, cx| this.load_chart(cx))),
                )
                .children(self.tracked_isins().into_iter().take(8).map(|isin| {
                    let i2 = isin.clone();
                    Button::new(SharedString::from(format!("q-{isin}")))
                        .ghost()
                        .small()
                        .label(isin)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.chart_isin.update(cx, |s, cx| s.set_value(i2.clone(), window, cx));
                            this.load_chart(cx);
                        }))
                })),
        );

        let Some(h) = self.chart.clone() else {
            return root
                .child(div().p_8().text_color(theme.muted_foreground).child(t!(
                    "Enter an ISIN (or the DGS code of a Spanish pension plan, e.g. N5138) and press “Show history”. Funds and ETFs: Financial Times, with justETF as fallback. Pension plans: comparadorfondos.com. Data is cached locally.",
                    "Introduce un ISIN (o el código DGS de un plan de pensiones español, p. ej. N5138) y pulsa «Ver histórico». Fondos y ETF: Financial Times, con justETF como alternativa. Planes de pensiones: comparadorfondos.com. Los datos se guardan en caché localmente.",
                )))
                .into_any_element();
        };

        let (last_d, last_p) = h.prices.last().copied().unwrap_or_default();
        root = root.child(
            h_flex()
                .gap_3()
                .items_center()
                .child(div().text_xl().font_weight(FontWeight::BOLD).child(h.info.name.clone()))
                .child(div().text_sm().text_color(theme.muted_foreground).child({
                    let (isin, ccy, src, n) = (&h.info.isin, &h.info.currency, &h.info.source, h.prices.len());
                    let since = h.prices.first().map(|p| crate::i18n::date(p.0)).unwrap_or_default();
                    tf!("{isin} · {ccy} · {src} · {n} prices since {since}", "{isin} · {ccy} · {src} · {n} precios desde {since}")
                })),
        );

        // returns per range + selector
        let mut range_bar = h_flex().gap_1().flex_wrap();
        for r in Range::ALL {
            let slice = r.slice(&h.prices);
            let ret = calc::range_return(slice).map(|x| x.0);
            let label = match ret {
                Some(v) => format!("{} ({}{})", r.label(), if v >= 0.0 { "+" } else { "" }, pct(v)),
                None => r.label().to_string(),
            };
            let btn = Button::new(SharedString::from(format!("range-{:?}", r)))
                .small()
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.chart_range = r;
                    cx.notify();
                }));
            range_bar = range_bar.child(if r == self.chart_range { btn.primary() } else { btn.outline() });
        }
        root = root.child(range_bar);

        let slice = self.chart_range.slice(&h.prices);
        let data = calc::downsample(slice, 600);
        let base = slice.first().map(|p| p.1).unwrap_or(1.0);
        let (ret, ann) = calc::range_return(slice).unwrap_or((0.0, None));
        let (min, max) = slice.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
        let cur = h.info.currency.clone();
        root = root.child(
            h_flex()
                .gap_3()
                .flex_wrap()
                .child(self.card(t!("Last price", "Último precio"), format!("{} {cur}", num(last_p, 4)), None, cx))
                .child(self.card(t!("Date", "Fecha"), crate::i18n::date(last_d), None, cx))
                .child(self.card(t!("Period return", "Rentabilidad del periodo"), pct(ret), Some(self.pl_color(ret, cx)), cx))
                .child(self.card(
                    t!("Annualised", "Anualizada"),
                    ann.map(pct).unwrap_or("—".into()),
                    ann.map(|a| self.pl_color(a, cx)),
                    cx,
                ))
                .child(self.card(t!("Min / Max", "Mín. / Máx."), format!("{} / {}", num(min, 2), num(max, 2)), None, cx)),
        );

        let n = data.len().max(1);
        let pad = ((max - min) * 0.05).max(max.abs() * 0.001 + 1e-6);
        let stroke = if ret >= 0.0 { theme.success } else { theme.danger };
        let cur2 = cur.clone();
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let succ = theme.success;
        let dang = theme.danger;
        let chart = LineChart::new(data)
            .id("history-chart")
            .x(|p: &(NaiveDate, f64)| crate::i18n::date(p.0))
            .y(|p: &(NaiveDate, f64)| p.1)
            .stroke(stroke)
            .linear()
            .tick_margin((n / 7).max(1))
            .y_axis(true)
            .y_domain(min - pad, max + pad)
            .y_tick_format(|v| num(v, 2))
            .reference_line(base)
            .tooltip_content(move |p: &(NaiveDate, f64), _, _| {
                let chg = p.1 / base - 1.0;
                v_flex()
                    .gap_0p5()
                    .text_xs()
                    .child(div().font_weight(FontWeight::BOLD).text_color(fg).child(crate::i18n::long_date(p.0)))
                    .child(div().text_color(fg).child({
                        let px = num(p.1, 4);
                        tf!("Price: {px} {cur2}", "Precio: {px} {cur2}")
                    }))
                    .child(
                        div()
                            .text_color(if chg >= 0.0 { succ } else { dang })
                            .child({
                                let c = format!("{}{}", if chg >= 0.0 { "+" } else { "" }, pct(chg));
                                tf!("Since start of range: {c}", "Desde el inicio del periodo: {c}")
                            }),
                    )
                    .child(div().text_color(muted).child({
                        let b = num(base, 4);
                        tf!("Base: {b}", "Base: {b}")
                    }))
            });
        root.child(div().h(px(440.)).w_full().p_2().border_1().border_color(theme.border).rounded_lg().child(chart))
            .into_any_element()
    }

    fn render_portfolio_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let invested: f64 = self.positions.iter().map(|p| p.invested).sum();
        let value: f64 = self.positions.iter().map(|p| p.value).sum();
        let buy_fees: f64 = self.positions.iter().map(|p| p.buy_fees).sum();
        let custody: f64 = self.positions.iter().map(|p| p.custody_accrued).sum();
        let first = self.purchases.iter().map(|p| p.date).min();
        let other = first
            .map(|f| (calc::today() - f).num_days().max(0) as f64 / 365.0 * self.settings.other_fees_year)
            .unwrap_or(0.0);
        let gross = value - invested;
        let pnl_before_tax = gross - custody - other;
        let tax = if self.settings.apply_cgt { calc::spanish_savings_tax(pnl_before_tax) } else { 0.0 };
        let net = pnl_before_tax - tax;
        let mut flows: Vec<(NaiveDate, f64)> =
            self.purchases.iter().map(|p| (p.date, -(p.shares * p.price + p.fees))).collect();
        flows.push((calc::today(), value - custody - other));
        let tir = calc::xirr(&flows);

        let cards = h_flex()
            .gap_3()
            .flex_wrap()
            .child(self.card(t!("Invested (incl. fees)", "Invertido (con comisiones)"), eur(invested), None, cx))
            .child(self.card(t!("Market value", "Valor de mercado"), eur(value), None, cx))
            .child(self.card(t!("Gross capital gain", "Ganancia patrimonial bruta"), eur(gross), Some(self.pl_color(gross, cx)), cx))
            .child(self.card(t!("Purchase fees", "Comisiones de compra"), eur(buy_fees), None, cx))
            .child(self.card(t!("Custody + other fees (est.)", "Custodia + otros gastos (est.)"), eur(custody + other), None, cx))
            .child(self.card(t!("Est. income tax if sold today", "IRPF estimado si vendes hoy"), eur(tax), None, cx))
            .child(self.card(
                t!("Net profit", "Beneficio neto"),
                format!("{} ({})", eur(net), pct(if invested > 0.0 { net / invested } else { 0.0 })),
                Some(self.pl_color(net, cx)),
                cx,
            ))
            .child(self.card(t!("Annual IRR (XIRR)", "TIR anual (XIRR)"), tir.map(pct).unwrap_or("—".into()), tir.map(|t| self.pl_color(t, cx)), cx));

        let form = self
            .section(t!("Record purchase", "Registrar compra"), cx)
            .child(
                h_flex()
                    .gap_2()
                    .items_end()
                    .flex_wrap()
                    .child(Self::labeled("ISIN / DGS", &self.buy_isin, 160.))
                    .child(Self::labeled(t!("Date", "Fecha"), &self.buy_date, 120.))
                    .child(Self::labeled(t!("Units", "Participaciones"), &self.buy_shares, 130.))
                    .child(Self::labeled(t!("Price", "Precio"), &self.buy_price, 120.))
                    .child(Self::labeled(t!("Total amount €", "Importe total €"), &self.buy_amount, 150.))
                    .child(
                        Button::new("add-buy")
                            .primary()
                            .label(t!("Add purchase", "Añadir compra"))
                            .on_click(cx.listener(|this, _, w, cx| this.add_purchase(w, cx))),
                    ),
            )
            .child({
                // fee preview: amount − units × price
                let sh = calc::parse_num(&self.buy_shares.read_value(cx));
                let px = calc::parse_num(&self.buy_price.read_value(cx));
                let am = calc::parse_num(&self.buy_amount.read_value(cx));
                let (txt, color) = match (sh, px, am) {
                    (Some(sh), Some(px), Some(am)) => {
                        let base = sh * px;
                        let fee = am - base;
                        if fee < -0.01 {
                            let (b, a) = (eur(base), eur(am));
                            (
                                tf!(
                                    "Units × price = {b} is greater than the amount {a}: check the data",
                                    "Participaciones × precio = {b} es mayor que el importe {a}: revisa los datos"
                                ),
                                theme.danger,
                            )
                        } else {
                            let fee = fee.max(0.0);
                            let (b, f, share) = (eur(base), eur(fee), pct(if am > 0.0 { fee / am } else { 0.0 }));
                            (
                                tf!(
                                    "Units × price = {b}  ·  Fee (amount − units × price) = {f}  ({share} of the amount)",
                                    "Participaciones × precio = {b}  ·  Comisión (importe − participaciones × precio) = {f}  ({share} del importe)"
                                ),
                                theme.foreground,
                            )
                        }
                    }
                    (Some(sh), Some(px), None) => {
                        let b = eur(sh * px);
                        (
                            tf!(
                                "Units × price = {b}. Enter the total amount paid to calculate the fee.",
                                "Participaciones × precio = {b}. Introduce el importe total pagado para calcular la comisión."
                            ),
                            theme.muted_foreground,
                        )
                    }
                    _ => (
                        t!(
                            "The fee is calculated automatically: total amount paid − units × price.",
                            "La comisión se calcula sola: importe total pagado − participaciones × precio."
                        )
                        .to_string(),
                        theme.muted_foreground,
                    ),
                };
                div().text_sm().text_color(color).child(txt)
            })
            .child(div().text_xs().text_color(theme.muted_foreground).child(t!(
                "You can record as many purchases as you like of the same ISIN, pension plan DGS code (N5138) or Morningstar code (0P…), with different dates, units, prices and amounts. Pressing Enter in any field also adds the purchase.",
                "Puedes registrar tantas compras como quieras del mismo ISIN, código DGS de plan de pensiones (N5138) o código Morningstar (0P…), con distintas fechas, participaciones, precios e importes. Pulsar Intro en cualquier campo también añade la compra.",
            )));

        // positions table
        let widths = [300., 110., 110., 110., 120., 120., 120., 90., 90.];
        let header = row(
            &[
                t!("Fund", "Fondo"),
                t!("Units", "Participaciones"),
                t!("Avg. price", "Precio medio"),
                t!("Last price", "Último precio"),
                t!("Invested", "Invertido"),
                t!("Value", "Valor"),
                t!("Profit", "Beneficio"),
                "%",
                t!("IRR", "TIR"),
            ],
            &widths,
            true,
            &theme,
        );
        let mut tbl = v_flex().child(header);
        for p in &self.positions {
            let c = self.pl_color(p.pnl, cx);
            tbl = tbl.child(
                h_flex()
                    .py_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_sm()
                    .child(cellv(format!("{}\n{}", p.name, p.isin), widths[0]))
                    .child(cellv(num(p.shares, 4), widths[1]))
                    .child(cellv(num(p.avg_price, 4), widths[2]))
                    .child(cellv(
                        format!(
                            "{}{}",
                            p.last_price.map(|x| num(x, 4)).unwrap_or_else(|| t!("no data", "sin datos").into()),
                            p.last_date.map(|d| format!("\n{}", crate::i18n::date(d))).unwrap_or_default()
                        ),
                        widths[3],
                    ))
                    .child(cellv(eur(p.invested), widths[4]))
                    .child(cellv(eur(p.value), widths[5]))
                    .child(cellv(eur(p.pnl), widths[6]).text_color(c))
                    .child(cellv(pct(p.pnl_pct), widths[7]).text_color(c))
                    .child(cellv(p.xirr.map(pct).unwrap_or("—".into()), widths[8])),
            );
        }

        // purchases table
        let pw = [110., 320., 120., 110., 100., 120., 100., 90.];
        let mut buys = v_flex().child(row(
            &[
                t!("Date", "Fecha"),
                t!("Fund", "Fondo"),
                t!("Units", "Participaciones"),
                t!("Price", "Precio"),
                t!("Fee", "Comisión"),
                t!("Amount", "Importe"),
                t!("Source", "Origen"),
                "",
            ],
            &pw,
            true,
            &theme,
        ));
        for p in self.purchases.iter().rev() {
            let id = p.id;
            buys = buys.child(
                h_flex()
                    .py_0p5()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_sm()
                    .items_center()
                    .child(cellv(crate::i18n::date(p.date), pw[0]))
                    .child(cellv(
                        format!("{} {}", p.isin, self.names.get(&p.isin).map(|n| short(n, 28)).unwrap_or_default()),
                        pw[1],
                    ))
                    .child(cellv(num(p.shares, 4), pw[2]))
                    .child(cellv(num(p.price, 4), pw[3]))
                    .child(cellv(eur(p.fees), pw[4]))
                    .child(cellv(eur(p.shares * p.price + p.fees), pw[5]))
                    .child(cellv(
                        p.plan_id.map(|i| tf!("Plan #{i}", "Aportación #{i}")).unwrap_or_else(|| t!("Manual", "Manual").into()),
                        pw[6],
                    ))
                    .child(
                        Button::new(SharedString::from(format!("del-buy-{id}")))
                            .danger()
                            .small()
                            .label(t!("Delete", "Borrar"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.db.delete_purchase(id);
                                this.reload_local();
                                cx.notify();
                            })),
                    ),
            );
        }

        v_flex()
            .gap_3()
            .child(cards)
            .child(form)
            .child(self.section(t!("Positions by ISIN / DGS", "Posiciones por ISIN / DGS"), cx).child(if self.positions.is_empty() {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(t!("No purchases recorded yet.", "Aún no hay compras registradas."))
                    .into_any_element()
            } else {
                tbl.into_any_element()
            }))
            .child(self.section(t!("Purchase history", "Historial de compras"), cx).child(buys))
            .into_any_element()
    }

    fn render_deposit_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let amount = calc::parse_num(&self.dep_amount.read_value(cx)).unwrap_or(0.0);
        let tae = calc::parse_num(&self.dep_tae.read_value(cx)).unwrap_or(0.0);
        let start = calc::parse_date(&self.dep_start.read_value(cx)).unwrap_or(calc::today());
        let wh = self.settings.deposit_withholding_pct;
        let sel = calc::deposit_calc(amount, tae, self.dep_months, start, wh);

        let mut months_bar = h_flex().gap_1().flex_wrap();
        for m in 1..=12u32 {
            let b = Button::new(SharedString::from(format!("dm-{m}")))
                .small()
                .label(term_label(m))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dep_months = m;
                    cx.notify();
                }));
            months_bar = months_bar.child(if m == self.dep_months { b.primary() } else { b.outline() });
        }

        let ecb_ref = self
            .ecb
            .as_ref()
            .and_then(|e| e.deposit_rate.clone())
            .map(|(d, v)| {
                let rate = pctn(v, 2);
                tf!(
                    "Reference: ECB deposit facility rate {rate} (as of {d})",
                    "Referencia: tipo de la facilidad de depósito del BCE {rate} (a {d})"
                )
            })
            .unwrap_or_default();

        let sim = self
            .section(t!("Deposit simulator", "Simulador de depósitos"), cx)
            .child(
                h_flex()
                    .gap_2()
                    .items_end()
                    .flex_wrap()
                    .child(Self::labeled(t!("Name / bank", "Nombre / banco"), &self.dep_name, 200.))
                    .child(Self::labeled(t!("Amount €", "Importe €"), &self.dep_amount, 140.))
                    .child(Self::labeled(t!("APY %", "TAE %"), &self.dep_tae, 90.))
                    .child(Self::labeled(t!("Start date", "Fecha de inicio"), &self.dep_start, 130.))
                    .child(
                        Button::new("save-dep")
                            .primary()
                            .label(t!("Save deposit", "Guardar depósito"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let amount = calc::parse_num(&this.dep_amount.read_value(cx)).unwrap_or(0.0);
                                let tae = calc::parse_num(&this.dep_tae.read_value(cx)).unwrap_or(0.0);
                                let start = calc::parse_date(&this.dep_start.read_value(cx)).unwrap_or(calc::today());
                                let mut name = this.dep_name.read_value(cx).trim().to_string();
                                if name.is_empty() {
                                    let (m, rate) = (this.dep_months, pctn(tae, 2));
                                    name = tf!("Deposit {m} months at {rate}", "Depósito {m} meses al {rate}");
                                }
                                if amount <= 0.0 {
                                    this.err(t!("Deposit not saved: the amount is not valid", "Depósito no guardado: el importe no es válido"));
                                } else {
                                    let _ = this.db.add_deposit(&name, amount, tae, this.dep_months, start);
                                    this.ok(tf!("Deposit “{name}” saved", "Depósito «{name}» guardado"));
                                    this.reload_local();
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(div().text_sm().child(t!("Term:", "Plazo:")))
            .child(months_bar)
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(self.card(t!("Maturity", "Vencimiento"), crate::i18n::date(sel.maturity), None, cx))
                    .child(self.card(t!("Gross interest", "Intereses brutos"), eur(sel.gross_interest), Some(theme.success), cx))
                    .child(self.card(
                        &{
                            let w = pctn(wh, 0);
                            tf!("Withholding tax ({w})", "Retención ({w})")
                        },
                        eur(sel.withholding),
                        None,
                        cx,
                    ))
                    .child(self.card(t!("Net interest", "Intereses netos"), eur(sel.net_interest), Some(theme.success), cx))
                    .child(self.card(t!("Total at maturity", "Total al vencimiento"), eur(sel.final_net), None, cx))
                    .child(self.card(t!("Equivalent nominal rate", "TIN equivalente"), pctn(sel.tin * 100.0, 3), None, cx)),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(ecb_ref));

        // all options
        let w = [110., 120., 140., 130., 140., 150.];
        let mut all = v_flex().child(row(
            &[
                t!("Term", "Plazo"),
                t!("Maturity", "Vencimiento"),
                t!("Gross interest", "Intereses brutos"),
                t!("Withholding", "Retención"),
                t!("Net interest", "Intereses netos"),
                t!("Final total", "Total final"),
            ],
            &w,
            true,
            &theme,
        ));
        for m in 1..=12u32 {
            let c = calc::deposit_calc(amount, tae, m, start, wh);
            let sel_row = m == self.dep_months;
            all = all.child(
                h_flex()
                    .py_0p5()
                    .text_sm()
                    .border_b_1()
                    .border_color(theme.border)
                    .when(sel_row, |d| d.bg(theme.accent))
                    .child(cellv(term_label(m), w[0]))
                    .child(cellv(crate::i18n::date(c.maturity), w[1]))
                    .child(cellv(eur(c.gross_interest), w[2]))
                    .child(cellv(eur(c.withholding), w[3]))
                    .child(cellv(eur(c.net_interest), w[4]))
                    .child(cellv(eur(c.final_net), w[5])),
            );
        }

        // saved deposits
        let dw = [240., 120., 70., 80., 110., 120., 130., 130., 90., 80.];
        let mut saved = v_flex().child(row(
            &[
                t!("Deposit", "Depósito"),
                t!("Principal", "Capital"),
                t!("APY", "TAE"),
                t!("Term", "Plazo"),
                t!("Maturity", "Vencimiento"),
                t!("Accrued", "Devengado"),
                t!("Current value", "Valor actual"),
                t!("Net at mat.", "Neto al venc."),
                t!("Status", "Estado"),
                "",
            ],
            &dw,
            true,
            &theme,
        ));
        for d in &self.deposits {
            let c = calc::deposit_status(d, &self.settings);
            let id = d.id;
            saved = saved.child(
                h_flex()
                    .py_0p5()
                    .items_center()
                    .text_sm()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(cellv(d.name.clone(), dw[0]))
                    .child(cellv(eur(d.amount), dw[1]))
                    .child(cellv(pctn(d.tae, 2), dw[2]))
                    .child(cellv(term_label(d.months), dw[3]))
                    .child(cellv(crate::i18n::date(c.maturity), dw[4]))
                    .child(cellv(eur(c.accrued_gross), dw[5]))
                    .child(cellv(eur(c.current_value), dw[6]))
                    .child(cellv(eur(c.final_net), dw[7]))
                    .child(cellv(if c.matured { t!("Matured", "Vencido") } else { t!("Active", "Activo") }.to_string(), dw[8]))
                    .child(
                        Button::new(SharedString::from(format!("del-dep-{id}")))
                            .danger()
                            .small()
                            .label(t!("Delete", "Borrar"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.db.delete_deposit(id);
                                this.reload_local();
                                cx.notify();
                            })),
                    ),
            );
        }

        v_flex()
            .gap_3()
            .child(sim)
            .child(self.section(t!("Comparison of all terms (same amount and APY)", "Comparativa de todos los plazos (mismo importe y TAE)"), cx).child(all))
            .child(self.section(t!("My deposits", "Mis depósitos"), cx).child(saved))
            .into_any_element()
    }

    fn render_treasury_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let cash = self.settings.cash;
        let funds: f64 = self.positions.iter().map(|p| p.value).sum();
        let deps: Vec<(Deposit, calc::DepositCalc)> =
            self.deposits.iter().map(|d| (d.clone(), calc::deposit_status(d, &self.settings))).collect();
        let dep_val: f64 = deps.iter().map(|(_, c)| if c.matured { c.final_net } else { c.current_value }).sum();
        let total = cash + funds + dep_val;
        let share = |v: f64| if total > 0.0 { pct(v / total) } else { "—".into() };

        let horizon = calc::add_months(calc::today(), 12);
        let upcoming_plans: f64 = self
            .plans
            .iter()
            .map(|p| {
                calc::plan_dates(p, horizon).into_iter().filter(|d| *d > calc::today()).count() as f64 * p.amount
            })
            .sum();
        let upcoming_mat: f64 = deps
            .iter()
            .filter(|(_, c)| !c.matured && c.maturity <= horizon)
            .map(|(_, c)| c.final_net)
            .sum();

        let cash_box = self
            .section(t!("Available cash (current account / liquidity)", "Efectivo disponible (cuenta corriente / liquidez)"), cx)
            .child(
                h_flex().gap_2().items_end().child(Self::labeled(t!("Cash €", "Efectivo €"), &self.cash_input, 180.)).child(
                    Button::new("save-cash").primary().label(t!("Save", "Guardar")).on_click(cx.listener(|this, _, _, cx| {
                        let mut s = this.settings.clone();
                        s.cash = calc::parse_num(&this.cash_input.read_value(cx)).unwrap_or(0.0);
                        let _ = this.db.save_settings(&s);
                        this.reload_local();
                        this.ok(t!("Cash updated", "Efectivo actualizado"));
                        cx.notify();
                    })),
                ),
            );

        let cards = h_flex()
            .gap_3()
            .flex_wrap()
            .child(self.card(t!("Total treasury balance", "Saldo total de tesorería"), eur(total), Some(theme.primary), cx))
            .child(self.card(t!("Cash", "Efectivo"), format!("{} · {}", eur(cash), share(cash)), None, cx))
            .child(self.card(t!("Funds / ETFs", "Fondos / ETF"), format!("{} · {}", eur(funds), share(funds)), None, cx))
            .child(self.card(t!("Deposits", "Depósitos"), format!("{} · {}", eur(dep_val), share(dep_val)), None, cx))
            .child(self.card(t!("Scheduled contributions 12 m", "Aportaciones programadas 12 m"), eur(upcoming_plans), None, cx))
            .child(self.card(t!("Deposit maturities 12 m", "Vencimientos de depósitos 12 m"), eur(upcoming_mat), None, cx));

        let w = [340., 140., 140., 140., 110., 90.];
        let mut by_isin = v_flex().child(row(
            &[
                t!("ISIN / DGS / fund", "ISIN / DGS / fondo"),
                t!("Invested", "Invertido"),
                t!("Value", "Valor"),
                t!("Profit", "Beneficio"),
                t!("Return", "Rentabilidad"),
                t!("Weight", "Peso"),
            ],
            &w,
            true,
            &theme,
        ));
        for p in &self.positions {
            let c = self.pl_color(p.pnl, cx);
            by_isin = by_isin.child(
                h_flex()
                    .py_0p5()
                    .text_sm()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(cellv(format!("{} · {}", p.isin, short(&p.name, 30)), w[0]))
                    .child(cellv(eur(p.invested), w[1]))
                    .child(cellv(eur(p.value), w[2]))
                    .child(cellv(eur(p.pnl), w[3]).text_color(c))
                    .child(cellv(pct(p.pnl_pct), w[4]).text_color(c))
                    .child(cellv(share(p.value), w[5])),
            );
        }

        let dw = [260., 130., 80., 120., 130., 140., 90.];
        let mut by_dep = v_flex().child(row(
            &[
                t!("Deposit", "Depósito"),
                t!("Principal", "Capital"),
                t!("APY", "TAE"),
                t!("Maturity", "Vencimiento"),
                t!("Accrued interest", "Intereses devengados"),
                t!("Current value", "Valor actual"),
                t!("Weight", "Peso"),
            ],
            &dw,
            true,
            &theme,
        ));
        for (d, c) in &deps {
            let v = if c.matured { c.final_net } else { c.current_value };
            by_dep = by_dep.child(
                h_flex()
                    .py_0p5()
                    .text_sm()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(cellv(format!("{}{}", d.name, if c.matured { t!(" (matured)", " (vencido)") } else { "" }), dw[0]))
                    .child(cellv(eur(d.amount), dw[1]))
                    .child(cellv(pctn(d.tae, 2), dw[2]))
                    .child(cellv(crate::i18n::date(c.maturity), dw[3]))
                    .child(cellv(eur(c.accrued_gross), dw[4]))
                    .child(cellv(eur(v), dw[5]))
                    .child(cellv(share(v), dw[6])),
            );
        }

        v_flex()
            .gap_3()
            .child(cards)
            .child(cash_box)
            .child(self.section(t!("Breakdown by ISIN / DGS", "Desglose por ISIN / DGS"), cx).child(by_isin))
            .child(self.section(t!("Breakdown by deposit", "Desglose por depósito"), cx).child(by_dep))
            .into_any_element()
    }

    fn render_plans_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let cur_values: BTreeMap<String, f64> = self.positions.iter().map(|p| (p.isin.clone(), p.value)).collect();
        let total_pct: f64 = self.allocations.iter().map(|a| a.pct).sum();
        let alloc_value: f64 = self.allocations.iter().map(|a| cur_values.get(&a.isin).copied().unwrap_or(0.0)).sum();

        // --- target allocation
        let today = calc::today();
        let year = today.year();
        // remaining annual room of each capped target (pension plans)
        let room_now: BTreeMap<String, f64> = self
            .allocations
            .iter()
            .filter_map(|a| {
                calc::annual_cap(&a.isin, &self.allocations)
                    .map(|c| (a.isin.clone(), (c - calc::contributed_in_year(&self.purchases, &a.isin, year, today)).max(0.0)))
            })
            .collect();
        let aw = [330., 90., 130., 90., 230., 80.];
        let mut alloc_tbl = v_flex().child(row(
            &[
                t!("Fund / plan", "Fondo / plan"),
                t!("Target %", "% objetivo"),
                t!("Current value", "Valor actual"),
                t!("Current %", "% actual"),
                &tf!("Annual cap (contributed {year})", "Límite anual (aportado en {year})"),
                "",
            ],
            &aw,
            true,
            &theme,
        ));
        for a in &self.allocations {
            let v = cur_values.get(&a.isin).copied().unwrap_or(0.0);
            let isin = a.isin.clone();
            let cap_txt = match calc::annual_cap(&a.isin, &self.allocations) {
                Some(c) => {
                    let (cap, done, left) = (
                        eur(c),
                        eur(calc::contributed_in_year(&self.purchases, &a.isin, year, today)),
                        eur(room_now.get(&a.isin).copied().unwrap_or(0.0)),
                    );
                    tf!("{cap} · contributed {done} · {left} left", "{cap} · aportado {done} · quedan {left}")
                }
                None => t!("no cap", "sin límite").into(),
            };
            alloc_tbl = alloc_tbl.child(
                h_flex()
                    .py_0p5()
                    .items_center()
                    .text_sm()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(cellv(
                        format!("{} · {}", a.isin, self.names.get(&a.isin).map(|n| short(n, 32)).unwrap_or_else(|| t!("(no data yet)", "(aún sin datos)").into())),
                        aw[0],
                    ))
                    .child(cellv(pctn(a.pct, 2), aw[1]))
                    .child(cellv(eur(v), aw[2]))
                    .child(cellv(if alloc_value > 0.0 { pct(v / alloc_value) } else { "—".into() }, aw[3]))
                    .child(cellv(cap_txt, aw[4]))
                    .child(
                        Button::new(SharedString::from(format!("del-al-{isin}")))
                            .danger()
                            .small()
                            .label(t!("Remove", "Quitar"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.db.delete_allocation(&isin);
                                this.reload_local();
                                cx.notify();
                            })),
                    ),
            );
        }
        let pct_ok = (total_pct - 100.0).abs() < 0.01;
        let alloc = self
            .section(t!("Portfolio target allocation", "Reparto objetivo de la cartera"), cx)
            .child(
                h_flex()
                    .gap_2()
                    .items_end()
                    .child(Self::labeled("ISIN / DGS", &self.alloc_isin, 180.))
                    .child(Self::labeled(t!("Target %", "% objetivo"), &self.alloc_pct, 110.))
                    .child(Self::labeled(t!("Annual cap € (DGS plans only)", "Límite anual € (solo planes DGS)"), &self.alloc_cap, 220.))
                    .child(Button::new("add-alloc").primary().label(t!("Add / update", "Añadir / actualizar")).on_click(cx.listener(
                        |this, _, window, cx| {
                            let raw = this.alloc_isin.read_value(cx);
                            let p = calc::parse_num(&this.alloc_pct.read_value(cx));
                            let cap_in = calc::parse_num(&this.alloc_cap.read_value(cx));
                            match p {
                                Some(p) if !data::normalize_id(&raw).is_empty() && p >= 0.0 => {
                                    this.resolve_id_then(raw, window, cx, move |this, isin, _, window, cx| {
                                        // the cap only applies to pension plans (DGS code)
                                        let cap = data::is_dgs(&isin).then(|| cap_in.unwrap_or(calc::DEFAULT_PENSION_CAP));
                                        let _ = this.db.set_allocation(&isin, p, cap);
                                        this.alloc_isin.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.alloc_pct.update(cx, |s, cx| s.set_value("", window, cx));
                                        let share = pctn(p, 2);
                                        this.ok(match cap {
                                            Some(c) => {
                                                let c = eur(c);
                                                tf!(
                                                    "{isin} in the allocation: {share} with an annual cap of {c}",
                                                    "{isin} en el reparto: {share} con un límite anual de {c}"
                                                )
                                            }
                                            None => tf!("{isin} added to the allocation at {share}", "{isin} añadido al reparto con un {share}"),
                                        });
                                        let new_isin = !this.histories.contains_key(&isin);
                                        this.reload_local();
                                        if new_isin {
                                            this.refresh_remote(cx);
                                        }
                                    });
                                }
                                _ => this.err(t!(
                                    "Not saved: enter an ISIN, DGS or Morningstar code and a percentage (0 or more)",
                                    "No guardado: introduce un ISIN, un código DGS o Morningstar y un porcentaje (0 o más)"
                                )),
                            }
                            cx.notify();
                        },
                    ))),
            )
            .child(alloc_tbl)
            .child(
                div()
                    .text_sm()
                    .text_color(if pct_ok { theme.success } else { theme.warning })
                    .child({
                        let sum = pctn(total_pct, 2);
                        let warn = if pct_ok {
                            ""
                        } else {
                            t!(
                                " (should add up to 100%; it is normalised proportionally)",
                                " (debería sumar 100 %; se normaliza proporcionalmente)"
                            )
                        };
                        tf!("Sum of percentages: {sum}{warn}", "Suma de porcentajes: {sum}{warn}")
                    }),
            );

        // --- split simulator
        let amount = calc::parse_num(&self.sim_amount.read_value(cx)).unwrap_or(0.0);
        let (split, unassigned) = calc::capped_split(&cur_values, &self.allocations, amount, &room_now);
        let sw = [340., 100., 150., 200., 130.];
        let mut sim_tbl = v_flex().child(row(
            &[
                t!("Fund / plan", "Fondo / plan"),
                t!("Target %", "% objetivo"),
                t!("Simple split", "Reparto simple"),
                t!("With rebalancing and caps", "Con rebalanceo y límites"),
                t!("% after contributing", "% tras aportar"),
            ],
            &sw,
            true,
            &theme,
        ));
        let after_total = alloc_value + amount - unassigned;
        for (a, (_, s)) in self.allocations.iter().zip(split.iter()) {
            let v = cur_values.get(&a.isin).copied().unwrap_or(0.0);
            sim_tbl = sim_tbl.child(
                h_flex()
                    .py_0p5()
                    .text_sm()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(cellv(format!("{} · {}", a.isin, self.names.get(&a.isin).map(|n| short(n, 30)).unwrap_or_default()), sw[0]))
                    .child(cellv(pctn(a.pct, 1), sw[1]))
                    .child(cellv(eur(amount * a.pct / total_pct.max(1e-9)), sw[2]))
                    .child(cellv(eur(*s), sw[3]).font_weight(FontWeight::BOLD))
                    .child(cellv(if after_total > 0.0 { pct((v + s) / after_total) } else { "—".into() }, sw[4])),
            );
        }
        let sim = self
            .section(t!("Simulator: how to split a contribution?", "Simulador: ¿cómo repartir una aportación?"), cx)
            .child(h_flex().gap_2().items_end().child(Self::labeled(t!("Amount to contribute €", "Importe a aportar €"), &self.sim_amount, 180.)))
            .child(sim_tbl)
            .when(unassigned > 0.005, |d| {
                let u = eur(unassigned);
                d.child(div().text_sm().text_color(theme.warning).child(tf!(
                    "Unassigned: {u} (all targets with an annual cap are full and there are no other funds in the allocation). It would stay as cash.",
                    "Sin asignar: {u} (todos los destinos con límite anual están completos y no hay otros fondos en el reparto). Quedaría como efectivo."
                )))
            })
            .child(div().text_xs().text_color(theme.muted_foreground).child(t!(
                "“With rebalancing and caps” takes into account what you already hold in each fund: money goes first to the underweight ones to move closer to the target percentages without selling anything. Pension plans receive at most what is left of their annual cap (calendar year); the excess is split among the other funds according to their percentages. “Simple split” applies the percentages directly, ignoring balances and caps.",
                "«Con rebalanceo y límites» tiene en cuenta lo que ya tienes en cada fondo: el dinero va primero a los que están por debajo de su peso para acercarse a los porcentajes objetivo sin vender nada. Los planes de pensiones reciben como máximo lo que les queda de su límite anual (año natural); el exceso se reparte entre los demás fondos según sus porcentajes. «Reparto simple» aplica los porcentajes directamente, sin tener en cuenta saldos ni límites.",
            )));

        // --- recurring contributions
        let mut every_bar = h_flex().gap_1();
        for (m, l) in [
            (1u32, t!("Monthly", "Mensual")),
            (2, t!("Bimonthly", "Bimestral")),
            (3, t!("Quarterly", "Trimestral")),
            (6, t!("Half-yearly", "Semestral")),
            (12, t!("Yearly", "Anual")),
        ] {
            let b = Button::new(SharedString::from(format!("pe-{m}")))
                .small()
                .label(l)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.plan_every = m;
                    cx.notify();
                }));
            every_bar = every_bar.child(if m == self.plan_every { b.primary() } else { b.outline() });
        }
        let pw = [60., 300., 110., 110., 110., 110., 120., 90.];
        let mut plans_tbl = v_flex().child(row(
            &[
                "#",
                t!("Target", "Destino"),
                t!("Amount", "Importe"),
                t!("Every", "Cada"),
                t!("Start", "Inicio"),
                t!("End", "Fin"),
                t!("Next", "Próxima"),
                "",
            ],
            &pw,
            true,
            &theme,
        ));
        for p in &self.plans {
            let id = p.id;
            plans_tbl = plans_tbl.child(
                h_flex()
                    .py_0p5()
                    .items_center()
                    .text_sm()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(cellv(format!("{id}"), pw[0]))
                    .child(cellv(
                        if p.target == calc::PORTFOLIO {
                            t!("Portfolio (per allocation)", "Cartera (según el reparto)").to_string()
                        } else {
                            format!("{} · {}", p.target, self.names.get(&p.target).map(|n| short(n, 22)).unwrap_or_default())
                        },
                        pw[1],
                    ))
                    .child(cellv(eur(p.amount), pw[2]))
                    .child(cellv(
                        {
                            let m = p.every_months;
                            let auto = if p.auto_register { " · auto" } else { "" };
                            tf!("{m} month(s){auto}", "{m} mes(es){auto}")
                        },
                        pw[3],
                    ))
                    .child(cellv(crate::i18n::date(p.start), pw[4]))
                    .child(cellv(p.end.map(crate::i18n::date).unwrap_or("—".into()), pw[5]))
                    .child(cellv(
                        calc::next_plan_date(p, calc::today() - chrono::Duration::days(1))
                            .map(crate::i18n::date)
                            .unwrap_or_else(|| t!("finished", "finalizada").into()),
                        pw[6],
                    ))
                    .child(
                        Button::new(SharedString::from(format!("del-plan-{id}")))
                            .danger()
                            .small()
                            .label(t!("Delete", "Borrar"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.db.delete_plan(id);
                                this.reload_local();
                                cx.notify();
                            })),
                    ),
            );
        }

        // upcoming contributions (calendar with split)
        let mut events: Vec<(NaiveDate, &Plan)> = vec![];
        let h = calc::add_months(calc::today(), 12);
        for p in &self.plans {
            for d in calc::plan_dates(p, h) {
                if d > calc::today() {
                    events.push((d, p));
                }
            }
        }
        events.sort_by_key(|e| e.0);
        let mut sim_values = cur_values.clone();
        let mut sim_room = room_now.clone();
        let mut sim_year = year;
        let mut cal = v_flex().gap_0p5();
        for (d, p) in events.iter().take(12) {
            if d.year() != sim_year {
                // new calendar year: the pension plan caps are renewed
                sim_year = d.year();
                for (isin, r) in sim_room.iter_mut() {
                    *r = calc::annual_cap(isin, &self.allocations).unwrap_or(f64::INFINITY);
                }
            }
            let mut parts = if p.target == calc::PORTFOLIO {
                calc::capped_split(&sim_values, &self.allocations, p.amount, &sim_room).0
            } else {
                let cap = calc::annual_cap(&p.target, &self.allocations);
                let room = sim_room.entry(p.target.clone()).or_insert_with(|| cap.unwrap_or(f64::INFINITY)).to_owned();
                vec![(p.target.clone(), p.amount.min(room))]
            };
            let assigned: f64 = parts.iter().map(|x| x.1).sum();
            if p.amount - assigned > 0.005 {
                parts.push((t!("Cash (cap reached)", "Efectivo (límite alcanzado)").into(), p.amount - assigned));
            }
            for (i, a) in &parts {
                *sim_values.entry(i.clone()).or_default() += a;
                if let Some(r) = sim_room.get_mut(i) {
                    *r = (*r - a).max(0.0);
                }
            }
            let txt = parts
                .iter()
                .filter(|x| x.1 > 0.005)
                .map(|(i, a)| {
                    let who = if i == calc::PORTFOLIO { t!("Portfolio", "Cartera") } else { i.as_str() };
                    format!("{} → {}", who, eur(*a))
                })
                .collect::<Vec<_>>()
                .join("   ·   ");
            cal = cal.child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .child(div().w(px(100.)).child(crate::i18n::date(*d)))
                    .child(div().w(px(110.)).font_weight(FontWeight::BOLD).child(eur(p.amount)))
                    .child(div().text_color(theme.muted_foreground).child(txt)),
            );
        }

        let plan_auto = self.plan_auto;
        let plans = self
            .section(t!("Scheduled recurring contributions", "Aportaciones periódicas programadas"), cx)
            .child(
                h_flex()
                    .gap_2()
                    .items_end()
                    .flex_wrap()
                    .child(Self::labeled(
                        &{
                            let portfolio = calc::PORTFOLIO;
                            tf!("Target (ISIN, DGS or {portfolio})", "Destino (ISIN, DGS o {portfolio})")
                        },
                        &self.plan_target,
                        200.,
                    ))
                    .child(Self::labeled(t!("Amount €", "Importe €"), &self.plan_amount, 120.))
                    .child(Self::labeled(t!("Start", "Inicio"), &self.plan_start, 120.))
                    .child(Self::labeled(t!("End (optional)", "Fin (opcional)"), &self.plan_end, 120.))
                    .child(every_bar),
            )
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(
                        Checkbox::new("plan-auto")
                            .label(t!(
                                "Automatically record each due contribution as a purchase (at that day's closing price)",
                                "Registrar automáticamente cada aportación vencida como compra (al precio de cierre de ese día)"
                            ))
                            .checked(plan_auto)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.plan_auto = *v;
                                cx.notify();
                            })),
                    )
                    .child(Button::new("add-plan").primary().label(t!("Schedule", "Programar")).on_click(cx.listener(
                        |this, _, window, cx| {
                            let mut target = data::normalize_id(&this.plan_target.read_value(cx));
                            // the Spanish name of the portfolio target is accepted too
                            if target == "CARTERA" {
                                target = calc::PORTFOLIO.to_string();
                            }
                            let amount = calc::parse_num(&this.plan_amount.read_value(cx)).unwrap_or(0.0);
                            let start = calc::parse_date(&this.plan_start.read_value(cx));
                            let end = calc::parse_date(&this.plan_end.read_value(cx));
                            let (every, auto) = (this.plan_every, this.plan_auto);
                            match start {
                                Some(start) if amount > 0.0 && !target.is_empty() => {
                                    let save = move |this: &mut Self, target: String, _: String, window: &mut Window, cx: &mut Context<Self>| {
                                        let _ = this.db.add_plan(&target, amount, every, start, end, auto);
                                        let a = eur(amount);
                                        this.ok(tf!(
                                            "Recurring contribution scheduled: {a} every {every} month(s) to {target}",
                                            "Aportación periódica programada: {a} cada {every} mes(es) a {target}"
                                        ));
                                        this.plan_target.update(cx, |s, cx| s.set_value(target.clone(), window, cx));
                                        let new_isin = target != calc::PORTFOLIO && !this.histories.contains_key(&target);
                                        this.reload_local();
                                        if new_isin {
                                            this.refresh_remote(cx);
                                        }
                                    };
                                    if target == calc::PORTFOLIO {
                                        save(this, target, String::new(), window, cx);
                                    } else {
                                        this.resolve_id_then(target, window, cx, save);
                                    }
                                }
                                _ => {
                                    let portfolio = calc::PORTFOLIO;
                                    this.err(tf!(
                                        "Not scheduled: a valid target (ISIN, DGS or {portfolio}), amount and start date are required",
                                        "No programada: hacen falta un destino válido (ISIN, DGS o {portfolio}), un importe y una fecha de inicio"
                                    ))
                                }
                            }
                            cx.notify();
                        },
                    ))),
            )
            .child(plans_tbl)
            .child(div().pt_2().text_sm().font_weight(FontWeight::BOLD).child(t!(
                "Upcoming contributions (12 months) and how to split them",
                "Próximas aportaciones (12 meses) y cómo repartirlas"
            )))
            .child(cal);

        v_flex().gap_3().child(alloc).child(sim).child(plans).into_any_element()
    }

    fn render_forecast_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        // ECB data
        let ecb = self.ecb.clone().unwrap_or_default();
        let fmt = |x: &Option<(String, f64)>| {
            x.as_ref().map(|(d, v)| format!("{} ({d})", pctn(*v, 2))).unwrap_or_else(|| t!("loading…", "cargando…").into())
        };
        let ecb_box = self
            .section(t!("Official forecasts — European Central Bank (ECB Data Portal)", "Previsiones oficiales — Banco Central Europeo (ECB Data Portal)"), cx)
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(self.card(t!("ECB deposit facility rate", "Facilidad de depósito del BCE"), fmt(&ecb.deposit_rate), None, cx))
                    .child(self.card(t!("Expected inflation next year (SPF)", "Inflación esperada el próximo año (SPF)"), fmt(&ecb.inflation_1y), None, cx))
                    .child(self.card(t!("Long-term inflation (SPF)", "Inflación a largo plazo (SPF)"), fmt(&ecb.inflation_lt), None, cx))
                    .child(self.card(t!("Long-term real GDP growth (SPF)", "Crecimiento real del PIB a largo plazo (SPF)"), fmt(&ecb.gdp_lt), None, cx)),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(t!(
                "SPF = ECB Survey of Professional Forecasters. Long-term inflation is used to express the result in today's euros; the deposit rate is the benchmark for cash (the cash return used in the simulation is set in “Fees & settings”).",
                "SPF = Encuesta del BCE a Expertos en Previsión Económica. La inflación a largo plazo se usa para expresar el resultado en euros de hoy; el tipo de depósito es la referencia para el efectivo (la rentabilidad del efectivo que usa la simulación se define en «Comisiones y ajustes»).",
            )));

        // parameters
        let mut hz = h_flex().gap_1().items_center().child(div().text_sm().mr_2().child(t!("Horizon:", "Horizonte:")));
        for y in [1u32, 3, 5, 10, 15, 20, 30] {
            let b = Button::new(SharedString::from(format!("hz-{y}")))
                .small()
                .label(if y == 1 { t!("1 year", "1 año").to_string() } else { tf!("{y} years", "{y} años") })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.horizon_years = y;
                    this.recompute_projection();
                    cx.notify();
                }));
            hz = hz.child(if y == self.horizon_years { b.primary() } else { b.outline() });
        }
        let params = h_flex()
            .gap_4()
            .items_end()
            .flex_wrap()
            .child(hz)
            .child(Self::labeled(
                t!("Expected annual return % (empty = 10-year historical)", "Rentabilidad anual esperada % (vacío = histórico de 10 años)"),
                &self.mu_override,
                330.,
            ))
            .child(Button::new("recalc").outline().label(t!("Recalculate", "Recalcular")).on_click(cx.listener(|this, _, _, cx| {
                this.recompute_projection();
                cx.notify();
            })));

        // per-fund statistics
        let fw = [360., 120., 120., 120., 120.];
        let mut ftbl = v_flex().child(row(
            &[
                t!("Fund", "Fondo"),
                t!("Current value", "Valor actual"),
                t!("Hist. CAGR", "TCAC hist."),
                t!("Volatility", "Volatilidad"),
                t!("Used", "Usada"),
            ],
            &fw,
            true,
            &theme,
        ));
        for (f, st) in &self.fund_proj {
            ftbl = ftbl.child(
                h_flex()
                    .py_0p5()
                    .text_sm()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(cellv(format!("{} · {}", f.isin, self.names.get(&f.isin).map(|n| short(n, 30)).unwrap_or_default()), fw[0]))
                    .child(cellv(eur(f.value0), fw[1]))
                    .child(cellv(
                        st.map(|s| {
                            let (c, y) = (pct(s.cagr), format!("{:.0}", s.years));
                            tf!("{c} ({y} y)", "{c} ({y} a)")
                        })
                        .unwrap_or("—".into()),
                        fw[2],
                    ))
                    .child(cellv(pct(f.sigma), fw[3]))
                    .child(cellv(pct(f.mu), fw[4])),
            );
        }

        let ex = self.proj_ex_deposits;
        let view = self.projection.view(ex).clone();
        let mode_picker = h_flex()
            .gap_3()
            .items_center()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t!("Show:", "Mostrar:")))
            .child(
                RadioGroup::horizontal("proj-mode")
                    .selected_index(Some(if ex { 1 } else { 0 }))
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        this.proj_ex_deposits = *ix == 1;
                        cx.notify();
                    }))
                    .child(Radio::new("pm-all").label(t!(
                        "Everything (funds, plans, deposits and cash)",
                        "Todo (fondos, planes, depósitos y efectivo)"
                    )))
                    .child(Radio::new("pm-ex").label(t!(
                        "Everything except deposits and cash (funds and plans only)",
                        "Todo menos depósitos y efectivo (solo fondos y planes)"
                    ))),
            );
        let mut out = v_flex().gap_3().child(ecb_box).child(params).child(mode_picker);
        if let Some(last) = view.last().cloned() {
            let infl = ecb.inflation_lt.as_ref().map(|x| x.1 / 100.0).unwrap_or(0.02);
            let real = last.p50 / (1.0 + infl).powf(self.horizon_years as f64);
            let gain = last.p50 - last.contributed;
            let tax = if self.settings.apply_cgt { calc::spanish_savings_tax(gain) } else { 0.0 };
            out = out.child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(self.card(
                        &{
                            let by = crate::i18n::month_short(last.date);
                            tf!("Initial capital + contributions by {by}", "Capital inicial + aportaciones hasta {by}")
                        },
                        eur(last.contributed),
                        None,
                        cx,
                    ))
                    .child(self.card(
                        t!("Pessimistic scenario (P10)", "Escenario pesimista (P10)"),
                        eur(last.p10),
                        Some(self.pl_color(last.p10 - last.contributed, cx)),
                        cx,
                    ))
                    .child(self.card(t!("Central scenario (P50)", "Escenario central (P50)"), eur(last.p50), Some(self.pl_color(gain, cx)), cx))
                    .child(self.card(t!("Optimistic scenario (P90)", "Escenario optimista (P90)"), eur(last.p90), Some(theme.success), cx))
                    .child(self.card(t!("P50 in today's € (ECB inflation)", "P50 en euros de hoy (inflación BCE)"), eur(real), None, cx))
                    .child(self.card(
                        t!("P50 net profit after income tax", "Beneficio neto P50 tras IRPF"),
                        eur(gain - tax),
                        Some(self.pl_color(gain - tax, cx)),
                        cx,
                    )),
            );
            let data = view.clone();
            let n = data.len();
            let fg = theme.foreground;
            let c1 = theme.blue;
            let c2 = theme.green;
            let c3 = theme.red;
            let c4 = theme.muted_foreground;
            let chart = AreaChart::new(data)
                .id("projection-chart")
                .x(|p: &calc::ProjectionPoint| crate::i18n::month_short(p.date))
                .y(|p: &calc::ProjectionPoint| p.p90)
                .stroke(c2)
                .fill(c2.opacity(0.10))
                .y(|p: &calc::ProjectionPoint| p.p50)
                .stroke(c1)
                .fill(c1.opacity(0.15))
                .y(|p: &calc::ProjectionPoint| p.p10)
                .stroke(c3)
                .fill(c3.opacity(0.10))
                .y(|p: &calc::ProjectionPoint| p.contributed)
                .stroke(c4)
                .fill(c4.opacity(0.0))
                .linear()
                .tick_margin((n / 8).max(1))
                .y_tick_format(|v| num(v, 0))
                .tooltip_content(move |p: &calc::ProjectionPoint, _, _| {
                    v_flex()
                        .gap_0p5()
                        .text_xs()
                        .text_color(fg)
                        .child(div().font_weight(FontWeight::BOLD).child(crate::i18n::month_year(p.date)))
                        .child(div().text_color(c2).child(format!("{}: {}", t!("Optimistic P90", "Optimista P90"), eur(p.p90))))
                        .child(div().text_color(c1).child(format!("{}: {}", t!("Central P50", "Central P50"), eur(p.p50))))
                        .child(div().text_color(c3).child(format!("{}: {}", t!("Pessimistic P10", "Pesimista P10"), eur(p.p10))))
                        .child(div().child(format!("{}: {}", t!("Expected value", "Valor esperado"), eur(p.expected))))
                        .child(div().text_color(c4).child(format!(
                            "{}: {}",
                            t!("Capital + contributions", "Capital + aportaciones"),
                            eur(p.contributed)
                        )))
                        .child(div().child(format!("{}: {}", t!("P50 profit", "Beneficio P50"), eur(p.p50 - p.contributed))))
                });
            out = out.child(
                self.section(
                    if ex {
                        t!(
                            "Simulation of funds and pension plans (excluding deposits and cash) with scheduled contributions",
                            "Simulación de fondos y planes de pensiones (sin depósitos ni efectivo) con las aportaciones programadas"
                        )
                    } else {
                        t!(
                            "Simulation of total wealth (funds + plans + deposits + cash + scheduled contributions)",
                            "Simulación del patrimonio total (fondos + planes + depósitos + efectivo + aportaciones programadas)"
                        )
                    },
                    cx,
                )
                    .child(
                        h_flex()
                            .gap_4()
                            .text_xs()
                            .child(div().text_color(c2).child(t!("■ P90 optimistic", "■ P90 optimista")))
                            .child(div().text_color(c1).child(t!("■ P50 central", "■ P50 central")))
                            .child(div().text_color(c3).child(t!("■ P10 pessimistic", "■ P10 pesimista")))
                            .child(div().text_color(c4).child(t!("■ Initial capital + contributions", "■ Capital inicial + aportaciones"))),
                    )
                    .child(div().h(px(420.)).w_full().child(chart))
                    .child(div().text_xs().text_color(theme.muted_foreground).child({
                        let (paths, corr) = (num(1000.0, 0), num(0.8, 1));
                        let portfolio = calc::PORTFOLIO;
                        tf!(
                            "Monte Carlo with {paths} monthly paths using each fund's historical return (CAGR) and volatility (max. 10 years; {corr} correlation between funds), net of purchase fees, custody fees and other costs. Each contribution to {portfolio} is split on every path according to the target allocation, rebalancing against the simulated values at that moment and respecting the pension plans' annual cap (whatever does not fit stays as cash). Deposits grow to their net value at maturity and then become cash, which earns the rate set in “Fees & settings”. Past performance does not guarantee future returns.",
                            "Monte Carlo con {paths} trayectorias mensuales usando la rentabilidad histórica (TCAC) y la volatilidad de cada fondo (máx. 10 años; correlación de {corr} entre fondos), descontadas las comisiones de compra, de custodia y otros gastos. Cada aportación a {portfolio} (la cartera) se reparte en cada trayectoria según el reparto objetivo, rebalanceando frente a los valores simulados en ese momento y respetando el límite anual de los planes de pensiones (lo que no cabe queda como efectivo). Los depósitos crecen hasta su valor neto al vencimiento y después pasan a efectivo, que rinde el tipo definido en «Comisiones y ajustes». Las rentabilidades pasadas no garantizan rentabilidades futuras."
                        )
                    })),
            );
            // yearly table
            let yw = [100., 150., 150., 150., 150., 150.];
            let mut ytbl = v_flex().child(row(
                &[t!("Date", "Fecha"), t!("Contributed", "Aportado"), "P10", "P50", "P90", t!("Expected", "Esperado")],
                &yw,
                true,
                &theme,
            ));
            for p in view.iter().step_by(12).skip(1).chain(std::iter::once(&last)) {
                ytbl = ytbl.child(
                    h_flex()
                        .py_0p5()
                        .text_sm()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(cellv(crate::i18n::month_short(p.date), yw[0]))
                        .child(cellv(eur(p.contributed), yw[1]))
                        .child(cellv(eur(p.p10), yw[2]))
                        .child(cellv(eur(p.p50), yw[3]))
                        .child(cellv(eur(p.p90), yw[4]))
                        .child(cellv(eur(p.expected), yw[5])),
                );
            }
            out = out.child(
                self.section(
                    if ex {
                        t!(
                            "Forecast yearly evolution (excluding deposits and cash)",
                            "Evolución anual prevista (sin depósitos ni efectivo)"
                        )
                    } else {
                        t!("Forecast yearly evolution (everything)", "Evolución anual prevista (todo)")
                    },
                    cx,
                )
                    .child(ytbl),
            );
        }
        out.child(self.section(t!("Assumptions per fund", "Hipótesis por fondo"), cx).child(ftbl)).into_any_element()
    }

    fn render_settings_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let apply = self.settings.apply_cgt;
        let lang_ix = crate::i18n::Lang::ALL.iter().position(|l| *l == crate::i18n::lang()).unwrap_or(0);
        v_flex()
            .gap_3()
            .child(
                // always bilingual, so anyone can find it
                self.section("Language / Idioma", cx)
                    .child(
                        RadioGroup::horizontal("lang")
                            .selected_index(Some(lang_ix))
                            .on_click(cx.listener(|this, ix: &usize, window, cx| {
                                if let Some(l) = crate::i18n::Lang::ALL.get(*ix) {
                                    this.set_language(*l, window, cx);
                                }
                            }))
                            .children(
                                crate::i18n::Lang::ALL
                                    .iter()
                                    .map(|l| Radio::new(SharedString::from(format!("lang-{}", l.code()))).label(l.native_name())),
                            ),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(t!(
                        "Applies to the interface and to the generated reports.",
                        "Se aplica a la interfaz y a los informes generados."
                    ))),
            )
            .child(
                self.section(t!("Simulated fees and costs", "Comisiones y gastos simulados"), cx)
                    .child(
                        h_flex()
                            .gap_3()
                            .items_end()
                            .flex_wrap()
                            .child(Self::labeled(t!("Purchase fee %", "Comisión de compra %"), &self.set_fee_pct, 170.))
                            .child(Self::labeled(t!("Fixed fee per purchase €", "Comisión fija por compra €"), &self.set_fee_fixed, 190.))
                            .child(Self::labeled(t!("Annual custody fee %", "Custodia anual %"), &self.set_custody, 150.))
                            .child(Self::labeled(t!("Other annual costs €", "Otros gastos anuales €"), &self.set_other, 170.))
                            .child(Self::labeled(t!("Deposit withholding tax %", "Retención de depósitos %"), &self.set_wh, 170.))
                            .child(Self::labeled(t!("Cash return % per year", "Rentabilidad del efectivo % anual"), &self.set_cash_rate, 230.)),
                    )
                    .child(
                        Checkbox::new("cgt")
                            .label(t!(
                                "Estimate Spanish savings tax (IRPF) on capital gains (savings scale: 19%–30%)",
                                "Estimar el IRPF (base del ahorro) sobre las ganancias patrimoniales (escala del ahorro: 19 %–30 %)"
                            ))
                            .checked(apply)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.settings.apply_cgt = *v;
                                let _ = this.db.save_settings(&this.settings);
                                this.reload_local();
                                cx.notify();
                            })),
                    )
                    .child(h_flex().child(
                        Button::new("save-settings")
                            .primary()
                            .label(t!("Save settings", "Guardar ajustes"))
                            .on_click(cx.listener(|this, _, _, cx| this.save_settings(cx))),
                    ))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(t!(
                        "Cash return: the rate your account pays (0 if it pays no interest); the forecast uses it for cash and for deposit money once deposits mature. The purchase fee is applied to every purchase/contribution (unless you enter a specific one). The custody fee accrues daily on the cost of each purchase. Funds' ongoing charges (TER) are already included in their net asset value.",
                        "Rentabilidad del efectivo: el tipo que paga tu cuenta (0 si no remunera); la previsión lo usa para el efectivo y para el dinero de los depósitos cuando vencen. La comisión de compra se aplica a cada compra/aportación (salvo que indiques una concreta). La custodia se devenga a diario sobre el coste de cada compra. Los gastos corrientes de los fondos (TER) ya están incluidos en su valor liquidativo.",
                    ))),
            )
            .child(
                self.section(t!("Database", "Base de datos"), cx)
                    .child(div().text_sm().child({
                        let file = self.db_file.display();
                        tf!("SQLite database in use: {file}", "Base de datos SQLite en uso: {file}")
                    }))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        if self.db_file == crate::db::default_db_path() {
                            t!(
                                "This is the default location (next to the application).",
                                "Es la ubicación por defecto (junto a la aplicación)."
                            )
                            .to_string()
                        } else {
                            let (conf, def) = (crate::db::LOCATION_FILE, crate::db::default_db_path());
                            let def = def.display();
                            tf!(
                                "Chosen by you; remembered in {conf} next to the application. Default location: {def}",
                                "Elegida por ti; se recuerda en {conf} junto a la aplicación. Ubicación por defecto: {def}"
                            )
                        },
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("db-open")
                                    .icon(IconName::FolderOpen)
                                    .label(t!("Open database…", "Abrir base de datos…"))
                                    .tooltip(t!(
                                        "Use an existing .db file (e.g. one kept in a synced folder)",
                                        "Usar un archivo .db existente (p. ej. uno guardado en una carpeta sincronizada)"
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| this.choose_db(false, window, cx))),
                            )
                            .child(
                                Button::new("db-new")
                                    .icon(IconName::Plus)
                                    .label(t!("New database…", "Nueva base de datos…"))
                                    .tooltip(t!(
                                        "Create an empty database in the folder you choose",
                                        "Crear una base de datos vacía en la carpeta que elijas"
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| this.choose_db(true, window, cx))),
                            )
                            .when(self.db_file != crate::db::default_db_path(), |d| {
                                d.child(
                                    Button::new("db-default")
                                        .ghost()
                                        .label(t!("Back to the default location", "Volver a la ubicación por defecto"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let p = crate::db::default_db_path();
                                            this.switch_db(p, window, cx)
                                        })),
                                )
                            }),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(t!(
                        "Switching databases does not copy or delete anything: the current file stays where it is. Close the app before copying a database file elsewhere.",
                        "Cambiar de base de datos no copia ni borra nada: el archivo actual se queda donde está. Cierra la aplicación antes de copiar un archivo de base de datos a otro sitio.",
                    ))),
            )
            .into_any_element()
    }
}

// ------------------------------------------------------------ table helpers
fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}

fn cellv(text: String, w: f32) -> Div {
    div().w(px(w)).px_1().overflow_hidden().child(text)
}

fn row(cols: &[&str], widths: &[f32], header: bool, theme: &gpui_component::Theme) -> Div {
    let mut r = h_flex().py_1().text_sm();
    if header {
        r = r
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border);
    }
    for (c, w) in cols.iter().zip(widths) {
        r = r.child(cellv(c.to_string(), *w));
    }
    r
}

trait ReadValue {
    fn read_value(&self, cx: &App) -> String;
}
impl ReadValue for Entity<InputState> {
    fn read_value(&self, cx: &App) -> String {
        self.read(cx).value().to_string()
    }
}

impl PortfolioApp {
    /// Left navigation: one item per section; collapses to icons only.
    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let collapsed = self.sidebar_collapsed;
        let items: Vec<SidebarMenuItem> = tab_names()
            .into_iter()
            .zip(tab_icons())
            .enumerate()
            .map(|(i, (name, icon))| {
                SidebarMenuItem::new(name)
                    .id(i)
                    .icon(icon)
                    .active(self.tab == i)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_tab(i, cx)))
            })
            .collect();
        Sidebar::new("nav")
            .w(px(250.))
            .collapsed(collapsed)
            .header(
                SidebarHeader::new()
                    .when(collapsed, |h| h.justify_center())
                    .when(!collapsed, |h| {
                        h.child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().muted_foreground)
                                .child(t!("SECTIONS", "SECCIONES")),
                        )
                    })
                    .child(
                        SidebarToggleButton::new()
                            .collapsed(collapsed)
                            .accessibility_label(if collapsed {
                                t!("Expand sidebar", "Expandir barra lateral")
                            } else {
                                t!("Collapse sidebar", "Contraer barra lateral")
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                    ),
            )
            .child(SidebarMenu::new().children(items))
    }

    fn select_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        self.tab = i;
        self.notice = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        let _ = self.db.set("sidebar_collapsed", if self.sidebar_collapsed { "1" } else { "0" }.to_string());
        cx.notify();
    }
}

impl Render for PortfolioApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let content = match self.tab {
            0 => self.render_chart_tab(cx),
            1 => self.render_portfolio_tab(cx),
            2 => self.render_deposit_tab(cx),
            3 => self.render_treasury_tab(cx),
            4 => self.render_plans_tab(cx),
            5 => self.render_forecast_tab(cx),
            _ => self.render_settings_tab(cx),
        };
        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                // Custom title bar: drag to move the window, double-click to maximise;
                // minimise / maximise / close are on the right.
                TitleBar::new()
                    // our own minimise / maximise / close buttons are drawn at the far right
                    .window_controls(false)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_3()
                            .items_center()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .child(format!("📊 {}", crate::APP_NAME)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(self.status.clone()),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .pr_2()
                            .items_center()
                            .child({
                                let weak = cx.entity().downgrade();
                                DropdownButton::new("report")
                                    .small()
                                    .ghost()
                                    .button(
                                        Button::new("report-pdf")
                                            .icon(IconName::FileDown)
                                            .label(t!("PDF report", "Informe PDF"))
                                            .loading(self.report_busy)
                                            .tooltip(t!(
                                                "Generates a PDF with a full summary of returns, portfolio analysis and outlook. Use the arrow to choose another format.",
                                                "Genera un PDF con un resumen completo de rentabilidades, análisis de la cartera y perspectivas. Usa la flecha para elegir otro formato."
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| this.generate_report(crate::report::ReportFormat::Pdf, cx))),
                                    )
                                    .menu_accessibility_label(t!("Report format", "Formato del informe"))
                                    .dropdown_menu(move |menu, _, _| {
                                        let mut menu = menu.label(t!("Generate report as", "Generar informe como"));
                                        for f in crate::report::ReportFormat::ALL {
                                            let weak = weak.clone();
                                            menu = menu.item(PopupMenuItem::new(f.menu_label()).on_click(move |_, _, cx| {
                                                let _ = weak.update(cx, |this, cx| this.generate_report(f, cx));
                                            }));
                                        }
                                        menu
                                    })
                            })
                            .child(
                                Button::new("theme-toggle")
                                    .small()
                                    .ghost()
                                    .icon(if theme.is_dark() { IconName::Sun } else { IconName::Moon })
                                    .tooltip(if theme.is_dark() {
                                        t!("Switch to light mode", "Cambiar a tema claro")
                                    } else {
                                        t!("Switch to dark mode", "Cambiar a tema oscuro")
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| this.toggle_theme(window, cx))),
                            )
                            .child(
                                Button::new("refresh")
                                    .small()
                                    .primary()
                                    .icon(IconName::RefreshCw)
                                    .label(t!("Refresh", "Actualizar"))
                                    .loading(self.pending > 0)
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh_remote(cx))),
                            ),
                    )
                    .child(window_controls(window, &theme)),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(self.render_sidebar(cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .when_some(self.notice.clone(), |d, (is_ok, msg)| {
                                let (bg, fg) = if is_ok {
                                    (theme.success.opacity(0.15), theme.success)
                                } else {
                                    (theme.danger.opacity(0.15), theme.danger)
                                };
                                d.child(
                                    h_flex()
                                        .mx_4()
                                        .mt_2()
                                        .px_3()
                                        .py_2()
                                        .gap_3()
                                        .items_center()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(fg)
                                        .bg(bg)
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(fg)
                                                .child(format!("{} {}", if is_ok { "✔" } else { "⚠" }, msg)),
                                        )
                                        .child(
                                            Button::new("close-notice")
                                                .ghost()
                                                .small()
                                                .label("✕")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.notice = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .id("content")
                                    .flex_1()
                                    .min_h_0()
                                    .track_scroll(&self.scroll)
                                    .overflow_y_scroll()
                                    .p_4()
                                    .child(content),
                            )
                    ),
            )
    }
}

/// Minimise, maximise/restore and close buttons at the far right of the title bar.
///
/// Hidden when the window manager draws its own title bar (server-side decorations, e.g. some
/// X11 sessions without a compositor) so the buttons never appear twice.
fn window_controls(window: &Window, theme: &gpui_component::Theme) -> AnyElement {
    let server_side = matches!(window.window_decorations(), gpui::Decorations::Server);
    if (server_side && std::env::var("MPA_FORCE_CONTROLS").is_err()) || cfg!(target_os = "macos") {
        return div().into_any_element();
    }
    let maximized = window.is_maximized();
    let control = |id: &'static str, icon: IconName, label: &'static str| {
        div()
            .id(id)
            .w(px(46.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(theme.foreground)
            .child(gpui_component::Icon::new(icon).small())
            // don't let a press on a button start a window drag from the title bar
            .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(label).build(window, cx))
    };
    let hover = theme.secondary_hover;
    let danger = theme.danger;
    h_flex()
        .h_full()
        .flex_shrink_0()
        .child(
            control("win-min", IconName::WindowMinimize, t!("Minimise", "Minimizar"))
                .hover(move |s| s.bg(hover))
                .on_click(|_, window, cx| {
                    cx.stop_propagation();
                    window.minimize_window()
                }),
        )
        .child(
            control(
                "win-max",
                if maximized { IconName::WindowRestore } else { IconName::WindowMaximize },
                if maximized { t!("Restore", "Restaurar") } else { t!("Maximise", "Maximizar") },
            )
            .hover(move |s| s.bg(hover))
            .on_click(|_, window, cx| {
                cx.stop_propagation();
                window.zoom_window()
            }),
        )
        .child(
            control("win-close", IconName::WindowClose, t!("Close", "Cerrar"))
                .hover(move |s| s.bg(danger).text_color(gpui::white()))
                .on_click(|_, window, cx| {
                    cx.stop_propagation();
                    window.remove_window()
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // not `super::*`: gpui's prelude exports its own `test` attribute
    use super::{pctn, tab_names, term_label};
    use crate::i18n::{Lang, with_lang};

    #[test]
    fn helpers_follow_the_language() {
        with_lang(Lang::Es, || {
            assert_eq!(tab_names()[0], "Gráfico");
            assert_eq!(tab_names()[6], "Comisiones y ajustes");
            assert_eq!(term_label(1), "1 mes");
            assert_eq!(term_label(6), "6 meses");
            assert_eq!(term_label(12), "1 año");
            assert_eq!(pctn(2.5, 2), "2,50 %");
            assert_eq!(pctn(1234.5, 1), "1.234,5 %");
        });
        with_lang(Lang::En, || {
            assert_eq!(tab_names()[1], "Portfolio");
            assert_eq!(tab_names()[4], "Contributions & allocation");
            assert_eq!(term_label(3), "3 months");
            assert_eq!(term_label(12), "1 year");
            assert_eq!(pctn(2.5, 2), "2.50%");
        });
    }
}
