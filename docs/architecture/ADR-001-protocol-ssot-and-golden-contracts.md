# ADR-001: Protocol SSOT and Cross-Language Golden Contracts

- **Status**: Accepted
- **Date**: 2026-12-03
- **Scope**: `crates/animus-protocol/`, `contracts/golden/`, `desktop/internal/{channel,protocol,daemon}/`, `web/app/src/shared/`

---

## Context

Phase 1 cross-stack architecture audits uncovered widespread contract drift across Rust, Go, TypeScript, Browser JS, and shell scripts:

1. **Wire DTO field mismatches causing runtime failures**:
   - `POST /api/v1/artifacts/{id}/action`: Go `desktop/internal/daemon/client.go` sent `{"artifact_id": ...}`, whereas Rust `animus-daemon` deserialized `actionId`/`action_id`.
   - `POST /api/v1/approvals/{id}/decide`: Desktop computed SHA-256 over truncated diff previews and omitted `nonce`, whereas Rust daemon verified full `diff_content` `diffSha256` and single-use `nonce`.
   - `MEDIA_TYPE_APPROVAL_DECISION` (`application/vnd.animus.approval-decision+json`) existed only in TypeScript (`web/app/src/shared/a2a.ts`), missing from both Rust and Go.
2. **Cryptographic attestation interoperability gap**:
   - `HubApprovalAttestation` lived inside `crates/animus-daemon/src/crypto.rs` rather than `animus-protocol`, and TypeScript advertised ECDSA P-256 (`ES256`) fallback while Rust strictly rejected `alg != "EdDSA"`.
3. **Duplicated policy & isolation tables**:
   - Dual-channel isolation coordinates (`17421`/`17420`, `.animus-dev`/`.animus`, Bundle IDs, systemd/launchd names) were hand-copied across 7 locations.
   - Tier 2 HTML forbidden patterns (`100vh`, `h-screen`, `allow-same-origin`, `http://`, `https://`) were hand-copied across 4 locations (Rust, Go, TS Worker, Browser JS), and `MAX_TIER2_HTML_BYTES` (256 KiB) lived in `animus-hook` instead of `animus-protocol::genui`.
   - Workspace version drifted across 7 locations (`0.1.1` in `Cargo.toml` vs `0.1.0` in Go/TS/Docs).

## Decision

1. **Establish `crates/animus-protocol` as the canonical Rust contract & stateless-primitive SSOT**:
   - Export `ANIMUS_VERSION = env!("CARGO_PKG_VERSION")`.
   - Centralize canonical stateless primitives in `animus_protocol::security`: `sha256_hex`, `truncate_utf8_bytes`, `canonicalize_json_jcs` (RFC 8785), unified `SCRUB_ENV` (`scrub_env`, `is_sensitive_env_key`), `validate_no_custom_agent_flag`, and domain constants (`ANIMUS_APPROVAL_ATTESTATION_DOMAIN`, `ANIMUS_RELAY_AUTH_DOMAIN`, `ANIMUS_ENROLL_DOMAIN`).
   - Centralize `MAX_TIER2_HTML_BYTES` (256 KiB), `TIER2_FORBIDDEN_PATTERNS`, `TIER2_IFRAME_SANDBOX`, and `TIER2_SRCDOC_CSP` inside `animus_protocol::genui::validate_tier2_html`.
   - Add `MEDIA_TYPE_APPROVAL_DECISION` and `HubApprovalAttestation` / `HubApprovalAttestationPayload` (nested `payload` preserving raw `.000Z` RFC 3339 strings for byte-exact JCS) to `animus_protocol`.
   - Centralize cross-client daemon REST DTOs in `animus_protocol::daemon_api` (`HealthResponse`, `OpsStatusResponse`, `OpsActionRequest`, `OpsActionResponse`, `RolloverRequest`, `RolloverResponse`, `WidgetActionRequest`, `WidgetActionResponse`, `ApprovalDecideRequest`).
   - Standardize Hub Approval Attestations on **Ed25519 (`alg: "EdDSA"`) only** across Rust, Go, and TypeScript.
2. **Establish `contracts/golden/` static JSON fixtures verified across all three languages**:
   - Five deterministic, schema-versioned fixtures live in `contracts/golden/`:
     1. `channel-specs.json`
     2. `genui-cards.json`
     3. `a2a-v1.json`
     4. `daemon-api.json`
     5. `approval-attestation-vector.json` (using explicitly marked `TEST_VECTOR_ONLY` raw 32-byte Ed25519 seed/key with zero PEM headers so `scripts/privacy-scan.sh` remains clean).
   - `crates/animus-protocol/tests/golden_contracts.rs` owns fixture generation (`ANIMUS_UPDATE_GOLDEN=1`) and verifies exact equality on every `cargo test`.
   - Wave 1 Go (`desktop/internal/{channel,protocol,daemon}`) and TypeScript (`web/app/tests/golden-contracts.test.ts`) suites consume the exact same five JSON files in CI.

## Alternatives Considered (Deletion Test)

- **Rejected: Protobuf / OpenAPI multi-language code generation (`buf`, `prost`, `quicktype`)**.
  - *Why rejected*: Animus uses mixed wire conventions intentionally (`snake_case` internally-tagged `CardBlock` for GenUI, ProtoJSON `camelCase` flat `Part` and outer-key `StreamResponse` for A2A v1.0.1, plus domain-separated RFC 8785 JCS Ed25519 transcripts). Adding multi-language codegen toolchains and generated-code glue introduces higher total complexity and build fragility than ~600 lines of clean hand-typed DTOs locked by zero-dependency cross-language golden tests.

## Consequences

- **Positive**: Any wire field rename, enum drift, port mismatch, JCS canonicalization discrepancy, or Ed25519 transcript divergence fails `cargo test`, `go test`, and `node --test` immediately.
- **Positive**: Zero new external build tools or runtime dependencies introduced; `animus-protocol` remains lightweight and zero-async.
- **Trade-off**: Developers modifying any shared wire type must update the Rust SSOT and run `ANIMUS_UPDATE_GOLDEN=1 cargo test -p animus-protocol --test golden_contracts`, then keep Go and TS tests green in the same PR.
