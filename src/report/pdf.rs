//! PDF renderer: lays the report blocks out with `printpdf` (vector output, no system
//! dependencies) and the embedded Liberation Sans font (`assets/fonts`, SIL OFL 1.1
//! licence), which covers accented characters and the € sign.

use super::model::*;
use crate::calc::{self, pct};
use anyhow::{Context, Result};
use chrono::NaiveDate;
use printpdf::*;
use std::io::{BufWriter, Cursor};
use std::path::Path;

pub(super) const FONT_REGULAR: &[u8] = include_bytes!("../../assets/fonts/LiberationSans-Regular.ttf");
pub(super) const FONT_BOLD: &[u8] = include_bytes!("../../assets/fonts/LiberationSans-Bold.ttf");

const PAGE_W: f32 = 210.0;
const PAGE_H: f32 = 297.0;
const MARGIN: f32 = 15.0;
const CONTENT_W: f32 = PAGE_W - 2.0 * MARGIN;
const FOOTER_SPACE: f32 = 14.0;

impl C {
    fn pdf(self) -> Color {
        Color::Rgb(Rgb::new(self.0, self.1, self.2, None))
    }
}

// -------------------------------------------------------------------- layout
struct Doc {
    doc: PdfDocumentReference,
    layer: PdfLayerReference,
    regular: IndirectFontRef,
    bold: IndirectFontRef,
    face_r: ttf_parser::Face<'static>,
    face_b: ttf_parser::Face<'static>,
    /// vertical cursor measured from the top (mm)
    y: f32,
    page_no: usize,
    date_txt: String,
    /// Layer of every page, so the footers ("Page x of y") are drawn once the total is known
    pages: Vec<PdfLayerReference>,
}

impl Doc {
    fn new(title: &str, date_txt: &str) -> Result<Self> {
        let (doc, page, layer) = PdfDocument::new(title, Mm(PAGE_W), Mm(PAGE_H), "Content");
        let regular = doc.add_external_font(Cursor::new(FONT_REGULAR)).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let bold = doc.add_external_font(Cursor::new(FONT_BOLD)).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let layer = doc.get_page(page).get_layer(layer);
        let d = Doc {
            doc,
            pages: vec![layer.clone()],
            layer,
            regular,
            bold,
            face_r: ttf_parser::Face::parse(FONT_REGULAR, 0)?,
            face_b: ttf_parser::Face::parse(FONT_BOLD, 0)?,
            y: MARGIN,
            page_no: 1,
            date_txt: date_txt.to_string(),
        };
        Ok(d)
    }

    fn new_page(&mut self) {
        let (p, l) = self.doc.add_page(Mm(PAGE_W), Mm(PAGE_H), "Content");
        self.layer = self.doc.get_page(p).get_layer(l);
        self.pages.push(self.layer.clone());
        self.page_no += 1;
        self.y = MARGIN;
    }

    /// Starts a new page if `h` mm do not fit.
    fn ensure(&mut self, h: f32) {
        if self.y + h > PAGE_H - FOOTER_SPACE {
            self.new_page();
        }
    }

    /// Draws the footer of every page ("Page x of y").
    fn footers(&mut self) {
        let total = self.pages.len();
        let left = format!("{} · {} · {}", crate::APP_NAME, t!("Portfolio report", "Informe de cartera"), self.date_txt);
        for (i, layer) in std::mem::take(&mut self.pages).into_iter().enumerate() {
            self.layer = layer;
            let y = PAGE_H - 8.0;
            self.line(MARGIN, y - 3.5, PAGE_W - MARGIN, y - 3.5, GRID, 0.3);
            self.text_at(&left, MARGIN, y, 7.0, false, MUTED);
            let n = i + 1;
            self.text_right(&tf!("Page {n} of {total}", "Página {n} de {total}"), PAGE_W - MARGIN, y, 7.0, false, MUTED);
        }
    }

