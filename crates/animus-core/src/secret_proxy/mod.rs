//! Varlock-style `@secret:<name>` credential boundary proxy, Harness² `SCRUB_ENV` child-process
//! environment sanitizer, `(domain, path_prefix, method)` outbound signing interceptor,
//! automatic response redaction, and HITL escalation signaling.

mod proxy;
mod redaction;
mod store;

#[cfg(test)]
mod secret_proxy_test;

pub use animus_protocol::security::ENV_SECRET_PREFIX;
pub use proxy::{
    HitlSignal, InterceptDecision, OutboundRequest, ResolvedOutboundRequest, SanitizedHttpResponse,
    VarlockProxy,
};
pub use store::{
    apply_scrubbed_env, apply_scrubbed_tokio_env, build_scrubbed_env, SecretStore, SecretValue,
};
