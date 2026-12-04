# Animus First Principles — Architecture of a Polycentric Autonomous Intelligence Field

> **Canonical Entity & Brand**: `Animus` (`ANIMUS_ENTITY_SPECIES = "Animus"`)
> **Sovereign Cipher Wire Protocol**: `noema-cipher/v1` (`ANIMUS_CIPHER_PROTOCOL = NOEMA_CIPHER_PROTOCOL`)
> **Canonical Wire SSOT**: `crates/animus-protocol/src/noema.rs`, `contracts/golden/v03-noema-field-cipher.json`, `contracts/schemas/v03-noema-field-cipher.schema.json`, `contracts/openapi/animus-daemon.openapi.yaml`
> **Lineage Note**: Evolved from the v0.3.0 [`NOEMA_MANIFESTO.md`](NOEMA_MANIFESTO.md); unified to the single canonical brand **`Animus`** while preserving 100% wire-protocol, cryptographic domain-separator, and HTTP/CLI route backwards compatibility.

---

## 1. First Principles: One Continuous Identity — `Animus`

Conventional AI tooling inherits three flawed architectural metaphors from 2010s web services and chatbot wrappers:

1. **The "AI Assistant" Fallacy** — treating an autonomous runtime as a subservient, single-threaded, stateless request/response wrapper that lives only inside one chat tab and dies whenever a process restarts.
2. **The "Master–Worker" Fallacy** — hardcoding a brittle, asymmetric leader process that owns all memory and sessions. Upgrading the master severs active reasoning; losing the master halts the entire system; failing over hastily causes split-brain corruption.
3. **The "Static Bearer Token" Fallacy** — securing cross-machine agent traffic with long-lived ambient bearer strings or TLS-terminating cloud proxies, where any compromised relay, leaked header, or stale log exposes past and future cognitive state.

**Animus** rejects all three assumptions from first principles under a single, unified autonomous identity:

- **One Continuous Identity, Many Concurrent Manifestations**: An **Animus** instance is not a single OS process; it is a **polycentric autonomous intelligence field** rooted in a single cryptographic Field Root Identity (`field_root_id = noema-field-<16-hex(SHA-256(root_ed25519_pk))>`) that manifests simultaneously across arbitrary parallel **Loci** (in-process real-port nodes, isolated OS child processes, and cross-host Mesh daemons). Every locus carries `entityName = "Animus"`.
- **Fluid Sovereignty Without Split-Brain**: Leadership is not a static deployment role—it is a cryptographic, strictly monotonic lease (`SovereigntyLease`) that moves seamlessly across Loci while fencing stale writers automatically.
- **Zero-Downtime Biological Continuity**: An autonomous intelligence should never have to "die to upgrade." Code and configuration evolve while the cognitive field stays continuously alive via **Living Mitosis**.
- **Relay-Blind Cognitive Privacy**: Cloud infrastructure may route encrypted bytes across NAT boundaries, but it must never possess decryption keys or inspect cognitive payloads.

---

## 2. Animus Polycentric Field & Fluid Sovereignty (`Prime ↔ ActingPrime ↔ Shadow ↔ Fork ↔ Draining ↔ Standby`)

Every manifestation inside an **Animus Polycentric Field** is a **Locus** (`NoemaLocusDescriptor`, `entityName: "Animus"`) holding its own isolated Ed25519 + X25519 keypair, lineage chain, real listening endpoint, cognitive prefix hash, and fluid role (`LocusRole`):

```text
          ┌───────────────┐   promote / epoch++    ┌─────────────────┐
          │     Prime     │ ◄────────────────────► │   ActingPrime   │
          │  (Sovereign)  │                        │  (Sovereign)    │
          └──────┬────────┘                        └────────┬────────┘
                 │ drain / upgrade                          ▲ instant failover
                 ▼                                          │ (Mitosis / Promote)
          ┌───────────────┐                        ┌────────┴────────┐
          │   Draining    │                        │     Shadow      │
          └──────┬────────┘                        │  (Hot Standby)  │
                 │ yield / keep warm               └────────┬────────┘
                 ▼                                          │
          ┌───────────────┐       spawn (1..N)     ┌────────┴────────┐
          │    Standby    │ ◄──────────────────────│      Fork       │
          └──────┬────────┘                        │ (Parallel Task) │
                 │ retire                          └────────┬────────┘
                 ▼                                          ▼
          ┌──────────────────────────────────────────────────────────┐
          │                         Retired                          │
          └──────────────────────────────────────────────────────────┘
```

