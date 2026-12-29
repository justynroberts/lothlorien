#!/bin/bash
# Build Lothlorien.component (Audio Unit v2) from a clean checkout.
#
#   au/build.sh              build the CLAP with cargo, then wrap it
#   au/build.sh --skip-cargo wrap the CLAP already in target/bundled
#
# Needs Rust, CMake and the Xcode command line tools. The first run downloads
# clap-wrapper and its SDKs into au/build (git-ignored). Nothing is installed or signed
# beyond the ad-hoc signature a local build needs; see the end of the output for how to try it.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
BUILD=$HERE/build
CLAP=$ROOT/target/bundled/Lothlorien.clap
COMPONENT=$BUILD/Lothlorien.component

[ "$(uname)" = Darwin ] || { echo "The Audio Unit is macOS only." >&2; exit 1; }

if [ "${1:-}" != "--skip-cargo" ]; then
  cd "$ROOT"
  installed=$(rustup target list --installed 2>/dev/null || true)
  if grep -x aarch64-apple-darwin <<<"$installed" >/dev/null && grep -x x86_64-apple-darwin <<<"$installed" >/dev/null; then
    cargo xtask bundle-universal lothlorien --release
  else
    echo "Only one Rust target is installed, so this build is for this Mac's processor only." >&2
    echo "For a universal build: rustup target add aarch64-apple-darwin x86_64-apple-darwin" >&2
    cargo xtask bundle lothlorien --release
  fi
fi

[ -f "$CLAP/Contents/MacOS/Lothlorien" ] || { echo "No CLAP at $CLAP" >&2; exit 1; }

# The architectures are taken from the CLAP at configure time, so start again if they changed.
ARCHS=$(lipo -archs "$CLAP/Contents/MacOS/Lothlorien")
if [ -f "$BUILD/CMakeCache.txt" ] && [ "$(cat "$BUILD/.archs" 2>/dev/null)" != "$ARCHS" ]; then
  rm -rf "$BUILD/CMakeCache.txt" "$BUILD/CMakeFiles"
fi

cmake -S "$HERE" -B "$BUILD" -DCMAKE_BUILD_TYPE=Release
echo "$ARCHS" > "$BUILD/.archs"
# Remove the old bundle so the embedded CLAP is always the one just built.
rm -rf "$COMPONENT"
cmake --build "$BUILD" --target lothlorien_au -j"$(sysctl -n hw.ncpu)"

BIN=$COMPONENT/Contents/MacOS/Lothlorien
[ -f "$BIN" ] || { echo "The build finished but $COMPONENT is missing." >&2; exit 1; }
cmp -s "$CLAP/Contents/MacOS/Lothlorien" "$COMPONENT/Contents/PlugIns/Lothlorien.clap/Contents/MacOS/Lothlorien" \
  || { echo "The CLAP inside the component is not the one in target/bundled." >&2; exit 1; }
[ "$(lipo -archs "$BIN" | tr ' ' '\n' | sort | xargs)" = "$(tr ' ' '\n' <<<"$ARCHS" | sort | xargs)" ] \
  || { echo "The component ($(lipo -archs "$BIN")) and its CLAP ($ARCHS) differ in architecture." >&2; exit 1; }

# Ad-hoc signature: macOS will not register an unsigned Audio Unit. Not a release signature.
codesign --force --deep --sign - "$COMPONENT"

echo
echo "Built:         $COMPONENT"
echo "Architectures: $(lipo -archs "$BIN")"
echo "Identity:      aufx Loth Fntl (Fintonlabs: Lothlorien)"
echo
echo "To try it:"
echo "  ditto \"$COMPONENT\" ~/Library/Audio/Plug-Ins/Components/Lothlorien.component"
echo "  killall -9 AudioComponentRegistrar; auval -v aufx Loth Fntl"
