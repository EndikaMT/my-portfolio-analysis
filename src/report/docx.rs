//! Word (DOCX) renderer built with `docx-rs`: A4 pages, heading styles (so Word's
//! navigation pane works), KPI grid, shaded-header tables and charts as PNG images.

use super::model::*;
use super::model::{Align, Block, Cell, Kpi, ParaStyle, Report, Table, Tone};
use super::svg;
use anyhow::{Context, Result};
use docx_rs::*;
use std::path::Path;

const FONT: &str = "Arial";
/// A4 in twentieths of a point
const PAGE_W: u32 = 11906;
const PAGE_H: u32 = 16838;
/// 15 mm margins
const MARGIN: i32 = 850;
const CONTENT_DXA: usize = (PAGE_W as usize) - 2 * (MARGIN as usize);
/// Content width in EMU (180 mm)
const CONTENT_EMU: u32 = 6_480_000;
const BULLETS: usize = 1;

fn heading_style(id: &str, name: &str, size: usize, color: &str, level: usize, before: u32) -> Style {
    Style::new(id, StyleType::Paragraph)
        .name(name)
        .based_on("Normal")
        .next("Normal")
        .q_format(true)
        .size(size)
        .bold()
        .color(color)
        .outline_lvl(level)
        .line_spacing(LineSpacing::new().before(before).after(100))
}

fn run(text: &str) -> Run {
    Run::new().add_text(keep_units(text))
}

fn cell_para(c: &Cell, align: Align, bold: bool) -> Paragraph {
    let mut r = run(&c.display()).size(16);
    if bold {
        r = r.bold();
    }
    let tone = c.tone();
    if tone != Tone::Normal {
        r = r.color(tone.color().hex());
    }
    let p = Paragraph::new().add_run(r).line_spacing(LineSpacing::new().before(0).after(0));
    if align == Align::R { p.align(AlignmentType::Right) } else { p }
}

fn table(t: &Table) -> docx_rs::Table {
    let total: f32 = t.widths.iter().sum::<f32>().max(1.0);
    let grid: Vec<usize> = t.widths.iter().map(|w| (w / total * CONTENT_DXA as f32) as usize).collect();
    let mut rows = vec![];
    let head: Vec<TableCell> = t
        .headers
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let mut p = Paragraph::new()
                .add_run(run(h).bold().size(16).color(WHITE.hex()))
                .line_spacing(LineSpacing::new().before(0).after(0));
            if t.aligns.get(i) == Some(&Align::R) {
                p = p.align(AlignmentType::Right);
            }
            TableCell::new()
                .add_paragraph(p)
                .shading(Shading::new().shd_type(ShdType::Clear).fill(ACCENT.hex()))
                .width(grid[i], WidthType::Dxa)
        })
        .collect();
    rows.push(TableRow::new(head).cant_split());
    for (ri, row) in t.rows.iter().enumerate() {
        let is_total = t.total_last_row && ri + 1 == t.rows.len();
        let cells: Vec<TableCell> = (0..t.headers.len())
            .map(|i| {
                let c = row.get(i).cloned().unwrap_or(Cell::Empty);
                let mut tc = TableCell::new()
                    .add_paragraph(cell_para(&c, t.aligns.get(i).copied().unwrap_or(Align::L), is_total))
                    .width(grid[i], WidthType::Dxa);
                if ri % 2 == 1 {
                    tc = tc.shading(Shading::new().shd_type(ShdType::Clear).fill(LIGHT.hex()));
                }
                tc
            })
            .collect();
        rows.push(TableRow::new(cells).cant_split());
    }
    docx_rs::Table::new(rows)
        .set_grid(grid)
        .width(CONTENT_DXA, WidthType::Dxa)
        .layout(TableLayoutType::Fixed)
        .margins(TableCellMargins::new().margin(30, 80, 30, 80))
        .set_borders(
            TableBorders::new()
                .set(TableBorder::new(TableBorderPosition::Top).color(GRID.hex()).size(4))
                .set(TableBorder::new(TableBorderPosition::Bottom).color(GRID.hex()).size(4))
                .set(TableBorder::new(TableBorderPosition::Left).color(GRID.hex()).size(4))
                .set(TableBorder::new(TableBorderPosition::Right).color(GRID.hex()).size(4))
                .set(TableBorder::new(TableBorderPosition::InsideH).color(GRID.hex()).size(4))
                .set(TableBorder::new(TableBorderPosition::InsideV).color(GRID.hex()).size(4)),
        )
}