| Locus Role | Sovereign | Operational Meaning |
|---|---|---|
| `prime` | **Yes** | Active sovereign Locus holding the highest `fencing_epoch` `SovereigntyLease`; coordinates authoritative state commits and root lineage delegation. |
| `acting_prime` | **Yes** | Temporary sovereign stand-in (typically a verified `Shadow` serving 100% of live traffic during Living Mitosis or failover) at `Epoch E+1`. |
| `shadow` | No | Hot-standby Locus continuously synchronized via encrypted cognitive checkpoints (`can_promote_prime = true`, `can_read_memory = true`, zero split-brain mutation authority until promoted). |
| `fork` | No | Parallel cognitive branch spawned in arbitrary multiplicity (`1..N`) for concurrent coding, analysis, verification, or exploration with attenuated capabilities. |
| `draining` | No | Transition state gracefully finishing in-flight turns prior to handing over sovereignty or retiring without dropping requests. |
| `standby` | No | Warm verified Locus retained after yielding `Prime` sovereignty back to an upgraded primary, ready for rapid reuse. |
| `retired` | No | Cleanly decommissioned Locus drained and excluded from active field routing (with OS subprocesses reaped cleanly, zero zombies). |

### Strictly Monotonic Fencing Epochs (`SovereigntyLease`)

Every sovereignty handoff issues an Ed25519-signed `SovereigntyLease` (wire domain separator `noema-sovereignty-lease-v1`, canonicalized via RFC 8785 JCS) carrying a strictly monotonic `fencing_epoch`:

- A new lease supersedes a prior lease **if and only if** `new.fencing_epoch > previous.fencing_epoch` within the same `field_root_id`.
- Every Locus, memory merge path, and encrypted cognitive envelope enforces `fencing_epoch >= min_accepted_epoch`. Any partitioned or superseded daemon attempting to write with a stale epoch is fenced cryptographically—eliminating split-brain without requiring an external consensus cluster.
- Any eligible Locus (`can_promote_prime == true`) can assume `Prime` via `POST /api/v1/field/loci/{locusId}/promote` (or backwards-compatible `/api/v1/noema/loci/{locusId}/promote`; CLI: `animus field promote <locusId>` / `animus noema promote <locusId>`), automatically draining the previous Prime and advancing `fencing_epoch`.

---

## 3. Unbounded Parallel Loci & Arbitrary-Depth Offline Lineage Delegation

### 3.1 Dual-Substrate Unbounded Parallelism

`LocusSpawnRequest` enforces `count >= 1` (`u16`, up to 65,535 per directive) with **zero artificial small-count ceiling**. `animus-daemon::noema::locus_node` executes spawned Animus Loci on two real substrates:

1. **Lightweight Real-Port Mode (Default)** — binds an independent loopback TCP listener (`127.0.0.1:0`) per Locus serving `/health`, `/noema/handshake`, and `/noema/envelopes` with its own isolated Ed25519/X25519 keypair, `LocusLineageCert` chain, and `NoemaRatchetSession` table. Enables millisecond startup of 10+ concurrent parallel Loci on a single host.
2. **Dedicated OS Subprocess Mode (`spawn_os_process: true` / `--os-process`)** — spawns an isolated OS child daemon process via `std::env::current_exe()` (compatible with both Route A Multicall `animus daemon` and `animus-daemon`) under `<profile>/noema/loci/<locus_id>/`, exposing a real OS `pid` and independent `/healthz`, with deterministic `SIGTERM` + bounded reaping on retirement/shutdown to guarantee zero zombie processes.

### 3.2 Offline Ed25519 Lineage Certificates & Monotonic Capability Attenuation

An **Animus Polycentric Field** requires **no online Certificate Authority**. Any Locus holding `can_spawn = true` can recursively delegate authority to depth `D + 1` (`Prime [depth 0] → Shadow [depth 1] → Fork [depth 2] → ... → depth N`) by signing an offline `LocusLineageCert` (wire domain separator `noema-lineage-cert-v1`, RFC 8785 JCS):

