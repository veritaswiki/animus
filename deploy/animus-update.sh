#!/usr/bin/env bash
# ==============================================================================
# Animus Linux Isolated Auto-Updater & Atomic Rollback (deploy/animus-update.sh)
#
# Installs immutable versioned Animus release bundles into an isolated directory
# (never coupling to a development checkout), verifies SHA-256 fail-closed,
# atomically switches the `current` symlink + bin symlinks, probes healthz, and
# automatically rolls back on restart or health failure.
# ==============================================================================
set -euo pipefail

REPO="${ANIMUS_UPDATE_REPO:-veritaswiki/animus}"
VERSION="latest"
TARGET=""
INSTALL_DIR="${ANIMUS_INSTALL_DIR:-${HOME}/.local/share/animus}"
BIN_DIR="${ANIMUS_BIN_DIR:-${HOME}/.local/bin}"
LOCAL_BUNDLE=""
CHECKSUM_FILE=""
HEALTH_URL="${ANIMUS_HEALTH_URL:-http://127.0.0.1:17420/healthz}"
HEALTH_TIMEOUT=15
RESTART_CMD="systemctl --user try-restart animus-daemon.service"
NO_RESTART=0
KEEP_RELEASES=3
DRY_RUN=0
FORCE=0
DO_ROLLBACK=0

usage() {
  cat << 'USAGE'
Usage: animus-update.sh [OPTIONS]

Options:
  --repo <owner/repo>        GitHub repository (default: veritaswiki/animus)
  --version <tag|latest>     Target release tag (default: latest)
  --target <triple>          Target triple (default: auto-detected Linux arch)
  --install-dir <dir>        Isolated install root (default: $HOME/.local/share/animus)
  --bin-dir <dir>            Symlink bin dir (default: $HOME/.local/bin)
  --local-bundle <path>      Install from local .tar.gz/.tar.zst bundle (offline mode)
  --checksum-file <path>     SHA256SUMS file for --local-bundle (fail-closed)
  --health-url <url>         Health probe URL after switch (empty to skip)
  --health-timeout <secs>    Health probe timeout in seconds (default: 15)
  --restart-cmd <cmd>        Command to restart daemon after switch
  --no-restart               Skip daemon restart after switching symlinks
  --keep <N>                 Number of historical releases to retain (default: 3)
  --rollback                 Atomically roll back to the previous installed release
  --force                    Reinstall even if already on target version
  --dry-run                  Print planned actions without mutating filesystem
  -h, --help                 Show this help message
USAGE
}

log() {
  printf '[animus-update] %s\n' "$*"
}

err() {
  printf '[animus-update] ERROR: %s\n' "$*" >&2
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --repo) REPO="${2:?missing --repo}"; shift 2 ;;
    --version) VERSION="${2:?missing --version}"; shift 2 ;;
    --target) TARGET="${2:?missing --target}"; shift 2 ;;
    --install-dir) INSTALL_DIR="${2:?missing --install-dir}"; shift 2 ;;
    --bin-dir) BIN_DIR="${2:?missing --bin-dir}"; shift 2 ;;
    --local-bundle) LOCAL_BUNDLE="${2:?missing --local-bundle}"; shift 2 ;;
    --checksum-file) CHECKSUM_FILE="${2:?missing --checksum-file}"; shift 2 ;;
    --health-url) HEALTH_URL="${2:-}"; shift 2 ;;
    --health-timeout) HEALTH_TIMEOUT="${2:?missing --health-timeout}"; shift 2 ;;
    --restart-cmd) RESTART_CMD="${2:?missing --restart-cmd}"; shift 2 ;;
    --no-restart) NO_RESTART=1; shift ;;
    --keep) KEEP_RELEASES="${2:?missing --keep}"; shift 2 ;;
    --rollback) DO_ROLLBACK=1; shift ;;
    --force) FORCE=1; shift ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) err "unknown option: $1"; usage >&2; exit 2 ;;
  esac
