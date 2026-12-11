#[cfg(test)]
mod tests {
    use animus_core::profile::init_profile;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    use tempfile::tempdir;

    use super::super::*;

    fn sample_peer(id: &str, endpoint: &str, key_byte: u8) -> StaticPeerConfig {
        StaticPeerConfig {
            id: id.to_string(),
            endpoint: endpoint.to_string(),
            pubkey_b64: URL_SAFE_NO_PAD.encode([key_byte; 32]),
            capabilities: vec!["mesh".to_string(), "noema".to_string()],
        }
    }

    #[test]
    fn different_ed25519_identities_produce_distinct_harness_ids_with_default_config() {
        let dir_a = tempdir().unwrap();
        let spec_a = Channel::Stable.spec(dir_a.path());
        init_profile(&spec_a, true).unwrap();
        let state_a = DaemonState::new(spec_a.clone(), ProfileConfig::default(), None).unwrap();

        let dir_b = tempdir().unwrap();
        let spec_b = Channel::Stable.spec(dir_b.path());
        init_profile(&spec_b, true).unwrap();
        let state_b = DaemonState::new(spec_b, ProfileConfig::default(), None).unwrap();

        assert_ne!(state_a.harness_id, "animus-harness-stable");
        assert_ne!(state_b.harness_id, "animus-harness-stable");
        assert_ne!(state_a.harness_id, state_b.harness_id);
        assert!(state_a.harness_id.starts_with("animus-harness-stable-"));
        assert!(state_b.harness_id.starts_with("animus-harness-stable-"));

        let state_a_reloaded = DaemonState::new(spec_a, ProfileConfig::default(), None).unwrap();
        assert_eq!(state_a.harness_id, state_a_reloaded.harness_id);
    }

    #[tokio::test]
    async fn static_peers_auto_register_and_sync_on_hot_reload() {
        let dir = tempdir().unwrap();
        let spec = Channel::Dev.spec(dir.path());
        init_profile(&spec, true).unwrap();

        let cfg = ProfileConfig {
            peers: vec![
                sample_peer("peer-alpha", "http://192.168.1.10:17421/", 11),
                sample_peer("peer-beta", "http://192.168.1.11:17421", 22),
            ],
            ..Default::default()
        };

        let state = DaemonState::new(spec, cfg.clone(), None).unwrap();

        let alpha = state.mesh.get_remote_host("peer-alpha").await.unwrap();
        assert_eq!(alpha.transport, MeshTransportKind::DirectA2a);
        assert_eq!(
            alpha.endpoint_url.as_deref(),
            Some("http://192.168.1.10:17421")
        );
        assert!(alpha.online);
        assert!(state.mesh.get_remote_host("peer-beta").await.is_some());

        state
            .mesh
            .upsert_remote_host(MeshHostSummary {
                host_id: "relay-ephemeral".to_string(),
                hostname: "relay-ephemeral".to_string(),
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                channel: Channel::Dev,
                version: ANIMUS_VERSION.to_string(),
                online: true,
                transport: MeshTransportKind::RelayWs,
                endpoint_url: None,
                last_seen_at: Utc::now().to_rfc3339(),
                agents: Vec::new(),
                active_session_count: 0,
            })
            .await;

        let mut updated = cfg;
        updated.peers = vec![
            sample_peer("peer-alpha", "http://192.168.1.99:17421", 11),
            sample_peer("peer-gamma", "http://10.0.0.8:17421", 33),
        ];
        state.replace_live_config(updated);

        assert!(state.mesh.get_remote_host("peer-beta").await.is_none());
        let alpha_updated = state.mesh.get_remote_host("peer-alpha").await.unwrap();
        assert_eq!(
            alpha_updated.endpoint_url.as_deref(),
            Some("http://192.168.1.99:17421")
        );
        let gamma = state.mesh.get_remote_host("peer-gamma").await.unwrap();
        assert_eq!(gamma.transport, MeshTransportKind::DirectA2a);
        assert_eq!(gamma.endpoint_url.as_deref(), Some("http://10.0.0.8:17421"));
        assert!(state
            .mesh
            .get_remote_host("relay-ephemeral")
            .await
            .is_some());
    }
}
