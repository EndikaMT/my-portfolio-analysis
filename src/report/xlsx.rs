//! Excel (XLSX) renderer built with `rust_xlsxwriter`: a Summary sheet, one sheet per
//! section with real numeric cells and number formats, and native Excel charts whose data
//! lives in a "Chart data" sheet.

use super::model::*;
use crate::calc;
use anyhow::{Context, Result};
use rust_xlsxwriter::*;
use std::path::Path;

/// Name of the sheet holding the series of the charts.
fn data_sheet() -> &'static str {
    t!("Chart data", "Datos de gráficos")
}

fn summary_sheet() -> &'static str {
    t!("Summary", "Resumen")
}

fn money_fmt() -> &'static str {
    t!("€#,##0.00", "#,##0.00 \"€\"")
}

fn date_fmt() -> &'static str {
    t!("yyyy-mm-dd", "dd/mm/yyyy")
}

/// Number format of a typed cell.
fn num_format(c: &Cell) -> String {
    match c {
        Cell::Money(_) => money_fmt().into(),
        Cell::SignedMoney(_) => {
            t!("[Color10]+€#,##0.00;[Red]-€#,##0.00;€0.00", "[Color10]+#,##0.00 \"€\";[Red]-#,##0.00 \"€\";0.00 \"€\"").into()
        }
        Cell::Pct(_) => "0.00%".into(),
        Cell::PctDec(_, d) => format!("0{}%", if *d > 0 { format!(".{}", "0".repeat(*d)) } else { String::new() }),
        Cell::SignedPct(_) => "[Color10]+0.00%;[Red]-0.00%;0.00%".into(),
        Cell::Num(_, d) => format!("#,##0{}", if *d > 0 { format!(".{}", "0".repeat(*d)) } else { String::new() }),
        Cell::Date(_) => date_fmt().into(),
        _ => "General".into(),
    }
}

fn base(bold: bool) -> Format {
    let f = Format::new().set_font_name("Arial").set_font_size(10);
    if bold { f.set_bold() } else { f }
}

/// Writes one typed cell.
fn write_cell(ws: &mut Worksheet, row: u32, col: u16, c: &Cell, align: Align, bold: bool) -> Result<()> {
    let mut f = base(bold).set_num_format(num_format(c));
    if align == Align::R {
        f = f.set_align(FormatAlign::Right);
    }
    match c {
        Cell::Text(s) => {
            ws.write_string_with_format(row, col, s, &f)?;
        }
        Cell::Date(d) => {
            use chrono::Datelike;
            let dt = ExcelDateTime::from_ymd(d.year() as u16, d.month() as u8, d.day() as u8)?;
            ws.write_datetime_with_format(row, col, &dt, &f)?;
        }
        Cell::Missing => {
            ws.write_string_with_format(row, col, "—", &f.set_font_color(Color::RGB(MUTED.rgb_u32())).set_align(FormatAlign::Right))?;
        }
        Cell::Empty => {
            ws.write_blank(row, col, &f)?;
        }
        other => match other.number() {
            Some(v) => {
                ws.write_number_with_format(row, col, v, &f)?;
            }
            None => {
                ws.write_string_with_format(row, col, "—", &f)?;
            }
        },
    }
    Ok(())
}

