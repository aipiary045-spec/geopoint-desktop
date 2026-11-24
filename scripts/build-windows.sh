#!/usr/bin/env bash
# Build the portable Windows x64 GeoPoint exe from Linux, without root.
#
# Produces artifacts/GeoPoint-windows-x64.zip containing GeoPoint.exe,
# WebView2Loader.dll and START-HERE.txt. This is not an installer and is not
# code-signed; see README notes in START-HERE.txt.
#
# Requirements: rustup with the x86_64-pc-windows-gnu target, node_modules
# installed, network access the first time (toolchain packages).
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
CROSS=$HOME/.local/cross
SHIM=$HOME/.local/mingw-shim
OUT=$ROOT/artifacts/GeoPoint-windows-x64
TARGET=x86_64-pc-windows-gnu

if [ ! -x "$CROSS/usr/bin/x86_64-w64-mingw32-gcc-posix" ]; then
  echo "== installing mingw-w64 cross toolchain into $CROSS"
  lists=$HOME/.apt/lists
  cache=$HOME/.apt/cache
  mkdir -p "$lists/partial" "$cache/archives/partial" "$CROSS"
  apt-get -o Dir::State::Lists="$lists" -o Dir::Cache="$cache" \
    -o Debug::NoLocking=1 update >/dev/null
  debs=$HOME/.cross-debs
  mkdir -p "$debs"
  (
    cd "$debs"
    apt-get -o Dir::State::Lists="$lists" -o Dir::Cache="$cache" \
      -o Debug::NoLocking=1 download \
      binutils-mingw-w64-x86-64 gcc-mingw-w64-x86-64-posix \
      mingw-w64-x86-64-dev mingw-w64-common gcc-mingw-w64-base
    for d in ./*.deb; do dpkg-deb -x "$d" "$CROSS"; done
  )
fi

# windres invokes the unprefixed-name driver; cargo also resolves CC.
ln -sf x86_64-w64-mingw32-gcc-posix "$CROSS/usr/bin/x86_64-w64-mingw32-gcc"

# webview2-com-sys ships MSVC import libs; BFD ld cannot read them, so build a
# GNU import library from the loader DLL's real exports.
if [ ! -f "$SHIM/libWebView2Loader.dll.a" ]; then
  echo "== creating MinGW WebView2 import library"
  wv=$(ls -d "$HOME"/.cargo/registry/src/*/webview2-com-sys-*/ | head -1)
  if [ -z "$wv" ] || [ ! -f "${wv}x64/WebView2Loader.dll" ]; then
    echo "webview2-com-sys source not found; run 'cargo fetch' first" >&2
    exit 1
  fi
  mkdir -p "$SHIM"
  {
    echo "LIBRARY WebView2Loader.dll"
    echo "EXPORTS"
    "$CROSS/usr/bin/x86_64-w64-mingw32-objdump" -p "${wv}x64/WebView2Loader.dll" |
      sed -n '/\[Ordinal\/Name Pointer\] Table/,/^$/p' |
      sed -nE 's/^\s*\[[ 0-9]+\] ([A-Za-z0-9_]+)$/  \1/p'
  } >"$SHIM/webview2.def"
  "$CROSS/usr/bin/x86_64-w64-mingw32-dlltool" \
    -d "$SHIM/webview2.def" -D WebView2Loader.dll \
    -l "$SHIM/libWebView2Loader.dll.a"
fi

cat >"$SHIM/link-gcc" <<EOF
#!/bin/sh
# Prefer the GNU WebView2 import lib. BFD ld auto-exports every symbol for
# -shared and overflows the ordinal field on Rust cdylibs; the DLL is unused.
for a in "\$@"; do
  if [ "\$a" = "-shared" ]; then
    exec "$CROSS/usr/bin/x86_64-w64-mingw32-gcc-posix" -L "$SHIM" -Wl,--exclude-all-symbols "\$@"
  fi
done
exec "$CROSS/usr/bin/x86_64-w64-mingw32-gcc-posix" -L "$SHIM" "\$@"
EOF
chmod +x "$SHIM/link-gcc"

# The frontend is embedded at compile time, so it must be built first, and the
# app crate must recompile even if cargo does not watch dist/ for changes.
(cd "$ROOT" && npm run build)
touch "$ROOT/src-tauri/build.rs"

export PATH="$CROSS/usr/bin:$HOME/.cargo/bin:/usr/bin:/bin"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="$SHIM/link-gcc"
export CC_x86_64_pc_windows_gnu="$CROSS/usr/bin/x86_64-w64-mingw32-gcc"
export AR_x86_64_pc_windows_gnu="$CROSS/usr/bin/x86_64-w64-mingw32-ar"

cargo build --release --target "$TARGET" --manifest-path "$ROOT/src-tauri/Cargo.toml"

mkdir -p "$OUT"
cp "$ROOT/src-tauri/target/$TARGET/release/geopoint-desktop.exe" "$OUT/GeoPoint.exe"
cp "$(ls -d "$HOME"/.cargo/registry/src/*/webview2-com-sys-*/ | head -1)x64/WebView2Loader.dll" "$OUT/"
cat >"$OUT/START-HERE.txt" <<'TXT'
GeoPoint — portable Windows build (64-bit, unsigned)

1. Keep GeoPoint.exe and WebView2Loader.dll in the same folder.
2. Double-click GeoPoint.exe.
   Windows SmartScreen will warn because this build is not code-signed:
   More info -> Run anyway.
3. Requires the Microsoft Edge WebView2 runtime. Windows 11 has it; on
   Windows 10 install it once from Microsoft if the window stays blank.

This is a test build. The original KMZ you import is never modified: it is
copied into the app's own library folder and kept as the source of truth.
TXT

python3 - "$OUT" "$ROOT/artifacts/GeoPoint-windows-x64.zip" <<'PY'
import pathlib, sys, zipfile
out, dest = pathlib.Path(sys.argv[1]), sys.argv[2]
with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as z:
    for f in out.iterdir():
        z.write(f, f"{out.name}/{f.name}")
PY

echo "== $ROOT/artifacts/GeoPoint-windows-x64.zip"