fn kpi_table(ks: &[Kpi]) -> docx_rs::Table {
    let per_row = 4;
    let w = CONTENT_DXA / per_row;
    let rows: Vec<TableRow> = ks
        .chunks(per_row)
        .map(|chunk| {
            let mut cells: Vec<TableCell> = chunk
                .iter()
                .map(|k| {
                    TableCell::new()
                        .add_paragraph(
                            Paragraph::new()
                                .add_run(run(&k.label).size(15).color(MUTED.hex()))
                                .line_spacing(LineSpacing::new().before(40).after(0)),
                        )
                        .add_paragraph(
                            Paragraph::new()
                                .add_run(run(&k.value.display()).size(22).bold().color(k.tone.color().hex()))
                                .line_spacing(LineSpacing::new().before(0).after(60)),
                        )
                        .shading(Shading::new().shd_type(ShdType::Clear).fill(LIGHT.hex()))
                        .set_border(TableCellBorder::new(TableCellBorderPosition::Left).color(ACCENT.hex()).size(24))
                        .width(w, WidthType::Dxa)
                })
                .collect();
            while cells.len() < per_row {
                cells.push(TableCell::new().add_paragraph(Paragraph::new()).width(w, WidthType::Dxa));
            }
            TableRow::new(cells).cant_split()
        })
        .collect();
    let white = |p| TableBorder::new(p).color("FFFFFF").size(24);
    docx_rs::Table::new(rows)
        .set_grid(vec![w; per_row])
        .width(CONTENT_DXA, WidthType::Dxa)
        .layout(TableLayoutType::Fixed)
        .margins(TableCellMargins::new().margin(20, 100, 20, 120))
        .set_borders(
            TableBorders::new()
                .set(white(TableBorderPosition::Top))
                .set(white(TableBorderPosition::Bottom))
                .set(white(TableBorderPosition::Left))
                .set(white(TableBorderPosition::Right))
                .set(white(TableBorderPosition::InsideH))
                .set(white(TableBorderPosition::InsideV)),
        )
}

fn image(svg_text: &str) -> Result<Paragraph> {
    let (png, w, h) = svg::to_png(svg_text, 2.0)?;
    let emu_h = (CONTENT_EMU as f64 * h as f64 / w.max(1) as f64) as u32;
    let pic = Pic::new_with_dimensions(png, w, h).size(CONTENT_EMU, emu_h);
    Ok(Paragraph::new().add_run(Run::new().add_image(pic)).line_spacing(LineSpacing::new().before(60).after(120)))
}

fn spacer() -> Paragraph {
    Paragraph::new().line_spacing(LineSpacing::new().before(0).after(0)).size(8)
}