/// Valid, unique worksheet name (≤ 31 characters, no `[]:*?/\`).
fn sheet_name(title: &str, used: &mut Vec<String>) -> String {
    let cleaned: String = title.replace(". ", " ").chars().filter(|c| !"[]:*?/\\'".contains(*c)).collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut name: String = if cleaned.chars().count() <= 31 || !crate::i18n::is_es() {
        cleaned.chars().take(31).collect()
    } else {
        // Spanish: cut at a word boundary (dropping a dangling connector) when that keeps
        // most of the title
        let cut: String = cleaned.chars().take(31).collect();
        let mut words: Vec<&str> = cut.split(' ').collect();
        if cleaned.chars().nth(31) != Some(' ') {
            words.pop();
        }
        while words.len() > 2 && ["y", "de", "del", "por", "para", "a", "en", "e"].contains(words.last().unwrap_or(&"")) {
            words.pop();
        }
        let short = words.join(" ");
        if short.chars().count() >= 16 { short } else { cut }
    };
    name = name.trim().to_string();
    if name.is_empty() {
        name = t!("Sheet", "Hoja").into();
    }
    let mut n = 2;
    let base_name = name.clone();
    while used.iter().any(|u| u.eq_ignore_ascii_case(&name)) {
        let suffix = format!(" ({n})");
        name = format!("{}{suffix}", base_name.chars().take(31 - suffix.len()).collect::<String>().trim_end());
        n += 1;
    }
    used.push(name.clone());
    name
}

/// Collects the series of every chart, written to the "Chart data" sheet at the end.
struct ChartData {
    ws: Worksheet,
    col: u16,
}

impl ChartData {
    /// Writes (date, value) columns for each series; returns the ranges (name, x, y) per series.
    fn add_line(&mut self, c: &LineChart) -> Result<Vec<(String, C, (u16, u32))>> {
        let mut out = vec![];
        let hdr = base(true).set_background_color(Color::RGB(LIGHT.rgb_u32()));
        let datef = base(false).set_num_format(date_fmt());
        let valf = base(false).set_num_format(match c.fmt {
            AxisFmt::Money => "#,##0.00",
            AxisFmt::Number => "0.00",
            AxisFmt::Percent => "0.00",
        });
        for s in &c.series {
            let pts = calc::downsample(&s.points, 400);
            if pts.is_empty() {
                continue;
            }
            let col = self.col;
            self.ws.write_string_with_format(0, col, &c.title, &hdr)?;
            self.ws.write_string_with_format(1, col, t!("Date", "Fecha"), &hdr)?;
            self.ws.write_string_with_format(1, col + 1, &s.name, &hdr)?;
            for (i, (d, v)) in pts.iter().enumerate() {
                use chrono::Datelike;
                let dt = ExcelDateTime::from_ymd(d.year() as u16, d.month() as u8, d.day() as u8)?;
                self.ws.write_datetime_with_format(2 + i as u32, col, &dt, &datef)?;
                self.ws.write_number_with_format(2 + i as u32, col + 1, *v, &valf)?;
            }
            self.ws.set_column_width(col, 11)?;
            self.ws.set_column_width(col + 1, 14)?;
            out.push((s.name.clone(), s.color, (col, 1 + pts.len() as u32)));
            self.col += 3;
        }
        Ok(out)
    }

    /// Writes a (name, values...) table; returns (first col, last row).
    fn add_table(&mut self, title: &str, headers: &[&str], rows: &[(String, Vec<f64>)], fmt: &str) -> Result<(u16, u32)> {
        let col = self.col;
        let hdr = base(true).set_background_color(Color::RGB(LIGHT.rgb_u32()));
        let valf = base(false).set_num_format(fmt);
        self.ws.write_string_with_format(0, col, title, &hdr)?;
        for (i, h) in headers.iter().enumerate() {
            self.ws.write_string_with_format(1, col + i as u16, *h, &hdr)?;
        }
        for (ri, (name, vals)) in rows.iter().enumerate() {
            self.ws.write_string_with_format(2 + ri as u32, col, name, &base(false))?;
            for (vi, v) in vals.iter().enumerate() {
                self.ws.write_number_with_format(2 + ri as u32, col + 1 + vi as u16, *v, &valf)?;
            }
        }
        self.ws.set_column_width(col, 30)?;
        self.col += headers.len() as u16 + 1;
        Ok((col, 1 + rows.len() as u32))
    }
}

