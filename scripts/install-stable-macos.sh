#!/usr/bin/env bash
# ==============================================================================
# Animus macOS Stable Channel Installer & Atomic Rollback Tool
#
# Strict guarantees:
#   - Installs ONLY official GitHub Release artifacts (verifies SHA256SUMS).
#   - Targets ONLY the `stable` channel:
#       App:     /Applications/Animus.app (wiki.veritas.animus)
#       Profile: $HOME/.animus/
#   - Atomically preserves /Applications/Animus.prev.app and
#     $HOME/.animus/backups/config-<prev-version>/ before upgrading.
#   - Supports `--rollback` for instant recovery.
#   - NEVER touches `Animus Dev.app` or `$HOME/.animus-dev/`.
# ==============================================================================
set -euo pipefail

REPO="veritaswiki/animus"
VERSION=""
ROLLBACK=false
DRY_RUN=false

APP_TARGET="/Applications/Animus.app"
APP_PREV="/Applications/Animus.prev.app"
PROFILE_DIR="${HOME}/.animus"
BACKUP_ROOT="${PROFILE_DIR}/backups"
VERSION_FILE="${PROFILE_DIR}/stable-version.txt"
BIN_DIR="${HOME}/.local/bin"

usage() {
  cat <<EOF
Usage: $0 [--version vX.Y.Z] [--repo owner/name] [--rollback] [--dry-run]

Options:
  --version vX.Y.Z   Install a specific SemVer release tag (default: latest stable Release)
  --repo owner/name  GitHub repository (default: veritaswiki/animus)
  --rollback         Atomically restore /Applications/Animus.prev.app and latest config backup
  --dry-run          Print planned operations without modifying disk
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      VERSION="$2"
      shift 2
      ;;
    --repo)
      REPO="$2"
      shift 2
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
    *)
      echo "[install-stable] Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

export ANIMUS_CHANNEL="stable"

if [[ "$(uname -s)" != "Darwin" && "${DRY_RUN}" != "true" ]]; then
  echo "[install-stable] ERROR: this installer targets macOS (Darwin). Pass --dry-run to inspect on other OSes." >&2
  exit 1
fi

do_rollback() {
  if [[ ! -d "${APP_PREV}" ]]; then
    echo "[install-stable] ERROR: no previous backup app found at ${APP_PREV}." >&2
    exit 1
  fi

  local tmp_swap="/Applications/Animus.rollback-tmp.app"
  echo "[install-stable] Rolling back ${APP_TARGET} <- ${APP_PREV}"
  if [[ "${DRY_RUN}" == "true" ]]; then
    echo "[dry-run] mv ${APP_TARGET} -> ${tmp_swap}; mv ${APP_PREV} -> ${APP_TARGET}; rm -rf ${tmp_swap}"
  else
    rm -rf "${tmp_swap}"
    if [[ -d "${APP_TARGET}" ]]; then
      mv "${APP_TARGET}" "${tmp_swap}"
    fi
    mv "${APP_PREV}" "${APP_TARGET}"
    rm -rf "${tmp_swap}"
  fi

  if [[ -d "${BACKUP_ROOT}" ]]; then
    local latest_backup
    latest_backup="$(ls -1dt "${BACKUP_ROOT}"/config-* 2>/dev/null | head -n 1 || true)"
    if [[ -n "${latest_backup}" && -f "${latest_backup}/config.toml" ]]; then
      echo "[install-stable] Restoring config from ${latest_backup}/config.toml"
      if [[ "${DRY_RUN}" == "true" ]]; then
        echo "[dry-run] cp ${latest_backup}/config.toml ${PROFILE_DIR}/config.toml"
      else
        cp "${latest_backup}/config.toml" "${PROFILE_DIR}/config.toml"
      fi
    fi
  fi

  echo "[install-stable] Rollback complete."
}

if [[ "${ROLLBACK}" == "true" ]]; then
  do_rollback
  exit 0
fi

