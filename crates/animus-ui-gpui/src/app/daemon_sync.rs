//! Background daemon connection lifecycle and SSE stream synchronization.

use animus_protocol::Channel;
use futures_util::StreamExt;
use gpui::Context;
use tokio::sync::mpsc;

use crate::client::{
    DaemonClient, DaemonEndpoint, SseEventEnvelope, SseFrameParser, SseSequenceCheck,
};
use crate::state::{ActiveTransportKind, WorkspaceSnapshot};

use super::AnimusWorkbenchApp;

enum DaemonUiUpdate {
    SnapshotLoaded {
        generation: u64,
        snapshot: Box<WorkspaceSnapshot>,
        transport: ActiveTransportKind,
        daemon_version: String,
        harness_id: String,
    },
    StreamEvent {
        generation: u64,
        envelope: SseEventEnvelope,
    },
    Disconnected {
        generation: u64,
        reason: String,
    },
}

impl AnimusWorkbenchApp {
    pub(super) fn start_daemon_connection(&mut self, cx: &mut Context<Self>) {
        self.connection_generation = self.connection_generation.saturating_add(1);
        let generation = self.connection_generation;

        if let Some(prev) = self.active_worker.take() {
            prev.abort();
        }

        let Some(rt) = self.tokio_rt.clone() else {
            self.state
                .mark_disconnected("Failed to initialize background Tokio runtime");
            return;
        };

        let (tx, mut rx) = mpsc::unbounded_channel::<DaemonUiUpdate>();
        let endpoint = self.endpoint.clone();
        let channel = endpoint.spec.channel;

        let worker = rt.spawn(async move {
            run_daemon_session(endpoint, channel, generation, tx).await;
        });
        self.active_worker = Some(worker);

        self._ui_stream_task = Some(cx.spawn(async move |this, cx| {
            while let Some(update) = rx.recv().await {
                let updated = this.update(cx, |app, cx| {
                    app.apply_daemon_update(update);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    fn apply_daemon_update(&mut self, update: DaemonUiUpdate) {
        match update {
            DaemonUiUpdate::SnapshotLoaded {
                generation,
                snapshot,
                transport,
                daemon_version,
                harness_id,
            } if generation == self.connection_generation => {
                self.state
                    .apply_live_snapshot(*snapshot, transport, daemon_version, harness_id);
            }
            DaemonUiUpdate::StreamEvent {
                generation,
                envelope,
            } if generation == self.connection_generation => {
                self.state.apply_stream_event(&envelope);
            }
            DaemonUiUpdate::Disconnected { generation, reason }
                if generation == self.connection_generation =>
            {
                self.state.mark_disconnected(reason);
            }
            _ => {}
        }
    }
}

async fn run_daemon_session(
    endpoint: DaemonEndpoint,
    channel: Channel,
    generation: u64,
    tx: mpsc::UnboundedSender<DaemonUiUpdate>,
) {
    let client = match DaemonClient::new(endpoint.clone()) {
        Ok(c) => c,
        Err(err) => {
            let _ = tx.send(DaemonUiUpdate::Disconnected {
                generation,
                reason: err.to_string(),
            });
            return;
        }
    };

    let snapshot = match client.fetch_live_snapshot(channel).await {
        Ok(snap) => snap,
        Err(err) => {
            let _ = tx.send(DaemonUiUpdate::Disconnected {
                generation,
                reason: err.to_string(),
            });
            return;
        }
    };

    let daemon_version = snapshot.health.version.clone();
    let harness_id = snapshot.health.harness_id.clone();
    if tx
        .send(DaemonUiUpdate::SnapshotLoaded {
            generation,
            snapshot: Box::new(snapshot),
            transport: ActiveTransportKind::LoopbackHttp,
            daemon_version,
            harness_id,
        })
        .is_err()
    {
        return;
    }

    let resp = match client.subscribe_events().await {
        Ok(r) => r,
        Err(err) => {
            let _ = tx.send(DaemonUiUpdate::Disconnected {
                generation,
                reason: format!("SSE stream unavailable: {err}"),
            });
            return;
        }
    };

    let mut parser = SseFrameParser::new();
    let mut byte_stream = resp.bytes_stream();
    while let Some(chunk_res) = byte_stream.next().await {
        let bytes = match chunk_res {
            Ok(b) => b,
            Err(err) => {
                let _ = tx.send(DaemonUiUpdate::Disconnected {
                    generation,
                    reason: format!("SSE stream error: {err}"),
                });
                return;
            }
        };
        let chunk_text = String::from_utf8_lossy(&bytes);
        let frames = parser.push_chunk(&chunk_text);
        let mut needs_resync = false;
        for (envelope, seq_check) in frames {
            if matches!(seq_check, SseSequenceCheck::GapDetected { .. }) {
                needs_resync = true;
            }
            if tx
                .send(DaemonUiUpdate::StreamEvent {
                    generation,
                    envelope,
                })
                .is_err()
            {
                return;
            }
        }
        if needs_resync {
            if let Ok(fresh) = client.fetch_live_snapshot(channel).await {
                let daemon_version = fresh.health.version.clone();
                let harness_id = fresh.health.harness_id.clone();
                if tx
                    .send(DaemonUiUpdate::SnapshotLoaded {
                        generation,
                        snapshot: Box::new(fresh),
                        transport: ActiveTransportKind::LoopbackHttp,
                        daemon_version,
                        harness_id,
                    })
                    .is_err()
                {
                    return;
                }
            }
        }
    }

    let _ = tx.send(DaemonUiUpdate::Disconnected {
        generation,
        reason: "Daemon SSE stream closed".to_string(),
    });
}
