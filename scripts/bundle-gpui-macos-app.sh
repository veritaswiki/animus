#!/usr/bin/env bash
# ==============================================================================
# Bundle compiled `animus-ui-gpui` binary into a signed macOS `Animus.app`
# Compatible with `scripts/install-stable-macos.sh` and `release.yml`.
# ==============================================================================
set -euo pipefail

BIN_PATH="${1:?Usage: $0 <path-to-animus-ui-gpui-binary> <output-dir> <version> [channel]}"
OUT_DIR="${2:?Usage: $0 <path-to-animus-ui-gpui-binary> <output-dir> <version> [channel]}"
VERSION="${3:?Usage: $0 <path-to-animus-ui-gpui-binary> <output-dir> <version> [channel]}"
CHANNEL="${4:-stable}"

if [[ ! -f "${BIN_PATH}" ]]; then
  echo "[bundle-gpui] ERROR: binary not found: ${BIN_PATH}" >&2
  exit 1
fi

if [[ "${CHANNEL}" == "dev" ]]; then
  APP_NAME="Animus Dev"
  BUNDLE_ID="wiki.veritas.animus.dev"
  ICON_SRC="crates/animus-ui-gpui/assets/icon-dev.png"
else
  APP_NAME="Animus"
  BUNDLE_ID="wiki.veritas.animus"
  ICON_SRC="crates/animus-ui-gpui/assets/icon.png"
fi

APP_DIR="${OUT_DIR}/${APP_NAME}.app"
rm -rf "${APP_DIR}"
mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources"

cp "${BIN_PATH}" "${APP_DIR}/Contents/MacOS/animus-desktop"
chmod 0755 "${APP_DIR}/Contents/MacOS/animus-desktop"

if command -v otool >/dev/null 2>&1; then
  if ! otool -L "${APP_DIR}/Contents/MacOS/animus-desktop" | grep -q 'CoreText\.framework'; then
    echo "[bundle-gpui] ERROR: binary missing CoreText.framework linkage (gpui font-kit disabled; text will not render)" >&2
    exit 1
  fi
fi

# Generate AppIcon.icns from PNG on macOS using sips + iconutil
if [[ -f "${ICON_SRC}" ]] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  ICONSET_TMP="$(mktemp -d)/AppIcon.iconset"
  mkdir -p "${ICONSET_TMP}"
  for sz in 16 32 64 128 256 512; do
    sips -z "${sz}" "${sz}" "${ICON_SRC}" --out "${ICONSET_TMP}/icon_${sz}x${sz}.png" >/dev/null
    sz2=$((sz * 2))
    sips -z "${sz2}" "${sz2}" "${ICON_SRC}" --out "${ICONSET_TMP}/icon_${sz}x${sz}@2x.png" >/dev/null
  done
  iconutil -c icns "${ICONSET_TMP}" -o "${APP_DIR}/Contents/Resources/AppIcon.icns"
  rm -rf "$(dirname "${ICONSET_TMP}")"
fi

cat > "${APP_DIR}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleExecutable</key>
  <string>animus-desktop</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>${BUNDLE_ID}</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>${APP_NAME}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>AnimusChannel</key>
  <string>${CHANNEL}</string>
  <key>AnimusUiEngine</key>
  <string>gpui</string>
</dict>
</plist>
EOF

if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "${APP_DIR}"
  codesign --verify --deep --strict "${APP_DIR}"
fi

echo "[bundle-gpui] Bundled ${APP_DIR} (${BUNDLE_ID} ${VERSION} channel=${CHANNEL})"
