//! User interface and report language (English / Spanish).
//!
//! The language is a process-wide setting (`set_lang`) chosen in *Fees & settings* and stored in
//! the `settings` table under the key `language`. Code that must render in a specific language
//! regardless of the global setting (report generation, tests) wraps the work in [`with_lang`],
//! which sets a thread-local override.
//!
//! Translatable text is written inline with both versions side by side:
//! `t!("Portfolio", "Cartera")` returns a `&'static str`, and
//! `tf!("{n} units", "{n} participaciones")` works like `format!`.

use chrono::{Datelike, NaiveDate};
use std::cell::Cell;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Es,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::En, Lang::Es];

    /// Code stored in the database.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Es => "es",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        match code.trim().to_ascii_lowercase().get(..2) {
            Some("en") => Some(Lang::En),
            Some("es") => Some(Lang::Es),
            _ => None,
        }
    }

    /// Name of the language written in that language (for the selector).
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Es => "Español",
        }
    }
}

static GLOBAL: AtomicU8 = AtomicU8::new(0);

thread_local! {
    static OVERRIDE: Cell<Option<Lang>> = const { Cell::new(None) };
}

/// Current language: the thread-local override if any, otherwise the global setting.
pub fn lang() -> Lang {
    OVERRIDE.with(|o| o.get()).unwrap_or(match GLOBAL.load(Ordering::Relaxed) {
        1 => Lang::Es,
        _ => Lang::En,
    })
}

pub fn is_es() -> bool {
    lang() == Lang::Es
}

/// Sets the process-wide language (the app calls this at start-up and when the user changes it).
pub fn set_lang(l: Lang) {
    GLOBAL.store(if l == Lang::Es { 1 } else { 0 }, Ordering::Relaxed);
}

/// Runs `f` with `l` as the language of the current thread, restoring the previous one after.
pub fn with_lang<R>(l: Lang, f: impl FnOnce() -> R) -> R {
    let prev = OVERRIDE.with(|o| o.replace(Some(l)));
    struct Restore(Option<Lang>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OVERRIDE.with(|o| o.set(self.0));
        }
    }
    let _restore = Restore(prev);
    f()
}

/// Language of the operating system (`LC_ALL`, `LC_MESSAGES`, `LANG`, `LANGUAGE`); English if
/// it is not Spanish. Used when the user has not chosen a language yet.
pub fn system_lang() -> Lang {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(v) = std::env::var(var) {
            if v.is_empty() || v == "C" || v == "POSIX" {
                continue;
            }
            return Lang::from_code(&v).unwrap_or(Lang::En);
        }
    }
    Lang::En
}

/// Picks the text for the current language: `t!("English", "Español")`.
#[macro_export]
macro_rules! t {
    ($en:expr, $es:expr $(,)?) => {
        if $crate::i18n::is_es() { $es } else { $en }
    };
}

/// `format!` with one template per language: `tf!("{n} units", "{n} participaciones")`.
/// Both templates must use the same arguments.
#[macro_export]
macro_rules! tf {
    ($en:literal, $es:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_es() { format!($es $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}

const MONTHS_EN: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];
const MONTHS_ES: [&str; 12] = [
    "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre",
    "diciembre",
];

/// Full month name (1 = January) in the current language.
pub fn month_name(m: u32) -> &'static str {
    let i = (m.clamp(1, 12) - 1) as usize;
    if is_es() { MONTHS_ES[i] } else { MONTHS_EN[i] }
}

/// Short date used in tables: `2026-03-16` (English, ISO) or `16/03/2026` (Spanish).
pub fn date(d: NaiveDate) -> String {
    if is_es() { d.format("%d/%m/%Y").to_string() } else { d.format("%Y-%m-%d").to_string() }
}

/// Month and year for chart axes: `2026-03` (English) or `03/2026` (Spanish).
pub fn month_short(d: NaiveDate) -> String {
    if is_es() { d.format("%m/%Y").to_string() } else { d.format("%Y-%m").to_string() }
}

/// Long date: `16 March 2026` / `16 de marzo de 2026`.
pub fn long_date(d: NaiveDate) -> String {
    if is_es() {
        format!("{} de {} de {}", d.day(), month_name(d.month()), d.year())
    } else {
        format!("{} {} {}", d.day(), month_name(d.month()), d.year())
    }
}

/// Month and year: `March 2026` / `marzo de 2026`.
pub fn month_year(d: NaiveDate) -> String {
    if is_es() {
        format!("{} de {}", month_name(d.month()), d.year())
    } else {
        format!("{} {}", month_name(d.month()), d.year())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_and_formats() {
        let d = NaiveDate::from_ymd_opt(2026, 3, 16).unwrap();
        with_lang(Lang::Es, || {
            assert!(is_es());
            assert_eq!(t!("Portfolio", "Cartera"), "Cartera");
            let n = 3;
            assert_eq!(tf!("{n} units", "{n} participaciones"), "3 participaciones");
            assert_eq!(date(d), "16/03/2026");
            assert_eq!(long_date(d), "16 de marzo de 2026");
            assert_eq!(month_year(d), "marzo de 2026");
        });
        with_lang(Lang::En, || {
            assert_eq!(t!("Portfolio", "Cartera"), "Portfolio");
            assert_eq!(date(d), "2026-03-16");
            assert_eq!(long_date(d), "16 March 2026");
        });
        assert_eq!(Lang::from_code("es_ES.UTF-8"), Some(Lang::Es));
        assert_eq!(Lang::from_code("en_GB"), Some(Lang::En));
        assert_eq!(Lang::from_code("fr"), None);
    }
}
