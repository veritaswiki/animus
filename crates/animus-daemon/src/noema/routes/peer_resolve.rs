use crate::state::DaemonState;

pub(super) const MAX_CONFIG_PEER_SCAN_BYTES: usize = 1024 * 1024;

pub(super) async fn resolve_direct_peer_endpoint(
    state: &DaemonState,
    target_locus_id: &str,
) -> Option<String> {
    let mut candidates = Vec::with_capacity(2);
    if let Some(remote_host_id) = state.noema.remote_host_for_locus(target_locus_id).await {
        candidates.push(remote_host_id);
    }
    candidates.push(target_locus_id.to_string());

    for candidate in &candidates {
        if let Some(endpoint) = state
            .mesh
            .get_remote_host(candidate)
            .await
            .and_then(|h| h.endpoint_url)
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
        {
            return Some(endpoint);
        }
    }

    let meta = tokio::fs::metadata(&state.spec.config_file).await.ok()?;
    if meta.len() > MAX_CONFIG_PEER_SCAN_BYTES as u64 {
        return None;
    }
    let raw = tokio::fs::read_to_string(&state.spec.config_file)
        .await
        .ok()?;
    (raw.len() <= MAX_CONFIG_PEER_SCAN_BYTES)
        .then(|| find_static_peer_endpoint(&raw, &candidates))
        .flatten()
}

fn strip_toml_comment(raw: &str) -> &str {
    let (mut quote, mut escaped) = (None, false);
    for (idx, ch) in raw.char_indices() {
        match quote {
            Some('"') if escaped => escaped = false,
            Some('"') if ch == '\\' => escaped = true,
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '#' => return raw.get(..idx).unwrap_or(raw),
            None => {}
        }
    }
    raw
}

pub(super) fn find_static_peer_endpoint(
    config_toml: &str,
    candidate_ids: &[String],
) -> Option<String> {
    if candidate_ids.is_empty() {
        return None;
    }
    let (mut in_peer, mut cur_id, mut cur_ep) = (false, None, None);
    let mut best: Option<(usize, String)> = None;
    let mut record = |active: bool, id: Option<String>, ep: Option<String>| {
        if let (true, Some(id), Some(ep)) = (active, id, ep) {
            let ep = ep.trim();
            if !id.trim().is_empty() && !ep.is_empty() {
                if let Some(rank) = candidate_ids.iter().position(|c| c == &id) {
                    if !best
                        .as_ref()
                        .is_some_and(|(best_rank, _)| *best_rank <= rank)
                    {
                        best = Some((rank, ep.to_string()));
                    }
                }
            }
        }
    };

    for raw_line in config_toml.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            record(in_peer, cur_id.take(), cur_ep.take());
            in_peer = line == "[[peers]]";
        } else if in_peer {
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "id" => cur_id = parse_toml_string_literal(v),
                    "endpoint" => cur_ep = parse_toml_string_literal(v),
                    _ => {}
                }
            }
        }
    }
    record(in_peer, cur_id, cur_ep);
    best.map(|(_, ep)| ep)
}

pub(super) fn parse_toml_string_literal(raw: &str) -> Option<String> {
    let trimmed = strip_toml_comment(raw).trim();
    if trimmed.starts_with('"') {
        serde_json::from_str::<String>(trimmed).ok()
    } else {
        trimmed
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .map(ToString::to_string)
    }
}
