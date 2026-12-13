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
icons=target/ScreenAsk.iconset
mkdir -p "$bundle/MacOS" "$bundle/Resources" "$icons" "$HOME/Applications"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" desktop/icons/master.png --out "$icons/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" desktop/icons/master.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$bundle/Resources/ScreenAsk.icns"
cp desktop/Info.plist "$bundle/"
cp target/release/screenask "$bundle/MacOS/ScreenAsk"
codesign --force --sign - target/ScreenAsk.app
codesign --verify --strict target/ScreenAsk.app
ditto target/ScreenAsk.app "$app"
codesign --verify --strict "$app"
open -g "$app"
