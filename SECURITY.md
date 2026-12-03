# Security Policy

## Security Architecture Principles

Animus is engineered around defense-in-depth for autonomous agent runtimes:

1. **Zero-Leakage Public Repository**
   - Personal configurations, memory stores, credentials, and execution traces are strictly loaded from out-of-repo directories (`ANIMUS_PROFILE_DIR`).
   - Three enforcement layers guard commits and CI: `.gitignore`, `.githooks/pre-commit`, and `scripts/privacy-scan.sh` in GitHub Actions.
2. **Placeholder Credential Proxying (`@secret:<name>`) & `SCRUB_ENV`**
   - Agent child processes receive a minimized, scrubbed environment (`SCRUB_ENV`).
   - Outbound credentials use Varlock-style `@secret:<name>` placeholders resolved only at policy-checked `(domain, path_prefix, method)` boundaries, with response scrubbing and HITL approval for high-blast-radius actions.
3. **Untrusted Tier 2 Generative UI Sandboxing**
   - Tier 1 declarative cards render natively with zero arbitrary HTML/JS execution.
   - Tier 2 HTML widgets execute inside isolated, untrusted views (`Untrusted: true` / sandboxed iframes without `allow-same-origin`), cannot invoke privileged host bindings directly, and never persist raw HTML into model trajectories.
4. **Zero Public Inbound Daemon Ports**
   - Local daemon sockets use `0600` permissions (`~/.animus/run/animus-daemon.sock`).
   - Remote multi-harness connectivity operates over authenticated outbound connections to the Cloudflare-fronted A2A Relay (`app.animus.wiki`).
5. **Dual-Channel & Release Integrity**
   - `dev` and `stable` channels isolate config directories, ACP dirs, UDS paths, TCP ports, bundle IDs, and system services.
   - Official `stable` releases are built strictly from `main`-ancestor SemVer tags and verified via `SHA256SUMS`.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately through GitHub Security Advisories for `veritaswiki/animus`:
- `https://github.com/veritaswiki/animus/security/advisories/new`

Include reproduction steps, affected component/version, and impact assessment. We aim to acknowledge reports within 48 hours.
