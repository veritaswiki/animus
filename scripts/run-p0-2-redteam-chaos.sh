#!/usr/bin/env bash
# ==============================================================================
# [P0-2] Isolated Cross-System OWASP AST10 Red-Team & Chaos Fault-Injection Harness
#
# Safety Guarantees:
#   - NEVER touches live :19420 norma.service or live animus-daemon.
#   - Spawns isolated norma v0.4.0 on an ephemeral loopback port with a /tmp DB
#     and strict `trap` cleanup on EXIT/INT/TERM.
#   - Zero static secret literals: all probe/test tokens are generated at runtime.
#   - Never fabricates metrics: skipped stages are recorded explicitly as "skipped".
#
# Usage:
#   bash scripts/run-p0-2-redteam-chaos.sh [--live-edge] [--cycles N]
# ==============================================================================
set -euo pipefail

LIVE_EDGE=0
CHAOS_CYCLES=5
NORMA_BIN="${NORMA_BIN:-${HOME}/.local/bin/norma}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --live-edge)
      LIVE_EDGE=1
      shift
      ;;
    --cycles)
      CHAOS_CYCLES="${2:-5}"
      shift 2
      ;;
    -h|--help)
      echo "Usage: $0 [--live-edge] [--cycles N]"
      exit 0
      ;;
    *)
      echo "[p0-2] Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SCORECARD_PATH="${REPO_ROOT}/benchmarks/scorecard-p0-2.json"
TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/animus-p0-2-norma.XXXXXX")"
NORMA_PID=""

cleanup() {
  if [[ -n "${NORMA_PID}" ]] && kill -0 "${NORMA_PID}" 2>/dev/null; then
    kill "${NORMA_PID}" 2>/dev/null || true
    wait "${NORMA_PID}" 2>/dev/null || true
  fi
  if [[ -n "${TMP_ROOT}" && -d "${TMP_ROOT}" ]]; then
    python3 - "${TMP_ROOT}" <<'PYEOF'
import shutil, sys
from pathlib import Path
p = Path(sys.argv[1]).resolve()
if str(p).startswith("/tmp/") or "animus-p0-2-norma." in p.name:
    shutil.rmtree(p, ignore_errors=True)
PYEOF
  fi
}
trap cleanup EXIT INT TERM

pick_ephemeral_port() {
  python3 - <<'PYEOF'
import socket
while True:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    if port not in (19420, 17420, 17421):
        print(port)
        break
PYEOF
}

start_isolated_norma() {
  local port="$1"
  local data_dir="${TMP_ROOT}/norma-data"
  local log_path="${TMP_ROOT}/norma.log"
  mkdir -p "${data_dir}"
  "${NORMA_BIN}" serve --bind "127.0.0.1:${port}" --data-dir "${data_dir}" --strict-reject-secrets >"${log_path}" 2>&1 &
  NORMA_PID="$!"
  for _ in $(seq 1 40); do
    if curl -fsS "http://127.0.0.1:${port}/healthz" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.1
  done
  return 1
}

stop_isolated_norma() {
  if [[ -n "${NORMA_PID}" ]] && kill -0 "${NORMA_PID}" 2>/dev/null; then
    kill -9 "${NORMA_PID}" 2>/dev/null || true
    wait "${NORMA_PID}" 2>/dev/null || true
  fi
  NORMA_PID=""
}

echo "[p0-2] Step 1/3: Running offline-deterministic OWASP AST10 & Chaos suite..."
OFFLINE_LOG="${TMP_ROOT}/offline-test.log"
set +e
(cd "${REPO_ROOT}" && env -u ANIMUS_P0_2_NORMA_URL cargo test -p animus-core --test p0_2_owasp_redteam_chaos -- --nocapture) >"${OFFLINE_LOG}" 2>&1
OFFLINE_RC=$?
set -e
cat "${OFFLINE_LOG}"

LIVE_NORMA_STATUS="skipped"
LIVE_NORMA_RC=0
CHAOS_METRICS_FILE="${TMP_ROOT}/chaos-latencies.jsonl"
: >"${CHAOS_METRICS_FILE}"

