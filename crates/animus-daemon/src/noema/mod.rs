//! Project NOEMA (Animus v0.3.0) polycentric multi-locus supervisor, Living Mitosis
//! zero-downtime hot-upgrade orchestrator, OpenAPI 3.1 HTTP routes, and relay-blind
//! Cloudflare DO WebSocket/A2A bridge.
//!
//! 100% delegates cryptographic primitives (Ed25519/X25519 identity, offline lineage
//! delegation, monotonic Fencing Epoch leases, NSRP double-ratchet E2EE, and encrypted
//! cognitive checkpoints) to [`animus_core::noema`].

pub mod locus_node;
pub mod mitosis;
pub mod relay_bridge;
pub mod routes;
pub mod sovereignty;
pub mod supervisor;

/// A2A extension URI advertising Project NOEMA polycentric field control (`noema-field/v1`).
pub const NOEMA_FIELD_EXTENSION_URI: &str = "https://animus.wiki/extensions/noema-field/v1";

/// A2A extension URI advertising NOEMA-CIPHER v1 (NSRP) relay-blind E2EE (`noema-cipher/v1`).
pub const NOEMA_CIPHER_EXTENSION_URI: &str = "https://animus.wiki/extensions/noema-cipher/v1";

/// Canonical media type for opaque NOEMA sealed envelopes tunneled over A2A.
pub const MEDIA_TYPE_NOEMA_ENVELOPE: &str = "application/vnd.animus.noema-envelope+json";

/// Canonical media type for NOEMA control payloads tunneled over A2A.
pub const MEDIA_TYPE_NOEMA_CONTROL: &str = "application/vnd.animus.noema-control+json";

/// Environment variable overriding the adaptive maximum active NOEMA loci per host.
pub const ENV_ANIMUS_NOEMA_MAX_LOCI: &str = "ANIMUS_NOEMA_MAX_LOCI";

/// Default upper safety ceiling for active logical loci on a single host.
pub const DEFAULT_MAX_ACTIVE_LOCI: usize = 128;

/// Absolute hard ceiling protecting against accidental OOM when env var is set very high.
pub const HARD_MAX_ACTIVE_LOCI: usize = 4096;

/// Default validity window (in days) for delegated child lineage certificates.
pub const DEFAULT_CHILD_CERT_VALIDITY_DAYS: i64 = 90;

/// Default validity window (in seconds) for monotonic Fencing Epoch sovereignty leases.
pub const DEFAULT_SOVEREIGNTY_LEASE_TTL_SECS: i64 = 86_400;

/// Maximum Living Mitosis execution records retained in memory and persisted on disk.
pub const MAX_MITOSIS_RUN_HISTORY: usize = 64;

/// Filename storing Living Mitosis run audit history inside `<profile>/noema/`.
pub const MITOSIS_RUNS_FILENAME: &str = "mitosis-runs.json";

pub use locus_node::{LocusHealthSnapshot, LocusNodeRuntime};
pub use mitosis::{execute_mitosis_upgrade, MitosisHotUpgradeOrchestrator};
pub use relay_bridge::{
    build_noema_update_frame, publish_noema_topology_over_relay, try_handle_a2a_noema_send_message,
    try_handle_relay_noema_frame,
};
pub use routes::{
    dispatch_locus_goal, get_noema_topology, post_noema_envelopes, post_noema_handshake,
    post_noema_loci_spawn, post_noema_locus_execute, post_noema_locus_promote,
    post_noema_locus_retire, post_noema_mitosis,
};
pub use supervisor::{NoemaFieldSupervisor, SpawnLocusOptions};
