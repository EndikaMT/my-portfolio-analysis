//! Format-neutral report model: a flat list of typed blocks built once by `build.rs` and
//! laid out by each renderer (PDF, HTML, DOCX, XLSX).

use crate::calc::{eur, num, pct};
use chrono::NaiveDate;

// ------------------------------------------------------------------- colours
/// RGB colour with components in 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct C(pub f32, pub f32, pub f32);

impl C {
    /// `RRGGBB` (no leading `#`), as used by DOCX/XLSX.
    pub fn hex(self) -> String {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("{:02X}{:02X}{:02X}", b(self.0), b(self.1), b(self.2))
    }
    /// `#rrggbb` for HTML/SVG.
    pub fn css(self) -> String {
        format!("#{}", self.hex().to_lowercase())
    }
    pub fn rgb_u32(self) -> u32 {
        u32::from_str_radix(&self.hex(), 16).unwrap_or(0)
    }
}

pub const BLACK: C = C(0.10, 0.12, 0.15);
pub const MUTED: C = C(0.42, 0.45, 0.50);
pub const ACCENT: C = C(0.05, 0.45, 0.55);
pub const LIGHT: C = C(0.94, 0.96, 0.97);
pub const GRID: C = C(0.85, 0.87, 0.89);
pub const GREEN: C = C(0.10, 0.55, 0.25);
pub const RED: C = C(0.78, 0.16, 0.16);
pub const ORANGE: C = C(0.85, 0.50, 0.05);
pub const WHITE: C = C(1.0, 1.0, 1.0);
pub const PALETTE: [C; 8] = [
    C(0.05, 0.45, 0.55),
    C(0.93, 0.55, 0.10),
    C(0.35, 0.30, 0.70),
    C(0.15, 0.60, 0.30),
    C(0.80, 0.25, 0.45),
    C(0.55, 0.55, 0.15),
    C(0.25, 0.55, 0.85),
    C(0.55, 0.35, 0.20),
];

/// Semantic colour of a bullet, KPI value or cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Muted,
    Accent,
    Positive,
    Negative,
    Warning,
}

impl Tone {
    pub fn color(self) -> C {
        match self {
            Tone::Normal => BLACK,
            Tone::Muted => MUTED,
            Tone::Accent => ACCENT,
            Tone::Positive => GREEN,
            Tone::Negative => RED,
            Tone::Warning => ORANGE,
        }
    }
    /// CSS class suffix used by the HTML renderer.
    pub fn class(self) -> &'static str {
        match self {
            Tone::Normal => "normal",
            Tone::Muted => "muted",
            Tone::Accent => "accent",
            Tone::Positive => "pos",
            Tone::Negative => "neg",
            Tone::Warning => "warn",
        }
    }
    /// Green for ≥ 0, red otherwise (KPIs of gains and returns).
    pub fn sign(v: f64) -> Tone {
        if v >= 0.0 { Tone::Positive } else { Tone::Negative }
    }
}

// --------------------------------------------------------------------- cells
/// A typed table/KPI value, so spreadsheets get real numbers and every renderer formats
/// it the same way.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Text(String),
    /// Euro amount: `€1,234.56`
    Money(f64),
    /// Euro amount with explicit sign, coloured: `+€1,234.56`
    SignedMoney(f64),
    /// Fraction shown as a percentage with 2 decimals: 0.1234 → `12.34%`
    Pct(f64),
    /// Fraction shown as a percentage with `n` decimals
    PctDec(f64, usize),
    /// Fraction with explicit sign, coloured: `+12.34%`
    SignedPct(f64),
    /// Plain number with `n` decimals
    Num(f64, usize),
    Date(NaiveDate),
    /// Not available: `—`
    Missing,
    /// Blank cell
    Empty,
}

impl Cell {
    pub fn text(s: impl Into<String>) -> Cell {
        Cell::Text(s.into())
    }
    pub fn opt_signed_pct(v: Option<f64>) -> Cell {
        v.map(Cell::SignedPct).unwrap_or(Cell::Missing)
    }
    pub fn opt_pct(v: Option<f64>) -> Cell {
        v.map(Cell::Pct).unwrap_or(Cell::Missing)
    }
    pub fn opt_num(v: Option<f64>, dec: usize) -> Cell {
        v.map(|x| Cell::Num(x, dec)).unwrap_or(Cell::Missing)
    }
    pub fn opt_money(v: Option<f64>) -> Cell {
        v.map(Cell::Money).unwrap_or(Cell::Missing)
    }

    pub fn display(&self) -> String {
        match self {
            Cell::Text(s) => s.clone(),
            Cell::Money(v) => eur(*v),
            Cell::SignedMoney(v) => signed_eur(*v),
            Cell::Pct(v) => pct(*v),
            Cell::PctDec(v, d) => crate::calc::pct_body(&num(v * 100.0, *d)),
            Cell::SignedPct(v) => signed_pct(*v),
            Cell::Num(v, d) => num(*v, *d),
            Cell::Date(d) => date_str(*d),
            Cell::Missing => "—".into(),
            Cell::Empty => String::new(),
        }
    }

