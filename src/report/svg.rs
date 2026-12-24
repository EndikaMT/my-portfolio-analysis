//! SVG charts shared by the HTML renderer (inline) and the DOCX renderer (rasterised to PNG
//! with `resvg`). Text and grid colours use `currentColor`, so the HTML page can switch
//! them for dark mode with CSS while the PNG uses the root `color` attribute.

use super::model::*;
use crate::calc::{self, pct};
use anyhow::{Result, anyhow};
use chrono::NaiveDate;
use std::fmt::Write;

pub const WIDTH: f32 = 720.0;
const FONT: &str = "Liberation Sans, Arial, Helvetica, sans-serif";

/// Escapes text for XML/HTML content and attribute values.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

/// Rough text width in px (Liberation Sans averages ~0.53 em per character).
fn text_w(s: &str, size: f32) -> f32 {
    s.chars().count() as f32 * size * 0.53
}

fn open(w: f32, h: f32, label: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" role="img" aria-label="{}" color="#1a1f26" font-family="{FONT}">"##,
        esc(label)
    )
}

fn text(out: &mut String, x: f32, y: f32, size: f32, anchor: &str, extra: &str, s: &str) {
    let _ = write!(
        out,
        r#"<text x="{x:.1}" y="{y:.1}" font-size="{size}" text-anchor="{anchor}" fill="currentColor" {extra}>{}</text>"#,
        esc(s)
    );
}

