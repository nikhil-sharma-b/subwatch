#!/bin/sh
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
APP="$ROOT/target/release/Subwatch.app"
CONTENTS="$APP/Contents"

cargo build --manifest-path "$ROOT/Cargo.toml" --release --bin subwatch-menubar
mkdir -p "$CONTENTS/MacOS" "$CONTENTS/Resources"
cp "$ROOT/macos/Info.plist" "$CONTENTS/Info.plist"
cp "$ROOT/target/release/subwatch-menubar" "$CONTENTS/MacOS/subwatch-menubar"
plutil -lint "$CONTENTS/Info.plist"

printf 'Packaged %s\n' "$APP"
