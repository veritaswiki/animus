/**
 * SQLite persistence store for `HarnessSessionDO`.
 * Owns `session_meta`, `inflight_calls`, `pending_approvals`, and `stream_buffer`
 * plus deterministic TTL / bounded-window GC sweeps.
 */

import type { ApprovalChallenge, Channel, StreamResponse } from "../../../../../../web/app/src/shared/a2a.ts";
import { safeJsonParse } from "../../lib/http.ts";

export const STREAM_BUFFER_MAX_PER_TASK = 200;
export const STREAM_BUFFER_TTL_MS = 15 * 60 * 1000;
export const INFLIGHT_CALL_TTL_MS = 300_000;

export interface StoredApprovalRow {
  approvalId: string;
  taskId: string;
  contextId: string;
  action: string;
  channel: Channel;
  diffSha256: string;
  nonce: string;
  status: string;
  decidedBy: string | null;
  decidedAt: number | null;
  expiresAt: number;
  challenge: ApprovalChallenge;
}

export class SessionStore {
  private readonly sql: SqlStorage;
  private initialized = false;

  constructor(sql: SqlStorage) {
    this.sql = sql;
  }

  ensureSchema(): void {
    if (this.initialized) return;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS session_meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
      );
    `);
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS inflight_calls (
        stream_id  TEXT PRIMARY KEY,
        caller_kind TEXT NOT NULL CHECK (caller_kind IN ('http_sync', 'http_sse', 'console_ws', 'a2a_peer')),
        caller_id  TEXT NOT NULL,
        a2a_method TEXT NOT NULL,
        task_id    TEXT,
        last_seq   INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
      );
    `);
    this.sql.exec(`
      CREATE INDEX IF NOT EXISTS idx_inflight_calls_expires_at ON inflight_calls(expires_at);
    `);
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS pending_approvals (
        approval_id    TEXT PRIMARY KEY,
        task_id        TEXT NOT NULL,
        context_id     TEXT NOT NULL,
        action         TEXT NOT NULL,
        channel        TEXT NOT NULL,
        diff_sha256    TEXT NOT NULL,
        nonce          TEXT NOT NULL,
        challenge_json TEXT NOT NULL,
        status         TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'rejected', 'expired')),
        decided_by     TEXT,
        decided_at     INTEGER,
        expires_at     INTEGER NOT NULL
      );
    `);
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS stream_buffer (
        task_id    TEXT NOT NULL,
        seq        INTEGER NOT NULL,
        event_json TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (task_id, seq)
      );
    `);
    this.sql.exec(`
      CREATE INDEX IF NOT EXISTS idx_stream_buffer_created_at ON stream_buffer(created_at);
    `);
    this.initialized = true;
  }

  getMeta(key: string): string | null {
    const rows = this.sql.exec(`SELECT value FROM session_meta WHERE key = ?`, key).toArray();
    if (rows.length === 0) return null;
    return String((rows[0] as Record<string, unknown>).value);
  }

  setMeta(key: string, value: string): void {
    this.sql.exec(
      `INSERT INTO session_meta (key, value) VALUES (?, ?)
       ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
      key,
      value,
    );
  }

  insertInflightCall(params: {
    streamId: string;
    callerKind: "http_sync" | "http_sse" | "console_ws" | "a2a_peer";
    callerId: string;
    a2aMethod: string;
    taskId: string | null;
    now: number;
    ttlMs?: number;
  }): void {
    this.sql.exec(
      `INSERT INTO inflight_calls (stream_id, caller_kind, caller_id, a2a_method, task_id, last_seq, created_at, expires_at)
       VALUES (?, ?, ?, ?, ?, 0, ?, ?)`,
      params.streamId,
      params.callerKind,
      params.callerId,
      params.a2aMethod,
      params.taskId,
      params.now,
      params.now + (params.ttlMs ?? INFLIGHT_CALL_TTL_MS),
    );
  }

  updateInflightCallProgress(streamId: string, taskId: string, seq: number): void {
    this.sql.exec(
      `UPDATE inflight_calls SET task_id = ?, last_seq = ? WHERE stream_id = ?`,
      taskId,
      seq,
      streamId,
    );
  }

  deleteInflightCall(streamId: string): void {
    this.sql.exec(`DELETE FROM inflight_calls WHERE stream_id = ?`, streamId);
  }

  clearAllInflightCalls(): void {
    this.sql.exec(`DELETE FROM inflight_calls`);
  }

  appendStreamEvent(taskId: string, seq: number, payload: StreamResponse, now: number): void {
    this.sql.exec(
      `INSERT OR REPLACE INTO stream_buffer (task_id, seq, event_json, created_at)
       VALUES (?, ?, ?, ?)`,
      taskId,
      seq,
      JSON.stringify(payload),
      now,
    );
    // Bounded per-task ring window: trim when seq exceeds window stride or periodically
    if (seq > STREAM_BUFFER_MAX_PER_TASK) {
      this.sql.exec(
        `DELETE FROM stream_buffer
         WHERE task_id = ?
           AND seq NOT IN (SELECT seq FROM stream_buffer WHERE task_id = ? ORDER BY seq DESC LIMIT ?)`,
        taskId,
        taskId,
        STREAM_BUFFER_MAX_PER_TASK,
      );
    }
  }

  getBufferedEventsForTask(taskId: string): Array<{ seq: number; payload: StreamResponse }> {
    const rows = this.sql
      .exec(`SELECT seq, event_json FROM stream_buffer WHERE task_id = ? ORDER BY seq ASC`, taskId)
      .toArray();
    const out: Array<{ seq: number; payload: StreamResponse }> = [];
    for (const r of rows) {
      const row = r as Record<string, unknown>;
      const parsed = safeJsonParse<StreamResponse | null>(String(row.event_json), null);
      if (parsed) {
        out.push({ seq: Number(row.seq), payload: parsed });
      }
    }
    return out;
  }

  getRecentStreamEvents(limit = 30): Array<{ taskId: string; seq: number; payload: unknown }> {
    const rows = this.sql
      .exec(
        `SELECT task_id, seq, event_json FROM stream_buffer ORDER BY created_at DESC LIMIT ?`,
        limit,
      )
      .toArray()
      .reverse();
    return rows.map((r) => {
      const row = r as Record<string, unknown>;
      return {
        taskId: String(row.task_id),
        seq: Number(row.seq),
        payload: safeJsonParse<unknown>(String(row.event_json), null),
      };
    });
  }

  savePendingApproval(
    challenge: ApprovalChallenge,
    contextId: string,
    channel: Channel,
    expiresAtMs: number,
  ): void {
    this.sql.exec(
      `INSERT OR REPLACE INTO pending_approvals
         (approval_id, task_id, context_id, action, channel, diff_sha256, nonce, challenge_json, status, expires_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?)`,
      challenge.approvalId,
      challenge.taskId,
      contextId,
      challenge.action,
      channel,
      challenge.diffSha256,
      challenge.nonce,
      JSON.stringify(challenge),
      expiresAtMs,
    );
  }

  getApproval(approvalId: string): StoredApprovalRow | null {
    const rows = this.sql
      .exec(`SELECT * FROM pending_approvals WHERE approval_id = ?`, approvalId)
      .toArray();
    if (rows.length === 0) return null;
    return this.mapApprovalRow(rows[0] as Record<string, unknown>);
  }

  listApprovals(now = Date.now()): Array<Record<string, unknown>> {
    this.sql.exec(
      `UPDATE pending_approvals SET status = 'expired' WHERE status = 'pending' AND expires_at <= ?`,
      now,
    );
    const rows = this.sql
      .exec(`SELECT * FROM pending_approvals ORDER BY expires_at DESC LIMIT 50`)
      .toArray();
    return rows.map((r) => {
      const mapped = this.mapApprovalRow(r as Record<string, unknown>);
      return {
        approvalId: mapped.approvalId,
        taskId: mapped.taskId,
        contextId: mapped.contextId,
        action: mapped.action,
        channel: mapped.channel,
        diffSha256: mapped.diffSha256,
        status: mapped.status,
        decidedBy: mapped.decidedBy,
        decidedAt: mapped.decidedAt,
        expiresAt: mapped.expiresAt,
        challenge: mapped.challenge,
      };
    });
  }

  markApprovalExpired(approvalId: string): void {
    this.sql.exec(
      `UPDATE pending_approvals SET status = 'expired' WHERE approval_id = ?`,
      approvalId,
    );
  }

  finalizeApproval(
    approvalId: string,
    nextStatus: "approved" | "rejected",
    decidedBy: string,
    now: number,
  ): void {
    this.sql.exec(
      `UPDATE pending_approvals SET status = ?, decided_by = ?, decided_at = ?
       WHERE approval_id = ? AND status = 'pending'`,
      nextStatus,
      decidedBy,
      now,
      approvalId,
    );
  }

  sweepExpired(now: number): void {
    this.sql.exec(
      `DELETE FROM stream_buffer WHERE created_at <= ?`,
      now - STREAM_BUFFER_TTL_MS,
    );
    this.sql.exec(`DELETE FROM inflight_calls WHERE expires_at <= ?`, now);
    this.sql.exec(
      `UPDATE pending_approvals SET status = 'expired' WHERE status = 'pending' AND expires_at <= ?`,
      now,
    );
  }

  hasPendingGcRows(): boolean {
    if (this.sql.exec(`SELECT 1 AS ok FROM stream_buffer LIMIT 1`).toArray().length > 0) {
      return true;
    }
    if (this.sql.exec(`SELECT 1 AS ok FROM inflight_calls LIMIT 1`).toArray().length > 0) {
      return true;
    }
    return (
      this.sql
        .exec(`SELECT 1 AS ok FROM pending_approvals WHERE status = 'pending' LIMIT 1`)
        .toArray().length > 0
    );
  }

  private mapApprovalRow(row: Record<string, unknown>): StoredApprovalRow {
    return {
      approvalId: String(row.approval_id),
      taskId: String(row.task_id),
      contextId: String(row.context_id),
      action: String(row.action),
      channel: row.channel === "dev" ? "dev" : "stable",
      diffSha256: String(row.diff_sha256),
      nonce: String(row.nonce),
      status: String(row.status),
      decidedBy: row.decided_by ? String(row.decided_by) : null,
      decidedAt: typeof row.decided_at === "number" ? row.decided_at : null,
      expiresAt: Number(row.expires_at),
      challenge: safeJsonParse<ApprovalChallenge>(String(row.challenge_json), {
        approvalId: String(row.approval_id),
        taskId: String(row.task_id),
        lane: "guarded",
        channel: row.channel === "dev" ? "dev" : "stable",
        action: String(row.action),
        summary: String(row.action),
        diffSha256: String(row.diff_sha256),
        expiresAt: new Date(Number(row.expires_at)).toISOString(),
        nonce: String(row.nonce),
      }),
    };
  }
}
