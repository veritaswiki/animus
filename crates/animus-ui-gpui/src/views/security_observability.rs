//! View 6: Security, Cryptography & Observability Console.
//!
//! Displays AuthN vs AuthZ boundary matrix (`tabular-nums`), tamper-evident
//! SHA-384 audit log stream with live hash-chain verification badge, PII &
//! secret redaction posture, `noema-cipher/v1` double-ratchet & CNSA 2.0
//! readiness posture, and backpressure / admission / latency percentile bars.

use gpui::{div, px, AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled};

use crate::state::{VerifiedAuditRow, WorkbenchState};
use crate::text_util::{truncate_middle, ChainVerifyState};
use crate::theme::{meta_divider, section_heading, status_dot, TabularNumsExt, Theme};

/// Anti-vacuous SHA-384 audit chain verification: an empty log NEVER reports verified.
pub fn is_audit_chain_verified(rows: &[VerifiedAuditRow]) -> bool {
    !rows.is_empty()
        && rows.iter().all(|r| {
            matches!(
                r.verify_state,
                ChainVerifyState::Genesis | ChainVerifyState::Verified
            )
        })
}

pub fn render_security_observability_view(state: &WorkbenchState, theme: &Theme) -> AnyElement {
    let snap = &state.snapshot;
    let topo = &snap.field_topology;
    let m = &snap.metrics;
    let chain_ok = is_audit_chain_verified(&snap.audit_rows);

    // Top 4-column Swiss hairline posture grid (flat surface, no card walls)
    let posture_cards = [
        (
            "Sovereign Cipher",
            format!("{} (E{})", topo.protocol, topo.current_fencing_epoch),
            "DH Ratchet /16, Skip <= 64",
            theme.status_ok,
        ),
        (
            "CNSA 2.0 Posture",
            "PQ-Ready (Hybrid Slot)".to_string(),
            "SHA-384 audit, ml-kem-768 reserved",
            theme.status_warn,
        ),
        (
            "Transport AuthN",
            if snap.local_auth_required {
                "UDS 0600 + TCP Bearer".to_string()
            } else {
                "UDS 0600 + Loopback".to_string()
            },
            "DNS-Rebind & CSRF guarded",
            theme.status_ok,
        ),
        (
            "PII & Secret Redaction",
            format!("{} redaction rules", snap.redaction_env_rules),
            if snap.varlock_enabled {
                "Varlock @secret active"
            } else {
                "Varlock disabled"
            },
            theme.status_info,
        ),
    ];

    let mut posture_strip = div()
        .flex()
        .bg(theme.bg_surface)
        .border_b_1()
        .border_color(theme.border_subtle);

    for (idx, (title, headline, sub, dot_c)) in posture_cards.into_iter().enumerate() {
        let mut cell = div()
            .flex_1()
            .min_w_0()
            .px(px(16.0))
            .py(px(12.0))
            .flex()
            .flex_col()
            .gap(px(3.0));
        if idx > 0 {
            cell = cell.border_l_1().border_color(theme.border_subtle);
        }
        posture_strip = posture_strip.child(
            cell
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(status_dot(dot_c))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(theme.text_primary)
                        .truncate()
                        .child(SharedString::from(headline)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(sub),
                ),
        );
    }

    // Middle split: AuthN vs AuthZ Matrix (left) + Backpressure & Latency Percentiles (right)
    let auth_rows = [
        ("Local UDS", "peer_cred() UID", "Owner-only 0600", "ACTIVE"),
        (
            "Local TCP HTTP",
            "Loopback + Bearer",
            "DNS-Rebind / 2MiB cap",
            if snap.local_auth_required {
                "ENFORCED"
            } else {
                "OPTIONAL"
            },
        ),
        (
            "Relay & A2A",
            "Ed25519 JWS/JWT",
            "b256 body + Hub Attest",
            if m.relay_connected {
                "CONNECTED"
            } else {
                "OFFLINE"
            },
        ),
        (
            "ACP Tool Gate",
            "Session Binding",
            "ACP Flag Guard, ApprovalReq",
            "Guarded",
        ),
        (
            "HITL Approvals",
            "diffSha256 + Nonce",
            "300s fail-closed",
            "ENFORCED",
        ),
        (
            "Field Loci",
            "LocusLineageCert",
            "Monotonic Cap Mask",
            "VERIFIED",
        ),
    ];

    let mut auth_matrix = div()
        .flex_1()
        .min_w_0()
        .p(px(16.0))
        .border_r_1()
        .border_color(theme.border_subtle)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(section_heading(theme, "AuthN × AuthZ Boundary Matrix"));

    for (layer, authn, authz, status) in auth_rows {
        auth_matrix = auth_matrix.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .py(px(5.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .tabular_nums()
                .min_w_0()
                .child(
                    div()
                        .w(px(110.0))
                        .flex_shrink_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .child(layer),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(theme.text_secondary)
                        .truncate()
                        .child(authn),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(authz),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(theme.status_ok)
                        .child(status),
                ),
        );
    }

    // Backpressure & Latency Percentiles column
    let capacities = [
        ("Sessions", m.active_sessions, 256usize),
        ("A2A Tasks", m.active_tasks, 512usize),
        ("Approvals", m.pending_approvals, 512usize),
        ("Audit Ring", m.ops_audit_entries, 500usize),
    ];

    let mut obs_col = div()
        .w(px(340.0))
        .flex_shrink_0()
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_heading(theme, "Admission, Backpressure & Latency"));

    for (label, used, cap) in capacities {
        let ratio = (used as f32 / cap.max(1) as f32).clamp(0.0, 1.0);
        let fill_w = (ratio * 160.0).max(3.0);
        let bar_c = if ratio >= 0.90 {
            theme.status_err
        } else if ratio >= 0.70 {
            theme.status_warn
        } else {
            theme.accent
        };
        obs_col = obs_col.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .text_xs()
                .tabular_nums()
                .child(
                    div()
                        .w(px(74.0))
                        .text_color(theme.text_secondary)
                        .child(label),
                )
                .child(
                    div()
                        .w(px(160.0))
                        .h(px(6.0))
                        .rounded(px(3.0))
                        .bg(theme.bg_elevated)
                        .overflow_hidden()
                        .child(div().w(px(fill_w)).h_full().bg(bar_c)),
                )
                .child(
                    div()
                        .w(px(58.0))
                        .text_color(theme.text_muted)
                        .child(format!("{used}/{cap}")),
                ),
        );
    }

    let lat = &snap.latency;
    obs_col = obs_col.child(
        div()
            .pt(px(8.0))
            .border_t_1()
            .border_color(theme.border_subtle)
            .flex()
            .flex_col()
            .gap(px(4.0))
            .tabular_nums()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(lat.source_label.clone())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_xs()
                    .text_color(theme.text_primary)
                    .child(format!("p50 {:.1}ms", lat.p50_ms))
                    .child(meta_divider(theme))
                    .child(format!("p95 {:.1}ms", lat.p95_ms))
                    .child(meta_divider(theme))
                    .child(format!("p99 {:.1}ms", lat.p99_ms)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(SharedString::from(format!(
                        "traceparent {}",
                        truncate_middle(&lat.last_traceparent, 14, 8)
                    ))),
            ),
    );

    // Bottom: Tamper-Evident SHA-384 Audit Stream
    let mut audit_sec = div()
        .flex_1()
        .min_w_0()
        .p(px(16.0))
        .border_t_1()
        .border_color(theme.border_subtle)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_xs()
                        .child(status_dot(if chain_ok {
                            theme.status_ok
                        } else {
                            theme.status_err
                        }))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .child("SHA-384 Tamper-Evident Audit Chain"),
                        )
                        .child(meta_divider(theme))
                        .child(
                            div()
                                .text_color(if chain_ok {
                                    theme.status_ok
                                } else {
                                    theme.status_err
                                })
                                .child(if snap.audit_rows.is_empty() {
                                    "No entries"
                                } else if chain_ok {
                                    "Verified"
                                } else {
                                    "Tamper alert"
                                }),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .tabular_nums()
                        .text_color(theme.text_muted)
                        .child(format!("{} entries", snap.audit_rows.len())),
                ),
        );

    for row in &snap.audit_rows {
        let badge = match row.verify_state {
            ChainVerifyState::Genesis => ("GENESIS", theme.status_info),
            ChainVerifyState::Verified => ("CHAIN OK", theme.status_ok),
            ChainVerifyState::SeqGap => ("SEQ GAP", theme.status_warn),
            ChainVerifyState::Tampered => ("TAMPERED", theme.status_err),
        };
        audit_sec = audit_sec.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .py(px(4.0))
                .border_b_1()
                .border_color(theme.border_subtle.opacity(0.5))
                .text_xs()
                .tabular_nums()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_color(theme.text_muted)
                                .child(format!("#{}", row.seq)),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .child(SharedString::from(row.op.clone())),
                        )
                        .child(meta_divider(theme))
                        .child(
                            div()
                                .text_color(theme.text_secondary)
                                .truncate()
                                .child(SharedString::from(row.detail.clone())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(div().text_color(theme.text_muted).child(SharedString::from(
                            truncate_middle(&row.entry_hash_hex, 8, 6),
                        )))
                        .child(div().text_color(badge.1).child(badge.0)),
                ),
        );
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .child(posture_strip)
        .child(div().flex().min_w_0().child(auth_matrix).child(obs_col))
        .child(audit_sec)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use animus_protocol::Channel;

    fn sample_row(seq: u64, verify_state: ChainVerifyState) -> VerifiedAuditRow {
        VerifiedAuditRow {
            seq,
            timestamp: "2026-12-04T00:00:00Z".to_string(),
            channel: Channel::Stable,
            op: "ops.status".to_string(),
            accepted: true,
            detail: "ok".to_string(),
            entry_hash_hex: "a".repeat(96),
            verify_state,
        }
    }

    #[test]
    fn audit_chain_verification_blocks_vacuous_empty_and_tampered_rows() {
        assert!(!is_audit_chain_verified(&[]));
        assert!(is_audit_chain_verified(&[
            sample_row(1, ChainVerifyState::Genesis),
            sample_row(2, ChainVerifyState::Verified),
        ]));
        assert!(!is_audit_chain_verified(&[
            sample_row(1, ChainVerifyState::Genesis),
            sample_row(3, ChainVerifyState::SeqGap),
        ]));
        assert!(!is_audit_chain_verified(&[
            sample_row(1, ChainVerifyState::Genesis),
            sample_row(2, ChainVerifyState::Tampered),
        ]));
    }
}
