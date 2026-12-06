//! Hot-swappable [`IdentityProvider`] SPI (`LocalBearerIdentityProvider`, first-class
//! [`ClavisOidcIdentityProvider`], and [`GenericOidcIdentityProvider`]) backed by
//! `ArcSwap<Arc<dyn IdentityProvider>>` and fail-closed `401` verification.

mod jwk;
mod local_provider;
mod oidc_provider;
mod spi;

#[cfg(test)]
mod identity_test;

pub use jwk::{JwkKey, JwkSet};
pub use local_provider::LocalBearerIdentityProvider;
pub use oidc_provider::{
    ClavisOidcIdentityProvider, GenericOidcIdentityProvider, OidcProviderConfig,
};
pub use spi::{
    generate_pkce_s256, IdentityProvider, IdentityProviderRouter, OidcDiscoverySnapshot,
    PkceChallenge, VerifiedPrincipal,
};
