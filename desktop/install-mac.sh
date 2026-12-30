#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release --locked
target/release/screenask --check-ui
app="$HOME/Applications/ScreenAsk.app"
if pgrep -x ScreenAsk >/dev/null; then
  echo "Quit ScreenAsk before installing an update." >&2
  exit 1
fi
bundle="target/ScreenAsk.app/Contents"
mkdir -p "$bundle/MacOS" "$bundle/Resources" "$HOME/Applications"
cp desktop/icons/ScreenAsk.icns "$bundle/Resources/"
cp desktop/Info.plist "$bundle/"
version=$(cargo pkgid -p screenask)
for key in CFBundleVersion CFBundleShortVersionString; do
  plutil -replace "$key" -string "${version##*[@#]}" "$bundle/Info.plist"
done
cp target/release/screenask "$bundle/MacOS/ScreenAsk"
codesign --force --sign - target/ScreenAsk.app
codesign --verify --strict target/ScreenAsk.app
ditto target/ScreenAsk.app "$app"
# Without a new date on the app itself, macOS keeps showing the old icon.
touch "$app"
codesign --verify --strict "$app"
open -g "$app"
