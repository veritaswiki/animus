#!/usr/bin/env bash
# ==============================================================================
# Animus macOS Stable Channel Auto-Updater (GitHub Releases + LaunchAgent)
#
# Modes:
#   animus-autoupdate-macos.sh [--check-now]
#     Checks latest GitHub Release tag against ~/.animus/stable-version.txt.
#     If a newer stable SemVer tag is available, downloads & runs the official
#     verified installer (SHA256SUMS + codesign + atomic rollback).
#
#   animus-autoupdate-macos.sh --install-agent
#     Installs/reloads ~/Library/LaunchAgents/wiki.veritas.animus.autoupdate.plist
#     to run automatically at login and every 6 hours (21600s).
#
#   animus-autoupdate-macos.sh --uninstall-agent
#     Unloads and removes the auto-update LaunchAgent.
# ==============================================================================
set -euo pipefail

REPO="${ANIMUS_RELEASE_REPO:-veritaswiki/animus}"
PROFILE_DIR="${HOME}/.animus"
VERSION_FILE="${PROFILE_DIR}/stable-version.txt"
BIN_DIR="${HOME}/.local/bin"
LOG_DIR="${PROFILE_DIR}/logs"
AGENT_LABEL="wiki.veritas.animus.autoupdate"
AGENT_PLIST="${HOME}/Library/LaunchAgents/${AGENT_LABEL}.plist"
SELF_TARGET="${BIN_DIR}/animus-autoupdate"
INSTALLER_TARGET="${BIN_DIR}/animus-install-stable"

ACTION="check"
if [[ "${1:-}" == "--install-agent" ]]; then
  ACTION="install"
elif [[ "${1:-}" == "--uninstall-agent" ]]; then
  ACTION="uninstall"
fi

if [[ "${ACTION}" == "uninstall" ]]; then
  launchctl bootout "gui/$(id -u)" "${AGENT_PLIST}" 2>/dev/null || true
  rm -f "${AGENT_PLIST}"
  echo "[animus-autoupdate] Removed LaunchAgent ${AGENT_LABEL}"
  exit 0
fi

if [[ "${ACTION}" == "install" ]]; then
  mkdir -p "${BIN_DIR}" "${LOG_DIR}" "${HOME}/Library/LaunchAgents"
  SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  cp "${BASH_SOURCE[0]}" "${SELF_TARGET}"
  chmod 0700 "${SELF_TARGET}"
  if [[ -f "${SCRIPT_DIR}/install-stable-macos.sh" ]]; then
    cp "${SCRIPT_DIR}/install-stable-macos.sh" "${INSTALLER_TARGET}"
    chmod 0700 "${INSTALLER_TARGET}"
  fi

  cat > "${AGENT_PLIST}" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${AGENT_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/bash</string>
    <string>${SELF_TARGET}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>StartInterval</key>
  <integer>21600</integer>
  <key>StandardOutPath</key>
  <string>${LOG_DIR}/autoupdate.log</string>
  <key>StandardErrorPath</key>
  <string>${LOG_DIR}/autoupdate.err.log</string>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key>
    <string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:${BIN_DIR}</string>
    <key>ANIMUS_CHANNEL</key>
    <string>stable</string>
  </dict>
</dict>
</plist>
EOF
  chmod 0600 "${AGENT_PLIST}"
  launchctl bootout "gui/$(id -u)" "${AGENT_PLIST}" 2>/dev/null || true
  launchctl bootstrap "gui/$(id -u)" "${AGENT_PLIST}"
  echo "[animus-autoupdate] Installed & loaded ${AGENT_LABEL} (every 6h + login)"
  exit 0
fi

mkdir -p "${PROFILE_DIR}" "${LOG_DIR}"
CURRENT_VER="$(cat "${VERSION_FILE}" 2>/dev/null | tr -d '[:space:]' || true)"

LATEST_TAG="$(curl -fsSL --max-time 15 "https://api.github.com/repos/${REPO}/releases/latest" \
  | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"

if [[ ! "${LATEST_TAG}" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "[animus-autoupdate] Could not resolve valid SemVer release tag (got '${LATEST_TAG}'); skipping."
  exit 0
fi

if [[ "${CURRENT_VER}" == "${LATEST_TAG}" ]]; then
  echo "[animus-autoupdate] Already up to date (${CURRENT_VER})."
  exit 0
fi

echo "[animus-autoupdate] Updating Animus stable: ${CURRENT_VER:-none} -> ${LATEST_TAG}"

if [[ -x "${INSTALLER_TARGET}" ]]; then
  "${INSTALLER_TARGET}" --version "${LATEST_TAG}" --repo "${REPO}"
else
  TMP_INST="$(mktemp)"
  trap 'rm -f "${TMP_INST}"' EXIT
  curl -fsSL --max-time 30 "https://raw.githubusercontent.com/${REPO}/${LATEST_TAG}/scripts/install-stable-macos.sh" -o "${TMP_INST}"
  chmod 0700 "${TMP_INST}"
  "${TMP_INST}" --version "${LATEST_TAG}" --repo "${REPO}"
fi
