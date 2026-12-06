//! Security scheme descriptor with redacted `Debug`.

use serde::{Deserialize, Serialize};

/// API Key security scheme details (`a2a.proto`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeySecurityScheme {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// `"query"` | `"header"` | `"cookie"`.
    pub location: String,
    pub name: String,
}

impl std::fmt::Debug for ApiKeySecurityScheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiKeySecurityScheme")
            .field("description", &self.description)
            .field("location", &self.location)
            .field("name", &self.name)
            .finish()
    }
}

use crate::a2a::agent_card::{
    HttpAuthSecurityScheme, MutualTlsSecurityScheme, OAuth2SecurityScheme,
    OpenIdConnectSecurityScheme,
};

/// ProtoJSON `oneof scheme` security scheme wrapper (A2A v1.0.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SecurityScheme {
    #[serde(rename = "apiKeySecurityScheme")]
    ApiKey(ApiKeySecurityScheme),
    #[serde(rename = "httpAuthSecurityScheme")]
    HttpAuth(HttpAuthSecurityScheme),
    #[serde(rename = "oauth2SecurityScheme")]
    OAuth2(OAuth2SecurityScheme),
    #[serde(rename = "openIdConnectSecurityScheme")]
    OpenIdConnect(OpenIdConnectSecurityScheme),
    #[serde(rename = "mtlsSecurityScheme")]
    Mtls(MutualTlsSecurityScheme),
}
