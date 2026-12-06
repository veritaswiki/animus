#!/usr/bin/env bash
# Offline deterministic sandbox test for deploy/animus-update.sh.
# Covers: initial install, idempotent skip, tampered SHA-256 fail-closed,
# incremental upgrade, and health-failure automatic atomic rollback with
# zero loss of isolated profile data.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
UPDATER="${SCRIPT_DIR}/animus-update.sh"

SANDBOX="$(mktemp -d "${TMPDIR:-/tmp}/animus-update-test.XXXXXX")"
SERVER_PID=""

cleanup() {
  if [[ -n "$SERVER_PID" ]]; then
    kill "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
  fi
  rm -rf "$SANDBOX"
}
trap cleanup EXIT

INSTALL_DIR="${SANDBOX}/install"
BIN_DIR="${SANDBOX}/bin"
PROFILE_DIR="${SANDBOX}/profile"
BUNDLES_DIR="${SANDBOX}/bundles"
HEALTH_STATE="${SANDBOX}/health_code"
mkdir -p "$PROFILE_DIR" "$BUNDLES_DIR"

# Isolated user data that must remain untouched across upgrades & rollbacks.
printf 'channel = "stable"\nuser_marker = "keep-intact"\n' > "${PROFILE_DIR}/config.toml"
printf '200' > "$HEALTH_STATE"

# Start local mock HTTP /healthz server on an ephemeral loopback port.
PORT_FILE="${SANDBOX}/port"
python3 - "$HEALTH_STATE" "$PORT_FILE" << 'PY' &
import http.server, socketserver, sys

state_file, port_file = sys.argv[1], sys.argv[2]

class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        code = int(open(state_file).read().strip())
        self.send_response(code)
        self.end_headers()
        self.wfile.write(b"ok\n" if code == 200 else b"unhealthy\n")
    def log_message(self, fmt, *args):
        pass

with socketserver.TCPServer(("127.0.0.1", 0), Handler) as httpd:
    open(port_file, "w").write(str(httpd.server_address[1]))
    httpd.serve_forever()
PY
SERVER_PID=$!

for _ in $(seq 1 30); do
  [[ -s "$PORT_FILE" ]] && break
  sleep 0.1
done
PORT="$(cat "$PORT_FILE")"
HEALTH_URL="http://127.0.0.1:${PORT}/healthz"

make_bundle() {
  local ver="$1"
  local stage="${SANDBOX}/stage-${ver}"
  mkdir -p "${stage}/bin"
  cat << BIN > "${stage}/bin/animus-daemon"
#!/usr/bin/env bash
echo "animus-daemon ${ver}"
BIN
  cat << BIN > "${stage}/bin/animus"
#!/usr/bin/env bash
echo "animus ${ver}"
BIN
  chmod +x "${stage}/bin/animus-daemon" "${stage}/bin/animus"
  local archive="animus-${ver}-x86_64-unknown-linux-gnu.tar.gz"
  tar -C "$stage" -czf "${BUNDLES_DIR}/${archive}" .
  (cd "$BUNDLES_DIR" && sha256sum "$archive" >> SHA256SUMS)
}

make_bundle "v0.6.0"
make_bundle "v0.6.1"
make_bundle "v0.6.2"

# 1. Initial isolated install (v0.6.0)
bash "$UPDATER" \
  --local-bundle "${BUNDLES_DIR}/animus-v0.6.0-x86_64-unknown-linux-gnu.tar.gz" \
  --checksum-file "${BUNDLES_DIR}/SHA256SUMS" \
  --install-dir "$INSTALL_DIR" \
  --bin-dir "$BIN_DIR" \
  --health-url "$HEALTH_URL" \
  --health-timeout 3 \
  --no-restart
[[ "$("${BIN_DIR}/animus-daemon")" == "animus-daemon v0.6.0" ]]
echo "[PASS] 1/5 initial isolated install v0.6.0"

# 2. Idempotent skip on same version
out="$(bash "$UPDATER" \
  --local-bundle "${BUNDLES_DIR}/animus-v0.6.0-x86_64-unknown-linux-gnu.tar.gz" \
  --checksum-file "${BUNDLES_DIR}/SHA256SUMS" \
  --install-dir "$INSTALL_DIR" \
  --bin-dir "$BIN_DIR" \
  --health-url "$HEALTH_URL" \
  --no-restart)"
[[ "$out" == *"already at version v0.6.0"* ]]
echo "[PASS] 2/5 idempotent skip v0.6.0"

# 3. Tampered SHA-256 must fail closed without touching current v0.6.0
cp "${BUNDLES_DIR}/animus-v0.6.1-x86_64-unknown-linux-gnu.tar.gz" "${SANDBOX}/tampered.tar.gz"
printf 'tamper' >> "${SANDBOX}/tampered.tar.gz"
cp "${BUNDLES_DIR}/SHA256SUMS" "${SANDBOX}/TAMPERED_SUMS"
sed -i "s/animus-v0.6.1-x86_64-unknown-linux-gnu.tar.gz/tampered.tar.gz/" "${SANDBOX}/TAMPERED_SUMS"
if bash "$UPDATER" \
  --version v0.6.1 \
  --local-bundle "${SANDBOX}/tampered.tar.gz" \
  --checksum-file "${SANDBOX}/TAMPERED_SUMS" \
  --install-dir "$INSTALL_DIR" \
  --bin-dir "$BIN_DIR" \
  --health-url "$HEALTH_URL" \
  --no-restart >/dev/null 2>&1; then
  echo "[FAIL] tampered archive unexpectedly succeeded" >&2
  exit 1
fi
[[ "$("${BIN_DIR}/animus-daemon")" == "animus-daemon v0.6.0" ]]
echo "[PASS] 3/5 SHA-256 tamper rejected fail-closed"

# 4. Incremental atomic upgrade to v0.6.1
bash "$UPDATER" \
  --local-bundle "${BUNDLES_DIR}/animus-v0.6.1-x86_64-unknown-linux-gnu.tar.gz" \
  --checksum-file "${BUNDLES_DIR}/SHA256SUMS" \
  --install-dir "$INSTALL_DIR" \
  --bin-dir "$BIN_DIR" \
  --health-url "$HEALTH_URL" \
  --health-timeout 3 \
  --no-restart
[[ "$("${BIN_DIR}/animus-daemon")" == "animus-daemon v0.6.1" ]]
echo "[PASS] 4/5 incremental atomic upgrade v0.6.0 -> v0.6.1"

# 5. Health failure on v0.6.2 triggers automatic atomic rollback to v0.6.1 + preserves profile data
printf '500' > "$HEALTH_STATE"
if bash "$UPDATER" \
  --local-bundle "${BUNDLES_DIR}/animus-v0.6.2-x86_64-unknown-linux-gnu.tar.gz" \
  --checksum-file "${BUNDLES_DIR}/SHA256SUMS" \
  --install-dir "$INSTALL_DIR" \
  --bin-dir "$BIN_DIR" \
  --health-url "$HEALTH_URL" \
  --health-timeout 2 \
  --no-restart >/dev/null 2>&1; then
  echo "[FAIL] unhealthy v0.6.2 upgrade unexpectedly succeeded" >&2
  exit 1
fi
[[ "$("${BIN_DIR}/animus-daemon")" == "animus-daemon v0.6.1" ]]
[[ "$(cat "${PROFILE_DIR}/config.toml")" == *"user_marker = \"keep-intact\""* ]]
echo "[PASS] 5/5 health failure auto-rolled back to v0.6.1 with profile data intact"

echo "=== deploy/test-animus-update.sh: ALL 5 SCENARIOS PASSED ==="
