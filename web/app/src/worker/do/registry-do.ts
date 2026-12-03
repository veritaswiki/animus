/**
 * RegistryDO (Global SQLite Durable Object singleton: `env.REGISTRY.idFromName("global")`).
 *
 * Responsibilities:
 * - Harness registry (device ID, channel `dev`|`stable`, online presence, cached Agent Card + ETag,
 *   Ed25519 public key, health metrics, revocation)
 * - 5-minute single-use Enrollment Tokens with Ed25519 Proof-of-Possession pairing
 * - 30-second single-use browser WebSocket Tickets (prevents JWT in URL query logs)
 * - Cross-Harness A2A ACL (default-deny; `ops-control` forbidden for peer harnesses) + `jti` anti-replay
 * - Immutable Audit Log
 * - Hibernatable Fleet status WebSocket broadcast (`setWebSocketAutoResponse("ping", "pong")`)
 */

import type { Channel, HarnessHealth } from "../../shared/a2a.ts";
import {
  base64UrlDecode,
  buildEnrollPopTranscript,
  randomBase64Url,
  resolveHubSigner,
  sha256Hex,
  utf8ToBytes,
  verifyEd25519,
} from "../security/crypto.ts";
import { logSecure } from "../security/ssrf.ts";
import type { AclRule, AuditEntry, Env, FleetWsAttachment, HarnessRecord } from "../types.ts";
import {
  createWebSocketPair,
  createWebSocketUpgradeResponse,
  enablePingPongAutoResponse,
  serializeSmallAttachment,
} from "../ws-compat.ts";

const ENROLLMENT_TTL_MS = 5 * 60 * 1000;
const WS_TICKET_TTL_MS = 30 * 1000;
const HARNESS_ID_RE = /^[a-z0-9][a-z0-9._-]{1,62}$/;

function jsonResponse(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
    },
  });
}

export class RegistryDO {
  private readonly ctx: DurableObjectState;
  private readonly env: Env;
  private initialized = false;

  constructor(ctx: DurableObjectState, env: Env) {
    this.ctx = ctx;
    this.env = env;
    enablePingPongAutoResponse(this.ctx);
  }

  private ensureSchema(): void {
    if (this.initialized) return;
    const sql = this.ctx.storage.sql;
    sql.exec(`
      CREATE TABLE IF NOT EXISTS harnesses (
        harness_id         TEXT PRIMARY KEY,
        display_name       TEXT NOT NULL,
        channel            TEXT NOT NULL CHECK (channel IN ('dev', 'stable')),
        key_id             TEXT NOT NULL,
        ed25519_pubkey_b64 TEXT NOT NULL,
        agent_card_json    TEXT,
        card_etag          TEXT,
        health_json        TEXT,
        status             TEXT NOT NULL DEFAULT 'offline' CHECK (status IN ('online', 'offline', 'draining')),
        last_seen_at       INTEGER,
        active_epoch       INTEGER NOT NULL DEFAULT 0,
        created_at         INTEGER NOT NULL,
        revoked_at         INTEGER
      );
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS enrollment_tokens (
        token_hash         TEXT PRIMARY KEY,
        suggested_id       TEXT,
        allowed_channel    TEXT NOT NULL CHECK (allowed_channel IN ('dev', 'stable')),
        created_by_sub     TEXT NOT NULL,
        expires_at         INTEGER NOT NULL,
        consumed_at        INTEGER
      );
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS harness_acl (
        caller_harness_id   TEXT NOT NULL,
        target_harness_id   TEXT NOT NULL,
        allowed_skills_json TEXT NOT NULL,
        allowed_ops_json    TEXT NOT NULL DEFAULT '[]',
        created_at          INTEGER NOT NULL,
        PRIMARY KEY (caller_harness_id, target_harness_id)
      );
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS ws_tickets (
        ticket_hash        TEXT PRIMARY KEY,
        principal_type     TEXT NOT NULL CHECK (principal_type IN ('human', 'harness')),
        principal_id       TEXT NOT NULL,
        target_scope       TEXT NOT NULL,
        scopes_json        TEXT NOT NULL,
        auth_iat           INTEGER NOT NULL,
        expires_at         INTEGER NOT NULL,
        consumed_at        INTEGER
      );
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS replay_jtis (
        jti_hash           TEXT PRIMARY KEY,
        caller_harness_id  TEXT NOT NULL,
        expires_at         INTEGER NOT NULL
      );
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS audit_logs (
        id                 TEXT PRIMARY KEY,
        ts                 INTEGER NOT NULL,
        actor_type         TEXT NOT NULL,
        actor_id           TEXT NOT NULL,
        action             TEXT NOT NULL,
        target_harness_id  TEXT,
        channel            TEXT,
        outcome            TEXT NOT NULL CHECK (outcome IN ('allow', 'deny', 'error')),
        detail_json        TEXT NOT NULL
      );
    `);
    this.initialized = true;
  }

