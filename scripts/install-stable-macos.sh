#!/usr/bin/env bash
# ==============================================================================
# Animus macOS Stable Channel Installer & Atomic Rollback Tool
#
# Strict guarantees:
#   - Installs ONLY official GitHub Release artifacts (verifies SHA256SUMS & codesign).
#   - Prefers ultra-compact `.tar.zst` archives when `zstd` is installed and listed
#     in Release `SHA256SUMS`, seamlessly falling back to `.tar.gz`.
#   - Supports Route A Multicall package layout (`animus`, standalone `<2ms` `animus-hook`,
#     and symlink `animus-daemon -> animus` for 100% LaunchAgent & CLI compatibility)
#     as well as legacy dual-binary releases.
#   - Targets ONLY the `stable` channel:
#       App:      /Applications/Animus.app (wiki.veritas.animus)
#       Profile:  $HOME/.animus/
#       Binaries: $HOME/.local/bin/{animus,animus-daemon,animus-hook}
#   - Atomically preserves $HOME/.animus/backups/Animus.prev.app.bak,
#     $HOME/.animus/backups/bin-<prev-ver>/, and
#     $HOME/.animus/backups/config-<prev-ver>-<stamp>/ before upgrading.
#   - Supports `--rollback` for instant atomic recovery of App + CLI/Daemon/Hook + config.
#   - NEVER touches `Animus Dev.app` or `$HOME/.animus-dev/`.
# ==============================================================================
set -euo pipefail

REPO="veritaswiki/animus"
VERSION=""
ROLLBACK=false
DRY_RUN=false

APP_TARGET="/Applications/Animus.app"
LEGACY_APP_PREV="/Applications/Animus.prev.app"
PROFILE_DIR="${HOME}/.animus"
BACKUP_ROOT="${PROFILE_DIR}/backups"
APP_PREV="${BACKUP_ROOT}/Animus.prev.app.bak"
VERSION_FILE="${PROFILE_DIR}/stable-version.txt"
PREV_VERSION_FILE="${BACKUP_ROOT}/prev-version.txt"
BIN_DIR="${HOME}/.local/bin"
BINARIES=(animus animus-daemon animus-hook)
LAUNCH_AGENT_LABEL="wiki.veritas.animus.daemon"
LAUNCH_AGENT_PLIST="${HOME}/Library/LaunchAgents/${LAUNCH_AGENT_LABEL}.plist"
DAEMON_HEALTH_URL="http://127.0.0.1:17420/api/v1/health"

