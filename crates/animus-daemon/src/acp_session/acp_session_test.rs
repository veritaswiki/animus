use std::sync::Arc;
use std::time::{Duration, Instant};

use animus_acp::{AcpProcessConfig, AcpSessionUpdate, AcpWarmPool, MockTransportFactory};
use animus_protocol::{Channel, ChannelSpec, DaemonStreamEvent, ProfileConfig};

use super::stream::{append_bounded_utf8, apply_acp_update};
use super::*;
use crate::state::{DaemonState, TurnStreamTracker};

fn build_test_state_with_pool(
) -> Result<(tempfile::TempDir, Arc<DaemonState>), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let spec = ChannelSpec::from_profile_dir(Channel::Dev, dir.path().join(".animus-dev"));
    let cfg = ProfileConfig::default();
    let acp_cfg = AcpProcessConfig::from_channel_spec(&spec, &cfg.acp)?;
    let pool = Arc::new(AcpWarmPool::with_factory(
        acp_cfg,
        Arc::new(MockTransportFactory::new()),
    )?);
    let state = DaemonState::new(spec, cfg, Some(pool))?;
    Ok((dir, state))
}

#[test]
fn append_bounded_utf8_enforces_ascii_cap_and_idempotency() {
    let mut buf = String::new();
    append_bounded_utf8(&mut buf, "hello", 8);
    assert_eq!(buf, "hello");

    append_bounded_utf8(&mut buf, " world!", 8);
    assert_eq!(buf, "hello wo");
    assert_eq!(buf.len(), 8);

    append_bounded_utf8(&mut buf, "extra", 8);
    assert_eq!(buf, "hello wo");
    assert_eq!(buf.len(), 8);

    let mut already_over = String::from("0123456789");
    append_bounded_utf8(&mut already_over, "abc", 4);
    assert_eq!(already_over, "0123456789");

    let mut zero_cap = String::new();
    append_bounded_utf8(&mut zero_cap, "abc", 0);
    assert!(zero_cap.is_empty());
}

#[test]
fn append_bounded_utf8_truncates_on_multibyte_char_boundaries() {
    let mut zh = String::new();
    append_bounded_utf8(&mut zh, "你好世界", 5);
    assert_eq!(zh, "你");
    assert_eq!(zh.len(), 3);

    append_bounded_utf8(&mut zh, "好", 5);
    assert_eq!(zh, "你");
    assert_eq!(zh.len(), 3);

    append_bounded_utf8(&mut zh, "ab", 5);
    assert_eq!(zh, "你ab");
    assert_eq!(zh.len(), 5);

    let mut emoji = String::new();
    append_bounded_utf8(&mut emoji, "a🚀b", 4);
    assert_eq!(emoji, "a");

    let mut emoji_exact = String::new();
    append_bounded_utf8(&mut emoji_exact, "a🚀b", 5);
    assert_eq!(emoji_exact, "a🚀");
    assert_eq!(emoji_exact.len(), 5);

    append_bounded_utf8(&mut emoji_exact, "✨", 5);
    assert_eq!(emoji_exact, "a🚀");
}

#[test]
fn session_lifecycle_policy_clamps_ttl_and_max_turns() {
    let resident = SessionLifecyclePolicy::default();
    assert_eq!(resident.lifecycle, AgentLifecycle::Resident);
    assert_eq!(resident.ttl_secs, None);
    assert_eq!(resident.max_turns, None);

    let clamped = SessionLifecyclePolicy::ephemeral(MAX_EPHEMERAL_TTL_SECS + 500, Some(0));
    assert_eq!(clamped.lifecycle, AgentLifecycle::Ephemeral);
    assert_eq!(clamped.ttl_secs, Some(MAX_EPHEMERAL_TTL_SECS));
    assert_eq!(clamped.max_turns, Some(1));

    let zero_ttl = SessionLifecyclePolicy::ephemeral(0, None);
    assert_eq!(zero_ttl.ttl_secs, Some(0));
    assert_eq!(zero_ttl.max_turns, None);
}

