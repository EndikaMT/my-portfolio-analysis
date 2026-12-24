# Architecture

```
my-portfolio-analysis/
├── Cargo.toml
├── build.rs                  # On Windows, embeds the icon and version info in the .exe
├── assets/
│   ├── icon.svg              # Source icon
│   ├── icon.png              # 256×256
│   ├── icon.ico              # 16–256 px (Windows)
│   ├── fonts/                # Liberation Sans (SIL OFL) for the PDF and the DOCX charts
│   └── my-portfolio-analysis.rc     # Windows resource (icon + VERSIONINFO)
├── docs/                     # This documentation
├── scripts/
│   └── install-linux.sh      # Per-user install with launcher and icon
└── src/
    ├── main.rs               # GPUI startup, window and graphics backend
    ├── i18n.rs               # Language (English/Spanish): t!/tf! macros, dates, month names
    ├── app.rs                # UI: state, sidebar sections and events
    ├── calc.rs               # Pure financial calculations and fund ratios (with tests)
    ├── data.rs               # Prices (FT, justETF, DGS plans), factsheets, ECB and Fed data
    ├── db.rs                 # SQLite persistence, database location, migration and download cache
    └── report/               # Report in four formats from one model
        ├── mod.rs            # ReportInput, ReportFormat, generate(), open_file(), tests
        ├── model.rs          # Format-neutral model: Report, Block, Table, typed Cell, Tone, colours
        ├── build.rs          # Report content: ReportInput → Report (all sections)
        ├── pdf.rs            # PDF renderer (printpdf + embedded Liberation Sans)
        ├── svg.rs            # SVG charts (inline in HTML, PNG via resvg for DOCX)
        ├── html.rs           # Self-contained HTML page
        ├── docx.rs           # Word renderer (docx-rs)
        └── xlsx.rs           # Excel renderer (rust_xlsxwriter)
```

## Main dependencies

| Crate | Use |
|---|---|
| `gpui` 0.3 + `gpui_platform` (wayland, x11) | Zed's GPU-accelerated UI framework |
| `gpui-component` 1.1 | Components: buttons, dropdown button, inputs, sidebar, charts with tooltips, checkboxes |
| `gpui-kit-assets` | Icons and assets for the components |
| `rusqlite` (bundled) | Embedded SQLite, no system dependency |
| `ureq` | Synchronous HTTP client (runs on the *background executor*) |
| `serde`, `serde_json`, `chrono`, `anyhow` | (De)serialisation of JSON and the download cache, dates, errors |
| `printpdf` 0.7 + `ttf-parser` | PDF report and text measurement to align tables |
| `docx-rs` 0.4 | Word (.docx) report |
| `resvg` 0.49 (feature `text`) | Rasterises the SVG charts to PNG for the Word report |
| `rust_xlsxwriter` 0.107 | Excel (.xlsx) report with native charts |
| `embed-resource` (build) | Compiles the Windows `.rc` |

## Application flow

```
main ─► gpui_platform::application() ─► open_window ─► Root(PortfolioApp)
                                                         │
PortfolioApp::new ─► Db::open ─► reload_local() ─► refresh_remote()
                                   │                     │ (background tasks)
                                   │                     ├─ data::fetch_history(isin) × N
                                   │                     ├─ data::fetch_ecb()
                                   │                     │     ▼
                                   │                     │  db.save_history() ─► reload_local() ─► cx.notify()
                                   │                     └─ refresh_factsheets()
                                   │                           ├─ data::fetch_fund_info(id) × N
                                   │                           └─ data::fetch_rates_outlook()
                                   │                                 ▼
                                   │                        db.save_cache() (remote_cache) ─► cx.notify()
                                   ▼
             reads purchases/deposits/plans/allocations/settings
             loads cached price histories, factsheets and rate outlook
             run_due_plans()  (records due contributions)
             calc::positions()
             recompute_projection()  (Monte Carlo)
```

- **`reload_local`** is synchronous and only reads SQLite: it is called after any change (adding or
  deleting purchases, deposits, plans, settings).
- **`refresh_remote`** starts the downloads with `cx.background_executor().spawn(...)` and applies
  the result with `cx.spawn(async move |this, cx| this.update(...))`. The *Refresh* button shows a
  spinner while downloads are pending.
