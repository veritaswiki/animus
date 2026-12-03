# Animus Cross-Language Golden Contract Fixtures (`contracts/golden/`)

Authoritative, deterministic wire-contract fixtures shared across **Rust** (`crates/animus-protocol`), **Go** (`desktop/internal/{channel,protocol,daemon}`), **TypeScript / JS** (`web/app/src/shared/`, `web/shared/`), and **CI governance** (`scripts/arch-check.sh`).

## Files

| Fixture | Scope |
|---|---|
| `channel-specs.json` | `dev` / `stable` 8-dimension isolation table, cross-channel rejection vectors, invalid channel inputs |
| `genui-cards.json` | All 7 `CardBlock` variants (`CardSchema`), 3 `GenUiMode` values, `UiArtifactRef`, Tier 2 size/CSP/sandbox/forbidden patterns & positive/negative cases |
| `a2a-v1.json` | A2A v1.0.1 constants (incl. 3 Extension URIs + `MEDIA_TYPE_APPROVAL_DECISION`), `AgentCard`, `SendMessage` req/resp, 4 flat `Part` variants, 4 `StreamResponse` variants, 9 `TASK_STATE_*`, 3 `ROLE_*`, `ApprovalChallenge` |
| `daemon-api.json` | `HealthResponse`, `OpsStatusResponse`, `RolloverRequest`/`Response`, `ApprovalDecideRequest`, `WidgetActionRequest`/`Response`, all 12 `DaemonStreamEvent` variants |
| `approval-attestation-vector.json` | `TEST_VECTOR_ONLY` Ed25519 keypair, `.000Z` RFC 3339 `HubApprovalAttestation`, RFC 8785 JCS canonical string, `animus-approval-attestation-v1\n` transcript, deterministic Ed25519 signature & JCS edge cases |
| `v02-mesh-memory-evolve.json` | v0.2.0 multi-ACP providers (`AcpProviderKind`), `MeshHostSummary`/`MeshHostsResponse`/`MeshAgentsResponse`, `MeshDispatchRequest`/`Response`, `HotReloadRequest`/`Report`, `AiMemoryFrame` (budget & KV-cache prefix invariants), `CausalMemoryEdge`, `SkillIndexEntry`, `MemoryGraphResponse`, `MemoryDecayRequest`/`Report`, and `SelfImproveRequest`/`SelfPrRun`/`SelfImproveResponse` (4-layer gate & causal attribution invariants) |
| `v03-noema-field-cipher.json` | v0.3.0 Project NOEMA polycentric autonomous intelligence field (`LocusRole`, `LocusCapabilityMask`, `LocusLineageCert`, `NoemaLocusDescriptor`, `NoemaTopologyResponse`), fluid sovereignty (`SovereigntyLease`, spawn/promote/retire DTOs), Living Mitosis zero-downtime hot-upgrade (`MitosisStage`, `MitosisUpgradeRequest`/`Run`), and NOEMA-CIPHER v1 / NSRP relay-blind E2E cognitive encryption (`NoemaHandshakeInit`/`Ack`, `NoemaSealedEnvelope`, `NoemaEnvelopeAck`, deterministic X25519+HKDF+ChaCha20-Poly1305+Ed25519 vectors) |

## Updating Fixtures

`crates/animus-protocol` is the single source of truth. Never hand-edit JSON files here without updating the Rust contract first:

```bash
ANIMUS_UPDATE_GOLDEN=1 cargo test -p animus-protocol --test golden_contracts
cargo test --workspace
```

After updating, verify Go (`desktop/`) and TypeScript (`web/app/`) golden contract tests stay green in the same commit.