    fn width(&self, s: &str, size: f32, bold: bool) -> f32 {
        let face = if bold { &self.face_b } else { &self.face_r };
        let upem = face.units_per_em() as f32;
        let units: f32 = s
            .chars()
            .map(|c| face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)).map(|a| a as f32).unwrap_or(upem * 0.5))
            .sum();
        units / upem * size * 0.352_778
    }

    /// Text with its baseline at `y` (measured from the top).
    fn text_at(&self, s: &str, x: f32, y: f32, size: f32, bold: bool, color: C) {
        self.layer.set_fill_color(color.pdf());
        let font = if bold { &self.bold } else { &self.regular };
        self.layer.use_text(s, size, Mm(x), Mm(PAGE_H - y), font);
    }

    fn text_right(&self, s: &str, x_right: f32, y: f32, size: f32, bold: bool, color: C) {
        let w = self.width(s, size, bold);
        self.text_at(s, x_right - w, y, size, bold, color);
    }

    fn fit(&self, s: &str, max_w: f32, size: f32, bold: bool) -> String {
        if self.width(s, size, bold) <= max_w {
            return s.to_string();
        }
        let mut out: String = s.to_string();
        while !out.is_empty() && self.width(&format!("{out}…"), size, bold) > max_w {
            out.pop();
        }
        format!("{}…", out.trim_end())
    }

    fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: C, thick: f32) {
        self.polyline(&[(x1, y1), (x2, y2)], color, thick);
    }

    fn polyline(&self, pts: &[(f32, f32)], color: C, thick: f32) {
        if pts.len() < 2 {
            return;
        }
        self.layer.set_outline_color(color.pdf());
        self.layer.set_outline_thickness(thick);
        self.layer.add_line(Line {
            points: pts.iter().map(|(x, y)| (Point::new(Mm(*x), Mm(PAGE_H - *y)), false)).collect(),
            is_closed: false,
        });
    }

    /// Filled rectangle; (x, y) is the top-left corner.
    fn rect(&self, x: f32, y: f32, w: f32, h: f32, color: C) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.layer.set_fill_color(color.pdf());
        self.layer
            .add_rect(Rect::new(Mm(x), Mm(PAGE_H - y - h), Mm(x + w), Mm(PAGE_H - y)).with_mode(path::PaintMode::Fill));
    }

    // ---- high-level blocks
    fn h2(&mut self, s: &str) {
        self.ensure(30.0);
        self.y += 6.0;
        self.text_at(s, MARGIN, self.y, 12.5, true, ACCENT);
        self.y += 2.0;
        self.line(MARGIN, self.y, PAGE_W - MARGIN, self.y, ACCENT, 0.6);
        self.y += 4.0;
    }

    fn h3(&mut self, s: &str) {
        self.ensure(16.0);
        self.y += 3.0;
        self.text_at(s, MARGIN, self.y, 10.0, true, BLACK);
        self.y += 3.0;
    }

    fn wrap(&self, s: &str, max_w: f32, size: f32, bold: bool) -> Vec<String> {
        let mut lines = vec![];
        for para in s.split('\n') {
            let mut cur = String::new();
            // keep "12,34 %" and "1.234,56 €" (Spanish formats) on one line
            let mut words: Vec<String> = vec![];
            for w in para.split_whitespace() {
                match words.last_mut() {
                    Some(prev) if w.starts_with(['%', '€']) && !w.chars().nth(1).is_some_and(|c| c.is_ascii_digit()) => {
                        prev.push(' ');
                        prev.push_str(w);
                    }
                    _ => words.push(w.to_string()),
                }
            }
            for word in &words {
                let word = word.as_str();
                let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if self.width(&cand, size, bold) > max_w && !cur.is_empty() {
                    lines.push(std::mem::take(&mut cur));
                    cur = word.to_string();
                } else {
                    cur = cand;
                }
            }
            lines.push(cur);
        }
        lines
    }

    fn para(&mut self, s: &str, size: f32, color: C) {
        let lh = size * 0.47;
        for l in self.wrap(s, CONTENT_W, size, false) {
            self.ensure(lh + 1.0);
            self.y += lh;
            self.text_at(&l, MARGIN, self.y, size, false, color);
        }
        self.y += 1.5;
    }

    fn bullet(&mut self, s: &str, color: C) {
        let size = 9.0;
        let lh = size * 0.47;
        let lines = self.wrap(s, CONTENT_W - 5.0, size, false);
        self.ensure(lh * lines.len().min(3) as f32 + 1.0);
        for (i, l) in lines.iter().enumerate() {
            self.ensure(lh + 1.0);
            self.y += lh;
            if i == 0 {
                self.text_at("•", MARGIN + 1.0, self.y, size, true, color);
            }
            self.text_at(l, MARGIN + 5.0, self.y, size, false, BLACK);
        }
        self.y += 1.2;
    }

    /// KPI cards (4 per row).
    fn kpis(&mut self, items: &[Kpi]) {
        let per_row = 4;
        let gap = 3.0;
        let w = (CONTENT_W - gap * (per_row as f32 - 1.0)) / per_row as f32;
        let h = 15.0;
        for chunk in items.chunks(per_row) {
            self.ensure(h + gap);
            for (i, k) in chunk.iter().enumerate() {
                let (label, value) = (&k.label, k.value.display());
                let x = MARGIN + i as f32 * (w + gap);
                self.rect(x, self.y, w, h, LIGHT);
                self.rect(x, self.y, 1.0, h, ACCENT);
                self.text_at(&self.fit(label, w - 5.0, 7.5, false), x + 3.0, self.y + 5.0, 7.5, false, MUTED);
                let vs = self.fit(&value, w - 5.0, 11.0, true);
                self.text_at(&vs, x + 3.0, self.y + 11.5, 11.0, true, k.tone.color());
            }
            self.y += h + gap;
        }
        self.y += 1.0;
    }

    /// Table with a header row; `widths` are proportions (scaled to the usable width).
    /// Signed cells are green/red; the total row (if any) is bold with a rule above it.
    fn table(&mut self, t: &Table) {
        let (headers, rows, widths, aligns) = (&t.headers, &t.rows, &t.widths, &t.aligns);
        let total: f32 = widths.iter().sum();
        let ws: Vec<f32> = widths.iter().map(|w| w / total * CONTENT_W).collect();
        let size = 7.8;
        let rh = 5.4;
        let header = |d: &mut Doc| {
            d.rect(MARGIN, d.y, CONTENT_W, rh + 0.6, ACCENT);
            let mut x = MARGIN;
            for (i, h) in headers.iter().enumerate() {
                let t = d.fit(h, ws[i] - 2.4, size, true);
                if aligns[i] == Align::R {
                    d.text_right(&t, x + ws[i] - 1.2, d.y + 4.0, size, true, WHITE);
                } else {
                    d.text_at(&t, x + 1.2, d.y + 4.0, size, true, WHITE);
                }
                x += ws[i];
            }
            d.y += rh + 0.6;
        };
        self.ensure(rh * 3.0);
        header(self);
        for (ri, row) in rows.iter().enumerate() {
            if self.y + rh > PAGE_H - FOOTER_SPACE {
                self.new_page();
                header(self);
            }
            let is_total = t.total_last_row && ri + 1 == rows.len();
            if ri % 2 == 1 {
                self.rect(MARGIN, self.y, CONTENT_W, rh, LIGHT);
            }
            if is_total {
                self.line(MARGIN, self.y, PAGE_W - MARGIN, self.y, BLACK, 0.4);
            }
            let mut x = MARGIN;
            for (i, cell) in row.iter().enumerate().take(ws.len()) {
                let color = cell.tone().color();
                let t = self.fit(&cell.display(), ws[i] - 2.4, size, is_total);
                if aligns[i] == Align::R {
                    self.text_right(&t, x + ws[i] - 1.2, self.y + 3.8, size, is_total, color);
                } else {
                    self.text_at(&t, x + 1.2, self.y + 3.8, size, is_total, color);
                }
                x += ws[i];
            }
            self.y += rh;
        }
        self.y += 3.0;
    }

    /// Line chart. Each series is (name, colour, points (date, value)).
    fn line_chart(&mut self, c: &LineChart) {
        let (title, series, h) = (c.title.as_str(), &c.series, c.height);
        let all: Vec<&(NaiveDate, f64)> = series.iter().flat_map(|s| s.points.iter()).collect();
        if all.len() < 2 {
            return;
        }
        self.ensure(h + 18.0);
        if !title.is_empty() {
            self.text_at(title, MARGIN, self.y + 3.5, 9.0, true, BLACK);
            self.y += 6.0;
        }
        let x0 = MARGIN + 20.0;
        let w = CONTENT_W - 22.0;
        let top = self.y;
        let dmin = all.iter().map(|p| p.0).min().unwrap();
        let dmax = all.iter().map(|p| p.0).max().unwrap();
        let (vmin, vmax) = y_range(all.iter().map(|p| p.1), c.fmt);
        let span_d = (dmax - dmin).num_days().max(1) as f64;
        let px = |d: NaiveDate| x0 + ((d - dmin).num_days() as f64 / span_d) as f32 * w;
        let py = |v: f64| top + h - ((v - vmin) / (vmax - vmin)) as f32 * h;
        for i in 0..=4 {
            let v = vmin + (vmax - vmin) * i as f64 / 4.0;
            let y = py(v);
            self.line(x0, y, x0 + w, y, GRID, 0.25);
            let lbl = axis_label(v, c.fmt);
            self.text_right(&lbl, x0 - 1.5, y + 1.0, 6.5, false, MUTED);
        }
        for i in 0..=4 {
            let d = dmin + chrono::Duration::days((span_d * i as f64 / 4.0) as i64);
            let x = px(d);
            let lbl = d.format(date_fmt(span_d)).to_string();
            let lw = self.width(&lbl, 6.5, false);
            self.text_at(&lbl, (x - lw / 2.0).clamp(x0 - 2.0, x0 + w - lw), top + h + 4.0, 6.5, false, MUTED);
        }
        for s in series {
            let pts: Vec<(f32, f32)> = calc::downsample(&s.points, 400).iter().map(|(d, v)| (px(*d), py(*v))).collect();
            self.polyline(&pts, s.color, 0.7);
            if c.markers {
                for (x, y) in &pts {
                    self.rect(x - 0.8, y - 0.8, 1.6, 1.6, s.color);
                }
            }
        }
        self.y = top + h + 8.5;
        let mut x = x0;
        for Series { name, color, .. } in series {
            let lw = 9.0 + self.width(name, 7.0, false);
            if x + lw > PAGE_W - MARGIN {
                x = x0;
                self.y += 4.0;
            }
            self.rect(x, self.y - 2.2, 4.0, 2.0, *color);
            self.text_at(name, x + 5.0, self.y, 7.0, false, BLACK);
            x += lw;
        }
        self.y += 5.0;
    }

    /// Horizontal stacked bar with a legend.
    fn stacked_bar(&mut self, parts: &[(String, f64)]) {
        let total: f64 = parts.iter().map(|p| p.1.max(0.0)).sum();
        if total <= 0.0 {
            return;
        }
        self.ensure(20.0);
        let h = 7.0;
        let mut x = MARGIN;
        for (i, (_, v)) in parts.iter().enumerate() {
            let w = (v.max(0.0) / total) as f32 * CONTENT_W;
            self.rect(x, self.y, w, h, PALETTE[i % PALETTE.len()]);
            if w > 16.0 {
                self.text_at(&pct(v / total), x + 1.5, self.y + 4.8, 7.0, true, WHITE);
            }
            x += w;
        }
        self.y += h + 4.5;
        let mut x = MARGIN;
        for (i, (name, v)) in parts.iter().enumerate() {
            let label = format!("{} ({})", name, pct(v / total));
            let lw = self.width(&label, 7.0, false) + 9.0;
            if x + lw > PAGE_W - MARGIN {
                x = MARGIN;
                self.y += 4.0;
            }
            self.rect(x, self.y - 2.2, 4.0, 2.0, PALETTE[i % PALETTE.len()]);
            self.text_at(&label, x + 5.0, self.y, 7.0, false, BLACK);
            x += lw;
        }
        self.y += 5.0;
    }

    /// Paired bars: current weight vs target.
    fn alloc_bars(&mut self, rows: &[(String, f64, f64)]) {
        let label_w = 62.0;
        let bar_w = CONTENT_W - label_w - 32.0;
        let max = rows.iter().map(|r| r.1.max(r.2)).fold(0.0, f64::max).max(0.01);
        let grey = C(0.70, 0.74, 0.78);
        for (name, actual, target) in rows {
            self.ensure(10.0);
            self.text_at(&self.fit(name, label_w - 2.0, 7.5, false), MARGIN, self.y + 4.5, 7.5, false, BLACK);
            let x = MARGIN + label_w;
            self.rect(x, self.y + 0.5, (actual / max) as f32 * bar_w, 3.0, ACCENT);
            self.rect(x, self.y + 4.0, (target / max) as f32 * bar_w, 3.0, grey);
            self.text_at(&format!("{} / {}", pct(*actual), pct(*target)), x + bar_w + 2.0, self.y + 4.5, 7.0, false, MUTED);
            self.y += 9.0;
        }
        self.rect(MARGIN + label_w, self.y, 4.0, 2.0, ACCENT);
        let current = t!("Current", "Actual");
        self.text_at(current, MARGIN + label_w + 5.0, self.y + 2.0, 7.0, false, BLACK);
        let x2 = MARGIN + label_w + 22.0f32.max(self.width(current, 7.0, false) + 10.0);
        self.rect(x2, self.y, 4.0, 2.0, grey);
        self.text_at(t!("Target", "Objetivo"), x2 + 5.0, self.y + 2.0, 7.0, false, BLACK);
        self.y += 7.0;
    }

    fn save(mut self, path: &Path) -> Result<()> {
        self.footers();
        let f = std::fs::File::create(path).with_context(|| format!("could not create {}", path.display()))?;
        self.doc.save(&mut BufWriter::new(f)).map_err(|e| anyhow::anyhow!("error writing the PDF: {e:?}"))?;
        Ok(())
    }
}