- **`refresh_factsheets`** (called by `refresh_remote`) downloads the factsheets of every tracked
  security and the ECB/Fed rate outlook in a separate task, so prices are not delayed. They are only
  used by the report.
- **`render`** builds the active section's view from already-computed state: it does no I/O.

## SQLite schema

```sql
securities(isin TEXT PRIMARY KEY, name, currency, source, updated)
prices(isin, date, close, PRIMARY KEY(isin, date))           -- price cache
purchases(id, isin, date, shares, price, fees, plan_id)      -- purchases (plan_id NULL = manual)
deposits(id, name, amount, tae, months, start)               -- tae = APY
plans(id, target, amount, every_months, start, end_date, auto_register)
plan_runs(plan_id, date, PRIMARY KEY(plan_id, date))         -- contributions already recorded
allocations(isin PRIMARY KEY, pct, annual_cap)               -- target allocation (+ pension plan annual cap)
settings(key PRIMARY KEY, value)                             -- cash, fees, etc.
remote_cache(key PRIMARY KEY, json, fetched)                 -- downloaded factsheets and rate outlook (JSON)
```

- Dates are stored as `YYYY-MM-DD` text.
- The database uses `journal_mode=WAL`.
- The schema is created with `CREATE TABLE IF NOT EXISTS`, so an existing database needs no manual
  migration.

`settings` keys: `cash`, `buy_fee_pct`, `buy_fee_fixed`, `custody_fee_pct`, `other_fees_year`,
`deposit_withholding_pct`, `apply_cgt`, `cash_rate_pct`, `theme` (`light` / `dark`).

Automatic migrations on open:

- if the `allocations.annual_cap` column is missing, it is added with `ALTER TABLE` (existing data is
  not modified);
- recurring contributions whose `plans.target` is the old Spanish keyword `CARTERA` are renamed to
  `PORTFOLIO`.

The `isin` column of the tables holds either an ISIN or a Spanish pension plan DGS code (`N5138`).

