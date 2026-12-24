#!/usr/bin/env bash
# Installs My Portfolio Analysis for the current user (Linux / GNOME, KDE...):
#   - copies the binary to ~/Apps/MyPortfolioAnalysis (or the given directory)
#   - installs the icon into ~/.local/share/icons/hicolor
#   - creates the launcher ~/.local/share/applications/my-portfolio-analysis.desktop
#
# Usage:  scripts/install-linux.sh [TARGET_DIR]
# Never touches an existing database in the target directory.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="${1:-$HOME/Apps/MyPortfolioAnalysis}"
BIN="$ROOT/target/release/my-portfolio-analysis"
APP_ID="my-portfolio-analysis"

if [ ! -x "$BIN" ]; then
  echo "Building in release mode..."
  (cd "$ROOT" && cargo build --release)
fi

mkdir -p "$DEST"
install -m 755 "$BIN" "$DEST/$APP_ID"
install -m 644 "$ROOT/assets/icon.png" "$DEST/icon.png"

ICONS="$HOME/.local/share/icons/hicolor"
for s in 16 24 32 48 64 128 256; do
  d="$ICONS/${s}x${s}/apps"
  mkdir -p "$d"
  if command -v rsvg-convert >/dev/null; then
    rsvg-convert -w "$s" -h "$s" "$ROOT/assets/icon.svg" -o "$d/$APP_ID.png"
  else
    install -m 644 "$ROOT/assets/icon.png" "$d/$APP_ID.png"
  fi
done
mkdir -p "$ICONS/scalable/apps"
install -m 644 "$ROOT/assets/icon.svg" "$ICONS/scalable/apps/$APP_ID.svg"

APPS="$HOME/.local/share/applications"
mkdir -p "$APPS"
cat > "$APPS/$APP_ID.desktop" <<EOF
[Desktop Entry]
Type=Application
Version=1.5
Name=My Portfolio Analysis
GenericName=Portfolio analysis
Comment=Track funds, ETFs, pension plans, deposits and cash
Exec=$DEST/$APP_ID
Path=$DEST
Icon=$APP_ID
Terminal=false
Categories=Office;Finance;
Keywords=funds;ETF;ISIN;portfolio;investment;pension;deposits;finance;
StartupNotify=true
StartupWMClass=$APP_ID
EOF
chmod +x "$APPS/$APP_ID.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" || true

echo "Installed in $DEST"
[ -f "$DEST/portfolio.db" ] || echo "No database in $DEST: an empty one will be created on first launch (or copy your portfolio.db there)."
echo "Search for \"My Portfolio Analysis\" in Activities and use \"Pin to Dash\"."
