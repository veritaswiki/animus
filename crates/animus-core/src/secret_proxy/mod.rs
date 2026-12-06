//! Varlock-style host-side secret boundary proxy, unified hot-swappable [`SecretProvider`] SPI
//! (`LocalEnvFileSecretProvider`, `ClavisSecretProvider`, `ExternalCliSecretProvider`), and
//! `ArcSwap` atomic runtime router.

mod clavis_provider;
mod external_cli_provider;
mod local_provider;
mod proxy;
mod redaction;
mod secret_ref;
mod spi;
mod store;

#[cfg(test)]
mod secret_proxy_test;
#[cfg(test)]
mod spi_test;

pub use clavis_provider::{ClavisApprovalStatus, ClavisSecretProvider};
pub use external_cli_provider::{ExternalCliBackend, ExternalCliSecretProvider};
pub use local_provider::LocalEnvFileSecretProvider;
pub use proxy::{InterceptDecision, OutboundRequest, VarlockProxy};
pub use secret_ref::{ClavisMode, FileFragment, SecretRef};
pub use spi::{
    BlindProxyRequest, LeaseOutcome, SanitizedHttpResponse, SecretLease, SecretProvider,
    SecretProviderCaps, SecretProviderRouter, MAX_LEASE_TTL_SECS,
};
pub use store::{
    apply_scrubbed_env, apply_scrubbed_tokio_env, build_scrubbed_env, SecretStore, SecretValue,
};