`remote_cache` keys: `fundinfo:<ISIN or DGS>` (a serialised `data::FundInfo`) and `rates` (a
serialised `data::RatesOutlook`); `fetched` is the download date. `Db::save_cache`, `load_cache` and
`load_cache_prefix` store and read any `serde` value (see
[Data sources](data-sources.md#cache-of-factsheets-and-rates)).

## Database location

`db::db_path()`:

1. `MPA_DB`, if set.
2. The database chosen in **Fees & settings → Database**, remembered as a `database=<path>` line in
   `my-portfolio-analysis.conf` next to the executable (`db::LOCATION_FILE`; the choice cannot be
   stored inside the database itself). It is ignored if that file no longer exists.
3. `portfolio.db` in the **executable's folder** (`db::default_db_path()`).
4. Development exception: if the executable is in `<project>/target/[<triple>/]<profile>/` and
   `<project>/Cargo.toml` exists, `<project>/` is used as the application folder (for `portfolio.db`
   and `my-portfolio-analysis.conf`), so that `cargo clean` does not delete your data.
5. Migration: if `portfolio.db` does not exist but `fondos.db` does (the “Fondos Tracker” version),
   it is copied with `VACUUM INTO` (a consistent copy, including the WAL). The original is neither
   modified nor deleted.

If the chosen database cannot be opened at start-up, the app falls back to the default one.

**Switching database** (`PortfolioApp::choose_db` / `switch_db`): *Open database…* uses the system
file dialog (`prompt_for_paths`) and *New database…* the save dialog (`prompt_for_new_path`, default
name `portfolio.db`). An existing file is first checked read-only with `db::check_portfolio_db`:
it must be an empty SQLite file or already contain this app's tables (`purchases`, `settings`), so
the app never adds its tables to an unrelated SQLite database. It is then opened with `Db::open`
(which creates the schema in a new file) and checked with `Db::settings_check`; if anything fails the
current one stays open. On success the path is written with `db::set_custom_db_path` (*Back to the
default location* deletes the `.conf` file), every in-memory cache (prices, names, factsheets, rate
outlook, chart) is cleared, `reload_local()` runs and a Refresh starts. Nothing is copied or deleted.

## Window and theme

- Navigation is a gpui-component `Sidebar` (`render_sidebar`): one `SidebarMenuItem` per section
  with an icon from `tab_icons()`, 250 px wide, collapsible to 48 px icons-only
  (`SidebarCollapsible::Icon`, collapsed items show their name as a tooltip) with a
  `SidebarToggleButton` in the header. The state is saved in `settings.sidebar_collapsed`.

- The window uses client-side decorations (`WindowDecorations::Client`) and gpui-component's
  `TitleBar`: dragging, double-click to maximise and resizable edges (`Root` wraps the view in
  `window_border`). This way it also works on GNOME/Wayland, which does not draw server-side
  decorations.
- The minimise / maximise-restore / close buttons are the app's own (`window_controls()` in
  `app.rs`, always at the far right; `TitleBar::window_controls(false)` disables the built-in ones).
  They call `window.minimize_window()`, `zoom_window()` and `remove_window()`, stop the mouse-down
  so a click never starts a window drag, and are hidden when the window manager draws server-side
  decorations (no duplicate buttons). `MPA_FORCE_CONTROLS=1` shows them anyway (for testing on a
  bare X server).
- The theme is switched with `Theme::change(ThemeMode::…)` and saved in `settings.theme`.

## Language (i18n)

The interface and the reports are bilingual (English / Spanish) without translation files: each
visible text is written with both versions side by side in `src/i18n.rs`'s macros,
`t!("Portfolio", "Cartera")` (a `&'static str`) and `tf!("{n} units", "{n} participaciones")` (like
`format!`). The current language is a process-wide value (`i18n::set_lang`), chosen in *Fees &
settings* and stored in `settings.language` (default: `i18n::system_lang()` from `LC_ALL` /
`LC_MESSAGES` / `LANG`). `i18n::with_lang(lang, f)` sets a thread-local override: the report is
built and rendered inside `with_lang(ReportInput.lang, …)` on a background thread, and tests use it
so they never depend on the global value.

- Formatting follows the language: `calc::eur`/`num`/`pct` (`€1,234.56` / `1.234,56 €`),
  `i18n::date`, `month_short`, `long_date`, `month_year`. Parsing (`calc::parse_num`,
  `parse_date`) accepts both conventions in either language.
- Everything translated is computed at render time; on a language change
  `PortfolioApp::set_language` saves the setting, re-sets the input placeholders
  (`apply_language`) and re-renders.
- Data downloaded with English labels (factsheet facts, ECB rate names) is cached as is and
  translated by `report/build.rs` when the report is in Spanish. Database keys and stored values
  (e.g. the `PORTFOLIO` plan target) never change with the language.
- Spanish XLSX output uses Spanish number formats (`#,##0.00 "€"`, `dd/mm/yyyy`) and sheet names;
  DOCX and HTML carry the language tag (`es-ES` / `en-GB`, `lang="es"`).

## Report

The report module (`src/report/`) separates **content** from **layout**: the content is built once
into a format-neutral model, and one renderer per format lays it out.

```
app.rs: generate_report(format) ─► ReportInput (cloned snapshot) ─► background executor
   report::generate(input, format)
      ├─ build::build(input) ─► model::Report { title, subtitle, generated, blocks }
      └─ write_report(report, format, path)
            ├─ Pdf  ─► pdf::render   (printpdf, Liberation Sans)
            ├─ Docx ─► docx::render  (docx-rs; charts: svg ─► PNG with resvg)
            ├─ Html ─► html::render  (inline CSS + svg charts)
            └─ Xlsx ─► xlsx::render  (rust_xlsxwriter, native charts)
   ─► reports/Portfolio-report-YYYY-MM-DD_HHMM.<pdf|docx|html|xlsx> ─► report::open_file()
```

- **`ReportInput`** (`mod.rs`) is a copy of the application state: positions, purchases, deposits,
  plans, allocations, settings, price histories, names, ECB data, projection and per-fund
  projections, plus the cached factsheets (`fund_info`) and rate outlook (`rates`). The report is
  generated on the *background executor* and opened with `xdg-open` / `open` / `cmd /C start`.
- **`ReportFormat`** (`Pdf`, `Docx`, `Html`, `Xlsx`) gives the menu label of the title-bar
  `DropdownButton` (“PDF (.pdf)”, “Word (.docx)”, “Web page (.html)”, “Excel workbook (.xlsx)”) and
  the file extension. Files go to `report::reports_dir()`, the `reports/` folder of the application
  folder (`db::app_dir()`).
- **`model.rs`**: a `Report` is a flat list of `Block`s: `H2 { id, text }` (section, with an anchor
  id), `H3`, `Para` (body, small, muted, note), `Bullet` (with a `Tone`), `Kpis`, `Table`,
  `LineChart`, `StackedBar` and `AllocBars`. Table cells are **typed** (`Cell::Money`,
  `SignedMoney`, `Pct`, `PctDec`, `SignedPct`, `Num`, `Date`, `Text`, `Missing`, `Empty`): each one
  knows its display text (`€1,234.56`, `+12.34%`, `YYYY-MM-DD`) and its tone (green/red for signed
  values), so the Excel renderer can write real numbers with number formats while the others write
  text.
- **`build.rs`** writes every section (see the [user guide](user-guide.md#report)): 1 Executive
  summary, 2 Treasury, 3 Performance by holding, 4 Historical performance of each fund, 5 Fund and
  plan factsheets, 6 Purchase history, 7 Deposits, 8 Target allocation and recurring contributions,
  9 Interest-rate outlook: ECB and Federal Reserve, 10 Outlook and simulation, 10b Scenarios by fund
  and plan, 11 Methodology and disclaimer.
- **`pdf.rs`**: custom layout engine (`Doc`): vertical cursor, automatic page breaks, tables with
  repeated headers, KPI cards and vector line and bar charts. Text widths are measured with
  `ttf-parser` to align numbers and truncate with “…”.
- **`svg.rs`**: SVG versions of the charts. Text and grid use `currentColor`, so the HTML page can
  recolour them for dark mode; for Word they are rasterised to PNG with `resvg`, loading the embedded
  Liberation Sans into `usvg::fontdb` (otherwise chart text would be blank).
- **`html.rs`**: one self-contained page (inline CSS and SVG, no external assets) with a table of
  contents, print styles and an automatic dark colour scheme (`prefers-color-scheme`).
- **`docx.rs`**: A4 pages, `Heading1`/`Heading2` styles with outline levels (so Word's navigation
  pane works), bookmarks on sections, KPI grid, shaded-header tables and charts as PNG images.
- **`xlsx.rs`**: a *Summary* sheet (title, contents and the executive summary), one sheet per
  section with numeric cells, number formats and frozen header rows, and native Excel charts whose
  series live in a *Chart data* sheet.

The Liberation Sans fonts are embedded under the SIL Open Font License (see
`assets/fonts/LICENSE`).

## Tests

```bash
cargo test
```

They cover ISIN validation, DGS code normalisation, the income tax scale, deposits, the rebalancing
split (including pension plan caps), the projection, fund ratios, number formatting and parsing,
XIRR, the parsing of factsheet tables, the typed report cells and writing the report in all four
formats. Tests that use the network or a real database are `#[ignore]`d (see
[Building](building.md#tests-and-quality)).

## Extending

- **Another price source**: add a `fetch_xxx(isin) -> Result<History>` function in `data.rs` and
  chain it in `fetch_history`.
- **New section**: add its name to `tab_names()`, its Lucide icon to `tab_icons()` (any icon of
  `gpui_kit_assets::IconName`, the app loads `AllAssets`) and a `render_xxx_tab` in `app.rs`, and
  wire it into the `match` in `render`.
- **New setting**: add the field to `Settings` and to `settings()` and `save_settings()` in `db.rs`,
  and an input in `render_settings_tab`.
- **New report content**: add blocks in `report/build.rs` (`r.h2(id, title)`, `r.table(...)`, …).
  All four formats pick it up; only a new `Block` variant needs a case in every renderer.
- **New report format**: add a variant to `ReportFormat` (label, menu label, extension), a
  `render(report, path)` module under `src/report/` and its case in `write_report`; the title-bar
  menu lists `ReportFormat::ALL` automatically.