    /// Green/red for signed values, normal otherwise.
    pub fn tone(&self) -> Tone {
        match self {
            Cell::SignedMoney(v) if *v > 0.005 => Tone::Positive,
            Cell::SignedMoney(v) if *v < -0.005 => Tone::Negative,
            Cell::SignedPct(v) if *v > 0.00005 => Tone::Positive,
            Cell::SignedPct(v) if *v < -0.00005 => Tone::Negative,
            _ => Tone::Normal,
        }
    }

    /// Numeric value for spreadsheets (fractions for percentages).
    pub fn number(&self) -> Option<f64> {
        match self {
            Cell::Money(v) | Cell::SignedMoney(v) | Cell::Pct(v) | Cell::PctDec(v, _) | Cell::SignedPct(v) | Cell::Num(v, _) => {
                v.is_finite().then_some(*v)
            }
            _ => None,
        }
    }
}

impl From<&str> for Cell {
    fn from(s: &str) -> Cell {
        Cell::Text(s.into())
    }
}
impl From<String> for Cell {
    fn from(s: String) -> Cell {
        Cell::Text(s)
    }
}

// -------------------------------------------------------------------- blocks
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    L,
    R,
}

#[derive(Clone, Debug)]
pub struct Kpi {
    pub label: String,
    pub value: Cell,
    pub tone: Tone,
}

pub fn kpi(label: &str, value: Cell) -> Kpi {
    Kpi { label: label.into(), value, tone: Tone::Normal }
}
pub fn kpi_t(label: &str, value: Cell, tone: Tone) -> Kpi {
    Kpi { label: label.into(), value, tone }
}

#[derive(Clone, Debug)]
pub struct Table {
    /// Short caption (used as a label above the table in spreadsheets)
    pub title: Option<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    /// Relative column widths
    pub widths: Vec<f32>,
    pub aligns: Vec<Align>,
    /// The last row is a total (bold, with a rule above it)
    pub total_last_row: bool,
}

impl Table {
    /// Builds a table; numeric columns are right-aligned automatically.
    pub fn new<S: AsRef<str>>(headers: &[S], widths: &[f32], rows: Vec<Vec<Cell>>) -> Table {
        let n = headers.len();
        let aligns = (0..n)
            .map(|i| {
                // numbers (and columns with only "—"/blank cells) are right-aligned
                let text = rows.iter().any(|r| r.get(i).is_some_and(|c| matches!(c, Cell::Text(_) | Cell::Date(_))));
                if text || i == 0 { Align::L } else { Align::R }
            })
            .collect();
        Table {
            title: None,
            headers: headers.iter().map(|s| s.as_ref().to_string()).collect(),
            rows,
            widths: widths.to_vec(),
            aligns,
            total_last_row: false,
        }
    }
    pub fn titled(mut self, t: impl Into<String>) -> Table {
        self.title = Some(t.into());
        self
    }
    pub fn total(mut self) -> Table {
        self.total_last_row = true;
        self
    }
    pub fn align(mut self, col: usize, a: Align) -> Table {
        if let Some(x) = self.aligns.get_mut(col) {
            *x = a;
        }
        self
    }
}

/// How the values of a line chart are labelled on the y axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisFmt {
    /// Euros (`€12.3k`)
    Money,
    /// Plain number with one decimal (e.g. base 100)
    Number,
    /// Values already in percent units (2.25 → `2.25%`)
    Percent,
}

#[derive(Clone, Debug)]
pub struct Series {
    pub name: String,
    pub color: C,
    pub points: Vec<(NaiveDate, f64)>,
}

#[derive(Clone, Debug)]
pub struct LineChart {
    pub title: String,
    pub series: Vec<Series>,
    /// Plot height in mm (PDF); other renderers scale proportionally
    pub height: f32,
    pub fmt: AxisFmt,
    /// Draw a marker at every point (short yearly series)
    pub markers: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParaStyle {
    /// Regular body text
    Body,
    /// Slightly smaller body text
    Small,
    /// Greyed note ("no data yet")
    Muted,
    /// Small grey footnote / source line
    Note,
}

#[derive(Clone, Debug)]
pub enum Block {
    /// Section title with an anchor id
    H2 { id: String, text: String },
    H3(String),
    Para { text: String, style: ParaStyle },
    Bullet { text: String, tone: Tone },
    Kpis(Vec<Kpi>),
    Table(Table),
    LineChart(LineChart),
    /// Horizontal stacked bar of (name, value)
    StackedBar(Vec<(String, f64)>),
    /// (name, current weight, target weight)
    AllocBars(Vec<(String, f64, f64)>),
}

#[derive(Clone, Debug)]
pub struct Report {
    pub title: String,
    pub subtitle: String,
    /// "YYYY-MM-DD HH:MM" (English) / "DD/MM/YYYY HH:MM" (Spanish)
    pub generated: String,
    /// Language the report was built in (the renderers use it for their own labels)
    pub lang: crate::i18n::Lang,
    pub blocks: Vec<Block>,
}

impl Report {
    /// Section titles with their anchors (table of contents).
    pub fn sections(&self) -> Vec<(String, String)> {
        self.blocks
            .iter()
            .filter_map(|b| match b {
                Block::H2 { id, text } => Some((id.clone(), text.clone())),
                _ => None,
            })
            .collect()
    }

