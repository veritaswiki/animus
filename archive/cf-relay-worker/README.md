# Archived Optional Cloudflare Relay Worker

This directory preserves the optional Cloudflare Workers A2A v1.0.1 / Mesh / NOEMA Relay Hub (`src/worker/`, `tests/`, `wrangler.jsonc`) archived from the default `web/app` runtime path.

## Why Archived

Animus is local-first and zero-relay by default:
- Local Web Console (`web/app/public`) is served directly by `animus-daemon` on `127.0.0.1:17420`.
- Multi-machine connectivity uses direct peer-to-peer A2A/Mesh/NOEMA over Tailscale / private networks with Ed25519 Peer JWT and X25519 + ChaCha20-Poly1305 E2EE.

## Optional Fallback Usage

If you ever need public internet relay traversal without Tailscale, you can still dry-run or deploy this optional Worker explicitly via:

```bash
node scripts/deploy-cf.mjs --target app --dry-run
```