resolve_latest_version() {
  if command -v gh >/dev/null 2>&1; then
    gh release view --repo "${REPO}" --json tagName --jq '.tagName'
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
APP_ARCHIVE="Animus-${VERSION}-darwin-arm64.tar.gz"
RUST_ARCHIVE="animus-${VERSION}-aarch64-apple-darwin.tar.gz"
SUMS_FILE="SHA256SUMS"

if [[ "${DRY_RUN}" == "true" ]]; then
  cat <<EOF
[dry-run] Channel:       stable (ANIMUS_CHANNEL=stable)
[dry-run] Release:       ${REPO} @ ${VERSION}
[dry-run] Downloads:     ${BASE_URL}/${SUMS_FILE}
                         ${BASE_URL}/${APP_ARCHIVE}
                         ${BASE_URL}/${RUST_ARCHIVE}
[dry-run] App target:    ${APP_TARGET} (previous saved to ${APP_PREV})
[dry-run] Profile dir:   ${PROFILE_DIR} (config backed up under ${BACKUP_ROOT})
EOF
  exit 0
fi

WORKDIR="$(mktemp -d)"
trap 'rm -rf "${WORKDIR}"' EXIT

echo "[install-stable] Downloading ${VERSION} artifacts from ${REPO}..."
curl -fsSL "${BASE_URL}/${SUMS_FILE}" -o "${WORKDIR}/${SUMS_FILE}"
curl -fsSL "${BASE_URL}/${APP_ARCHIVE}" -o "${WORKDIR}/${APP_ARCHIVE}"
curl -fsSL "${BASE_URL}/${RUST_ARCHIVE}" -o "${WORKDIR}/${RUST_ARCHIVE}"

echo "[install-stable] Verifying SHA256SUMS..."
(
  cd "${WORKDIR}"
  grep -E "(${APP_ARCHIVE}|${RUST_ARCHIVE})$" "${SUMS_FILE}" > SHA256SUMS.filtered
  if [[ "$(wc -l < SHA256SUMS.filtered | tr -d ' ')" -ne 2 ]]; then
    echo "[install-stable] ERROR: expected release archives missing from SHA256SUMS." >&2
    exit 1
  fi
  shasum -a 256 -c SHA256SUMS.filtered
)

mkdir -p "${PROFILE_DIR}" "${PROFILE_DIR}/run" "${PROFILE_DIR}/gemini" "${BACKUP_ROOT}" "${BIN_DIR}"
chmod 700 "${PROFILE_DIR}/run"

PREV_VER="initial"
if [[ -f "${VERSION_FILE}" ]]; then
  PREV_VER="$(tr -cd 'A-Za-z0-9._-' < "${VERSION_FILE}")"
fi
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
BACKUP_DIR="${BACKUP_ROOT}/config-${PREV_VER}-${STAMP}"
mkdir -p "${BACKUP_DIR}"
if [[ -f "${PROFILE_DIR}/config.toml" ]]; then
  cp "${PROFILE_DIR}/config.toml" "${BACKUP_DIR}/config.toml"
  echo "[install-stable] Backed up config.toml to ${BACKUP_DIR}/"
fi

echo "[install-stable] Extracting verified archives..."
mkdir -p "${WORKDIR}/app" "${WORKDIR}/bin"
tar -xzf "${WORKDIR}/${APP_ARCHIVE}" -C "${WORKDIR}/app"
tar -xzf "${WORKDIR}/${RUST_ARCHIVE}" -C "${WORKDIR}/bin"

if [[ ! -d "${WORKDIR}/app/Animus.app" ]]; then
  echo "[install-stable] ERROR: archive ${APP_ARCHIVE} did not contain Animus.app." >&2
  exit 1
fi

# Atomic swap preserving Animus.prev.app for --rollback
STAGE_APP="/Applications/Animus.staging.app"
rm -rf "${STAGE_APP}"
cp -R "${WORKDIR}/app/Animus.app" "${STAGE_APP}"

if [[ -d "${APP_TARGET}" ]]; then
  rm -rf "${APP_PREV}"
  mv "${APP_TARGET}" "${APP_PREV}"
fi
mv "${STAGE_APP}" "${APP_TARGET}"

for bin_name in animus-daemon animus-hook animus; do
  if [[ -f "${WORKDIR}/bin/${bin_name}" ]]; then
    install -m 0755 "${WORKDIR}/bin/${bin_name}" "${BIN_DIR}/${bin_name}"
  fi
done

printf '%s\n' "${VERSION}" > "${VERSION_FILE}"
echo "[install-stable] Installed Animus ${VERSION} to ${APP_TARGET} and ${BIN_DIR}."
echo "[install-stable] Previous version preserved at ${APP_PREV} (run '$0 --rollback' to revert)."