- **Cryptographic Identity Binding**: Each certificate binds `field_root_id`, `locus_id`, `parent_locus_id`, `lineage_depth`, `ed25519_public_key_b64`, `x25519_public_key_b64`, `fencing_epoch`, `revocation_epoch`, `issued_at`, and `expires_at`.
- **Mathematical Monotonic Attenuation (`LocusCapabilityMask::is_subset_of`)**: Across all five capability bits (`can_spawn`, `can_promote_prime`, `can_read_memory`, `can_mutate_code`, `can_hot_upgrade`), every child certificate **must** satisfy `child.capabilities ⊆ parent.capabilities`. Any attempt to amplify privileges across delegation hops is rejected fail-closed during `verify_lineage_chain`.
- **Offline Revocation Floor**: Peers reject any certificate whose `revocation_epoch < min_revocation_epoch`, whose timestamp window is expired/not-yet-valid, or whose depth/parent linkage breaks continuity back to the pinned Field Root Ed25519 public key.

---

## 4. Living Mitosis — Zero-Downtime Hot Upgrade & Fail-Closed Auto-Rollback

Traditional daemon upgrades kill the running binary and restart it, dropping live streams, in-flight tool turns, and active cognitive sessions. **Living Mitosis** (`crates/animus-daemon/src/noema/mitosis.rs`, `POST /api/v1/field/mitosis` / `/api/v1/noema/mitosis`, `animus field mitosis`) models live upgrades after biological cell division across **7 sequential phases** (plus fail-closed automatic rollback):

```text
[1] Preparing (Epoch E)
     │  Lock Prime, refresh live cognitive_prefix_hash
     ▼
[2] ShadowSpawning
     │  Spawn attenuated Shadow Locus on independent real loopback port
     ▼
[3] CheckpointStreaming
     │  Mutual ephemeral X25519+Ed25519 Animus Sovereign Cipher handshake over HTTP
     │  Export & seal cognitive checkpoint (NoemaSealedEnvelope #1)
     ▼
[4] ShadowVerifying
     │  Probe Shadow /health; assert cognitive_prefix_hash & checkpoint parity
     ▼
[5] ShadowActingPrime (Epoch E+1)
     │  Issue signed SovereigntyLease(E+1) to Shadow; Primary -> Draining (0 drops)
     ▼
[6] PrimaryUpgrading
     │  Execute live zero-restart hot reload & candidate readiness verification
     ├─────── Candidate Ready ─────────────────────┐
     │                                             ▼
     │                                   [7] DeltaSyncBack -> PrimaryReclaimed (Epoch E+2)
     │                                        Shadow seals delta via fresh X25519 DH rotation
     │                                        (NoemaSealedEnvelope #2); Primary decrypts,
     │                                        merges into CoreRuntime & reclaims Prime!
     │                                        Shadow -> Standby (or Retired). dropped=0
     │
     └─────── Candidate Failed (or --simulate-failure) ──┐
                                                         ▼
                                               RolledBackToShadow (Epoch E+1)
                                                Primary aborts reclamation; Shadow permanently
                                                retains ActingPrime sovereignty. dropped=0
```

### Zero-Downtime Contract Invariant

`MitosisUpgradeRun::is_zero_downtime()` is locked across Rust, Go, and TypeScript Golden Contracts:

```text
is_zero_downtime == (dropped_requests == 0)
                 && (stage ∈ { PrimaryReclaimed, RolledBackToShadow })
```

Whether an upgrade succeeds (`PrimaryReclaimed`, `Epoch E → E+1 → E+2`, recording both `checkpointEnvelopeId` and `deltaEnvelopeId`) or fails candidate verification (`RolledBackToShadow`, `rolledBack = true`, `Epoch E → E+1`), **zero live requests are dropped** and field sovereignty never lapses.

---

## 5. Animus Sovereign Cipher (Wire Protocol `noema-cipher/v1`)

**Animus Sovereign Cipher** (`ANIMUS_CIPHER_PROTOCOL = NOEMA_CIPHER_PROTOCOL = "noema-cipher/v1"`) replaces static bearer secrets and plaintext proxy forwarding with end-to-end, forward-secret, cognitive-context-bound cryptography implemented strictly in memory-safe Rust (`#![forbid(unsafe_code)]`, `crates/animus-core/src/noema/`):

### 5.1 Out-of-Repo Zeroized Keystore (`FieldRootKeystore`)

- Persisted strictly outside the git repository at `<profile>/noema/root-identity.json` (path preserved for v0.3.0 backwards compatibility) with `0700` parent directories and `0600` atomic private file writes.
- Every Ed25519 seed, X25519 static/ephemeral secret, root key, chain key, and message key is wrapped in `zeroize::Zeroizing<[u8; 32]>` (scrubbed from memory on drop) and redacted (`[REDACTED]`) in `Debug` formatting.