/// Writes the report as a PDF.
pub fn render(r: &Report, path: &Path) -> Result<()> {
    let mut d = Doc::new(&format!("{} - {}", r.title, t!("Portfolio report", "Informe de cartera")), &r.generated)?;
    // header band
    d.rect(0.0, 0.0, PAGE_W, 34.0, ACCENT);
    d.text_at(&r.title, MARGIN, 16.0, 22.0, true, WHITE);
    d.text_at(&r.subtitle, MARGIN, 24.0, 11.0, false, C(0.9, 0.97, 1.0));
    let sub = tf!("Generated on {} · prices at the latest available quote", "Generado el {} · precios a la última cotización disponible", r.generated);
    d.text_at(&sub, MARGIN, 30.0, 8.0, false, C(0.85, 0.93, 0.96));
    d.y = 38.0;
    let mut after_para = false;
    for b in &r.blocks {
        match b {
            Block::H2 { text, .. } => d.h2(text),
            Block::H3(t) => {
                if after_para {
                    d.y += 2.0;
                }
                d.h3(t)
            }
            Block::Para { text, style } => {
                let (size, color) = match style {
                    ParaStyle::Body => (8.5, BLACK),
                    ParaStyle::Small => (8.0, BLACK),
                    ParaStyle::Muted => (9.0, MUTED),
                    ParaStyle::Note => (7.5, MUTED),
                };
                d.para(text, size, color)
            }
            Block::Bullet { text, tone } => d.bullet(text, tone.color()),
            Block::Kpis(k) => d.kpis(k),
            Block::Table(t) => d.table(t),
            Block::LineChart(c) => d.line_chart(c),
            Block::StackedBar(p) => d.stacked_bar(p),
            Block::AllocBars(rows) => d.alloc_bars(rows),
        }
        after_para = matches!(b, Block::Para { .. });
    }
    d.save(path)
}