/// Writes blocks of one section into a worksheet.
struct SheetWriter {
    ws: Worksheet,
    name: String,
    row: u32,
    widths: Vec<f64>,
    table_headers: Vec<u32>,
    /// Charts placed below the section's content (so tables start at the top)
    pending: Vec<(Chart, u32)>,
}

impl SheetWriter {
    fn new(name: String) -> SheetWriter {
        let mut ws = Worksheet::new();
        let _ = ws.set_name(&name);
        SheetWriter { ws, name, row: 0, widths: vec![], table_headers: vec![], pending: vec![] }
    }

    fn width(&mut self, col: usize, chars: usize) {
        if self.widths.len() <= col {
            self.widths.resize(col + 1, 8.0);
        }
        self.widths[col] = self.widths[col].max((chars as f64 * 1.1 + 2.0).min(60.0));
    }

    fn title(&mut self, text: &str, size: f64) -> Result<()> {
        let f = base(true).set_font_size(size).set_font_color(Color::RGB(ACCENT.rgb_u32()));
        self.ws.write_string_with_format(self.row, 0, text, &f)?;
        self.ws.set_row_height(self.row, size * 1.6)?;
        self.row += 1;
        Ok(())
    }

    fn text(&mut self, text: &str, f: &Format) -> Result<()> {
        for line in text.split('\n') {
            self.ws.write_string_with_format(self.row, 0, line, f)?;
            self.row += 1;
        }
        Ok(())
    }