done

detect_target() {
  local arch
  arch="$(uname -m)"
  case "$arch" in
    x86_64|amd64) printf 'x86_64-unknown-linux-gnu' ;;
    aarch64|arm64) printf 'aarch64-unknown-linux-gnu' ;;
    *) err "unsupported architecture: ${arch}"; exit 1 ;;
  esac
}

if [[ -z "$TARGET" ]]; then
  TARGET="$(detect_target)"
fi

RELEASES_DIR="${INSTALL_DIR}/releases"
CURRENT_LINK="${INSTALL_DIR}/current"
PREV_FILE="${INSTALL_DIR}/previous_version"
LOCK_FILE="${INSTALL_DIR}/.update.lock"

current_version() {
  if [[ -L "$CURRENT_LINK" ]]; then
    basename "$(readlink -f "$CURRENT_LINK")"
  else
    printf ''
  fi
}

atomic_switch_release() {
  local release_dir="$1"
  local tmp_link="${INSTALL_DIR}/.current.tmp.$$"
  ln -sfn "$release_dir" "$tmp_link"
  mv -Tf "$tmp_link" "$CURRENT_LINK"

  mkdir -p "$BIN_DIR"
  local bin_name candidate tmp_bin
  for bin_name in animus animus-daemon animus-hook; do
    candidate=""
    if [[ -x "${release_dir}/bin/${bin_name}" ]]; then
      candidate="${CURRENT_LINK}/bin/${bin_name}"
    elif [[ -x "${release_dir}/${bin_name}" ]]; then
      candidate="${CURRENT_LINK}/${bin_name}"
    fi
    if [[ -n "$candidate" ]]; then
      tmp_bin="${BIN_DIR}/.${bin_name}.tmp.$$"
      ln -sfn "$candidate" "$tmp_bin"
      mv -Tf "$tmp_bin" "${BIN_DIR}/${bin_name}"
    fi
  done
}

run_restart() {
  if [[ "$NO_RESTART" -eq 1 || -z "$RESTART_CMD" ]]; then
    return 0
  fi
  bash -c "$RESTART_CMD"
}

probe_health() {
  if [[ -z "$HEALTH_URL" ]]; then
    return 0
  fi
  local deadline=$(( $(date +%s) + HEALTH_TIMEOUT ))
  while (( $(date +%s) <= deadline )); do
    if curl -fsS --max-time 2 "$HEALTH_URL" >/dev/null 2>&1; then
      return 0
    fi
    sleep 1
  done
  return 1
}

