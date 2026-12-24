//! HTML renderer: one self-contained page (inline CSS and SVG charts, no external assets),
//! print-friendly and with a dark colour scheme.

use super::model::*;
use super::svg::{self, esc};
use anyhow::{Context, Result};
use std::fmt::Write;
use std::path::Path;

const CSS: &str = r#"
:root{--fg:#1a1f26;--muted:#6b7380;--accent:#0d7380;--bg:#ffffff;--card:#f0f5f7;--grid:#d9dee3;--stripe:#f6f9fa;--pos:#1a8c40;--neg:#c72929;--warn:#d98008;--head-fg:#ffffff}
@media (prefers-color-scheme: dark){:root{--fg:#e3e7ec;--muted:#9aa3ad;--accent:#3fb4c2;--bg:#14181d;--card:#1e252c;--grid:#333c45;--stripe:#1a2026;--pos:#4cc777;--neg:#f06a6a;--warn:#f0a43a;--head-fg:#0b1013}}
*{box-sizing:border-box}
html{background:var(--bg);color:var(--fg)}
body{margin:0;font:14px/1.5 "Liberation Sans",Arial,Helvetica,sans-serif}
header.top{background:var(--accent);color:var(--head-fg);padding:28px 40px 20px}
header.top h1{margin:0;font-size:30px}
header.top .sub{font-size:16px;opacity:.95}
header.top .gen{font-size:12px;opacity:.85;margin-top:4px}
main{max-width:1100px;margin:0 auto;padding:12px 40px 40px}
nav.toc{background:var(--card);border-left:4px solid var(--accent);padding:10px 18px;margin:18px 0}
nav.toc ul{margin:6px 0;padding-left:0;list-style:none;columns:2;column-gap:32px}
nav.toc li{margin:2px 0;break-inside:avoid}
nav.toc a{color:var(--accent);text-decoration:none}
nav.toc a:hover{text-decoration:underline}
h2{color:var(--accent);font-size:21px;border-bottom:2px solid var(--accent);padding-bottom:3px;margin:34px 0 12px}
h3{font-size:15px;margin:20px 0 6px}
p{margin:6px 0}
p.small{font-size:13px}
p.muted{color:var(--muted)}
p.note{color:var(--muted);font-size:12px}
ul.bullets{margin:6px 0;padding-left:0;list-style:none}
ul.bullets li{position:relative;padding-left:20px;margin:4px 0}
ul.bullets li::before{content:"•";position:absolute;left:4px;font-weight:bold;color:var(--tone,var(--accent))}
ul.bullets li.muted{color:var(--muted)}
.t-normal{--tone:var(--fg)}.t-muted{--tone:var(--muted)}.t-accent{--tone:var(--accent)}.t-pos{--tone:var(--pos)}.t-neg{--tone:var(--neg)}.t-warn{--tone:var(--warn)}
.kpis{display:grid;grid-template-columns:repeat(auto-fill,minmax(220px,1fr));gap:10px;margin:10px 0 14px}
.kpi{background:var(--card);border-left:4px solid var(--accent);padding:8px 12px}
.kpi .l{font-size:12px;color:var(--muted)}
.kpi .v{font-size:19px;font-weight:bold}
.kpi .v.pos,td.pos{color:var(--pos)}.kpi .v.neg,td.neg{color:var(--neg)}
.tw{overflow-x:auto;margin:8px 0 14px}
table{border-collapse:collapse;width:100%;font-size:13px}
th{background:var(--accent);color:var(--head-fg);text-align:left;padding:5px 7px;position:sticky;top:0;font-weight:bold}
td{padding:4px 7px;border-bottom:1px solid var(--grid)}
tbody tr:nth-child(even){background:var(--stripe)}
.r{text-align:right;font-variant-numeric:tabular-nums;white-space:nowrap}
tr.total td{font-weight:bold;border-top:2px solid var(--fg)}
figure{margin:10px 0 16px}
figure svg{width:100%;max-width:860px;height:auto;color:var(--fg);display:block}
footer{color:var(--muted);font-size:12px;border-top:1px solid var(--grid);margin-top:30px;padding-top:8px}
@media print{
 html,body{background:#fff;color:#000}
 header.top{-webkit-print-color-adjust:exact;print-color-adjust:exact}
 th,.kpi,tbody tr:nth-child(even){-webkit-print-color-adjust:exact;print-color-adjust:exact}
 main{max-width:none;padding:0 10mm}
 nav.toc{display:none}
 h2{break-after:avoid;page-break-after:avoid}
 h3{break-after:avoid}
 table,figure,.kpi{break-inside:avoid}
 th{position:static}
}
"#;

fn cell_td(c: &Cell, align: Align) -> String {
    let mut cls = vec![];
    if align == Align::R {
        cls.push("r");
    }
    match c.tone() {
        Tone::Positive => cls.push("pos"),
        Tone::Negative => cls.push("neg"),
        _ => {}
    }
    let class = if cls.is_empty() { String::new() } else { format!(r#" class="{}""#, cls.join(" ")) };
    format!("<td{class}>{}</td>", esc(&c.display()))
}

/// Renders the report as a single HTML document string.
pub fn to_html(r: &Report) -> String {
    let mut o = String::new();
    let _ = write!(
        o,
        "<!DOCTYPE html>\n<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta name=\"color-scheme\" content=\"light dark\">\n<title>{} — {} {}</title>\n<style>{CSS}</style>\n</head>\n<body>\n",
        crate::i18n::lang().code(),
        esc(&r.title),
        t!("Portfolio report", "Informe de cartera"),
        esc(&r.generated)
    );
    let _ = write!(
        o,
        "<header class=\"top\"><h1>{}</h1><div class=\"sub\">{}</div><div class=\"gen\">{}</div></header>\n<main>\n",
        esc(&r.title),
        esc(&r.subtitle),
        esc(&tf!("Generated on {} · prices at the latest available quote", "Generado el {} · precios a la última cotización disponible", r.generated))
    );
    let _ = write!(o, "<nav class=\"toc\"><strong>{}</strong><ul>", t!("Contents", "Índice"));
    for (id, text) in r.sections() {
        let _ = write!(o, "<li><a href=\"#{}\">{}</a></li>", esc(&id), esc(&text));
    }
    o.push_str("</ul></nav>\n");

    let mut in_list = false;
    for b in &r.blocks {
        let is_bullet = matches!(b, Block::Bullet { .. });
        if in_list && !is_bullet {
            o.push_str("</ul>\n");
            in_list = false;
        }
        match b {
            Block::H2 { id, text } => {
                let _ = writeln!(o, "<h2 id=\"{}\">{}</h2>", esc(id), esc(text));
            }
            Block::H3(t) => {
                let _ = writeln!(o, "<h3>{}</h3>", esc(t));
            }
            Block::Para { text, style } => {
                let cls = match style {
                    ParaStyle::Body => "",
                    ParaStyle::Small => " class=\"small\"",
                    ParaStyle::Muted => " class=\"muted\"",
                    ParaStyle::Note => " class=\"note\"",
                };
                for line in text.split('\n') {
                    let _ = writeln!(o, "<p{cls}>{}</p>", esc(line));
                }
            }
            Block::Bullet { text, tone } => {
                if !in_list {
                    o.push_str("<ul class=\"bullets\">\n");
                    in_list = true;
                }
                let muted = if *tone == Tone::Muted { " muted" } else { "" };
                let _ = writeln!(o, "<li class=\"t-{}{muted}\">{}</li>", tone.class(), esc(text));
            }
            Block::Kpis(ks) => {
                o.push_str("<div class=\"kpis\">");
                for k in ks {
                    let cls = match k.tone {
                        Tone::Positive => " pos",
                        Tone::Negative => " neg",
                        _ => "",
                    };
                    let _ = write!(
                        o,
                        "<div class=\"kpi\"><div class=\"l\">{}</div><div class=\"v{cls}\">{}</div></div>",
                        esc(&k.label),
                        esc(&k.value.display())
                    );
                }
                o.push_str("</div>\n");
            }
            Block::Table(t) => {
                match &t.title {
                    Some(title) => {
                        let _ = write!(o, "<div class=\"tw\"><table aria-label=\"{}\">", esc(title));
                    }
                    None => o.push_str("<div class=\"tw\"><table>"),
                }
                o.push_str("<thead><tr>");
                for (i, h) in t.headers.iter().enumerate() {
                    let cls = if t.aligns.get(i) == Some(&Align::R) { " class=\"r\"" } else { "" };
                    let _ = write!(o, "<th{cls}>{}</th>", esc(h));
                }
                o.push_str("</tr></thead><tbody>");
                for (ri, row) in t.rows.iter().enumerate() {
                    let total = t.total_last_row && ri + 1 == t.rows.len();
                    o.push_str(if total { "<tr class=\"total\">" } else { "<tr>" });
                    for (i, c) in row.iter().enumerate() {
                        o.push_str(&cell_td(c, t.aligns.get(i).copied().unwrap_or(Align::L)));
                    }
                    o.push_str("</tr>");
                }
                o.push_str("</tbody></table></div>\n");
            }
            Block::LineChart(c) => {
                let _ = writeln!(o, "<figure>{}</figure>", svg::line_chart(c));
            }
            Block::StackedBar(p) => {
                let _ = writeln!(o, "<figure>{}</figure>", svg::stacked_bar(p));
            }
            Block::AllocBars(rows) => {
                let _ = writeln!(o, "<figure>{}</figure>", svg::alloc_bars(rows));
            }
        }
    }
    if in_list {
        o.push_str("</ul>\n");
    }
    let _ = write!(
        o,
        "<footer>{} · {} · {}</footer>\n</main>\n</body>\n</html>\n",
        esc(&r.title),
        t!("Portfolio report", "Informe de cartera"),
        esc(&r.generated)
    );
    // no-break spaces before "%" and "€" in the body (not in the CSS)
    match o.find("</style>") {
        Some(i) => format!("{}{}", &o[..i], keep_units(&o[i..])),
        None => o,
    }
}

pub fn render(r: &Report, path: &Path) -> Result<()> {
    std::fs::write(path, to_html(r)).with_context(|| format!("could not write {}", path.display()))
}