pub fn to_docx(r: &Report) -> Result<Docx> {
    let fonts = RunFonts::new().ascii(FONT).hi_ansi(FONT).cs(FONT).east_asia(FONT);
    let footer = Footer::new().add_paragraph(
        Paragraph::new()
            .add_run(
                run(&format!("{} · {} · {} · {} ", r.title, t!("Portfolio report", "Informe de cartera"), r.generated, t!("Page", "Página")))
                    .size(14)
                    .color(MUTED.hex()),
            )
            .add_page_num(PageNum::new())
            .add_run(run(t!(" of ", " de ")).size(14).color(MUTED.hex()))
            .add_num_pages(NumPages::new())
            .size(14)
            .color(MUTED.hex())
            .align(AlignmentType::Right),
    );
    let mut doc = Docx::new()
        .page_size(PAGE_W, PAGE_H)
        .page_margin(PageMargin::new().top(MARGIN).bottom(MARGIN).left(MARGIN).right(MARGIN).header(400).footer(400))
        .default_fonts(fonts)
        .default_size(18)
        .add_style(
            Style::new("Title", StyleType::Paragraph)
                .name("Title")
                .based_on("Normal")
                .next("Normal")
                .q_format(true)
                .size(48)
                .bold()
                .color(ACCENT.hex()),
        )
        .add_style(Style::new("Subtitle", StyleType::Paragraph).name("Subtitle").based_on("Normal").q_format(true).size(24).color(MUTED.hex()))
        .add_style(heading_style("Heading1", "heading 1", 26, &ACCENT.hex(), 0, 360))
        .add_style(heading_style("Heading2", "heading 2", 21, &BLACK.hex(), 1, 200))
        .add_abstract_numbering(
            AbstractNumbering::new(BULLETS).add_level(
                Level::new(0, Start::new(1), NumberFormat::new("bullet"), LevelText::new("•"), LevelJc::new("left"))
                    .indent(Some(360), Some(SpecialIndentType::Hanging(260)), None, None),
            ),
        )
        .add_numbering(Numbering::new(BULLETS, BULLETS))
        .footer(footer)
        .created_at(&chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string());

    doc = doc
        .add_paragraph(Paragraph::new().style("Title").add_run(run(&r.title)))
        .add_paragraph(Paragraph::new().style("Subtitle").add_run(run(&r.subtitle)))
        .add_paragraph(
            Paragraph::new()
                .add_run(
                    run(&tf!("Generated on {} · prices at the latest available quote", "Generado el {} · precios a la última cotización disponible", r.generated))
                        .size(16)
                        .color(MUTED.hex()),
                ),
        );

    let mut bm = 0usize;
    for b in &r.blocks {
        match b {
            Block::H2 { id, text } => {
                bm += 1;
                doc = doc.add_paragraph(
                    Paragraph::new().style("Heading1").add_bookmark_start(bm, id.clone()).add_run(run(text)).add_bookmark_end(bm).keep_next(true),
                );
            }
            Block::H3(t) => doc = doc.add_paragraph(Paragraph::new().style("Heading2").add_run(run(t)).keep_next(true)),
            Block::Para { text, style } => {
                let (size, color) = match style {
                    ParaStyle::Body => (18, BLACK),
                    ParaStyle::Small => (17, BLACK),
                    ParaStyle::Muted => (18, MUTED),
                    ParaStyle::Note => (15, MUTED),
                };
                doc = doc.add_paragraph(
                    Paragraph::new().add_run(run(text).size(size).color(color.hex())).line_spacing(LineSpacing::new().before(40).after(80)),
                );
            }
            Block::Bullet { text, tone } => {
                let color = if *tone == Tone::Muted { MUTED } else { BLACK };
                doc = doc.add_paragraph(
                    Paragraph::new()
                        .numbering(NumberingId::new(BULLETS), IndentLevel::new(0))
                        .add_run(run(text).color(color.hex()))
                        .line_spacing(LineSpacing::new().before(20).after(40)),
                );
            }
            Block::Kpis(ks) => doc = doc.add_table(kpi_table(ks)).add_paragraph(spacer()),
            Block::Table(t) => doc = doc.add_table(table(t)).add_paragraph(spacer()),
            Block::LineChart(c) => doc = doc.add_paragraph(image(&svg::line_chart(c))?),
            Block::StackedBar(p) => doc = doc.add_paragraph(image(&svg::stacked_bar(p))?),
            Block::AllocBars(rows) => doc = doc.add_paragraph(image(&svg::alloc_bars(rows))?),
        }
    }
    Ok(doc)
}

/// Builds the package XML, tagging the default run language (spell checking, hyphenation).
pub fn to_xml(r: &Report) -> Result<XMLDocx> {
    let mut x = to_docx(r)?.build();
    let tag = t!("en-GB", "es-ES");
    let styles = String::from_utf8_lossy(&x.styles).into_owned();
    if let Some(i) = styles.find("</w:rPr></w:rPrDefault>") {
        let mut s = styles;
        s.insert_str(i, &format!("<w:lang w:val=\"{tag}\" w:eastAsia=\"{tag}\" w:bidi=\"ar-SA\" />"));
        x.styles = s.into_bytes();
    }
    Ok(x)
}

pub fn render(r: &Report, path: &Path) -> Result<()> {
    let x = to_xml(r)?;
    let f = std::fs::File::create(path).with_context(|| format!("could not create {}", path.display()))?;
    x.pack(f).map_err(|e| anyhow::anyhow!("error writing the DOCX: {e}"))?;
    Ok(())
}