verify_sha256_entry() {
  local archive_path="$1"
  local sums_path="$2"
  local archive_base expected actual line fname hash

  if [[ ! -f "$sums_path" ]]; then
    err "checksum file not found (fail-closed): ${sums_path}"
    return 1
  fi

  archive_base="$(basename "$archive_path")"
  expected=""
  while IFS= read -r line || [[ -n "$line" ]]; do
    [[ -z "$line" || "$line" == \#* ]] && continue
    hash="${line%%[[:space:]]*}"
    fname="${line#*"${hash}"}"
    fname="${fname#"${fname%%[![:space:]]*}"}"
    fname="${fname#\*}"
    if [[ "$fname" == "$archive_base" || "$(basename "$fname")" == "$archive_base" ]]; then
      expected="$hash"
      break
    fi
  done < "$sums_path"

  if [[ -z "$expected" ]]; then
    err "archive '${archive_base}' missing from checksum file (fail-closed)"
    return 1
  fi
  if [[ ! "$expected" =~ ^[0-9a-fA-F]{64}$ ]]; then
    err "malformed SHA-256 entry for '${archive_base}'"
    return 1
  fi

  actual="$(sha256sum "$archive_path" | awk '{print $1}')"
  if [[ "${actual,,}" != "${expected,,}" ]]; then
    err "SHA-256 mismatch for ${archive_base}: expected=${expected} actual=${actual}"
    return 1
  fi
  log "SHA-256 verified: ${archive_base}"
}

validate_tar_entries() {
  local archive_path="$1"
  local listing entry
  case "$archive_path" in
    *.tar.zst) listing="$(zstd -dc "$archive_path" | tar -tf -)" ;;
    *) listing="$(tar -tzf "$archive_path")" ;;
  esac
  while IFS= read -r entry; do
    [[ -z "$entry" ]] && continue
    if [[ "$entry" == /* || "$entry" == *".."* ]]; then
      err "unsafe tar entry rejected (fail-closed): ${entry}"
      return 1
    fi
  done <<< "$listing"
}

prune_old_releases() {
  local active_ver="$1"
  local prev_ver="$2"
  local keep="$KEEP_RELEASES"
  [[ ! -d "$RELEASES_DIR" ]] && return 0

  local dirs=()
  local d
  while IFS= read -r d; do
    [[ -n "$d" ]] && dirs+=("$d")
  done < <(ls -1t "$RELEASES_DIR" 2>/dev/null || true)

  local kept=0
  for d in "${dirs[@]}"; do
    if [[ "$d" == "$active_ver" || ( -n "$prev_ver" && "$d" == "$prev_ver" ) ]]; then
      kept=$((kept + 1))
      continue
    fi
    if (( kept < keep )); then
      kept=$((kept + 1))
      continue
    fi
    log "pruning old release: ${d}"
    rm -rf "${RELEASES_DIR:?}/${d}"
  done
}

# Handle explicit --rollback
if [[ "$DO_ROLLBACK" -eq 1 ]]; then
  if [[ ! -f "$PREV_FILE" ]]; then
    err "no previous release recorded in ${PREV_FILE}"
    exit 1
  fi
  prev_ver="$(tr -d '[:space:]' < "$PREV_FILE")"
  prev_dir="${RELEASES_DIR}/${prev_ver}"
  if [[ -z "$prev_ver" || ! -d "$prev_dir" ]]; then
    err "recorded previous release '${prev_ver}' does not exist"
    exit 1
  fi
  if [[ "$DRY_RUN" -eq 1 ]]; then
    log "[dry-run] would roll back current -> ${prev_dir}"
    exit 0
  fi
  atomic_switch_release "$prev_dir"
  run_restart
  if ! probe_health; then
    err "health check failed after manual rollback to ${prev_ver}"
    exit 1
  fi
  log "rolled back to ${prev_ver}"
  exit 0
fi

WORK_TMP="$(mktemp -d "${TMPDIR:-/tmp}/animus-update.XXXXXX")"
cleanup() {
  rm -rf "$WORK_TMP"
}
trap cleanup EXIT

ARCHIVE_PATH=""
SUMS_PATH=""

if [[ -n "$LOCAL_BUNDLE" ]]; then
  if [[ ! -f "$LOCAL_BUNDLE" ]]; then
    err "local bundle not found: ${LOCAL_BUNDLE}"
    exit 1
  fi
  ARCHIVE_PATH="$LOCAL_BUNDLE"
  if [[ -n "$CHECKSUM_FILE" ]]; then
    SUMS_PATH="$CHECKSUM_FILE"
  else
    SUMS_PATH="$(dirname "$LOCAL_BUNDLE")/SHA256SUMS"
  fi
  if [[ "$VERSION" == "latest" ]]; then
    base="$(basename "$LOCAL_BUNDLE")"
    if [[ "$base" =~ ^animus-(v?[0-9]+\.[0-9]+\.[0-9]+[^-]*)- ]]; then
      VERSION="${BASH_REMATCH[1]}"
    else
      err "cannot infer --version from bundle name '${base}'; pass --version explicitly"
      exit 1
    fi
  fi
else
  if [[ "$VERSION" == "latest" ]]; then
    api_json="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest")"
    VERSION="$(printf '%s' "$api_json" | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
    if [[ -z "$VERSION" ]]; then
      err "failed to resolve latest release tag from ${REPO}"
      exit 1
    fi
  fi
  base_url="https://github.com/${REPO}/releases/download/${VERSION}"
  ARCHIVE_NAME="animus-${VERSION}-${TARGET}.tar.gz"
  ARCHIVE_PATH="${WORK_TMP}/${ARCHIVE_NAME}"
  SUMS_PATH="${WORK_TMP}/SHA256SUMS"
  if [[ "$DRY_RUN" -eq 1 ]]; then
    log "[dry-run] repo=${REPO} version=${VERSION} target=${TARGET} install_dir=${INSTALL_DIR}"
    exit 0
  fi
  log "downloading ${VERSION} checksums and archive..."
  curl -fsSL "${base_url}/SHA256SUMS" -o "$SUMS_PATH"
  curl -fsSL "${base_url}/${ARCHIVE_NAME}" -o "$ARCHIVE_PATH"
fi

if [[ ! "$VERSION" =~ ^v?[0-9A-Za-z._-]+$ ]]; then
  err "invalid version identifier: ${VERSION}"
  exit 1
fi

PREV_VERSION="$(current_version)"
if [[ "$PREV_VERSION" == "$VERSION" && "$FORCE" -ne 1 ]]; then
  log "already at version ${VERSION}; skipping (idempotent)"
  exit 0
fi

if [[ "$DRY_RUN" -eq 1 ]]; then
  log "[dry-run] would install ${VERSION} from ${ARCHIVE_PATH} into ${RELEASES_DIR}/${VERSION} (prev=${PREV_VERSION:-none})"
  exit 0
fi

mkdir -p "$RELEASES_DIR"
exec 9>"$LOCK_FILE"
flock -n 9 || { err "another animus-update instance is running"; exit 1; }

verify_sha256_entry "$ARCHIVE_PATH" "$SUMS_PATH"
validate_tar_entries "$ARCHIVE_PATH"

STAGE_DIR="${WORK_TMP}/stage"
mkdir -p "$STAGE_DIR"
case "$ARCHIVE_PATH" in
  *.tar.zst) zstd -dc "$ARCHIVE_PATH" | tar -xf - -C "$STAGE_DIR" ;;
  *) tar -xzf "$ARCHIVE_PATH" -C "$STAGE_DIR" ;;
esac

if [[ ! -x "${STAGE_DIR}/animus-daemon" && ! -x "${STAGE_DIR}/bin/animus-daemon" ]]; then
  err "release archive does not contain an executable animus-daemon binary"
  exit 1
fi

TARGET_RELEASE_DIR="${RELEASES_DIR}/${VERSION}"
rm -rf "$TARGET_RELEASE_DIR"
mv "$STAGE_DIR" "$TARGET_RELEASE_DIR"

if [[ -n "$PREV_VERSION" && "$PREV_VERSION" != "$VERSION" ]]; then
  printf '%s\n' "$PREV_VERSION" > "$PREV_FILE"
fi

atomic_switch_release "$TARGET_RELEASE_DIR"

if ! run_restart || ! probe_health; then
  err "post-switch restart or health check failed for ${VERSION}; rolling back..."
  if [[ -n "$PREV_VERSION" && -d "${RELEASES_DIR}/${PREV_VERSION}" ]]; then
    atomic_switch_release "${RELEASES_DIR}/${PREV_VERSION}"
    run_restart || true
    log "rolled back atomically to ${PREV_VERSION}"
  else
    rm -f "$CURRENT_LINK"
    err "no previous version available for rollback"
  fi
  exit 1
fi

prune_old_releases "$VERSION" "$PREV_VERSION"
log "successfully updated animus to ${VERSION} (prev=${PREV_VERSION:-none})"