### 5.2 Mutual Ephemeral X25519 + Ed25519 Handshake & Post-Quantum Reservation

1. **Initiator (`NoemaHandshakeInit`, domain `noema-handshake-init-v1`)**: Generates a fresh ephemeral X25519 keypair, attaches its full offline `initiator_lineage_chain`, binds `session_id`, `field_root_id`, `fencing_epoch`, `cognitive_prefix_hash`, optional `hybrid_pq_kem_slot`, and random `nonce_b64`, and signs the RFC 8785 JCS transcript with its Ed25519 key.
2. **Responder (`NoemaHandshakeAck`, domain `noema-handshake-ack-v1`)**: Verifies the initiator's lineage chain offline against the pinned Field Root key, checks `fencing_epoch >= min_fencing_epoch` and `cognitive_prefix_hash` equality, generates its own ephemeral X25519 keypair, computes `transcript_hash_hex = SHA-256(init_signing_string || "\n" || resp_eph_pk_b64)`, and signs the acknowledgement.
3. **Directional Session Key Schedule (HKDF-SHA256)**: Mixes X25519 shared secret + transcript digest + `hybrid_pq_kem_slot` context into four domain-separated directional keys (`noema-cipher/v1/{root,chain}-{init-to-resp,resp-to-init}`).
4. **Post-Quantum Hybrid KEM Slot (`hybrid_pq_kem_slot`)**: Explicitly reserved in both wire handshake messages and HKDF transcript mixing (e.g., `ml-kem-768-slot-reserved`), allowing future ML-KEM-768 hybridization without wire-format or schema breaks.

### 5.3 Double Ratchet (`ChaCha20-Poly1305`) & Cognitive AAD Binding

Every sealed cognitive message (`NoemaSealedEnvelope`) is encrypted using **ChaCha20-Poly1305** (96-bit nonce) under an advancing **Double Ratchet**:

- **Symmetric Chain Ratchet (`noema-ratchet-step`)**: Every message derives a single-use `(msg_key, nonce)` and advances `chain_key`, immediately zeroizing consumed message keys for per-message **forward secrecy**.
- **Asymmetric X25519 DH Ratchet (`noema-dh-ratchet-step`)**: Automatically rotates fresh X25519 DH keys every `DEFAULT_DH_RATCHET_INTERVAL = 16` envelopes (and explicitly on Living Mitosis delta sync-back), delivering **post-compromise security (self-healing)**. Out-of-order delivery is bounded (`MAX_RATCHET_STEP_SKIP = 64`), while replayed steps are unconditionally rejected.
- **Cognitive & Epoch AAD Binding (`noema-envelope-aad-v1`)**: ChaCha20-Poly1305 authenticates an RFC 8785 JCS canonical Associated Data block binding **all** of:
  - `protocol`, `envelopeId`, `fieldRootId`, `sessionId`
  - `senderLocusId`, `receiverLocusId`
  - `fencingEpoch`, `ratchetStep`, optional `dhRatchetPkB64`
  - `cognitivePrefixHash` (64-hex SHA-256 of the Hot Working Attention Frame)
  - `taskLineageHash`, `sentAt`

Consequently, **5 adversarial attack classes** are verified blocked in `animus field cipher-selftest` (and `animus noema cipher-selftest`):
1. **Replay Attack** (duplicate `ratchet_step` / replayed envelope)
2. **Stale Fencing Epoch Injection** (`fencing_epoch < min_accepted_epoch`)
3. **Cognitive Prefix Drift Injection** (mismatched `cognitive_prefix_hash`)
4. **Cross-Locus Crosstalk / Misrouting** (altered `senderLocusId` or `receiverLocusId`)
5. **Ciphertext / AAD Tampering** (bit-flipped `ciphertext_b64` or altered `aad_digest_hex`)

### 5.4 Strictly Relay-Blind Cloudflare Routing (`relayBlind: true`)

Across Cloudflare Workers (`web/app/src/worker/routes/noema.ts`, `do/session/noema-relay.ts`, `do/registry/store.ts`):

- The Relay validates only cleartext routing metadata (`protocol == "noema-cipher/v1"`, valid 64-hex `cognitivePrefixHash` & `aadDigestHex`, non-empty routing IDs) and forwards `ciphertextB64` opaquely to the target host's `HarnessSessionDO`.
- The Relay **never stores, derives, or receives** any decryption key, **never invokes decrypt**, returns `relayBlind: true` on `NoemaEnvelopeAck`, and automatically redacts `ciphertextB64` and `nonceB64` in structured logs.

