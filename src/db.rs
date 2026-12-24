//! SQLite persistence.

use anyhow::Result;
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Purchase {
    pub id: i64,
    pub isin: String,
    pub date: NaiveDate,
    pub shares: f64,
    pub price: f64,
    pub fees: f64,
    pub plan_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Deposit {
    pub id: i64,
    pub name: String,
    pub amount: f64,
    pub tae: f64,
    pub months: u32,
    pub start: NaiveDate,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub id: i64,
    /// Specific ISIN or [`crate::calc::PORTFOLIO`] (split by the target allocation)
    pub target: String,
    pub amount: f64,
    pub every_months: u32,
    pub start: NaiveDate,
    pub end: Option<NaiveDate>,
    /// Automatically register contributions already due as purchases
    pub auto_register: bool,
}

#[derive(Debug, Clone)]
pub struct Allocation {
    pub isin: String,
    pub pct: f64,
    /// Annual contribution cap in € (pension plans). None = no own cap
    /// (DGS codes fall back to `calc::DEFAULT_PENSION_CAP`).
    pub cap: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub cash: f64,
    pub buy_fee_pct: f64,
    pub buy_fee_fixed: f64,
    pub custody_fee_pct: f64,
    pub other_fees_year: f64,
    pub deposit_withholding_pct: f64,
    pub apply_cgt: bool,
    /// Annual return on cash in % (interest-bearing account); 0 = no interest
    pub cash_rate_pct: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cash: 0.0,
            buy_fee_pct: 0.0,
            buy_fee_fixed: 0.0,
            custody_fee_pct: 0.0,
            other_fees_year: 0.0,
            deposit_withholding_pct: 19.0,
            apply_cgt: true,
            cash_rate_pct: 0.0,
        }
    }
}

pub struct Db {
    conn: Connection,
}

/// Database path.
///
/// 1. `MPA_DB` if set.
/// 2. `portfolio.db` in the same directory as the executable.
///    If the executable is inside `target/<profile>` (run with `cargo run`),
///    the project root is used so that `cargo clean` never deletes the data.
///
/// Migration: if `portfolio.db` does not exist but `fondos.db` does (older versions,
/// "Fondos Tracker"), its contents are copied to `portfolio.db` with `VACUUM INTO`.
/// The old file is **not deleted** and remains as a backup.
pub fn db_path() -> PathBuf {
    if let Ok(p) = std::env::var("MPA_DB") {
        return PathBuf::from(p);
    }
    // a database chosen by the user, unless it has been moved or deleted
    if let Some(p) = custom_db_path().filter(|p| p.exists()) {
        return p;
    }
    let dir = app_dir();
    let path = dir.join(DB_FILE);
    let legacy = dir.join(LEGACY_DB_FILE);
    if !path.exists() && legacy.exists() {
        match migrate_legacy(&legacy, &path) {
            Ok(()) => eprintln!("Data migrated from {} to {} (the original is kept)", legacy.display(), path.display()),
            Err(e) => {
                eprintln!("Could not migrate {}: {e:#}. Still using the old file.", legacy.display());
                return legacy;
            }
        }
    }
    path
}

pub const DB_FILE: &str = "portfolio.db";
/// Small text file next to the executable that remembers a database chosen by the user
/// (`database=<path>`). It cannot live inside the database itself.
pub const LOCATION_FILE: &str = "my-portfolio-analysis.conf";

/// Checks that an existing file is a database of this app (or an empty SQLite file) before
/// opening it, so the app never adds its tables to an unrelated SQLite database.
pub fn check_portfolio_db(path: &std::path::Path) -> Result<()> {
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let ours = tables.iter().any(|t| t == "purchases") && tables.iter().any(|t| t == "settings");
    if tables.is_empty() || ours {
        Ok(())
    } else {
        anyhow::bail!(t!(
            "it is an SQLite file but not a My Portfolio Analysis database",
            "es un archivo SQLite, pero no una base de datos de My Portfolio Analysis"
        ))
    }
}

/// Default database location (next to the executable).
pub fn default_db_path() -> PathBuf {
    app_dir().join(DB_FILE)
}

/// Database chosen in "Fees & settings", if any.
pub fn custom_db_path() -> Option<PathBuf> {
    let text = std::fs::read_to_string(app_dir().join(LOCATION_FILE)).ok()?;
    text.lines()
        .find_map(|l| l.trim().strip_prefix("database=").map(|p| PathBuf::from(p.trim())))
        .filter(|p| !p.as_os_str().is_empty())
}

