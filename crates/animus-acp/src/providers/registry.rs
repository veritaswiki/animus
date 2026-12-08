use std::collections::BTreeMap;
use std::ffi::OsStr;

use animus_protocol::{AcpConfig, AcpProviderKind, MeshAgentDescriptor, MeshAgentStatus};

use crate::error::AcpError;

use super::discovery::{find_executable, probe_binary_version, sanitize_provider_id};
use super::spec::AcpProviderSpec;

/// Resolved routing decision selecting a concrete [`AcpProviderSpec`] for a session or dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRouteDecision {
    pub spec: AcpProviderSpec,
    pub reason: String,
}

/// Registry of built-in and custom ACP providers with multi-provider routing and discovery.
#[derive(Debug, Clone)]
pub struct AcpProviderRegistry {
    default_provider: AcpProviderKind,
    specs: BTreeMap<String, AcpProviderSpec>,
    order: Vec<String>,
    openai_compat_configured: bool,
    openai_compat_model: String,
}

impl AcpProviderRegistry {
    pub fn from_config(cfg: &AcpConfig) -> Result<Self, AcpError> {
        if !cfg.forbid_custom_agent_flag {
            return Err(AcpError::InvalidConfig(
                "acp.forbid_custom_agent_flag must remain true".to_string(),
            ));
        }

        let mut specs = BTreeMap::new();
        let mut order = Vec::new();

        for kind in [
            AcpProviderKind::Antigravity,
            AcpProviderKind::ClaudeCode,
            AcpProviderKind::Codex,
            AcpProviderKind::Pi,
            AcpProviderKind::OpenCode,
            AcpProviderKind::OpenAiCompat,
        ] {
            let spec = AcpProviderSpec::builtin(kind, cfg);
            order.push(spec.id.clone());
            specs.insert(spec.id.clone(), spec);
        }

        for (raw_id, command) in &cfg.custom_providers {
            let spec = AcpProviderSpec::custom(raw_id, command)?;
            if !specs.contains_key(&spec.id) {
                order.push(spec.id.clone());
            }
            specs.insert(spec.id.clone(), spec);
        }

        Ok(Self {
            default_provider: cfg.default_provider,
            specs,
            order,
            openai_compat_configured: cfg.openai_compat.is_configured(),
            openai_compat_model: cfg.openai_compat.effective_model(),
        })
    }

    /// Returns the configured default provider kind.
    pub fn default_provider(&self) -> AcpProviderKind {
        self.default_provider
    }

    /// Lists all registered provider specifications in deterministic display order.
    pub fn specs(&self) -> Vec<&AcpProviderSpec> {
        self.order
            .iter()
            .filter_map(|id| self.specs.get(id))
            .collect()
    }

    /// Looks up a registered provider specification by canonical ID (e.g. `"antigravity"` or custom ID).
    pub fn get(&self, id: &str) -> Option<&AcpProviderSpec> {
        self.specs.get(id)
    }

    /// Looks up the primary specification for a [`AcpProviderKind`].
    pub fn get_by_kind(&self, kind: AcpProviderKind) -> Option<&AcpProviderSpec> {
        if let Some(exact) = self.specs.get(kind.as_str()) {
            return Some(exact);
        }
        self.order
            .iter()
            .filter_map(|id| self.specs.get(id))
            .find(|spec| spec.kind == kind)
    }

    /// Resolves a session/dispatch provider using the canonical fallback chain:
    /// 1. Explicit `requested_agent_id` suffix matching a registered provider ID
    /// 2. Explicit `requested_provider`
    /// 3. Configured `AcpConfig.default_provider`
    /// 4. Safe fallback [`AcpProviderKind::Antigravity`]
    pub fn resolve_route(
        &self,
        requested_provider: Option<AcpProviderKind>,
        requested_agent_id: Option<&str>,
    ) -> Result<ProviderRouteDecision, AcpError> {
        if let Some(agent_id) = requested_agent_id.map(str::trim).filter(|s| !s.is_empty()) {
            let suffix = agent_id
                .rsplit_once(':')
                .map(|(_, right)| right)
                .unwrap_or(agent_id);
            if let Some(spec) = self.specs.get(suffix) {
                return Ok(ProviderRouteDecision {
                    spec: spec.clone(),
                    reason: format!("matched explicit agentId '{agent_id}'"),
                });
            }
            if let Ok(parsed_kind) = AcpProviderKind::parse(suffix) {
                if let Some(spec) = self.get_by_kind(parsed_kind) {
                    return Ok(ProviderRouteDecision {
                        spec: spec.clone(),
                        reason: format!("matched provider kind from agentId '{agent_id}'"),
                    });
                }
            }
        }

        if let Some(provider) = requested_provider {
            if let Some(spec) = self.get_by_kind(provider) {
                return Ok(ProviderRouteDecision {
                    spec: spec.clone(),
                    reason: format!("explicit provider '{provider}'"),
                });
            }
        }

        if let Some(spec) = self.get_by_kind(self.default_provider) {
            return Ok(ProviderRouteDecision {
                spec: spec.clone(),
                reason: format!("configured default_provider '{}'", self.default_provider),
            });
        }

        let fallback = self
            .get_by_kind(AcpProviderKind::Antigravity)
            .ok_or_else(|| {
                AcpError::InvalidConfig(
                    "Antigravity fallback provider missing from registry".to_string(),
                )
            })?;
        Ok(ProviderRouteDecision {
            spec: fallback.clone(),
            reason: "fallback to antigravity".to_string(),
        })
    }

    /// Scans `search_path` (or configured binary paths) non-invasively for all registered
    /// providers and returns sanitized [`MeshAgentDescriptor`] records with zero leaked host paths.
    pub fn discover_agents(
        &self,
        host_id: &str,
        search_path: Option<&OsStr>,
        probe_version: bool,
    ) -> Vec<MeshAgentDescriptor> {
        let safe_host = sanitize_provider_id(host_id);
        let host_label = if safe_host.is_empty() {
            "local".to_string()
        } else {
            safe_host
        };

        self.specs()
            .into_iter()
            .map(|spec| {
                let (available, status, version) = if spec.kind == AcpProviderKind::OpenAiCompat {
                    if self.openai_compat_configured {
                        let label = sanitize_model_label(&self.openai_compat_model);
                        (true, MeshAgentStatus::Ready, label)
                    } else {
                        (false, MeshAgentStatus::Offline, "unconfigured".to_string())
                    }
                } else {
                    let resolved = find_executable(&spec.binary, search_path);
                    match resolved {
                        Some(bin_path) => {
                            let ver = if probe_version {
                                probe_binary_version(&bin_path, &spec.version_args)
                                    .unwrap_or_else(|| "detected".to_string())
                            } else {
                                "detected".to_string()
                            };
                            (true, MeshAgentStatus::Ready, ver)
                        }
                        None => (false, MeshAgentStatus::Offline, "unavailable".to_string()),
                    }
                };

                let mut capabilities = spec.capabilities;
                if spec.kind == AcpProviderKind::Antigravity {
                    capabilities.forbid_custom_agent_flag = true;
                }

                MeshAgentDescriptor {
                    agent_id: format!("{host_label}:{}", spec.id),
                    host_id: host_label.clone(),
                    provider: spec.kind,
                    display_name: spec.display_name.clone(),
                    version,
                    available,
                    status,
                    active_sessions: 0,
                    capabilities,
                    tags: spec.tags.clone(),
                }
            })
            .collect()
    }
}

fn sanitize_model_label(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':'))
        .take(48)
        .collect();
    if cleaned.is_empty() {
        "configured".to_string()
    } else {
        cleaned
    }
}
