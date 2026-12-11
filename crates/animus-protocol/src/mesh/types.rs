use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::noema::default_true;

use super::provider::{AcpProviderCapabilities, AcpProviderKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshAgentStatus {
    Ready,
    Busy,
    #[default]
    Offline,
    Degraded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshAgentDescriptor {
    pub agent_id: String,
    pub host_id: String,
    pub provider: AcpProviderKind,
    pub display_name: String,
    pub version: String,
    pub available: bool,
    pub status: MeshAgentStatus,
    #[serde(default)]
    pub active_sessions: u32,
    #[serde(default)]
    pub capabilities: AcpProviderCapabilities,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshTransportKind {
    #[default]
    Local,
    RelayWs,
    DirectA2a,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshHostSummary {
    pub host_id: String,
    pub hostname: String,
    pub os: String,
    pub arch: String,
    pub channel: Channel,
    pub version: String,
    pub online: bool,
    pub transport: MeshTransportKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    pub last_seen_at: String,
    #[serde(default)]
    pub agents: Vec<MeshAgentDescriptor>,
    #[serde(default)]
    pub active_session_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotReloadRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default = "default_true")]
    pub reload_config: bool,
    #[serde(default = "default_true")]
    pub reload_harness: bool,
    #[serde(default = "default_true")]
    pub reload_memory: bool,
}

impl Default for HotReloadRequest {
    fn default() -> Self {
        Self {
            reason: None,
            reload_config: true,
            reload_harness: true,
            reload_memory: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotReloadReport {
    pub reload_id: String,
    pub reloaded_at: String,
    pub generation: u64,
    #[serde(default)]
    pub reloaded_components: Vec<String>,
    pub active_gene_count: usize,
    pub active_rule_count: usize,
    pub agent_card_rebuilt: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}
