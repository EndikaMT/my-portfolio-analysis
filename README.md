# My Portfolio Analysis

![icon](assets/icon.png)

A desktop application written in **Rust + [GPUI](https://gpui.rs)** (with
[`gpui-component`](https://crates.io/crates/gpui-component)) to track investment funds, ETFs,
**Spanish pension plans** (by DGS code), term deposits and your personal treasury, and to generate
a **report in PDF, Word, HTML or Excel** with a full analysis of the portfolio. All data is stored
in a **SQLite** file in the same folder as the application, or in a database file you choose.
The interface and the reports are available in **English and Spanish** (switch in *Fees & settings*).

![My Portfolio Analysis](MyPortfolioAnalysis.png?v=2)

## Features

| Section | What it does |
|---|---|
| **Chart** | Shows the price history of an ISIN (fund/ETF) or a DGS code (Spanish pension plan, e.g. `N5138`) over the ranges *All, 10 years, 5, 3, 2, 1 year, 6 months and 1 month*. Hovering shows the date, the price and the change since the start of the range. |
| **Portfolio** | Purchases by ISIN or DGS code with date, units, price and total amount paid; the fee is calculated as amount − units × price (several purchases per fund are allowed). Computes gross and net profit, fees, custody costs, estimated income tax and IRR (XIRR). |
| **Deposits** | Term-deposit simulator for 1 to 11 months or 1 year, with a comparison of all terms. Saved deposits show accrued interest and maturity. |
| **Treasury** | Total balance (cash + funds + deposits), broken down by ISIN and by deposit, plus the cash you will need over the next 12 months. |
| **Contributions & allocation** | Target percentages (e.g. MSCI World 90% / Emerging Markets 10%), a simulator showing how to split each contribution given what you already hold (rebalancing), the pension plans' annual cap, and fixed-amount recurring contributions that are recorded automatically. |
| **Forecast** | Official **ECB** forecasts and a Monte Carlo simulation (P10/P50/P90) over 1–30 years, with contributions split month by month according to the allocation. Two views: “Everything” and “Everything except deposits and cash”. |
| **Fees & settings** | Purchase fees, custody fee, other costs, deposit withholding tax, cash return and the Spanish savings income tax (IRPF) estimate. The **Database** section opens another SQLite file (e.g. one in a synced folder), creates a new one or goes back to the default location. **Language / Idioma** switches the interface and the reports between English and Spanish. |

When the app opens, and every time you press **Refresh**, prices, ECB data, fund and plan factsheets
and the ECB/Federal Reserve interest-rate outlook are downloaded and everything is recalculated.

In the title bar:

- **PDF report** (split button): the main button generates
  `reports/Portfolio-report-YYYY-MM-DD_HHMM.pdf` (`Informe-cartera-…` in Spanish) in the application folder and opens it. The arrow
  opens **Generate report as**: **PDF (.pdf)**, **Word (.docx)**, **Web page (.html)** or **Excel
  workbook (.xlsx)**. Every format has the same content: an executive summary with automatic key
  points, treasury, performance by holding and its evolution, the historical performance of each
  fund (1 month to 10 years, volatility, maximum drawdown), **fund and plan factsheets** (key facts,
  ongoing charges, Sharpe/Sortino and other ratios), purchases, deposits, allocation and
  contribution split, the **ECB and Federal Reserve interest-rate outlook**, and the outlook (ECB +
  Monte Carlo) in both views, with year-by-year scenarios for each fund and plan.
- **Sun / moon**: switches between light and dark mode (remembered across restarts).
- **Minimise, maximise and close**. Drag the bar to move the window and double-click it to
  maximise. Works the same on GNOME/Wayland, KDE, X11 and Windows.

## Quick start

```bash
git clone https://github.com/EndikaMT/my-portfolio-analysis.git
cd my-portfolio-analysis
cargo run --release
```

The `portfolio.db` database is created in the same folder as the executable. When you run it with
`cargo run`, it is created in the project root instead, so that `cargo clean` does not delete it.
It is listed in `.gitignore` and is never committed to the repository. To keep it somewhere else
(e.g. a synced folder) or to start a separate one, use **Fees & settings → Database** (see the
[user guide](docs/user-guide.md#database-file)).

On Windows, the application icon is embedded in the `.exe` (see
[Building](docs/building.md#windows)).

### Upgrading from earlier versions

- **From “Fondos Tracker”**: on first launch the data in `fondos.db` is copied automatically to
  `portfolio.db`. The old file is not deleted and stays as a backup.
- **From the Spanish version of the app**: recurring contributions that targeted the whole
  portfolio used the keyword `CARTERA`; it is now `PORTFOLIO`, and existing databases are migrated
  automatically when opened. New reports go to `reports/`; earlier reports in `informes/` are
  left untouched.

## Documentation

| Document | Contents |
|---|---|
| [User guide](docs/user-guide.md) | How to use each section (left sidebar), the report (PDF, Word, HTML, Excel), the database file and the light/dark theme, with examples |
| [Financial calculations](docs/calculations.md) | Formulas: profit, IRR, custody, income tax, deposits, rebalancing, Monte Carlo, fund ratios (Sharpe, Sortino, drawdown) |
| [Data sources](docs/data-sources.md) | Financial Times, justETF, comparadorfondos.com (DGS), factsheets, ECB, FRED (Federal Reserve): endpoints, cache, limitations |
| [Architecture](docs/architecture.md) | Modules, report model and renderers, SQLite schema, refresh flow |
| [Building and distribution](docs/building.md) | Linux, Windows (with icon), macOS, environment variables |

## Disclaimer

This tool is for personal, informational use only. It is not financial advice. Forecasts are based
on historical data, ECB surveys and central-bank projections: past performance does not guarantee
future returns.

## License

The source code is released under the [MIT License](LICENSE). The embedded Liberation Sans fonts
(`assets/fonts/`) keep their own SIL Open Font License 1.1.