/// Legend items laid out left to right with wrapping; returns the height used.
fn legend(out: &mut String, items: &[(String, C)], x0: f32, y0: f32, max_x: f32) -> f32 {
    let (mut x, mut y) = (x0, y0);
    for (name, color) in items {
        let w = 20.0 + text_w(name, 11.0) + 14.0;
        if x + w > max_x && x > x0 {
            x = x0;
            y += 17.0;
        }
        let _ = write!(out, r#"<rect x="{x:.1}" y="{:.1}" width="14" height="7" fill="{}"/>"#, y - 8.0, color.css());
        text(out, x + 19.0, y, 11.0, "start", "", name);
        x += w;
    }
    y - y0 + 17.0
}

/// Line chart with title, y gridlines and labels, date axis and legend.
pub fn line_chart(c: &LineChart) -> String {
    let w = WIDTH;
    let (left, right) = (70.0, 16.0);
    let top = if c.title.is_empty() { 10.0 } else { 30.0 };
    let ph = (c.height * 4.0).max(150.0);
    let pw = w - left - right;
    let all: Vec<(NaiveDate, f64)> = c.series.iter().flat_map(|s| s.points.iter().copied()).collect();
    // legend height estimate (same algorithm as `legend`)
    let items: Vec<(String, C)> = c.series.iter().map(|s| (s.name.clone(), s.color)).collect();
    let mut probe = String::new();
    let legend_h = legend(&mut probe, &items, left, 0.0, w - right);
    let h = top + ph + 28.0 + legend_h;
    let mut o = open(w, h, &c.title);
    if !c.title.is_empty() {
        let size = (14.0f32).min(w / (c.title.chars().count() as f32 * 0.53)).max(9.0);
        text(&mut o, 0.0, 18.0, size, "start", r#"font-weight="bold""#, &c.title);
    }
    if all.len() < 2 {
        o.push_str("</svg>");
        return o;
    }
    let dmin = all.iter().map(|p| p.0).min().unwrap_or_default();
    let dmax = all.iter().map(|p| p.0).max().unwrap_or_default();
    let (vmin, vmax) = y_range(all.iter().map(|p| p.1), c.fmt);
    let span_d = (dmax - dmin).num_days().max(1) as f64;
    let px = |d: NaiveDate| left + ((d - dmin).num_days() as f64 / span_d) as f32 * pw;
    let py = |v: f64| top + ph - ((v - vmin) / (vmax - vmin)) as f32 * ph;
    for i in 0..=4 {
        let v = vmin + (vmax - vmin) * i as f64 / 4.0;
        let y = py(v);
        let _ = write!(
            o,
            r#"<line x1="{left}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="currentColor" stroke-opacity="0.15" stroke-width="1"/>"#,
            left + pw
        );
        text(&mut o, left - 6.0, y + 4.0, 11.0, "end", r#"fill-opacity="0.7""#, &axis_label(v, c.fmt));
    }
    let _ = write!(
        o,
        r#"<line x1="{left}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="currentColor" stroke-opacity="0.45" stroke-width="1"/>"#,
        top + ph,
        left + pw,
        top + ph
    );
    for i in 0..=4 {
        let d = dmin + chrono::Duration::days((span_d * i as f64 / 4.0) as i64);
        let anchor = match i {
            0 => "start",
            4 => "end",
            _ => "middle",
        };
        text(&mut o, px(d), top + ph + 16.0, 11.0, anchor, r#"fill-opacity="0.7""#, &d.format(date_fmt(span_d)).to_string());
    }
    for s in &c.series {
        let pts: Vec<String> =
            calc::downsample(&s.points, 400).iter().map(|(d, v)| format!("{:.1},{:.1}", px(*d), py(*v))).collect();
        let _ = write!(
            o,
            r#"<polyline points="{}" fill="none" stroke="{}" stroke-width="2" stroke-linejoin="round"/>"#,
            pts.join(" "),
            s.color.css()
        );
        if c.markers {
            for (d, v) in &s.points {
                let _ = write!(o, r#"<circle cx="{:.1}" cy="{:.1}" r="3.5" fill="{}"/>"#, px(*d), py(*v), s.color.css());
            }
        }
    }
    legend(&mut o, &items, left, top + ph + 40.0, w - right);
    o.push_str("</svg>");
    o
}

/// Horizontal stacked bar with percentage labels and a legend.
pub fn stacked_bar(parts: &[(String, f64)]) -> String {
    let w = WIDTH;
    let total: f64 = parts.iter().map(|p| p.1.max(0.0)).sum();
    let items: Vec<(String, C)> = parts
        .iter()
        .enumerate()
        .map(|(i, (n, v))| (format!("{} ({})", n, pct(if total > 0.0 { v / total } else { 0.0 })), PALETTE[i % PALETTE.len()]))
        .collect();
    let mut probe = String::new();
    let lh = legend(&mut probe, &items, 0.0, 0.0, w);
    let h = 30.0 + 16.0 + lh;
    let mut o = open(w, h, t!("Composition of net worth", "Composición del patrimonio"));
    if total > 0.0 {
        let mut x = 0.0;
        for (i, (_, v)) in parts.iter().enumerate() {
            let bw = (v.max(0.0) / total) as f32 * w;
            let _ = write!(o, r#"<rect x="{x:.1}" y="0" width="{bw:.1}" height="28" fill="{}"/>"#, PALETTE[i % PALETTE.len()].css());
            if bw > 60.0 {
                let _ = write!(
                    o,
                    r##"<text x="{:.1}" y="19" font-size="12" font-weight="bold" fill="#ffffff">{}</text>"##,
                    x + 6.0,
                    esc(&pct(v / total))
                );
            }
            x += bw;
        }
    }
    legend(&mut o, &items, 0.0, 46.0, w);
    o.push_str("</svg>");
    o
}

/// Paired bars per fund: current weight vs target weight.
pub fn alloc_bars(rows: &[(String, f64, f64)]) -> String {
    let w = WIDTH;
    let label_w = 250.0;
    let bar_w = w - label_w - 130.0;
    let max = rows.iter().map(|r| r.1.max(r.2)).fold(0.0, f64::max).max(0.01);
    let grey = C(0.70, 0.74, 0.78);
    let row_h = 34.0;
    let h = rows.len() as f32 * row_h + 26.0;
    let mut o = open(w, h, t!("Current vs target allocation", "Reparto actual frente al objetivo"));
    for (i, (name, actual, target)) in rows.iter().enumerate() {
        let y = i as f32 * row_h;
        let mut n = name.clone();
        if text_w(&n, 12.0) > label_w - 10.0 {
            let max = ((label_w - 10.0) / (12.0 * 0.53)) as usize;
            n = format!("{}…", n.chars().take(max.saturating_sub(1)).collect::<String>().trim_end());
        }
        text(&mut o, 0.0, y + 18.0, 12.0, "start", "", &n);
        let _ = write!(
            o,
            r#"<rect x="{label_w}" y="{:.1}" width="{:.1}" height="11" fill="{}"/>"#,
            y + 3.0,
            (actual / max) as f32 * bar_w,
            ACCENT.css()
        );
        let _ = write!(
            o,
            r#"<rect x="{label_w}" y="{:.1}" width="{:.1}" height="11" fill="{}"/>"#,
            y + 16.0,
            (target / max) as f32 * bar_w,
            grey.css()
        );
        text(&mut o, label_w + bar_w + 8.0, y + 18.0, 11.0, "start", r#"fill-opacity="0.7""#, &format!("{} / {}", pct(*actual), pct(*target)));
    }
    let y = rows.len() as f32 * row_h + 12.0;
    legend(&mut o, &[(t!("Current", "Actual").into(), ACCENT), (t!("Target", "Objetivo").into(), grey)], label_w, y, w);
    o.push_str("</svg>");
    o
}

/// Rasterises an SVG to PNG at `scale` (white background), with the embedded fonts.
pub fn to_png(svg: &str, scale: f32) -> Result<(Vec<u8>, u32, u32)> {
    use resvg::{tiny_skia, usvg};
    let mut db = usvg::fontdb::Database::new();
    db.load_font_data(super::pdf::FONT_REGULAR.to_vec());
    db.load_font_data(super::pdf::FONT_BOLD.to_vec());
    let opt = usvg::Options { font_family: "Liberation Sans".into(), fontdb: std::sync::Arc::new(db), ..Default::default() };
    let tree = usvg::Tree::from_str(svg, &opt).map_err(|e| anyhow!("SVG: {e}"))?;
    let size = tree.size();
    let (w, h) = ((size.width() * scale).ceil() as u32, (size.height() * scale).ceil() as u32);
    let mut pix = tiny_skia::Pixmap::new(w.max(1), h.max(1)).ok_or_else(|| anyhow!("empty image"))?;
    pix.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pix.as_mut());
    let png = pix.encode_png().map_err(|e| anyhow!("PNG: {e}"))?;
    Ok((png, w, h))
}