#[tokio::test]
async fn apply_acp_update_accumulates_bounded_text_and_meters_usage(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let spec = ChannelSpec::from_profile_dir(Channel::Dev, dir.path().join(".animus-dev"));
    let state = DaemonState::new(spec, ProfileConfig::default(), None)?;
    let session_id = "sess-acp-update-test";
    let _ = state.ensure_session(session_id).await;
    let mut event_rx = state.event_tx.subscribe();

    let mut tracker = TurnStreamTracker::new(session_id, 1);
    let mut response_text = String::new();

    apply_acp_update(
        &state,
        session_id,
        1,
        &mut tracker,
        &mut response_text,
        AcpSessionUpdate::AgentMessageChunk {
            text: "hello ".to_string(),
        },
    )
    .await;
    apply_acp_update(
        &state,
        session_id,
        1,
        &mut tracker,
        &mut response_text,
        AcpSessionUpdate::AgentMessageChunk {
            text: "世界🚀".to_string(),
        },
    )
    .await;
    assert_eq!(response_text, "hello 世界🚀");

    let mut text_deltas = Vec::new();
    while let Ok(ev) = event_rx.try_recv() {
        if let DaemonStreamEvent::TextDelta { delta, .. } = ev {
            text_deltas.push(delta);
        }
    }
    assert_eq!(
        text_deltas,
        vec!["hello ".to_string(), "世界🚀".to_string()]
    );

    response_text = "a".repeat(MAX_ACP_RESPONSE_BYTES - 2);
    apply_acp_update(
        &state,
        session_id,
        1,
        &mut tracker,
        &mut response_text,
        AcpSessionUpdate::AgentMessageChunk {
            text: "你好".to_string(),
        },
    )
    .await;
    assert_eq!(response_text.len(), MAX_ACP_RESPONSE_BYTES - 2);

    apply_acp_update(
        &state,
        session_id,
        1,
        &mut tracker,
        &mut response_text,
        AcpSessionUpdate::AgentMessageChunk {
            text: "xyz".to_string(),
        },
    )
    .await;
    assert_eq!(response_text.len(), MAX_ACP_RESPONSE_BYTES);
    assert!(response_text.ends_with("xy"));

    apply_acp_update(
        &state,
        session_id,
        1,
        &mut tracker,
        &mut response_text,
        AcpSessionUpdate::UsageUpdate {
            used: 0,
            size: 128_000,
            input_tokens: 1_000,
            output_tokens: 250,
            cache_read_tokens: 100,
            cost: None,
        },
    )
    .await;

    {
        let sessions = state.sessions.read().await;
        let sess = sessions.get(session_id).ok_or("session missing")?;
        assert_eq!(sess.meter.turn, 1);
        assert_eq!(sess.meter.input_tokens, 1_000);
        assert_eq!(sess.meter.output_tokens, 250);
        assert_eq!(sess.meter.cache_read_tokens, 100);
        assert_eq!(sess.meter.context_window_tokens, 128_000);
        assert_eq!(sess.consecutive_low_cache_turns, 1);
    }

    let mut saw_meter_event = false;
    while let Ok(ev) = event_rx.try_recv() {
        if let DaemonStreamEvent::ContextMeterUpdated { meter } = ev {
            assert_eq!(meter.input_tokens, 1_000);
            assert_eq!(meter.output_tokens, 250);
            saw_meter_event = true;
        }
    }
    assert!(saw_meter_event);

    apply_acp_update(
        &state,
        session_id,
        2,
        &mut tracker,
        &mut response_text,
        AcpSessionUpdate::UsageUpdate {
            used: 0,
            size: 0,
            input_tokens: 1_000,
            output_tokens: 50,
            cache_read_tokens: 900,
            cost: None,
        },
    )
    .await;

    let sessions = state.sessions.read().await;
    let sess = sessions.get(session_id).ok_or("session missing")?;
    assert_eq!(sess.meter.turn, 2);
    assert_eq!(sess.meter.output_tokens, 300);
    assert_eq!(sess.meter.context_window_tokens, 128_000);
    assert_eq!(sess.consecutive_low_cache_turns, 0);
    Ok(())
}