    fn block(&mut self, b: &Block, charts: &mut ChartData) -> Result<()> {
        match b {
            Block::H2 { text, .. } => {
                self.title(text, 14.0)?;
                self.row += 1;
            }
            Block::H3(t) => {
                self.row += 1;
                self.ws.write_string_with_format(self.row, 0, t, &base(true).set_font_size(11))?;
                self.row += 1;
            }
            Block::Para { text, style } => {
                let f = match style {
                    ParaStyle::Body | ParaStyle::Small => base(false),
                    ParaStyle::Muted => base(false).set_font_color(Color::RGB(MUTED.rgb_u32())),
                    ParaStyle::Note => base(false).set_italic().set_font_size(9).set_font_color(Color::RGB(MUTED.rgb_u32())),
                };
                self.text(text, &f)?;
            }
            Block::Bullet { text, tone } => {
                let f = base(false).set_font_color(Color::RGB(if *tone == Tone::Muted { MUTED } else { BLACK }.rgb_u32()));
                self.text(&format!("• {text}"), &f)?;
            }
            Block::Kpis(ks) => {
                let hdr = base(true).set_font_color(Color::White).set_background_color(Color::RGB(ACCENT.rgb_u32()));
                self.ws.write_string_with_format(self.row, 0, t!("Indicator", "Indicador"), &hdr)?;
                self.ws.write_string_with_format(self.row, 1, t!("Value", "Valor"), &hdr.clone().set_align(FormatAlign::Right))?;
                self.row += 1;
                for k in ks {
                    self.ws.write_string_with_format(self.row, 0, &k.label, &base(false))?;
                    write_cell(&mut self.ws, self.row, 1, &k.value, Align::R, true)?;
                    self.width(0, k.label.chars().count());
                    self.width(1, k.value.display().chars().count() + 2);
                    self.row += 1;
                }
                self.row += 1;
            }
            Block::Table(t) => {
                let hdr = base(true).set_font_color(Color::White).set_background_color(Color::RGB(ACCENT.rgb_u32())).set_text_wrap();
                self.table_headers.push(self.row);
                for (i, h) in t.headers.iter().enumerate() {
                    let f = if t.aligns.get(i) == Some(&Align::R) { hdr.clone().set_align(FormatAlign::Right) } else { hdr.clone() };
                    self.ws.write_string_with_format(self.row, i as u16, h, &f)?;
                    self.width(i, h.chars().count().min(18));
                }
                self.row += 1;
                for (ri, row) in t.rows.iter().enumerate() {
                    let total = t.total_last_row && ri + 1 == t.rows.len();
                    for (i, c) in row.iter().enumerate().take(t.headers.len()) {
                        write_cell(&mut self.ws, self.row, i as u16, c, t.aligns.get(i).copied().unwrap_or(Align::L), total)?;
                        self.width(i, c.display().chars().count());
                    }
                    self.row += 1;
                }
                self.row += 1;
            }
            Block::LineChart(c) => {
                let ranges = charts.add_line(c)?;
                if ranges.is_empty() {
                    return Ok(());
                }
                let mut chart = Chart::new(if c.markers { ChartType::ScatterStraightWithMarkers } else { ChartType::ScatterStraight });
                chart.title().set_name(&c.title);
                for (name, color, (col, last)) in &ranges {
                    chart
                        .add_series()
                        .set_name(name.as_str())
                        .set_categories((data_sheet(), 2, *col, *last, *col))
                        .set_values((data_sheet(), 2, *col + 1, *last, *col + 1))
                        .set_format(ChartLine::new().set_color(Color::RGB(color.rgb_u32())).set_width(1.75));
                }
                chart.x_axis().set_num_format(t!("yyyy-mm", "mm/yyyy"));
                chart.y_axis().set_num_format(match c.fmt {
                    AxisFmt::Money => t!("€#,##0", "#,##0 \"€\""),
                    AxisFmt::Number => "0",
                    AxisFmt::Percent => t!("0.00\"%\"", "0.00\" %\""),
                });
                chart.legend().set_position(ChartLegendPosition::Bottom);
                chart.set_width(820).set_height(360);
                self.pending.push((chart, 20));
            }
            Block::StackedBar(parts) => {
                let rows: Vec<(String, Vec<f64>)> = parts.iter().map(|(n, v)| (n.clone(), vec![v.max(0.0)])).collect();
                let title = t!("Composition of net worth", "Composición del patrimonio");
                let (col, last) = charts.add_table(title, &[t!("Asset", "Activo"), t!("Value", "Valor")], &rows, "#,##0.00")?;
                let mut chart = Chart::new(ChartType::Pie);
                chart.title().set_name(title);
                let colors: Vec<Color> = (0..parts.len()).map(|i| Color::RGB(PALETTE[i % PALETTE.len()].rgb_u32())).collect();
                chart
                    .add_series()
                    .set_name(t!("Value", "Valor"))
                    .set_categories((data_sheet(), 2, col, last, col))
                    .set_values((data_sheet(), 2, col + 1, last, col + 1))
                    .set_point_colors(&colors)
                    .set_data_label(ChartDataLabel::new().show_percentage());
                chart.legend().set_position(ChartLegendPosition::Right);
                chart.set_width(620).set_height(300);
                self.pending.push((chart, 16));
            }
            Block::AllocBars(rows) => {
                let data: Vec<(String, Vec<f64>)> = rows.iter().map(|(n, a, t)| (n.clone(), vec![*a, *t])).collect();
                let title = t!("Current vs target allocation", "Reparto actual frente al objetivo");
                let (current, target) = (t!("Current", "Actual"), t!("Target", "Objetivo"));
                let (col, last) = charts.add_table(title, &[t!("Fund / plan", "Fondo / plan"), current, target], &data, "0.00%")?;
                let mut chart = Chart::new(ChartType::Bar);
                chart.title().set_name(title);
                for (k, (name, color)) in [(current, ACCENT), (target, C(0.70, 0.74, 0.78))].iter().enumerate() {
                    let vc = col + 1 + k as u16;
                    chart
                        .add_series()
                        .set_name(*name)
                        .set_categories((data_sheet(), 2, col, last, col))
                        .set_values((data_sheet(), 2, vc, last, vc))
                        .set_format(ChartSolidFill::new().set_color(Color::RGB(color.rgb_u32())));
                }
                chart.x_axis().set_num_format("0%");
                chart.legend().set_position(ChartLegendPosition::Bottom);
                chart.set_width(720).set_height((120 + rows.len() as u32 * 40).min(600));
                self.pending.push((chart, (8 + rows.len() as u32 * 2).min(30)));
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Worksheet> {
        if !self.pending.is_empty() {
            self.row += 1;
            self.ws.write_string_with_format(self.row, 0, t!("Charts", "Gráficos"), &base(true).set_font_size(11))?;
            self.row += 1;
        }
        for (chart, rows) in std::mem::take(&mut self.pending) {
            self.ws.insert_chart(self.row, 0, &chart)?;
            self.row += rows;
        }
        let widths = std::mem::take(&mut self.widths);
        for (i, w) in widths.iter().enumerate() {
            self.ws.set_column_width(i as u16, if i == 0 { w.max(14.0) } else { *w })?;
        }
        // freeze the header of a single-table sheet; otherwise keep the section title visible
        match self.table_headers.as_slice() {
            [h] => {
                self.ws.set_freeze_panes(h + 1, 0)?;
            }
            _ => {
                self.ws.set_freeze_panes(1, 0)?;
            }
        }
        let _ = &self.name;
        Ok(self.ws)
    }
}

pub fn to_workbook(r: &Report) -> Result<Workbook> {
    let mut wb = Workbook::new();
    let mut used = vec![summary_sheet().to_string(), data_sheet().to_string()];
    let mut charts = ChartData { ws: Worksheet::new(), col: 0 };
    charts.ws.set_name(data_sheet())?;

    // split the blocks into sections
    let mut sections: Vec<(String, Vec<&Block>)> = vec![];
    for b in &r.blocks {
        match b {
            Block::H2 { text, .. } => sections.push((text.clone(), vec![b])),
            _ => {
                if sections.is_empty() {
                    sections.push((String::new(), vec![]));
                }
                if let Some(s) = sections.last_mut() {
                    s.1.push(b);
                }
            }
        }
    }
    let names: Vec<String> =
        sections.iter().enumerate().map(|(i, (t, _))| if i == 0 { summary_sheet().into() } else { sheet_name(t, &mut used) }).collect();

    // Summary: title, contents, then the first section (KPIs and key points)
    let mut sum = SheetWriter::new(summary_sheet().into());
    sum.title(&r.title, 18.0)?;
    sum.text(&r.subtitle, &base(false).set_font_size(12))?;
    sum.text(
        &tf!("Generated on {} · prices at the latest available quote", "Generado el {} · precios a la última cotización disponible", r.generated),
        &base(false).set_font_color(Color::RGB(MUTED.rgb_u32())),
    )?;
    sum.row += 1;
    sum.ws.write_string_with_format(sum.row, 0, t!("Contents", "Índice"), &base(true).set_font_size(11))?;
    sum.row += 1;
    for (i, (t, _)) in sections.iter().enumerate().skip(1) {
        sum.ws.write_url_with_text(sum.row, 0, format!("internal:'{}'!A1", names[i]).as_str(), t.as_str())?;
        sum.row += 1;
    }
    sum.row += 1;
    let mut sheets = vec![];
    if let Some((_, blocks)) = sections.first() {
        for b in blocks {
            sum.block(b, &mut charts)?;
        }
    }
    sheets.push(sum.finish()?);
    for (i, (_, blocks)) in sections.iter().enumerate().skip(1) {
        let mut sw = SheetWriter::new(names[i].clone());
        for b in blocks {
            sw.block(b, &mut charts)?;
        }
        sheets.push(sw.finish()?);
    }
    for ws in sheets {
        wb.push_worksheet(ws);
    }
    wb.push_worksheet(charts.ws);
    Ok(wb)
}

pub fn render(r: &Report, path: &Path) -> Result<()> {
    let mut wb = to_workbook(r)?;
    wb.save(path).with_context(|| format!("error writing {}", path.display()))?;
    Ok(())
}
