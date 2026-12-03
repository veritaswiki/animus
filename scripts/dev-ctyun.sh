#!/usr/bin/env bash
# ==============================================================================
# Animus Linux Remote Dev Channel Runner (`dev` channel ONLY)
#
# Strictly enforces `dev` isolation:
#   - ANIMUS_CHANNEL=dev
#   - ANIMUS_PROFILE_DIR=$HOME/.animus-dev
#   - ANIMUS_DAEMON_ADDR=127.0.0.1:17421
#   - ANIMUS_UDS_PATH=$HOME/.animus-dev/run/animus-daemon.sock (0600)
#   - ANIMUS_GEMINI_DIR=$HOME/.animus-dev/gemini
#   - ANIMUS_APP_DATA_DIR=antigravity-acp-dev
#
# NEVER touches `stable` (~/.animus, 127.0.0.1:17420, animus-daemon.service).
# ==============================================================================
set -euo pipefail

# Refuse any attempt to cross-contaminate with the stable channel.
if [[ "${ANIMUS_CHANNEL:-dev}" != "dev" ]]; then
  echo "[dev-ctyun] ERROR: refusing to run with ANIMUS_CHANNEL=${ANIMUS_CHANNEL}. This script is locked to 'dev'." >&2
  exit 1
fi

DEV_PROFILE_DIR="${HOME}/.animus-dev"
STABLE_PROFILE_DIR="${HOME}/.animus"

if [[ -n "${ANIMUS_PROFILE_DIR:-}" && "${ANIMUS_PROFILE_DIR}" == "${STABLE_PROFILE_DIR}"* ]]; then
  echo "[dev-ctyun] ERROR: refusing to use stable profile directory (${ANIMUS_PROFILE_DIR})." >&2
  exit 1
fi

export ANIMUS_CHANNEL="dev"
export ANIMUS_PROFILE_DIR="${DEV_PROFILE_DIR}"
export ANIMUS_DAEMON_ADDR="127.0.0.1:17421"
export ANIMUS_UDS_PATH="${DEV_PROFILE_DIR}/run/animus-daemon.sock"
export ANIMUS_GEMINI_DIR="${DEV_PROFILE_DIR}/gemini"
export ANIMUS_APP_DATA_DIR="antigravity-acp-dev"
export ANIMUS_SYSTEMD_UNIT="animus-daemon-dev.service"
export RUST_LOG="${RUST_LOG:-info}"

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"

init_dev_dirs() {
  mkdir -p "${DEV_PROFILE_DIR}" "${DEV_PROFILE_DIR}/run" "${DEV_PROFILE_DIR}/gemini" \
           "${DEV_PROFILE_DIR}/cas" "${DEV_PROFILE_DIR}/traces" "${DEV_PROFILE_DIR}/plugins"
  chmod 700 "${DEV_PROFILE_DIR}/run"
  if [[ ! -f "${DEV_PROFILE_DIR}/config.toml" ]]; then
    if [[ -x "${BIN_DIR}/animus-dev" ]]; then
      "${BIN_DIR}/animus-dev" --channel dev init-profile >/dev/null
    elif [[ -x "${REPO_ROOT}/target/debug/animus" ]]; then
      "${REPO_ROOT}/target/debug/animus" --channel dev init-profile >/dev/null
    else
      sed 's/^mode = "stable"/mode = "dev"/; s/127\.0\.0\.1:17420/127.0.0.1:17421/' \
        "${REPO_ROOT}/config.example.toml" > "${DEV_PROFILE_DIR}/config.toml"
    fi
    echo "[dev-ctyun] Created isolated dev config at ${DEV_PROFILE_DIR}/config.toml"
  fi
}

cmd="${1:-env}"
case "${cmd}" in
  env)
    init_dev_dirs
    cat <<EOF
ANIMUS_CHANNEL=${ANIMUS_CHANNEL}
ANIMUS_PROFILE_DIR=${ANIMUS_PROFILE_DIR}
ANIMUS_DAEMON_ADDR=${ANIMUS_DAEMON_ADDR}
ANIMUS_UDS_PATH=${ANIMUS_UDS_PATH}
ANIMUS_GEMINI_DIR=${ANIMUS_GEMINI_DIR}
ANIMUS_APP_DATA_DIR=${ANIMUS_APP_DATA_DIR}
ANIMUS_SYSTEMD_UNIT=${ANIMUS_SYSTEMD_UNIT}
EOF
    ;;
  check)
    cd "${REPO_ROOT}"
    "${REPO_ROOT}/scripts/privacy-scan.sh" --all
    "${REPO_ROOT}/scripts/arch-check.sh"
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    ;;
  build)
    init_dev_dirs
    mkdir -p "${BIN_DIR}"
    cd "${REPO_ROOT}"
    cargo build --workspace
    install -m 0755 "${REPO_ROOT}/target/debug/animus-daemon" "${BIN_DIR}/animus-daemon-dev"
    install -m 0755 "${REPO_ROOT}/target/debug/animus-hook" "${BIN_DIR}/animus-hook-dev"
    install -m 0755 "${REPO_ROOT}/target/debug/animus" "${BIN_DIR}/animus-dev"
    echo "[dev-ctyun] Installed dev binaries into ${BIN_DIR} (*-dev suffix; stable untouched)."
    ;;
  run)
    init_dev_dirs
    cd "${REPO_ROOT}"
    exec cargo run -p animus-daemon -- --channel dev
    ;;
  -h|--help)
    echo "Usage: $0 [env|check|build|run]"
    ;;
  *)
    echo "[dev-ctyun] Unknown subcommand: ${cmd} (expected: env|check|build|run)" >&2
    exit 2
    ;;
esac