/// Remembers `path` as the database to open (None = back to the default location).
pub fn set_custom_db_path(path: Option<&std::path::Path>) -> Result<()> {
    let file = app_dir().join(LOCATION_FILE);
    match path {
        Some(p) if p != default_db_path() => {
            std::fs::write(&file, format!("# My Portfolio Analysis: database chosen by the user\ndatabase={}\n", p.display()))?
        }
        _ => {
            if file.exists() {
                std::fs::remove_file(&file)?;
            }
        }
    }
    Ok(())
}
pub const LEGACY_DB_FILE: &str = "fondos.db";

/// Consistent copy (including anything in the WAL) without modifying the original.
fn migrate_legacy(from: &std::path::Path, to: &std::path::Path) -> Result<()> {
    let conn = Connection::open_with_flags(from, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.execute("VACUUM INTO ?1", [to.to_string_lossy().as_ref()])?;
    Ok(())
}

/// Application directory (the executable's, or the project root during development).
pub fn app_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    // .../project/target/[<triple>/]<profile>/my-portfolio-analysis
    for anc in exe_dir.ancestors().take(3) {
        if anc.file_name().is_some_and(|n| n == "target") {
            if let Some(root) = anc.parent() {
                if root.join("Cargo.toml").exists() {
                    return root.to_path_buf();
                }
            }
        }
    }
    exe_dir
}

fn d(s: String) -> NaiveDate {
    NaiveDate::parse_from_str(&s, "%Y-%m-%d").unwrap_or_default()
}