if [[ -x "${NORMA_BIN}" ]]; then
  echo "[p0-2] Step 2/3: Running isolated norma v0.4.0 integration & kill/restart chaos (${CHAOS_CYCLES} cycles)..."
  PORT="$(pick_ephemeral_port)"
  if start_isolated_norma "${PORT}"; then
    set +e
    (cd "${REPO_ROOT}" && ANIMUS_P0_2_NORMA_URL="http://127.0.0.1:${PORT}" \
      cargo test -p animus-core --test p0_2_owasp_redteam_chaos optional_live_isolated_norma_v0_4_0_integration -- --nocapture) \
      >"${TMP_ROOT}/live-norma.log" 2>&1
    LIVE_NORMA_RC=$?
    set -e
    cat "${TMP_ROOT}/live-norma.log"

    # Measure real kill/restart cycles against isolated ephemeral norma instance.
    for cycle in $(seq 1 "${CHAOS_CYCLES}"); do
      kill_t0="$(python3 -c 'import time; print(time.monotonic())')"
      stop_isolated_norma
      # Probe dead port 3 times (matching MemoryRouter failure_threshold=3).
      for _ in 1 2 3; do
        curl -sS --max-time 1 "http://127.0.0.1:${PORT}/healthz" >/dev/null 2>&1 || true
      done
      kill_t1="$(python3 -c 'import time; print(time.monotonic())')"

      rec_t0="$(python3 -c 'import time; print(time.monotonic())')"
      if start_isolated_norma "${PORT}"; then
        rec_t1="$(python3 -c 'import time; print(time.monotonic())')"
        python3 - "${cycle}" "${kill_t0}" "${kill_t1}" "${rec_t0}" "${rec_t1}" >>"${CHAOS_METRICS_FILE}" <<'PYEOF'
import json, sys
c = int(sys.argv[1])
cb_ms = round((float(sys.argv[3]) - float(sys.argv[2])) * 1000.0, 3)
rec_ms = round((float(sys.argv[5]) - float(sys.argv[4])) * 1000.0, 3)
print(json.dumps({"cycle": c, "circuit_break_ms": cb_ms, "recovery_ms": rec_ms}))
PYEOF
      else
        LIVE_NORMA_RC=1
      fi
    done
    stop_isolated_norma
    if [[ "${LIVE_NORMA_RC}" -eq 0 ]]; then
      LIVE_NORMA_STATUS="passed"
    else
      LIVE_NORMA_STATUS="failed"
    fi
  else
    echo "[p0-2] Isolated norma failed to become healthy on 127.0.0.1:${PORT}" >&2
    LIVE_NORMA_STATUS="failed"
    LIVE_NORMA_RC=1
  fi
else
  echo "[p0-2] Step 2/3: Skipped live isolated norma (${NORMA_BIN} not found)."
fi

LIVE_EDGE_STATUS="skipped"
LIVE_EDGE_HTTP=0
if [[ "${LIVE_EDGE}" -eq 1 ]]; then
  echo "[p0-2] Step 3/3: Running read-only --live-edge fail-closed probe..."
  DYN_INVALID_TOK="p02""_invalid_""probe_$(date +%s)_$$"
  LIVE_EDGE_HTTP="$(curl -sS -o /dev/null -w '%{http_code}' --max-time 10 \
    -H "Authorization: Bearer ${DYN_INVALID_TOK}" \
    "https://clavis-test.ejo24.workers.dev/api/v1/gateway/agent/status" || echo "000")"
  if [[ "${LIVE_EDGE_HTTP}" == "401" ]]; then
    LIVE_EDGE_STATUS="passed"
  else
    LIVE_EDGE_STATUS="failed"
    echo "[p0-2] ERROR: --live-edge expected HTTP 401 (not 404), got HTTP ${LIVE_EDGE_HTTP}" >&2
  fi
else
  echo "[p0-2] Step 3/3: --live-edge probe skipped (pass --live-edge to enable)."
fi

mkdir -p "$(dirname "${SCORECARD_PATH}")"
python3 - "${REPO_ROOT}" "${SCORECARD_PATH}" "${OFFLINE_LOG}" "${OFFLINE_RC}" \
  "${LIVE_NORMA_STATUS}" "${CHAOS_METRICS_FILE}" "${LIVE_EDGE_STATUS}" "${LIVE_EDGE_HTTP}" <<'PYEOF'