#[tokio::test]
async fn lifecycle_sweep_reaps_ephemeral_ttl_max_turns_and_terminal_while_keeping_resident(
) -> Result<(), Box<dyn std::error::Error>> {
    let (_dir, state) = build_test_state_with_pool()?;

    let _ = state.ensure_session("sess-resident").await;
    let _ = state.ensure_session("sess-eph-ttl").await;
    let _ = state.ensure_session("sess-eph-turns").await;
    let _ = state.ensure_session("sess-eph-term").await;

    let res_b = get_or_create_session_binding_with_lifecycle(
        &state,
        "sess-resident",
        "/tmp",
        SessionLifecyclePolicy::resident(),
    )
    .await?;
    let ttl_b = get_or_create_session_binding_with_lifecycle(
        &state,
        "sess-eph-ttl",
        "/tmp",
        SessionLifecyclePolicy::ephemeral(60, Some(5)),
    )
    .await?;
    let turns_b = get_or_create_session_binding_with_lifecycle(
        &state,
        "sess-eph-turns",
        "/tmp",
        SessionLifecyclePolicy::ephemeral(300, Some(2)),
    )
    .await?;
    let _term_b = get_or_create_session_binding_with_lifecycle(
        &state,
        "sess-eph-term",
        "/tmp",
        SessionLifecyclePolicy::ephemeral(300, Some(5)),
    )
    .await?;

    let base = Instant::now();
    assert!(sweep_acp_session_bindings_at(&state, base).await.is_empty());

    assert!(!mark_session_binding_terminal(&state, "missing-sess").await);
    assert!(mark_session_binding_terminal(&state, "sess-eph-term").await);
    turns_b.record_turn_completed(base);
    turns_b.record_turn_completed(base);
    let first = sweep_acp_session_bindings_at(&state, base + Duration::from_secs(10)).await;
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].session_id, "sess-eph-term");
    assert_eq!(first[0].reason, SessionReapReason::TerminalState);
    assert_eq!(first[1].session_id, "sess-eph-turns");
    assert_eq!(first[1].reason, SessionReapReason::MaxTurnsReached);

    let second = sweep_acp_session_bindings_at(&state, base + Duration::from_secs(65)).await;
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].session_id, "sess-eph-ttl");
    assert_eq!(second[0].reason, SessionReapReason::ExpiredTtl);
    assert!(!ttl_b.client.is_alive());

    let third = sweep_acp_session_bindings_at(&state, base + Duration::from_secs(86_400)).await;
    assert!(third.is_empty());
    assert!(res_b.client.is_alive());
    assert!(state
        .acp_bindings
        .read()
        .await
        .contains_key("sess-resident"));
    Ok(())
}

#[tokio::test]
async fn get_or_create_replaces_terminal_alive_binding_and_reap_clears_state(
) -> Result<(), Box<dyn std::error::Error>> {
    let (_dir, state) = build_test_state_with_pool()?;
    let sid = "sess-reap-replace";
    let _ = state.ensure_session(sid).await;

    let first = get_or_create_session_binding_with_lifecycle(
        &state,
        sid,
        "/tmp",
        SessionLifecyclePolicy::ephemeral(300, Some(5)),
    )
    .await?;
    first.mark_terminal();
    assert!(first.is_terminal());

    let second = get_or_create_session_binding_with_lifecycle(
        &state,
        sid,
        "/tmp",
        SessionLifecyclePolicy::ephemeral(300, Some(5)),
    )
    .await?;
    assert!(!Arc::ptr_eq(&first, &second));
    assert!(!first.client.is_alive());
    assert!(second.client.is_alive());
    assert!(!second.is_terminal());

    reap_ephemeral_session(&state, sid).await;
    assert!(!state.acp_bindings.read().await.contains_key(sid));
    assert!(!state.sessions.read().await.contains_key(sid));
    Ok(())
}

#[tokio::test]
async fn touch_activity_is_monotonic_and_concurrent_get_or_create_converges(
) -> Result<(), Box<dyn std::error::Error>> {
    let (_dir, state) = build_test_state_with_pool()?;
    let sid = "sess-concurrent";
    let _ = state.ensure_session(sid).await;

    let (r1, r2) = tokio::join!(
        get_or_create_session_binding(&state, sid, "/tmp"),
        get_or_create_session_binding(&state, sid, "/tmp")
    );
    let b1 = r1?;
    let b2 = r2?;
    assert_eq!(b1.acp_session_id, b2.acp_session_id);

    let future = b1.created_at + Duration::from_secs(100);
    b1.touch_activity(future);
    b1.touch_activity(b1.created_at + Duration::from_secs(10));
    assert_eq!(
        b1.evaluate_reap_reason(b1.created_at + Duration::from_secs(120)),
        None
    );
    Ok(())
}

#[tokio::test]
async fn execute_live_acp_turn_completes_and_records_turn_count(
) -> Result<(), Box<dyn std::error::Error>> {
    let (_dir, state) = build_test_state_with_pool()?;
    let sid = "sess-live-turn";
    let _ = state.ensure_session(sid).await;

    let outcome = execute_live_acp_turn(&state, sid, 1, "/tmp", "hello mock").await?;
    assert!(!outcome.acp_session_id.is_empty());
    let binding = state
        .acp_bindings
        .read()
        .await
        .get(sid)
        .cloned()
        .ok_or("binding missing")?;
    assert_eq!(binding.turns_executed(), 1);
    Ok(())
}