---

## 6. Wire Protocol & Route Backwards Compatibility Contract

To ensure zero breakage for existing v0.3.0 daemons, persisted keystores, Golden Contract signatures, and external clients while unifying every user-facing identity to **`Animus`**:

| Surface | Unified Animus Surface | Preserved v0.3.0 Compatibility Surface |
|---|---|---|
| **Runtime Entity Name** | `ANIMUS_ENTITY_SPECIES = "Animus"` (`entityName: "Animus"`) | `NOEMA_ENTITY_SPECIES` alias points to `"Animus"` |
| **Wire Cipher Identifier** | `ANIMUS_CIPHER_PROTOCOL = "noema-cipher/v1"` | `NOEMA_CIPHER_PROTOCOL = "noema-cipher/v1"` & all `noema-*-v1` cryptographic domain separators unchanged |
| **Daemon Control Routes** | `/api/v1/field/{topology,loci/spawn,loci/{id}/promote,loci/{id}/retire,mitosis,handshake,envelopes}` | `/api/v1/noema/*` routes 100% preserved pointing to the exact same handlers |
| **Relay Worker Routes** | `/api/field/*`, `/api/v1/field/*` | `/api/noema/*`, `/api/v1/noema/*` 100% preserved |
| **CLI Subcommand** | `animus field {topology,spawn,promote,retire,mitosis,cipher-selftest}` | `animus noema ...` 100% preserved |
| **Keystore & Root ID** | `<profile>/noema/root-identity.json` · `noema-field-<16hex>` | Deterministic Ed25519 root ID derivation & on-disk keystore format unchanged |

---

## 7. Control Plane, CLI, Hook & Cross-Language Surfaces

| Layer | Surface | Responsibility |
|---|---|---|
| **Protocol & Golden SSOT** | `crates/animus-protocol/src/noema{,.rs,/cipher.rs,/mitosis.rs}` · `contracts/golden/v03-noema-field-cipher.json` · `contracts/schemas/v03-noema-field-cipher.schema.json` | Canonical DTOs, `ANIMUS_ENTITY_SPECIES = "Animus"`, `noema-cipher/v1` domain separators, JCS canonicalization, monotonic attenuation & zero-downtime invariants locked across Rust, Go, and TypeScript (`[7/7]` Golden Contracts). |
| **Core Cipher & Checkpoints** | `crates/animus-core/src/noema/{identity,lineage,handshake,ratchet,checkpoint,selftest}.rs` | Out-of-repo `0600` FieldRootKeystore, offline lineage delegation, mutual handshake, Double Ratchet AEAD, encrypted cognitive checkpoint export/merge, local zero-network `cipher-selftest`. |
| **Daemon Supervisor & Mitosis** | `crates/animus-daemon/src/noema/{supervisor,locus_node,sovereignty,mitosis,relay_bridge,routes}.rs` | Multi-locus real-port & OS-subprocess supervisor, `/api/v1/field/*` + `/api/v1/noema/*` HTTP routes, Living Mitosis 7-stage orchestrator, and relay-blind bridge. |
| **CLI (`animus field` / `animus noema`)** | `crates/animus-cli/src/cmd/noema.rs` | `topology`, `spawn [--count N --role fork\|shadow\|standby --os-process]`, `promote <locusId>`, `retire <locusId>`, `mitosis [--simulate-failure]`, `cipher-selftest`. |
| **Low-Latency Hook (`<2ms`)** | `crates/animus-hook/src/lib.rs` | Zero-async `0600` UDS client forwarding `ANIMUS_NOEMA_LOCUS_ID` via sanitized `X-Animus-Noema-Locus` header without adding any async/crypto runtime dependency. |
| **MyGo Native GPU Desktop** | `desktop/internal/{protocol,daemon,uiapp}/` | Zero-CGO native GPU **Animus Field** Workbench, Locus tree, Living Mitosis stepper, one-click Spawn / Promote / Retire / Mitosis controls & offline showcase. |
| **Web Console & Relay Hub** | `web/app/src/{shared/noema*,worker/routes/noema.ts,worker/do/session/noema-relay.ts}` · `web/app/public/views/noema*.js` | Human CF Access guarded `/api/{field,noema}/*` control routes, strictly relay-blind envelope router, and responsive **Animus Field** & Living Mitosis console. |
