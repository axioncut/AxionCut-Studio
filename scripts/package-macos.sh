#!/usr/bin/env bash
# AetherCut Studio — macOS Self-Contained .app Bundle & .dmg Installer Packager
# Bundles aethercut binary, Web-Inspector UI, App Icon (.icns), and relocates all
# LGPL FFmpeg .dylib dependencies into Contents/Frameworks/ (no Homebrew needed on target Mac!).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

VERSION="${1:-}"
if [ -z "$VERSION" ]; then
  VERSION="$(awk '/^\[workspace\.package\]/{f=1;next} /^\[/{f=0} f && /^[[:space:]]*version[[:space:]]*=/{gsub(/.*"/,""); gsub(/".*/,""); print; exit}' Cargo.toml || echo "0.1.0")"
fi
if ! printf '%s' "$VERSION" | grep -Eq '^[0-9A-Za-z._-]+$'; then
  echo "ERROR: Invalid version string '$VERSION'" >&2
  exit 1
fi
ARCH="$(uname -m)"
if [ "$ARCH" = "arm64" ]; then ARCH_LABEL="arm64"; else ARCH_LABEL="x64"; fi

echo "=== AetherCut Studio macOS Packager v${VERSION} (${ARCH_LABEL}) ==="

# 1. Verify linked FFmpeg is strictly LGPL-clean (no --enable-gpl / --enable-nonfree)
FFMPEG_BIN=""
if [ -n "${FFMPEG_DIR:-}" ] && [ -x "${FFMPEG_DIR}/bin/ffmpeg" ]; then
  FFMPEG_BIN="${FFMPEG_DIR}/bin/ffmpeg"
elif command -v ffmpeg >/dev/null 2>&1; then
  FFMPEG_BIN="$(command -v ffmpeg)"
fi

if [ -z "$FFMPEG_BIN" ]; then
  if [ "${STRICT_LGPL:-1}" = "1" ]; then
    echo "ERROR: Cannot audit FFmpeg license (no ffmpeg binary found under FFMPEG_DIR or PATH) while STRICT_LGPL=1." >&2
    exit 1
  fi
else
  BUILDCONF="$("$FFMPEG_BIN" -buildconf 2>&1 || true)"
  if printf '%s\n' "$BUILDCONF" | grep -qE -- '--enable-gpl|--enable-nonfree'; then
    echo "WARN: FFmpeg at $FFMPEG_BIN has GPL/nonfree flags. Build against an LGPL-only FFmpeg prefix (FFMPEG_DIR)." >&2
    if [ "${STRICT_LGPL:-1}" = "1" ]; then
      echo "ERROR: Aborting due to STRICT_LGPL=1." >&2
      exit 1
    fi
  fi
fi

# 2. Build Frontend & Release Binary
echo "[1/5] Building Web-Inspector production bundle..."
npm --prefix web-inspector ci || npm --prefix web-inspector install
npm --prefix web-inspector run build

echo "[2/5] Building optimized Rust release binary..."
cargo build --release --bin aethercut

# 3. Assemble AetherCut.app Bundle
echo "[3/5] Assembling dist/AetherCut.app..."
DIST_DIR="$REPO_ROOT/dist"
APP_DIR="$DIST_DIR/AetherCut.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Frameworks" "$APP_DIR/Contents/Resources/web-inspector/dist"

cp "$REPO_ROOT/target/release/aethercut" "$APP_DIR/Contents/MacOS/aethercut"
chmod +x "$APP_DIR/Contents/MacOS/aethercut"
cp -R "$REPO_ROOT/web-inspector/dist/." "$APP_DIR/Contents/Resources/web-inspector/dist/"
cp "$REPO_ROOT/packaging/LICENSE.txt" "$APP_DIR/Contents/Resources/LICENSE.txt"
cp "$REPO_ROOT/packaging/THIRD_PARTY_LICENSES.txt" "$APP_DIR/Contents/Resources/THIRD_PARTY_LICENSES.txt"
sed "s/__VERSION__/${VERSION}/g" "$REPO_ROOT/packaging/macos/Info.plist" > "$APP_DIR/Contents/Info.plist"

# Generate Apple's exact 10 canonical .iconset sizes from 1024px master PNG
ICON_WORK="$DIST_DIR/_icons"
rm -rf "$ICON_WORK/AetherCut.iconset"
mkdir -p "$ICON_WORK/AetherCut.iconset"
python3 "$REPO_ROOT/packaging/gen-icon.py" "$ICON_WORK"
if command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  MASTER_PNG="$ICON_WORK/aethercut_1024.png"
  sips -z 16 16 "$MASTER_PNG" --out "$ICON_WORK/AetherCut.iconset/icon_16x16.png" >/dev/null
  sips -z 32 32 "$MASTER_PNG" --out "$ICON_WORK/AetherCut.iconset/icon_16x16@2x.png" >/dev/null
  sips -z 32 32 "$MASTER_PNG" --out "$ICON_WORK/AetherCut.iconset/icon_32x32.png" >/dev/null
  sips -z 64 64 "$MASTER_PNG" --out "$ICON_WORK/AetherCut.iconset/icon_32x32@2x.png" >/dev/null
  sips -z 128 128 "$MASTER_PNG" --out "$ICON_WORK/AetherCut.iconset/icon_128x128.png" >/dev/null
  sips -z 256 256 "$MASTER_PNG" --out "$ICON_WORK/AetherCut.iconset/icon_128x128@2x.png" >/dev/null
  sips -z 256 256 "$MASTER_PNG" --out "$ICON_WORK/AetherCut.iconset/icon_256x256.png" >/dev/null
  sips -z 512 512 "$MASTER_PNG" --out "$ICON_WORK/AetherCut.iconset/icon_256x256@2x.png" >/dev/null
  sips -z 512 512 "$MASTER_PNG" --out "$ICON_WORK/AetherCut.iconset/icon_512x512.png" >/dev/null
  cp "$MASTER_PNG" "$ICON_WORK/AetherCut.iconset/icon_512x512@2x.png"
  iconutil -c icns "$ICON_WORK/AetherCut.iconset" -o "$APP_DIR/Contents/Resources/AetherCut.icns"
fi

# 4. Relocate non-system dylibs (FFmpeg LGPL + transitive deps) into Contents/Frameworks/
echo "[4/5] Bundling & relocating non-system dylibs..."
resolve_dylib_path() {
  local raw="$1"
  local parent_dir="$2"
  case "$raw" in
    @rpath/*)
      local tail="${raw#@rpath/}"
      if [ -n "${FFMPEG_DIR:-}" ] && [ -f "${FFMPEG_DIR}/lib/${tail}" ]; then
        printf '%s\n' "${FFMPEG_DIR}/lib/${tail}"
      elif [ -f "${parent_dir}/${tail}" ]; then
        printf '%s\n' "${parent_dir}/${tail}"
      fi
      ;;
    @loader_path/*)
      local tail="${raw#@loader_path/}"
      if [ -f "${parent_dir}/${tail}" ]; then
        printf '%s\n' "${parent_dir}/${tail}"
      fi
      ;;
    /*)
      if [ -f "$raw" ]; then
        printf '%s\n' "$raw"
      fi
      ;;
  esac
}

bundle_dylibs() {
  local target_bin="$1"
  local target_src_dir="$2"
  while IFS= read -r dep; do
    [ -z "$dep" ] && continue
    case "$dep" in
      /usr/lib/*|/System/Library/*|@executable_path/*) continue ;;
    esac
    # Already relocated inside Contents/Frameworks
    if [[ "$dep" == @loader_path/* ]] && [ "$target_bin" != "$APP_DIR/Contents/MacOS/aethercut" ]; then
      local existing_base="${dep#@loader_path/}"
      if [ -f "$APP_DIR/Contents/Frameworks/$existing_base" ]; then
        continue
      fi
    fi
    local resolved
    resolved="$(resolve_dylib_path "$dep" "$target_src_dir" || true)"
    if [ -z "$resolved" ] || [ ! -f "$resolved" ]; then
      echo "ERROR: Unresolved non-system dylib '$dep' referenced by '$target_bin'" >&2
      exit 1
    fi
    local base
    base="$(basename "$resolved")"
    local dest="$APP_DIR/Contents/Frameworks/$base"
    if [ ! -f "$dest" ]; then
      cp -L "$resolved" "$dest"
      chmod 644 "$dest"
      install_name_tool -id "@loader_path/$base" "$dest"
      bundle_dylibs "$dest" "$(dirname "$resolved")"
    fi
    if [ "$target_bin" = "$APP_DIR/Contents/MacOS/aethercut" ]; then
      install_name_tool -change "$dep" "@executable_path/../Frameworks/$base" "$target_bin"
    else
      install_name_tool -change "$dep" "@loader_path/$base" "$target_bin"
    fi
  done < <(otool -L "$target_bin" | tail -n +2 | sed -E 's/^[[:space:]]+//; s/ \(compatibility version.*$//')
}
bundle_dylibs "$APP_DIR/Contents/MacOS/aethercut" "${FFMPEG_DIR:-/usr/local}/lib"

# Post-relocation audit: zero GPL libraries and zero host-absolute (/opt/homebrew, /usr/local, $REPO_ROOT) links
ALL_LINKED="$(
  otool -L "$APP_DIR/Contents/MacOS/aethercut"
  for lib in "$APP_DIR"/Contents/Frameworks/*.dylib; do
    [ -f "$lib" ] && otool -L "$lib"
  done
)"
if [ "${STRICT_LGPL:-1}" = "1" ] && printf '%s\n' "$ALL_LINKED" | grep -qiE 'libx264|libx265|libxvid|libfdk|libpostproc'; then
  echo "ERROR: GPL/nonfree library detected in bundled Mach-O dependencies!" >&2
  exit 1
fi
if printf '%s\n' "$ALL_LINKED" | grep -E "(/opt/homebrew/|/usr/local/|$REPO_ROOT/)" | grep -v ":$"; then
  echo "ERROR: Unrelocated host library path detected in AetherCut.app!" >&2
  exit 1
fi

# Inside-out code signing (required for Apple Silicon; avoids deprecated --deep)
SIGN_ID="${MACOS_SIGN_IDENTITY:--}"
for lib in "$APP_DIR"/Contents/Frameworks/*.dylib; do
  [ -f "$lib" ] && codesign --force --sign "$SIGN_ID" "$lib"
done
codesign --force --sign "$SIGN_ID" "$APP_DIR/Contents/MacOS/aethercut"
codesign --force --sign "$SIGN_ID" "$APP_DIR"

# 5. Build Drag-to-Applications DMG
echo "[5/5] Creating compressed macOS .dmg installer..."
DMG_STAGE="$DIST_DIR/_dmg_stage"
DMG_OUT="$DIST_DIR/AetherCut-${VERSION}-macos-${ARCH_LABEL}.dmg"
rm -rf "$DMG_STAGE" "$DMG_OUT"
mkdir -p "$DMG_STAGE"
cp -R "$APP_DIR" "$DMG_STAGE/"
ln -s /Applications "$DMG_STAGE/Applications"
hdiutil create -volname "AetherCut Studio ${VERSION}" -srcfolder "$DMG_STAGE" -ov -format UDZO "$DMG_OUT"
rm -rf "$DMG_STAGE"

shasum -a 256 "$DMG_OUT" > "$DIST_DIR/SHA256SUMS-macos-${ARCH_LABEL}.txt"
echo "=== DONE: $DMG_OUT ==="