impl Db {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS securities(
                isin TEXT PRIMARY KEY, name TEXT, currency TEXT, source TEXT, updated TEXT);
             CREATE TABLE IF NOT EXISTS prices(
                isin TEXT NOT NULL, date TEXT NOT NULL, close REAL NOT NULL,
                PRIMARY KEY(isin, date));
             CREATE TABLE IF NOT EXISTS purchases(
                id INTEGER PRIMARY KEY AUTOINCREMENT, isin TEXT NOT NULL, date TEXT NOT NULL,
                shares REAL NOT NULL, price REAL NOT NULL, fees REAL NOT NULL DEFAULT 0,
                plan_id INTEGER);
             CREATE TABLE IF NOT EXISTS deposits(
                id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, amount REAL NOT NULL,
                tae REAL NOT NULL, months INTEGER NOT NULL, start TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS plans(
                id INTEGER PRIMARY KEY AUTOINCREMENT, target TEXT NOT NULL, amount REAL NOT NULL,
                every_months INTEGER NOT NULL, start TEXT NOT NULL, end_date TEXT,
                auto_register INTEGER NOT NULL DEFAULT 1);
             CREATE TABLE IF NOT EXISTS plan_runs(
                plan_id INTEGER NOT NULL, date TEXT NOT NULL, PRIMARY KEY(plan_id, date));
             CREATE TABLE IF NOT EXISTS allocations(isin TEXT PRIMARY KEY, pct REAL NOT NULL);
             CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS remote_cache(key TEXT PRIMARY KEY, json TEXT NOT NULL, fetched TEXT NOT NULL);",
        )?;
        // Migration: annual contribution cap (pension plans). Adding a column
        // does not modify existing data.
        let has_cap = conn
            .prepare("SELECT 1 FROM pragma_table_info('allocations') WHERE name='annual_cap'")?
            .exists([])?;
        if !has_cap {
            conn.execute_batch("ALTER TABLE allocations ADD COLUMN annual_cap REAL;")?;
        }
        // Migration: the whole-portfolio contribution target was renamed from the Spanish
        // "CARTERA" to "PORTFOLIO".
        conn.execute("UPDATE plans SET target='PORTFOLIO' WHERE target='CARTERA'", [])?;
        Ok(Self { conn })
    }

    // ---------- securities and prices ----------
    pub fn save_history(&self, h: &crate::data::History) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO securities(isin,name,currency,source,updated) VALUES(?1,?2,?3,?4,date('now'))
             ON CONFLICT(isin) DO UPDATE SET name=excluded.name, currency=excluded.currency,
             source=excluded.source, updated=excluded.updated",
            params![h.info.isin, h.info.name, h.info.currency, h.info.source],
        )?;
        {
            let mut st = tx.prepare(
                "INSERT OR REPLACE INTO prices(isin,date,close) VALUES(?1,?2,?3)",
            )?;
            for (date, c) in &h.prices {
                st.execute(params![h.info.isin, date.to_string(), c])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_history(&self, isin: &str) -> Result<Option<crate::data::History>> {
        let info = self
            .conn
            .query_row(
                "SELECT name,currency,source FROM securities WHERE isin=?1",
                [isin],
                |r| {
                    Ok(crate::data::SecurityInfo {
                        isin: isin.to_string(),
                        name: r.get(0)?,
                        currency: r.get(1)?,
                        source: r.get(2)?,
                    })
                },
            )
            .optional()?;
        let Some(info) = info else { return Ok(None) };
        let mut st = self
            .conn
            .prepare("SELECT date, close FROM prices WHERE isin=?1 ORDER BY date")?;
        let prices = st
            .query_map([isin], |r| Ok((d(r.get(0)?), r.get::<_, f64>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(crate::data::History { info, prices }))
    }

    // ---------- purchases ----------
    pub fn add_purchase(
        &self,
        isin: &str,
        date: NaiveDate,
        shares: f64,
        price: f64,
        fees: f64,
        plan_id: Option<i64>,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO purchases(isin,date,shares,price,fees,plan_id) VALUES(?1,?2,?3,?4,?5,?6)",
            params![isin, date.to_string(), shares, price, fees, plan_id],
        )?;
        Ok(())
    }

    pub fn delete_purchase(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM purchases WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn purchases(&self) -> Result<Vec<Purchase>> {
        let mut st = self.conn.prepare(
            "SELECT id,isin,date,shares,price,fees,plan_id FROM purchases ORDER BY date, id",
        )?;
        let v = st
            .query_map([], |r| {
                Ok(Purchase {
                    id: r.get(0)?,
                    isin: r.get(1)?,
                    date: d(r.get(2)?),
                    shares: r.get(3)?,
                    price: r.get(4)?,
                    fees: r.get(5)?,
                    plan_id: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }

    // ---------- deposits ----------
    pub fn add_deposit(&self, name: &str, amount: f64, tae: f64, months: u32, start: NaiveDate) -> Result<()> {
        self.conn.execute(
            "INSERT INTO deposits(name,amount,tae,months,start) VALUES(?1,?2,?3,?4,?5)",
            params![name, amount, tae, months, start.to_string()],
        )?;
        Ok(())
    }
    pub fn delete_deposit(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM deposits WHERE id=?1", [id])?;
        Ok(())
    }
    pub fn deposits(&self) -> Result<Vec<Deposit>> {
        let mut st = self
            .conn
            .prepare("SELECT id,name,amount,tae,months,start FROM deposits ORDER BY start, id")?;
        let v = st
            .query_map([], |r| {
                Ok(Deposit {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    amount: r.get(2)?,
                    tae: r.get(3)?,
                    months: r.get(4)?,
                    start: d(r.get(5)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }

    // ---------- periodic plans ----------
    pub fn add_plan(
        &self,
        target: &str,
        amount: f64,
        every_months: u32,
        start: NaiveDate,
        end: Option<NaiveDate>,
        auto_register: bool,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO plans(target,amount,every_months,start,end_date,auto_register) VALUES(?1,?2,?3,?4,?5,?6)",
            params![target, amount, every_months, start.to_string(), end.map(|e| e.to_string()), auto_register as i32],
        )?;
        Ok(())
    }
    pub fn delete_plan(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM plans WHERE id=?1", [id])?;
        self.conn.execute("DELETE FROM plan_runs WHERE plan_id=?1", [id])?;
        Ok(())
    }
    pub fn plans(&self) -> Result<Vec<Plan>> {
        let mut st = self.conn.prepare(
            "SELECT id,target,amount,every_months,start,end_date,auto_register FROM plans ORDER BY id",
        )?;
        let v = st
            .query_map([], |r| {
                Ok(Plan {
                    id: r.get(0)?,
                    target: r.get(1)?,
                    amount: r.get(2)?,
                    every_months: r.get::<_, u32>(3)?.max(1),
                    start: d(r.get(4)?),
                    end: r.get::<_, Option<String>>(5)?.map(d),
                    auto_register: r.get::<_, i32>(6)? != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }
    pub fn plan_ran(&self, plan_id: i64, date: NaiveDate) -> bool {
        self.conn
            .query_row(
                "SELECT 1 FROM plan_runs WHERE plan_id=?1 AND date=?2",
                params![plan_id, date.to_string()],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }
    pub fn mark_plan_run(&self, plan_id: i64, date: NaiveDate) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO plan_runs(plan_id,date) VALUES(?1,?2)",
            params![plan_id, date.to_string()],
        )?;
        Ok(())
    }

    // ---------- target allocation ----------
    pub fn set_allocation(&self, isin: &str, pct: f64, cap: Option<f64>) -> Result<()> {
        self.conn.execute(
            "INSERT INTO allocations(isin,pct,annual_cap) VALUES(?1,?2,?3)
             ON CONFLICT(isin) DO UPDATE SET pct=excluded.pct, annual_cap=excluded.annual_cap",
            params![isin, pct, cap],
        )?;
        Ok(())
    }
    pub fn delete_allocation(&self, isin: &str) -> Result<()> {
        self.conn.execute("DELETE FROM allocations WHERE isin=?1", [isin])?;
        Ok(())
    }
    pub fn allocations(&self) -> Result<Vec<Allocation>> {
        let mut st = self.conn.prepare("SELECT isin,pct,annual_cap FROM allocations ORDER BY pct DESC")?;
        let v = st
            .query_map([], |r| Ok(Allocation { isin: r.get(0)?, pct: r.get(1)?, cap: r.get(2)? }))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }

    // ---------- cache of downloaded data (factsheets, rate outlook) ----------
    /// Stores any serialisable value so reports work offline with the last download.
    pub fn save_cache<T: serde::Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let json = serde_json::to_string(value)?;
        self.conn.execute(
            "INSERT INTO remote_cache(key,json,fetched) VALUES(?1,?2,date('now'))
             ON CONFLICT(key) DO UPDATE SET json=excluded.json, fetched=excluded.fetched",
            params![key, json],
        )?;
        Ok(())
    }
    pub fn load_cache<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        let json: String = self.conn.query_row("SELECT json FROM remote_cache WHERE key=?1", [key], |r| r.get(0)).optional().ok()??;
        serde_json::from_str(&json).ok()
    }
    /// All cached values whose key starts with `prefix` (e.g. "fundinfo:").
    pub fn load_cache_prefix<T: serde::de::DeserializeOwned>(&self, prefix: &str) -> Vec<(String, T)> {
        let Ok(mut st) = self.conn.prepare("SELECT key, json FROM remote_cache WHERE key LIKE ?1 || '%'") else {
            return vec![];
        };
        st.query_map([prefix], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map(|rows| {
                rows.filter_map(|r| r.ok())
                    .filter_map(|(k, j)| Some((k.strip_prefix(prefix)?.to_string(), serde_json::from_str(&j).ok()?)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Fails if the file is not a usable SQLite database of this app.
    pub fn settings_check(&self) -> Result<()> {
        self.conn.query_row("SELECT count(*) FROM purchases", [], |r| r.get::<_, i64>(0))?;
        Ok(())
    }

    // ---------- settings ----------
    pub fn get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }
    pub fn set(&self, key: &str, value: String) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
    pub fn settings(&self) -> Settings {
        let def = Settings::default();
        let f = |k: &str, dv: f64| self.get(k).and_then(|v| v.parse().ok()).unwrap_or(dv);
        Settings {
            cash: f("cash", def.cash),
            buy_fee_pct: f("buy_fee_pct", def.buy_fee_pct),
            buy_fee_fixed: f("buy_fee_fixed", def.buy_fee_fixed),
            custody_fee_pct: f("custody_fee_pct", def.custody_fee_pct),
            other_fees_year: f("other_fees_year", def.other_fees_year),
            deposit_withholding_pct: f("deposit_withholding_pct", def.deposit_withholding_pct),
            apply_cgt: self.get("apply_cgt").map(|v| v == "1").unwrap_or(def.apply_cgt),
            cash_rate_pct: f("cash_rate_pct", def.cash_rate_pct),
        }
    }
    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        self.set("cash", s.cash.to_string())?;
        self.set("buy_fee_pct", s.buy_fee_pct.to_string())?;
        self.set("buy_fee_fixed", s.buy_fee_fixed.to_string())?;
        self.set("cash_rate_pct", s.cash_rate_pct.to_string())?;
        self.set("custody_fee_pct", s.custody_fee_pct.to_string())?;
        self.set("other_fees_year", s.other_fees_year.to_string())?;
        self.set("deposit_withholding_pct", s.deposit_withholding_pct.to_string())?;
        self.set("apply_cgt", if s.apply_cgt { "1" } else { "0" }.into())?;
        Ok(())
    }
}