    // ---- builder helpers
    pub fn h2(&mut self, id: &str, text: &str) {
        self.blocks.push(Block::H2 { id: id.into(), text: text.into() });
    }
    pub fn h3(&mut self, text: impl Into<String>) {
        self.blocks.push(Block::H3(text.into()));
    }
    pub fn para(&mut self, text: impl Into<String>, style: ParaStyle) {
        self.blocks.push(Block::Para { text: text.into(), style });
    }
    pub fn bullet(&mut self, text: impl Into<String>, tone: Tone) {
        self.blocks.push(Block::Bullet { text: text.into(), tone });
    }
    pub fn kpis(&mut self, k: Vec<Kpi>) {
        self.blocks.push(Block::Kpis(k));
    }
    pub fn table(&mut self, t: Table) {
        self.blocks.push(Block::Table(t));
    }
    pub fn chart(&mut self, title: impl Into<String>, series: Vec<Series>, height: f32, fmt: AxisFmt) {
        let all = series.iter().map(|s| s.points.len()).sum::<usize>();
        if all >= 2 {
            self.blocks.push(Block::LineChart(LineChart { title: title.into(), series, height, fmt, markers: false }));
        }
    }
}

// ------------------------------------------------------------------- formats
/// Compact euro amount for chart axes: `€950`, `€12.3k`, `€1.25M` (`-€12.3k` if negative).
pub fn compact_eur(v: f64) -> String {
    let a = v.abs();
    let body = if a >= 1_000_000.0 {
        format!("{}M", num(a / 1_000_000.0, 2))
    } else if a >= 10_000.0 {
        format!("{}k", num(a / 1000.0, 1))
    } else {
        num(a, 0)
    };
    let sign = if v < 0.0 && body.chars().any(|c| c.is_ascii_digit() && c != '0') { "-" } else { "" };
    crate::calc::eur_body(&format!("{sign}{body}"))
}

/// Euro amount with an explicit sign: `+€1,234.56` / `-€1,234.56`.
pub fn signed_eur(v: f64) -> String {
    if v > 0.005 {
        format!("+{}", eur(v))
    } else if v < -0.005 {
        format!("-{}", eur(-v))
    } else {
        eur(0.0)
    }
}

pub fn signed_pct(v: f64) -> String {
    if v > 0.00005 {
        format!("+{}", pct(v))
    } else if v < -0.00005 {
        format!("-{}", pct(-v))
    } else {
        pct(0.0)
    }
}

/// Joins a Spanish `12,34 %` / `1.234,56 €` to its number with a no-break space, so text
/// wrapping (HTML, Word) never leaves the unit alone at the start of a line.
pub fn keep_units(s: &str) -> String {
    if crate::i18n::is_es() { s.replace(" %", "\u{a0}%").replace(" €", "\u{a0}€") } else { s.to_string() }
}

pub fn date_str(d: NaiveDate) -> String {
    crate::i18n::date(d)
}

/// Axis label of a chart value.
pub fn axis_label(v: f64, fmt: AxisFmt) -> String {
    match fmt {
        AxisFmt::Money => compact_eur(v),
        AxisFmt::Number => num(v, 1),
        AxisFmt::Percent => crate::calc::pct_body(&num(v, 2)),
    }
}

/// Date label format of a chart's x axis for a span of `days`.
pub fn date_fmt(days: f64) -> &'static str {
    if crate::i18n::is_es() {
        if days < 150.0 { "%d/%m/%Y" } else { "%m/%Y" }
    } else if days < 150.0 {
        "%Y-%m-%d"
    } else {
        "%Y-%m"
    }
}

/// Nice y range for a chart: padded, clamped at 0 for non-negative money series.
pub fn y_range(values: impl Iterator<Item = f64>, fmt: AxisFmt) -> (f64, f64) {
    let (mut vmin, mut vmax) = values.fold((f64::MAX, f64::MIN), |a, v| (a.0.min(v), a.1.max(v)));
    if fmt == AxisFmt::Money && vmin > 0.0 && vmin < vmax * 0.35 {
        vmin = 0.0;
    }
    let orig_min = vmin;
    let pad = ((vmax - vmin) * 0.06).max(vmax.abs() * 0.001 + 1e-9);
    vmin -= pad;
    vmax += pad;
    if fmt != AxisFmt::Number && orig_min >= 0.0 {
        vmin = vmin.max(0.0);
    }
    (vmin, vmax)
}