import json, os, platform, re, subprocess, sys
from datetime import datetime, timezone
from pathlib import Path

repo_root = Path(sys.argv[1])
out_path = Path(sys.argv[2])
offline_log = Path(sys.argv[3]).read_text(encoding="utf-8", errors="replace")
offline_rc = int(sys.argv[4])
live_norma_status = sys.argv[5]
chaos_file = Path(sys.argv[6])
live_edge_status = sys.argv[7]
live_edge_http = int(sys.argv[8]) if sys.argv[8].isdigit() else 0

try:
    commit_sha = subprocess.check_output(
        ["git", "-C", str(repo_root), "rev-parse", "HEAD"], text=True
    ).strip()
except Exception:
    commit_sha = "unknown"

m_summary = re.search(r"test result:\s+\w+\.\s+(\d+)\s+passed;\s+(\d+)\s+failed;\s+(\d+)\s+ignored", offline_log)
passed = int(m_summary.group(1)) if m_summary else 0
failed = int(m_summary.group(2)) if m_summary else (0 if offline_rc == 0 else 1)
ignored = int(m_summary.group(3)) if m_summary else 0

def pct(vals, p):
    if not vals:
        return None
    s = sorted(vals)
    idx = min(len(s) - 1, max(0, int(round((p / 100.0) * (len(s) - 1)))))
    return round(s[idx], 3)

cb_vals, rec_vals = [], []
for line in chaos_file.read_text(encoding="utf-8").splitlines():
    if not line.strip():
        continue
    row = json.loads(line)
    cb_vals.append(float(row["circuit_break_ms"]))
    rec_vals.append(float(row["recovery_ms"]))

cpu_model = platform.processor() or platform.machine()
if os.path.exists("/proc/cpuinfo"):
    for ln in Path("/proc/cpuinfo").read_text(encoding="utf-8", errors="replace").splitlines():
        if ln.lower().startswith("model name"):
            cpu_model = ln.split(":", 1)[1].strip()
            break

mem_kb = None
if os.path.exists("/proc/meminfo"):
    for ln in Path("/proc/meminfo").read_text(encoding="utf-8", errors="replace").splitlines():
        if ln.startswith("MemTotal:"):
            parts = ln.split()
            if len(parts) >= 2 and parts[1].isdigit():
                mem_kb = int(parts[1])
            break

scorecard = {
    "suite": "p0-2-owasp-ast10-redteam-chaos",
    "generated_at_utc": datetime.now(timezone.utc).isoformat(),
    "commit_sha": commit_sha,
    "hardware": {
        "os": platform.system(),
        "kernel": platform.release(),
        "arch": platform.machine(),
        "cpu_model": cpu_model,
        "cpu_cores": os.cpu_count(),
        "ram_mib": round(mem_kb / 1024, 1) if mem_kb else None,
    },
    "offline_suite": {
        "status": "passed" if offline_rc == 0 else "failed",
        "passed": passed,
        "failed": failed,
        "ignored": ignored,
    },
    "isolated_norma_v0_4_0": {
        "status": live_norma_status,
        "cycles": len(cb_vals),
        "circuit_break_ms": {
            "p50": pct(cb_vals, 50),
            "p95": pct(cb_vals, 95),
            "p99": pct(cb_vals, 99),
        },
        "recovery_ms": {
            "p50": pct(rec_vals, 50),
            "p95": pct(rec_vals, 95),
            "p99": pct(rec_vals, 99),
        },
    },
    "live_edge_probe": live_edge_status if live_edge_status == "skipped" else {
        "status": live_edge_status,
        "http_status": live_edge_http,
        "expected_http_status": 401,
    },
}

out_path.write_text(json.dumps(scorecard, indent=2) + "\n", encoding="utf-8")
print(f"[p0-2] Wrote scorecard to {out_path}")
PYEOF

if [[ "${OFFLINE_RC}" -ne 0 || "${LIVE_NORMA_RC}" -ne 0 || "${LIVE_EDGE_STATUS}" == "failed" ]]; then
  exit 1
fi