usage() {
  cat <<EOF
Usage: $0 [vX.Y.Z] [--version vX.Y.Z] [--repo owner/name] [--rollback] [--dry-run]

Options:
  vX.Y.Z             Positional SemVer release tag (equivalent to --version vX.Y.Z)
  --version vX.Y.Z   Install a specific SemVer release tag (default: latest stable Release)
  --repo owner/name  GitHub repository (default: veritaswiki/animus)
  --rollback         Atomically restore previous Animus.app backup, CLI/Daemon/Hook binaries & latest config backup
  --dry-run          Print planned operations without modifying disk
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      if [[ $# -lt 2 || -z "${2:-}" ]]; then
        echo "[install-stable] ERROR: --version requires a vX.Y.Z value." >&2
        usage >&2
        exit 2
      fi
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${1#--version=}"
      shift
      ;;
    --repo)
      if [[ $# -lt 2 || -z "${2:-}" ]]; then
        echo "[install-stable] ERROR: --repo requires an owner/name value." >&2
        usage >&2
        exit 2
      fi
      REPO="$2"
      shift 2
      ;;
    --repo=*)
      REPO="${1#--repo=}"
      shift
      ;;
    --rollback)
      ROLLBACK=true
      shift
      ;;
    --dry-run)
      DRY_RUN=true
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      echo "[install-stable] Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
    *)
      if [[ -z "${VERSION}" ]]; then
        VERSION="$1"
        shift
      else
        echo "[install-stable] Unexpected extra argument: $1 (version already set to '${VERSION}')" >&2
        usage >&2
        exit 2
      fi
      ;;
  esac
done

export ANIMUS_CHANNEL="stable"

if [[ "$(uname -s)" != "Darwin" && "${DRY_RUN}" != "true" ]]; then
  echo "[install-stable] ERROR: this installer targets macOS (Darwin). Pass --dry-run to inspect on other OSes." >&2
  exit 1
fi

atomic_install_binary() {
  local src="$1"
  local dst="$2"
  local dst_dir
  dst_dir="$(dirname "${dst}")"
  local base
  base="$(basename "${dst}")"
  local stage="${dst_dir}/.${base}.staging.$$"
  install -m 0755 "${src}" "${stage}"
  mv -f "${stage}" "${dst}"
}

atomic_install_symlink() {
  local link_target="$1"
  local dst="$2"
  local dst_dir
  dst_dir="$(dirname "${dst}")"
  local base
  base="$(basename "${dst}")"
  local stage="${dst_dir}/.${base}.symlink.$$"
  rm -f "${stage}"
  ln -s "${link_target}" "${stage}"
  mv -f "${stage}" "${dst}"
}

extract_archive() {
  local archive="$1"
  local dest="$2"
  if [[ "${archive}" == *.tar.zst ]]; then
    zstd -dc "${archive}" | tar -xf - -C "${dest}"
  else
    tar -xzf "${archive}" -C "${dest}"
  fi
}

select_archive_format() {
  local base_name="$1"
  local sums_path="$2"
  if command -v zstd >/dev/null 2>&1 && grep -qE "[[:space:]]${base_name}\.tar\.zst$" "${sums_path}"; then
    printf '%s.tar.zst\n' "${base_name}"
  else
    printf '%s.tar.gz\n' "${base_name}"
  fi
}

resolve_rollback_bin_backup() {
  if [[ -f "${PREV_VERSION_FILE}" ]]; then
    local prev_ver
    prev_ver="$(tr -cd 'A-Za-z0-9._-' < "${PREV_VERSION_FILE}")"
    if [[ -n "${prev_ver}" && -d "${BACKUP_ROOT}/bin-${prev_ver}" ]]; then
      printf '%s\n' "${BACKUP_ROOT}/bin-${prev_ver}"
      return 0
    fi
  fi
  if [[ -d "${BACKUP_ROOT}" ]]; then
    ls -1dt "${BACKUP_ROOT}"/bin-* 2>/dev/null | head -n 1 || true
  fi
}

probe_daemon_health_version() {
  local expected_raw="${1:-}"
  local expected_ver="${expected_raw#v}"
  if ! command -v curl >/dev/null 2>&1; then
    return 0
  fi

  local health_json=""
  health_json="$(curl -fsS --max-time 3 "${DAEMON_HEALTH_URL}" 2>/dev/null || true)"
  if [[ -z "${health_json}" ]]; then
    echo "[install-stable] NOTE: ${DAEMON_HEALTH_URL} did not respond within 3s (daemon may still be warming up or using UDS-only)."
    return 0
  fi

  local running_ver=""
  if command -v python3 >/dev/null 2>&1; then
    running_ver="$(printf '%s' "${health_json}" | python3 -c 'import json,sys
try:
  d = json.load(sys.stdin)
  print(d.get("version", ""))
except Exception:
  pass
' 2>/dev/null || true)"
  else
    running_ver="$(printf '%s' "${health_json}" | sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1 || true)"
  fi

  if [[ -z "${running_ver}" ]]; then
    echo "[install-stable] Health endpoint ${DAEMON_HEALTH_URL} responded OK."
  elif [[ -n "${expected_ver}" && "${expected_ver}" != "initial" && "${running_ver}" == "${expected_ver}" ]]; then
    echo "[install-stable] Verified running daemon health (${DAEMON_HEALTH_URL}): version=${running_ver} matches ${expected_raw}."
  elif [[ -n "${expected_ver}" && "${expected_ver}" != "initial" ]]; then
    echo "[install-stable] WARNING: daemon health (${DAEMON_HEALTH_URL}) reported version=${running_ver} (expected ${expected_ver})." >&2
  else
    echo "[install-stable] Daemon health (${DAEMON_HEALTH_URL}) active: version=${running_ver}."
  fi
}

reload_launch_agent() {
  local expected_ver="${1:-}"
  if ! command -v launchctl >/dev/null 2>&1; then
    echo "[install-stable] launchctl not available; skipping LaunchAgent reload."
    return 0
  fi

  local uid_num
  uid_num="$(id -u)"
  local domain="gui/${uid_num}"
  local target="${domain}/${LAUNCH_AGENT_LABEL}"
  local reloaded=false

  if launchctl print "${target}" >/dev/null 2>&1; then
    echo "[install-stable] Hot-reloading loaded LaunchAgent via launchctl kickstart -k ${target}..."
    if launchctl kickstart -k "${target}"; then
      reloaded=true
    else
      echo "[install-stable] WARNING: launchctl kickstart -k ${target} exited non-zero." >&2
    fi
  elif [[ -f "${LAUNCH_AGENT_PLIST}" ]]; then
    echo "[install-stable] Bootstrapping LaunchAgent ${LAUNCH_AGENT_LABEL} from ${LAUNCH_AGENT_PLIST}..."
    if launchctl bootstrap "${domain}" "${LAUNCH_AGENT_PLIST}" 2>/dev/null || launchctl print "${target}" >/dev/null 2>&1; then
      launchctl kickstart -k "${target}" || true
      reloaded=true
    else
      echo "[install-stable] WARNING: failed to bootstrap ${LAUNCH_AGENT_PLIST}; start daemon manually if needed." >&2
    fi
  else
    echo "[install-stable] LaunchAgent ${LAUNCH_AGENT_LABEL} not installed/loaded; skipping daemon reload."
    return 0
  fi

  if [[ "${reloaded}" == "true" ]]; then
    sleep 2
    probe_daemon_health_version "${expected_ver}"
  fi
}

do_rollback() {
  local tmp_swap="/Applications/.Animus.rollback-tmp.$$.app"
  local rollback_stage="/Applications/.Animus.rollback-stage.$$.app"
  local backup_app_src="${APP_PREV}"
  if [[ ! -d "${backup_app_src}" && -d "${LEGACY_APP_PREV}" ]]; then
    backup_app_src="${LEGACY_APP_PREV}"
  fi
  local latest_bin_backup=""
  latest_bin_backup="$(resolve_rollback_bin_backup)"
  local latest_config_backup=""
  if [[ -d "${BACKUP_ROOT}" ]]; then
    latest_config_backup="$(ls -1dt "${BACKUP_ROOT}"/config-* 2>/dev/null | head -n 1 || true)"
  fi

  if [[ "${DRY_RUN}" == "true" ]]; then
    local app_status="missing"
    [[ -d "${backup_app_src}" ]] && app_status="present"
    cat <<EOF
[dry-run] Channel:       stable (ANIMUS_CHANNEL=stable)
[dry-run] App rollback:  ${APP_TARGET} <- ${backup_app_src} (${app_status})
                         cp -pR ${backup_app_src} -> ${rollback_stage}; mv ${APP_TARGET} -> ${tmp_swap}; mv ${rollback_stage} -> ${APP_TARGET}; rm -rf ${tmp_swap}
[dry-run] Bin rollback:  ${BIN_DIR}/{animus,animus-daemon,animus-hook} <- ${latest_bin_backup:-${BACKUP_ROOT}/bin-<prev-ver>}
[dry-run] Config restore: ${PROFILE_DIR}/config.toml <- ${latest_config_backup:-${BACKUP_ROOT}/config-<prev-ver>-<stamp>}/config.toml
[dry-run] Version file:  ${VERSION_FILE} <- ${PREV_VERSION_FILE}
[dry-run] Daemon reload: launchctl kickstart -k gui/$(id -u)/${LAUNCH_AGENT_LABEL} (if loaded/present) + health probe ${DAEMON_HEALTH_URL}
EOF
    return 0
  fi

  if [[ ! -d "${backup_app_src}" ]]; then
    echo "[install-stable] ERROR: no previous backup app found at ${APP_PREV} (or legacy ${LEGACY_APP_PREV})." >&2
    exit 1
  fi

  echo "[install-stable] Rolling back ${APP_TARGET} <- ${backup_app_src}"
  rm -rf "${tmp_swap}" "${rollback_stage}"
  cp -pR "${backup_app_src}" "${rollback_stage}"
  if [[ -d "${APP_TARGET}" ]]; then
    mv "${APP_TARGET}" "${tmp_swap}"
  fi
  mv "${rollback_stage}" "${APP_TARGET}"
  rm -rf "${tmp_swap}"
  if [[ "${backup_app_src}" == "${LEGACY_APP_PREV}" ]]; then
    rm -rf "${LEGACY_APP_PREV}"
  fi

  if [[ -n "${latest_bin_backup}" && -d "${latest_bin_backup}" ]]; then
    mkdir -p "${BIN_DIR}"
    local restored_count=0
    for bin_name in "${BINARIES[@]}"; do
      if [[ -L "${latest_bin_backup}/${bin_name}" ]]; then
        local target_link
        target_link="$(readlink "${latest_bin_backup}/${bin_name}")"
        echo "[install-stable] Restoring symlink ${BIN_DIR}/${bin_name} -> ${target_link}"
        atomic_install_symlink "${target_link}" "${BIN_DIR}/${bin_name}"
        restored_count=$((restored_count + 1))
      elif [[ -f "${latest_bin_backup}/${bin_name}" ]]; then
        echo "[install-stable] Restoring binary ${BIN_DIR}/${bin_name} <- ${latest_bin_backup}/${bin_name}"
        atomic_install_binary "${latest_bin_backup}/${bin_name}" "${BIN_DIR}/${bin_name}"
        restored_count=$((restored_count + 1))
      fi
    done
    if [[ "${restored_count}" -eq 0 ]]; then
      echo "[install-stable] WARNING: backup directory ${latest_bin_backup} contained no binaries to restore." >&2
    fi
  else
    echo "[install-stable] WARNING: no CLI/Daemon/Hook binary backup found under ${BACKUP_ROOT}/bin-*." >&2
  fi

  if [[ -n "${latest_config_backup}" && -f "${latest_config_backup}/config.toml" ]]; then
    echo "[install-stable] Restoring config from ${latest_config_backup}/config.toml"
    cp "${latest_config_backup}/config.toml" "${PROFILE_DIR}/config.toml"
  fi

  local restored_ver=""
  if [[ -f "${PREV_VERSION_FILE}" ]]; then
    restored_ver="$(tr -cd 'A-Za-z0-9._-' < "${PREV_VERSION_FILE}")"
    if [[ -n "${restored_ver}" && "${restored_ver}" != "initial" ]]; then
      printf '%s\n' "${restored_ver}" > "${VERSION_FILE}"
    elif [[ "${restored_ver}" == "initial" ]]; then
      rm -f "${VERSION_FILE}"
    fi
  fi

  reload_launch_agent "${restored_ver}"
  echo "[install-stable] Rollback complete."
}

if [[ "${ROLLBACK}" == "true" ]]; then
  do_rollback
  exit 0
fi

resolve_latest_version() {
  if command -v gh >/dev/null 2>&1; then
    gh release view --repo "${REPO}" --json tagName,isPrerelease \
      --jq 'if .isPrerelease then error("prerelease rejected") else .tagName end'
  else
    curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
      | python3 -c 'import json,sys; d=json.load(sys.stdin); assert not d.get("prerelease"), "prerelease rejected"; print(d["tag_name"])'
  fi
}

if [[ -z "${VERSION}" ]]; then
  VERSION="$(resolve_latest_version)"
fi

if [[ ! "${VERSION}" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "[install-stable] ERROR: refusing non-SemVer tag '${VERSION}'. Only stable vX.Y.Z tags are allowed." >&2
  exit 1
fi

ARCH="$(uname -m)"
if [[ "${ARCH}" != "arm64" && "${DRY_RUN}" != "true" ]]; then
  echo "[install-stable] ERROR: expected Apple Silicon (arm64), found ${ARCH}." >&2
  exit 1
fi

BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
APP_BASE="Animus-${VERSION}-darwin-arm64"
RUST_BASE="animus-${VERSION}-aarch64-apple-darwin"
SUMS_FILE="SHA256SUMS"

PREV_VER="initial"
if [[ -f "${VERSION_FILE}" ]]; then
  PREV_VER="$(tr -cd 'A-Za-z0-9._-' < "${VERSION_FILE}")"
  [[ -z "${PREV_VER}" ]] && PREV_VER="initial"
fi

if [[ "${DRY_RUN}" == "true" ]]; then
  PREFERRED_EXT="tar.gz"
  if command -v zstd >/dev/null 2>&1; then
    PREFERRED_EXT="tar.zst (fallback: tar.gz)"
  fi
  cat <<EOF
[dry-run] Channel:       stable (ANIMUS_CHANNEL=stable)
[dry-run] Release:       ${REPO} @ ${VERSION}
[dry-run] Archive mode:  ${PREFERRED_EXT}
[dry-run] Downloads:     ${BASE_URL}/${SUMS_FILE}
                         ${BASE_URL}/${APP_BASE}.tar.{zst|gz}
                         ${BASE_URL}/${RUST_BASE}.tar.{zst|gz}
[dry-run] Verification:  shasum -a 256 -c SHA256SUMS + codesign --verify --deep --strict Animus.app
[dry-run] App target:    ${APP_TARGET} (previous saved to ${APP_PREV})
[dry-run] Bin target:    ${BIN_DIR}/{animus,animus-daemon,animus-hook} (Route A multicall symlink supported; backup: ${BACKUP_ROOT}/bin-${PREV_VER}/)
[dry-run] Profile dir:   ${PROFILE_DIR} (config backed up under ${BACKUP_ROOT}/config-${PREV_VER}-<stamp>/)
[dry-run] Daemon reload: launchctl kickstart -k gui/$(id -u)/${LAUNCH_AGENT_LABEL} (if loaded/present) + health probe ${DAEMON_HEALTH_URL}
EOF
  exit 0
fi

WORKDIR="$(mktemp -d)"
STAGE_APP="/Applications/.Animus.staging.$$.app"
APP_PREV_STAGE=""
trap 'rm -rf "${WORKDIR}" "${STAGE_APP}"; [[ -n "${APP_PREV_STAGE}" ]] && rm -rf "${APP_PREV_STAGE}" || true' EXIT

echo "[install-stable] Downloading ${VERSION} checksums from ${REPO}..."
curl -fsSL "${BASE_URL}/${SUMS_FILE}" -o "${WORKDIR}/${SUMS_FILE}"

APP_ARCHIVE="$(select_archive_format "${APP_BASE}" "${WORKDIR}/${SUMS_FILE}")"
RUST_ARCHIVE="$(select_archive_format "${RUST_BASE}" "${WORKDIR}/${SUMS_FILE}")"

echo "[install-stable] Downloading ${APP_ARCHIVE} and ${RUST_ARCHIVE}..."
curl -fsSL "${BASE_URL}/${APP_ARCHIVE}" -o "${WORKDIR}/${APP_ARCHIVE}"
curl -fsSL "${BASE_URL}/${RUST_ARCHIVE}" -o "${WORKDIR}/${RUST_ARCHIVE}"

echo "[install-stable] Verifying SHA256SUMS..."
(
  cd "${WORKDIR}"
  grep -E "[[:space:]](${APP_ARCHIVE}|${RUST_ARCHIVE})$" "${SUMS_FILE}" > SHA256SUMS.filtered
  if [[ "$(wc -l < SHA256SUMS.filtered | tr -d ' ')" -ne 2 ]]; then
    echo "[install-stable] ERROR: expected release archives missing from SHA256SUMS." >&2
    exit 1
  fi
  shasum -a 256 -c SHA256SUMS.filtered
)

mkdir -p "${PROFILE_DIR}" "${PROFILE_DIR}/run" "${PROFILE_DIR}/gemini" "${BACKUP_ROOT}" "${BIN_DIR}"
chmod 700 "${PROFILE_DIR}/run" "${BACKUP_ROOT}"

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
BACKUP_DIR="${BACKUP_ROOT}/config-${PREV_VER}-${STAMP}"
mkdir -p "${BACKUP_DIR}"
if [[ -f "${PROFILE_DIR}/config.toml" ]]; then
  cp "${PROFILE_DIR}/config.toml" "${BACKUP_DIR}/config.toml"
  echo "[install-stable] Backed up config.toml to ${BACKUP_DIR}/"
fi

# Atomically back up existing CLI/Daemon/Hook binaries & symlinks before overwriting
BIN_BACKUP_DIR="${BACKUP_ROOT}/bin-${PREV_VER}"
BIN_BACKUP_STAGE="${BACKUP_ROOT}/.bin-${PREV_VER}.staging.$$"
rm -rf "${BIN_BACKUP_STAGE}"
mkdir -p "${BIN_BACKUP_STAGE}"
backed_up_bins=0
for bin_name in "${BINARIES[@]}"; do
  if [[ -L "${BIN_DIR}/${bin_name}" ]]; then
    link_target="$(readlink "${BIN_DIR}/${bin_name}")"
    ln -s "${link_target}" "${BIN_BACKUP_STAGE}/${bin_name}"
    backed_up_bins=$((backed_up_bins + 1))
  elif [[ -f "${BIN_DIR}/${bin_name}" ]]; then
    cp -p "${BIN_DIR}/${bin_name}" "${BIN_BACKUP_STAGE}/${bin_name}"
    backed_up_bins=$((backed_up_bins + 1))
  fi
done
if [[ "${backed_up_bins}" -gt 0 ]]; then
  rm -rf "${BIN_BACKUP_DIR}"
  mv "${BIN_BACKUP_STAGE}" "${BIN_BACKUP_DIR}"
  echo "[install-stable] Backed up ${backed_up_bins} binary/symlink entry(ies) to ${BIN_BACKUP_DIR}/"
else
  rm -rf "${BIN_BACKUP_STAGE}"
fi

echo "[install-stable] Extracting verified archives..."
mkdir -p "${WORKDIR}/app" "${WORKDIR}/bin"
extract_archive "${WORKDIR}/${APP_ARCHIVE}" "${WORKDIR}/app"
extract_archive "${WORKDIR}/${RUST_ARCHIVE}" "${WORKDIR}/bin"

if [[ ! -d "${WORKDIR}/app/Animus.app" ]]; then
  echo "[install-stable] ERROR: archive ${APP_ARCHIVE} did not contain Animus.app." >&2
  exit 1
fi

echo "[install-stable] Verifying Animus.app bundle signature (codesign --verify --deep --strict)..."
if ! codesign --verify --deep --strict "${WORKDIR}/app/Animus.app"; then
  echo "[install-stable] ERROR: codesign verification failed for Animus.app; aborting upgrade." >&2
  exit 1
fi

rm -rf "${STAGE_APP}"
cp -pR "${WORKDIR}/app/Animus.app" "${STAGE_APP}"

if [[ -d "${APP_TARGET}" ]]; then
  APP_PREV_STAGE="${BACKUP_ROOT}/.Animus.prev.$$.staging"
  rm -rf "${APP_PREV_STAGE}"
  cp -pR "${APP_TARGET}" "${APP_PREV_STAGE}"
  rm -rf "${APP_PREV}"
  mv "${APP_PREV_STAGE}" "${APP_PREV}"
  rm -rf "${APP_TARGET}"
fi
mv "${STAGE_APP}" "${APP_TARGET}"
if [[ -d "${LEGACY_APP_PREV}" ]]; then
  rm -rf "${LEGACY_APP_PREV}"
  echo "[install-stable] Removed legacy ${LEGACY_APP_PREV} (backup now stored under ${APP_PREV})."
fi

# Install Route A Multicall (`animus` + symlink `animus-daemon -> animus` + standalone `animus-hook`)
# or legacy dual-binary layout transparently so LaunchAgent `wiki.veritas.animus.daemon` always works.
if [[ -f "${WORKDIR}/bin/animus" ]]; then
  atomic_install_binary "${WORKDIR}/bin/animus" "${BIN_DIR}/animus"
fi
if [[ -f "${WORKDIR}/bin/animus-hook" ]]; then
  atomic_install_binary "${WORKDIR}/bin/animus-hook" "${BIN_DIR}/animus-hook"
fi
if [[ -L "${WORKDIR}/bin/animus-daemon" ]]; then
  daemon_link_target="$(readlink "${WORKDIR}/bin/animus-daemon")"
  atomic_install_symlink "${daemon_link_target}" "${BIN_DIR}/animus-daemon"
elif [[ -f "${WORKDIR}/bin/animus-daemon" ]]; then
  atomic_install_binary "${WORKDIR}/bin/animus-daemon" "${BIN_DIR}/animus-daemon"
elif [[ -f "${BIN_DIR}/animus" ]]; then
  atomic_install_symlink "animus" "${BIN_DIR}/animus-daemon"
fi

printf '%s\n' "${PREV_VER}" > "${PREV_VERSION_FILE}"
printf '%s\n' "${VERSION}" > "${VERSION_FILE}"
reload_launch_agent "${VERSION}"
echo "[install-stable] Installed Animus ${VERSION} (${APP_ARCHIVE}, ${RUST_ARCHIVE}) to ${APP_TARGET} and ${BIN_DIR}."
echo "[install-stable] Previous version preserved at ${APP_PREV} and ${BIN_BACKUP_DIR} (run '$0 --rollback' to revert)."
