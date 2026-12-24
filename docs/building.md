# Building and distribution

Common requirements: **Rust 1.85+** (edition 2024; tested with 1.100) and an internet connection on
the first build to download the crates.

```bash
cargo build --release
# binary: target/release/my-portfolio-analysis   (Windows: target\release\my-portfolio-analysis.exe)
```

## Linux

System libraries required by GPUI:

| Distribution | Packages |
|---|---|
| Arch / CachyOS | `vulkan-icd-loader libxkbcommon libxkbcommon-x11 wayland libxcb fontconfig freetype2` |
| Debian / Ubuntu | `libvulkan1 libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxcb1-dev libfontconfig-dev libfreetype-dev` |
| Fedora | `vulkan-loader libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libxcb-devel fontconfig-devel freetype-devel` |

You also need a GPU driver with Vulkan support (Mesa, NVIDIA…).

GPUI uses **Wayland** if `WAYLAND_DISPLAY` is set and **X11** otherwise. To force X11:

```bash
WAYLAND_DISPLAY= MPA_X11=1 ./target/release/my-portfolio-analysis
```

### Portable distribution

Copy the binary to a folder (e.g. `~/Apps/MyPortfolioAnalysis/`). The `portfolio.db` database will be
created in that same folder. If you choose another database file in **Fees & settings → Database**,
its path is remembered in `my-portfolio-analysis.conf` in that folder; copy that file too if you move
the installation.

To make it appear in the application list with its icon (and to be able to pin it to the GNOME
dash), run:

```bash
scripts/install-linux.sh            # default target: ~/Apps/MyPortfolioAnalysis
```

The script builds the release binary if needed, copies it, installs the icon into
`~/.local/share/icons/hicolor` and creates `~/.local/share/applications/my-portfolio-analysis.desktop`.
The `StartupWMClass=my-portfolio-analysis` line matches the window's `app_id`, so GNOME groups the
open window with the pinned icon. It never touches an existing `portfolio.db` in the target folder.

## Windows

### Executable icon

When building **for Windows**, `build.rs` embeds in the `.exe`:

- the `assets/icon.ico` icon (16, 24, 32, 48, 64, 128 and 256 px);
- the version information (`ProductName`, `FileDescription`, `FileVersion`…), shown under
  *Properties → Details*.

This is done by the `embed-resource` crate from `assets/my-portfolio-analysis.rc`. On Linux and macOS
this step does nothing. To disable it on Windows, set `MPA_NO_ICON=1` before building.

Windows *release* builds also do not open a console next to the window
(`windows_subsystem = "windows"`). *Debug* builds do, so you can see the logs.

### Building on Windows (native)

1. Install [rustup](https://rustup.rs) with the `stable-x86_64-pc-windows-msvc` toolchain.
2. Install *Visual Studio Build Tools* with the **Desktop development with C++** workload. It
   includes the `rc.exe` resource compiler used by `embed-resource`.
3. Build:

   ```powershell
   cargo build --release
   ```

4. Distribute `target\release\my-portfolio-analysis.exe`. `portfolio.db` will be created next to the
   `.exe`.

### Cross-compiling for Windows from Linux

The icon resource can be compiled with `llvm-rc`, which ships with LLVM. The `.rc` deliberately does
not include any Windows SDK headers so that this works. Linking the full executable requires the MSVC
libraries; the easiest way is [`cargo-xwin`](https://github.com/rust-cross/cargo-xwin):

```bash
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin
cargo xwin build --release --target x86_64-pc-windows-msvc
```

### Changing the icon

1. Edit `assets/icon.svg`.
2. Regenerate the PNG and ICO (requires `rsvg-convert` and ImageMagick):

   ```bash
   cd assets
   for s in 16 24 32 48 64 128 256; do rsvg-convert -w $s -h $s icon.svg -o /tmp/icon-$s.png; done
   magick /tmp/icon-{16,24,32,48,64,128,256}.png icon.ico
   cp /tmp/icon-256.png icon.png
   ```

3. Rebuild. `build.rs` detects the change to `icon.ico`.

## macOS

```bash
cargo build --release
```

Xcode Command Line Tools are required. For an `.app` with an icon you can use
[`cargo-bundle`](https://github.com/burtonageo/cargo-bundle) with `assets/icon.png`. Outside a
bundle, the database is created next to the binary.

## Fonts

The reports embed **Liberation Sans** (Regular and Bold) from `assets/fonts/`, licensed under the
SIL Open Font License (see `assets/fonts/LICENSE`). The PDF uses it for all text, and the charts of
the Word report are rasterised with `resvg` using the same fonts, so no system fonts are needed. The
HTML report uses the browser's sans-serif font and the Excel workbook the spreadsheet's default font.

## Report dependencies

All four report formats are written in pure Rust, without system libraries or external programs:

| Format | Crate |
|---|---|
| PDF | `printpdf` 0.7 (pinned to `=0.7.0`) + `ttf-parser` 0.19 |
| Word (.docx) | `docx-rs` 0.4 (`default-features = false`); charts rasterised to PNG with `resvg` 0.49 (`default-features = false`, feature `text`) |
| Web page (.html) | none: one self-contained file with inline CSS and SVG |
| Excel (.xlsx) | `rust_xlsxwriter` 0.107 |

The generated file is opened with the system's default application (`xdg-open` on Linux, `open` on
macOS, `cmd /C start` on Windows), so you need a viewer for the chosen format.

## Environment variables

| Variable | Effect |
|---|---|
| `MPA_DB=/path/file.db` | Use a different database (e.g. for testing). Takes precedence over the database chosen in Fees & settings |
| `MPA_X11=1` | Linux: force the X11 backend (together with `WAYLAND_DISPLAY=`) |
| `MPA_NO_ICON=1` | When building for Windows, do not embed the icon |
| `RUST_LOG=info` | More detailed logs (default `warn`) |
| `MPA_TAB=0..6` | Debugging: open directly on that tab (0 = Chart … 6 = Fees & settings) |
| `MPA_CHART=<ISIN>` | Debugging: load that ISIN in the chart on startup |
| `MPA_RANGE=0..7` | Debugging: initial chart range (0 = All … 7 = 1 month) |
| `MPA_REPORT_DB=/path/copy.db` | Tests: database used by the ignored `report_from_db` test (use a **copy** of your data) |
| `MPA_REPORT_FETCH=1` | Tests: with `MPA_REPORT_DB`, download factsheets, rates and ECB data into that copy first |

## Tests and quality

```bash
cargo test          # unit tests for calculations, ISIN/DGS validation and the four report formats
cargo clippy        # lints
```

Tests that need the network or your data are marked `#[ignore]`:

```bash
cargo test -- --ignored fund_info_and_rates        # downloads factsheets and the rate outlook
MPA_REPORT_DB=$TMPDIR/portfolio-copy.db cargo test --release -- --ignored --nocapture report_from_db
```

`report_from_db` writes the report in every format (PDF, DOCX, HTML, XLSX) to the temporary
directory (`mpa-report-real.*`, paths printed with `--nocapture`) from a real database; it is the
only way to exercise sections that stay empty with synthetic data. Always run it on a copy of
`portfolio.db`.