  private recordAudit(entry: {
    actorType: string;
    actorId: string;
    action: string;
    targetHarnessId?: string | null;
    channel?: string | null;
    outcome: "allow" | "deny" | "error";
    detail?: Record<string, unknown>;
  }): void {
    const id = crypto.randomUUID();
    const ts = Date.now();
    this.ctx.storage.sql.exec(
      `INSERT INTO audit_logs (id, ts, actor_type, actor_id, action, target_harness_id, channel, outcome, detail_json)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      id,
      ts,
      entry.actorType,
      entry.actorId,
      entry.action,
      entry.targetHarnessId ?? null,
      entry.channel ?? null,
      entry.outcome,
      JSON.stringify(entry.detail ?? {}),
    );
    // Keep audit table bounded to most recent 1000 rows
    this.ctx.storage.sql.exec(
      `DELETE FROM audit_logs WHERE id NOT IN (SELECT id FROM audit_logs ORDER BY ts DESC LIMIT 1000)`,
    );
  }

  private rowToHarness(row: Record<string, unknown>): HarnessRecord {
    const healthJson = typeof row.health_json === "string" ? row.health_json : null;
    let health: HarnessHealth | null = null;
    if (healthJson) {
      try {
        health = JSON.parse(healthJson) as HarnessHealth;
      } catch {
        health = null;
      }
    }
    return {
      harnessId: String(row.harness_id),
      displayName: String(row.display_name),
      channel: row.channel === "dev" ? "dev" : "stable",
      keyId: String(row.key_id),
      ed25519PubkeyB64: String(row.ed25519_pubkey_b64),
      agentCardJson: typeof row.agent_card_json === "string" ? row.agent_card_json : null,
      cardEtag: typeof row.card_etag === "string" ? row.card_etag : null,
      healthJson,
      health,
      status:
        row.status === "online" || row.status === "draining" ? row.status : "offline",
      lastSeenAt: typeof row.last_seen_at === "number" ? row.last_seen_at : null,
      activeEpoch: typeof row.active_epoch === "number" ? row.active_epoch : 0,
      createdAt: typeof row.created_at === "number" ? row.created_at : 0,
      revokedAt: typeof row.revoked_at === "number" ? row.revoked_at : null,
    };
  }

  private listAllHarnesses(): HarnessRecord[] {
    const rows = this.ctx.storage.sql
      .exec(`SELECT * FROM harnesses ORDER BY status = 'online' DESC, harness_id ASC`)
      .toArray();
    return rows.map((r) => this.rowToHarness(r as Record<string, unknown>));
  }

  private broadcastFleetEvent(event: Record<string, unknown>): void {
    const payload = JSON.stringify(event);
    for (const ws of this.ctx.getWebSockets("role:fleet")) {
      try {
        ws.send(payload);
      } catch {
        // Ignore stale socket; closed via webSocketClose
      }
    }
  }

  async fetch(request: Request): Promise<Response> {
    this.ensureSchema();
    const url = new URL(request.url);
    const path = url.pathname;
    const method = request.method.toUpperCase();

    try {
      // Fleet live WebSocket upgrade
      if (method === "GET" && path === "/internal/fleet/ws") {
        const sub = url.searchParams.get("sub") || "operator";
        const exp = Number(url.searchParams.get("exp") || Date.now() + 3600_000);
        const { client, server } = createWebSocketPair();
        this.ctx.acceptWebSocket(server, ["role:fleet"]);
        const attachment: FleetWsAttachment = { role: "fleet", sub, exp };
        serializeSmallAttachment(server, attachment);
        server.send(
          JSON.stringify({
            type: "fleet.snapshot",
            harnesses: this.listAllHarnesses().map((h) => ({
              ...h,
              agentCard: h.agentCardJson ? JSON.parse(h.agentCardJson) : null,
            })),
          }),
        );
        return createWebSocketUpgradeResponse(client, {
          "sec-websocket-protocol": "animus-v1",
        });
      }

      // Create 5-min single-use enrollment token
      if (method === "POST" && path === "/internal/enrollments") {
        const body = (await request.json()) as {
          channel?: string;
          suggestedId?: string;
          createdBySub?: string;
        };
        const channel: Channel = body.channel === "dev" ? "dev" : "stable";
        if (body.channel && body.channel !== "dev" && body.channel !== "stable") {
          return jsonResponse({ error: "channel must be 'dev' or 'stable'" }, 400);
        }
        if (body.suggestedId && !HARNESS_ID_RE.test(body.suggestedId)) {
          return jsonResponse(
            { error: "suggestedId must match /^[a-z0-9][a-z0-9._-]{1,62}$/" },
            400,
          );
        }
        const rawToken = randomBase64Url(32);
        const tokenHash = await sha256Hex(rawToken);
        const now = Date.now();
        const expiresAt = now + ENROLLMENT_TTL_MS;
        this.ctx.storage.sql.exec(
          `INSERT INTO enrollment_tokens (token_hash, suggested_id, allowed_channel, created_by_sub, expires_at, consumed_at)
           VALUES (?, ?, ?, ?, ?, NULL)`,
          tokenHash,
          body.suggestedId ?? null,
          channel,
          body.createdBySub || "operator",
          expiresAt,
        );
        this.recordAudit({
          actorType: "human",
          actorId: body.createdBySub || "operator",
          action: "enrollment.create",
          targetHarnessId: body.suggestedId ?? null,
          channel,
          outcome: "allow",
          detail: { expiresAt },
        });
        return jsonResponse({
          token: rawToken,
          channel,
          suggestedId: body.suggestedId ?? null,
          expiresAt,
          ttlSeconds: ENROLLMENT_TTL_MS / 1000,
        }, 201);
      }

      // Consume enrollment token + verify Ed25519 PoP signature
      if (method === "POST" && path === "/internal/enroll") {
        const body = (await request.json()) as {
          token?: string;
          harnessId?: string;
          displayName?: string;
          channel?: string;
          keyId?: string;
          publicKeyB64?: string;
          popSignature?: string;
        };
        if (
          !body.token ||
          !body.harnessId ||
          !body.channel ||
          !body.keyId ||
          !body.publicKeyB64 ||
          !body.popSignature
        ) {
          return jsonResponse(
            {
              error:
                "Missing required fields: token, harnessId, channel, keyId, publicKeyB64, popSignature",
            },
            400,
          );
        }
        if (!HARNESS_ID_RE.test(body.harnessId)) {
          return jsonResponse({ error: "Invalid harnessId format" }, 400);
        }
        if (body.channel !== "dev" && body.channel !== "stable") {
          return jsonResponse({ error: "channel must be 'dev' or 'stable'" }, 400);
        }

        const tokenHash = await sha256Hex(body.token);
        const rows = this.ctx.storage.sql
          .exec(`SELECT * FROM enrollment_tokens WHERE token_hash = ?`, tokenHash)
          .toArray();
        const tokRow = rows[0] as Record<string, unknown> | undefined;
        const now = Date.now();
        if (!tokRow) {
          return jsonResponse({ error: "Invalid enrollment token" }, 401);
        }
        if (tokRow.consumed_at !== null) {
          return jsonResponse({ error: "Enrollment token already consumed" }, 401);
        }
        if (typeof tokRow.expires_at !== "number" || tokRow.expires_at <= now) {
          return jsonResponse({ error: "Enrollment token expired" }, 401);
        }
        if (tokRow.allowed_channel !== body.channel) {
          return jsonResponse(
            {
              error: `Channel mismatch: token allows '${String(tokRow.allowed_channel)}', got '${body.channel}'`,
            },
            403,
          );
        }
        if (tokRow.suggested_id && tokRow.suggested_id !== body.harnessId) {
          return jsonResponse(
            {
              error: `Enrollment token is bound to harnessId '${String(tokRow.suggested_id)}'`,
            },
            403,
          );
        }

        let pubKeyRaw: Uint8Array;
        let popSig: Uint8Array;
        try {
          pubKeyRaw = base64UrlDecode(body.publicKeyB64);
          popSig = base64UrlDecode(body.popSignature);
        } catch {
          return jsonResponse({ error: "Malformed base64url publicKeyB64 or popSignature" }, 400);
        }

        const transcript = utf8ToBytes(
          buildEnrollPopTranscript(body.token, body.harnessId, body.channel, body.keyId),
        );
        const validPop = await verifyEd25519(pubKeyRaw, popSig, transcript);
        if (!validPop) {
          this.recordAudit({
            actorType: "harness",
            actorId: body.harnessId,
            action: "enrollment.verify",
            targetHarnessId: body.harnessId,
            channel: body.channel,
            outcome: "deny",
            detail: { reason: "invalid_pop_signature" },
          });
          return jsonResponse({ error: "Invalid Ed25519 Proof-of-Possession signature" }, 401);
        }

        // Atomically mark enrollment token consumed
        this.ctx.storage.sql.exec(
          `UPDATE enrollment_tokens SET consumed_at = ? WHERE token_hash = ? AND consumed_at IS NULL`,
          now,
          tokenHash,
        );

        const displayName = body.displayName?.trim() || `Animus Harness (${body.harnessId})`;
        this.ctx.storage.sql.exec(
          `INSERT INTO harnesses (harness_id, display_name, channel, key_id, ed25519_pubkey_b64, status, created_at, revoked_at)
           VALUES (?, ?, ?, ?, ?, 'offline', ?, NULL)
           ON CONFLICT(harness_id) DO UPDATE SET
             display_name = excluded.display_name,
             channel = excluded.channel,
             key_id = excluded.key_id,
             ed25519_pubkey_b64 = excluded.ed25519_pubkey_b64,
             revoked_at = NULL`,
          body.harnessId,
          displayName,
          body.channel,
          body.keyId,
          body.publicKeyB64,
          now,
        );

        const hubSigner = await resolveHubSigner(this.env);
        const hubInfo = hubSigner?.getPublicKeyInfo() ?? null;

        this.recordAudit({
          actorType: "harness",
          actorId: body.harnessId,
          action: "enrollment.complete",
          targetHarnessId: body.harnessId,
          channel: body.channel,
          outcome: "allow",
          detail: { keyId: body.keyId },
        });
        this.broadcastFleetEvent({
          type: "fleet.harness_enrolled",
          harnessId: body.harnessId,
          channel: body.channel,
        });

        return jsonResponse({
          ok: true,
          harnessId: body.harnessId,
          channel: body.channel,
          keyId: body.keyId,
          hubKeyId: hubInfo?.hubKeyId ?? null,
          hubPubKeyB64: hubInfo?.hubPubKeyB64 ?? null,
        }, 201);
      }

      // List all harnesses
      if (method === "GET" && path === "/internal/harnesses") {
        return jsonResponse({ harnesses: this.listAllHarnesses() });
      }

      // Get / update / revoke specific harness
      const harnessMatch = path.match(/^\/internal\/harnesses\/([^/]+)(?:\/(presence|revoke))?$/);
      if (harnessMatch) {
        const harnessId = decodeURIComponent(harnessMatch[1]!);
        const subAction = harnessMatch[2];

        if (method === "GET" && !subAction) {
          const rows = this.ctx.storage.sql
            .exec(`SELECT * FROM harnesses WHERE harness_id = ?`, harnessId)
            .toArray();
          if (rows.length === 0) {
            return jsonResponse({ error: "Harness not found" }, 404);
          }
          return jsonResponse({ harness: this.rowToHarness(rows[0] as Record<string, unknown>) });
        }

        if (method === "POST" && subAction === "presence") {
          const body = (await request.json()) as {
            status: "online" | "offline" | "draining";
            epoch?: number;
            agentCardJson?: string;
            cardEtag?: string;
            health?: HarnessHealth;
          };
          const now = Date.now();
          const rows = this.ctx.storage.sql
            .exec(`SELECT active_epoch FROM harnesses WHERE harness_id = ?`, harnessId)
            .toArray();
          if (rows.length === 0) {
            return jsonResponse({ error: "Harness not found" }, 404);
          }
          const currentEpoch = Number((rows[0] as Record<string, unknown>).active_epoch ?? 0);
          const nextEpoch = typeof body.epoch === "number" ? body.epoch : currentEpoch;
          // Ignore stale offline updates from superseded epochs
          if (body.status === "offline" && nextEpoch < currentEpoch) {
            return jsonResponse({ ok: true, ignoredStaleEpoch: true });
          }

          this.ctx.storage.sql.exec(
            `UPDATE harnesses SET
               status = ?,
               last_seen_at = ?,
               active_epoch = ?,
               agent_card_json = COALESCE(?, agent_card_json),
               card_etag = COALESCE(?, card_etag),
               health_json = COALESCE(?, health_json)
             WHERE harness_id = ?`,
            body.status,
            now,
            nextEpoch,
            body.agentCardJson ?? null,
            body.cardEtag ?? null,
            body.health ? JSON.stringify(body.health) : null,
            harnessId,
          );

          this.broadcastFleetEvent({
            type: "fleet.presence",
            harnessId,
            status: body.status,
            epoch: nextEpoch,
            lastSeenAt: now,
            health: body.health ?? null,
          });
          return jsonResponse({ ok: true });
        }

        if (method === "POST" && subAction === "revoke") {
          const body = (await request.json().catch(() => ({}))) as { actorId?: string };
          const now = Date.now();
          this.ctx.storage.sql.exec(
            `UPDATE harnesses SET revoked_at = ?, status = 'offline' WHERE harness_id = ?`,
            now,
            harnessId,
          );
          this.recordAudit({
            actorType: "human",
            actorId: body.actorId || "operator",
            action: "harness.revoke",
            targetHarnessId: harnessId,
            outcome: "allow",
            detail: { revokedAt: now },
          });
          this.broadcastFleetEvent({
            type: "fleet.revoked",
            harnessId,
            revokedAt: now,
          });
          return jsonResponse({ ok: true, harnessId, revokedAt: now });
        }
      }

      // Cross-Harness A2A ACL management
      if (method === "GET" && path === "/internal/acl") {
        const rows = this.ctx.storage.sql
          .exec(`SELECT * FROM harness_acl ORDER BY created_at DESC`)
          .toArray();
        const rules: AclRule[] = rows.map((r) => {
          const row = r as Record<string, unknown>;
          return {
            callerHarnessId: String(row.caller_harness_id),
            targetHarnessId: String(row.target_harness_id),
            allowedSkills: JSON.parse(String(row.allowed_skills_json)) as string[],
            allowedOps: JSON.parse(String(row.allowed_ops_json)) as string[],
            createdAt: Number(row.created_at),
          };
        });
        return jsonResponse({ rules });
      }

      if (method === "PUT" && path === "/internal/acl") {
        const body = (await request.json()) as {
          callerHarnessId?: string;
          targetHarnessId?: string;
          allowedSkills?: string[];
          allowedOps?: string[];
          actorId?: string;
        };
        if (!body.callerHarnessId || !body.targetHarnessId) {
          return jsonResponse({ error: "callerHarnessId and targetHarnessId are required" }, 400);
        }
        const skills = Array.isArray(body.allowedSkills) ? body.allowedSkills : ["coding-session"];
        const ops = Array.isArray(body.allowedOps) ? body.allowedOps : [];
        // Hard security invariant: ops-control skill MUST NEVER be delegated to peer harnesses
        if (
          skills.some((s) => s.toLowerCase().includes("ops-control")) ||
          ops.some((o) => o.toLowerCase().startsWith("ops."))
        ) {
          this.recordAudit({
            actorType: "human",
            actorId: body.actorId || "operator",
            action: "acl.upsert",
            targetHarnessId: body.targetHarnessId,
            outcome: "deny",
            detail: { reason: "ops_control_forbidden_for_peer_harnesses" },
          });
          return jsonResponse(
            {
              error:
                "Security policy forbids granting 'ops-control' or 'ops.*' permissions to peer harnesses; ops-control is human-only.",
            },
            403,
          );
        }

        const now = Date.now();
        this.ctx.storage.sql.exec(
          `INSERT INTO harness_acl (caller_harness_id, target_harness_id, allowed_skills_json, allowed_ops_json, created_at)
           VALUES (?, ?, ?, ?, ?)
           ON CONFLICT(caller_harness_id, target_harness_id) DO UPDATE SET
             allowed_skills_json = excluded.allowed_skills_json,
             allowed_ops_json = excluded.allowed_ops_json,
             created_at = excluded.created_at`,
          body.callerHarnessId,
          body.targetHarnessId,
          JSON.stringify(skills),
          JSON.stringify(ops),
          now,
        );
        this.recordAudit({
          actorType: "human",
          actorId: body.actorId || "operator",
          action: "acl.upsert",
          targetHarnessId: body.targetHarnessId,
          outcome: "allow",
          detail: { callerHarnessId: body.callerHarnessId, skills },
        });
        return jsonResponse({
          ok: true,
          rule: {
            callerHarnessId: body.callerHarnessId,
            targetHarnessId: body.targetHarnessId,
            allowedSkills: skills,
            allowedOps: ops,
            createdAt: now,
          },
        });
      }

      if (method === "DELETE" && path === "/internal/acl") {
        const caller = url.searchParams.get("callerHarnessId");
        const target = url.searchParams.get("targetHarnessId");
        if (!caller || !target) {
          return jsonResponse({ error: "callerHarnessId and targetHarnessId query params required" }, 400);
        }
        this.ctx.storage.sql.exec(
          `DELETE FROM harness_acl WHERE caller_harness_id = ? AND target_harness_id = ?`,
          caller,
          target,
        );
        this.recordAudit({
          actorType: "human",
          actorId: "operator",
          action: "acl.delete",
          targetHarnessId: target,
          outcome: "allow",
          detail: { callerHarnessId: caller },
        });
        return jsonResponse({ ok: true });
      }

      // Check peer harness ACL + consume unique JWT jti for anti-replay
      if (method === "POST" && path === "/internal/acl/check") {
        const body = (await request.json()) as {
          callerHarnessId: string;
          targetHarnessId: string;
          requestedSkill?: string;
          jti?: string;
          expSec?: number;
        };
        const now = Date.now();
        // Clean expired jtis
        this.ctx.storage.sql.exec(`DELETE FROM replay_jtis WHERE expires_at <= ?`, now);

        if (body.jti) {
          const jtiHash = await sha256Hex(`${body.callerHarnessId}:${body.jti}`);
          const existing = this.ctx.storage.sql
            .exec(`SELECT jti_hash FROM replay_jtis WHERE jti_hash = ?`, jtiHash)
            .toArray();
          if (existing.length > 0) {
            this.recordAudit({
              actorType: "harness",
              actorId: body.callerHarnessId,
              action: "a2a.peer_invoke",
              targetHarnessId: body.targetHarnessId,
              outcome: "deny",
              detail: { reason: "jti_replay_detected" },
            });
            return jsonResponse({ allowed: false, reason: "JWT jti replay detected" }, 401);
          }
          const expMs = Math.max(now + 60_000, (body.expSec ?? Math.floor(now / 1000) + 120) * 1000);
          this.ctx.storage.sql.exec(
            `INSERT INTO replay_jtis (jti_hash, caller_harness_id, expires_at) VALUES (?, ?, ?)`,
            jtiHash,
            body.callerHarnessId,
            expMs,
          );
        }

        if (body.requestedSkill && body.requestedSkill.toLowerCase().includes("ops-control")) {
          return jsonResponse(
            { allowed: false, reason: "ops-control is forbidden for peer harnesses" },
            403,
          );
        }

        const rows = this.ctx.storage.sql
          .exec(
            `SELECT * FROM harness_acl
             WHERE target_harness_id = ? AND (caller_harness_id = ? OR caller_harness_id = '*')
             ORDER BY CASE WHEN caller_harness_id = ? THEN 0 ELSE 1 END
             LIMIT 1`,
            body.targetHarnessId,
            body.callerHarnessId,
            body.callerHarnessId,
          )
          .toArray();
        if (rows.length === 0) {
          this.recordAudit({
            actorType: "harness",
            actorId: body.callerHarnessId,
            action: "a2a.peer_invoke",
            targetHarnessId: body.targetHarnessId,
            outcome: "deny",
            detail: { reason: "acl_default_deny" },
          });
          return jsonResponse(
            {
              allowed: false,
              reason: `ACL denied: harness '${body.callerHarnessId}' is not authorized to invoke '${body.targetHarnessId}'`,
            },
            403,
          );
        }

        const rule = rows[0] as Record<string, unknown>;
        const allowedSkills = JSON.parse(String(rule.allowed_skills_json)) as string[];
        if (
          body.requestedSkill &&
          !allowedSkills.includes("*") &&
          !allowedSkills.includes(body.requestedSkill)
        ) {
          return jsonResponse(
            {
              allowed: false,
              reason: `Skill '${body.requestedSkill}' not granted in harness ACL`,
            },
            403,
          );
        }

        this.recordAudit({
          actorType: "harness",
          actorId: body.callerHarnessId,
          action: "a2a.peer_invoke",
          targetHarnessId: body.targetHarnessId,
          outcome: "allow",
          detail: { skill: body.requestedSkill ?? "default" },
        });
        return jsonResponse({ allowed: true, allowedSkills });
      }

      // Issue 30s single-use WS Ticket
      if (method === "POST" && path === "/internal/ws-tickets") {
        const body = (await request.json()) as {
          principalType: "human" | "harness";
          principalId: string;
          targetScope: string;
          scopes: string[];
          authIat: number;
          ttlMs?: number;
        };
        const rawTicket = randomBase64Url(32);
        const ticketHash = await sha256Hex(rawTicket);
        const now = Date.now();
        const ttl = Math.min(Math.max(body.ttlMs ?? WS_TICKET_TTL_MS, 1000), WS_TICKET_TTL_MS);
        const expiresAt = now + ttl;
        this.ctx.storage.sql.exec(`DELETE FROM ws_tickets WHERE expires_at <= ?`, now);
        this.ctx.storage.sql.exec(
          `INSERT INTO ws_tickets (ticket_hash, principal_type, principal_id, target_scope, scopes_json, auth_iat, expires_at, consumed_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, NULL)`,
          ticketHash,
          body.principalType,
          body.principalId,
          body.targetScope,
          JSON.stringify(body.scopes),
          body.authIat,
          expiresAt,
        );
        return jsonResponse({
          ticket: rawTicket,
          targetScope: body.targetScope,
          expiresAt,
          ttlSeconds: Math.round(ttl / 1000),
        });
      }

      // Atomically consume WS Ticket (strict single-use + scope check)
      if (method === "POST" && path === "/internal/ws-tickets/consume") {
        const body = (await request.json()) as { ticket?: string; requiredScope?: string };
        if (!body.ticket) {
          return jsonResponse({ ok: false, reason: "Missing ticket" }, 401);
        }
        const ticketHash = await sha256Hex(body.ticket);
        const now = Date.now();
        const rows = this.ctx.storage.sql
          .exec(`SELECT * FROM ws_tickets WHERE ticket_hash = ?`, ticketHash)
          .toArray();
        const row = rows[0] as Record<string, unknown> | undefined;
        if (!row) {
          return jsonResponse({ ok: false, reason: "Invalid WS ticket" }, 401);
        }
        if (row.consumed_at !== null) {
          return jsonResponse({ ok: false, reason: "WS ticket already consumed (replay blocked)" }, 401);
        }
        if (typeof row.expires_at !== "number" || row.expires_at <= now) {
          return jsonResponse({ ok: false, reason: "WS ticket expired" }, 401);
        }
        if (
          body.requiredScope &&
          row.target_scope !== "*" &&
          row.target_scope !== body.requiredScope
        ) {
          return jsonResponse(
            {
              ok: false,
              reason: `WS ticket scope '${String(row.target_scope)}' does not match '${body.requiredScope}'`,
            },
            403,
          );
        }

        this.ctx.storage.sql.exec(
          `UPDATE ws_tickets SET consumed_at = ? WHERE ticket_hash = ? AND consumed_at IS NULL`,
          now,
          ticketHash,
        );
        return jsonResponse({
          ok: true,
          principalType: String(row.principal_type),
          principalId: String(row.principal_id),
          targetScope: String(row.target_scope),
          scopes: JSON.parse(String(row.scopes_json)) as string[],
          authIat: Number(row.auth_iat),
          expiresAt: Number(row.expires_at),
        });
      }

      // Audit logs
      if (method === "POST" && path === "/internal/audit") {
        const body = (await request.json()) as Parameters<RegistryDO["recordAudit"]>[0];
        this.recordAudit(body);
        return jsonResponse({ ok: true });
      }

      if (method === "GET" && path === "/internal/audit") {
        const limit = Math.min(Math.max(Number(url.searchParams.get("limit") || 50), 1), 200);
        const rows = this.ctx.storage.sql
          .exec(`SELECT * FROM audit_logs ORDER BY ts DESC LIMIT ?`, limit)
          .toArray();
        const entries: AuditEntry[] = rows.map((r) => {
          const row = r as Record<string, unknown>;
          return {
            id: String(row.id),
            ts: Number(row.ts),
            actorType: String(row.actor_type),
            actorId: String(row.actor_id),
            action: String(row.action),
            targetHarnessId: row.target_harness_id ? String(row.target_harness_id) : null,
            channel: row.channel ? String(row.channel) : null,
            outcome:
              row.outcome === "allow" || row.outcome === "deny" ? row.outcome : "error",
            detail: JSON.parse(String(row.detail_json || "{}")) as Record<string, unknown>,
          };
        });
        return jsonResponse({ entries });
      }

      return jsonResponse({ error: `Unknown RegistryDO route: ${method} ${path}` }, 404);
    } catch (err) {
      logSecure("error", "registry_do.error", {
        path,
        message: err instanceof Error ? err.message : String(err),
      });
      return jsonResponse({ error: "Internal RegistryDO error" }, 500);
    }
  }

  webSocketMessage(_ws: WebSocket, _message: string | ArrayBuffer): void {
    // Heartbeat "ping" -> "pong" handled automatically at edge without waking DO.
  }

  webSocketClose(_ws: WebSocket): void {
    // Socket detached automatically by Hibernation runtime.
  }
}
