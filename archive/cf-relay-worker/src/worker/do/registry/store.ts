/**
 * SQLite persistence store for `RegistryDO`.
 * Owns `harnesses`, `enrollment_tokens`, `harness_acl`, `ws_tickets`, `replay_jtis`, and `audit_logs`
 * (with indexed `audit_logs(ts DESC)`).
 */

import type { HarnessHealth } from "../../../../../../web/app/src/shared/a2a.ts";
import { normalizeMeshAgents, type MeshAgentDescriptor } from "../../../../../../web/app/src/shared/mesh.ts";
import {
  NOEMA_CIPHER_PROTOCOL,
  NOEMA_ENTITY_SPECIES,
  isLocusRoleActive,
  isLocusRoleSovereign,
  normalizeNoemaHostSnapshot,
  type LocusRole,
  type MitosisUpgradeRun,
  type NoemaHostSnapshot,
  type NoemaLocusDescriptor,
  type NoemaTopologyResponse,
  type SovereigntyLease,
} from "../../../../../../web/app/src/shared/noema.ts";
import {
  applyUiPreferencesPatch,
  createDefaultUiPreferences,
  normalizeStoredUiPreferences,
  type UiPreferences,
  type UiPreferencesPatch,
} from "../../../../../../web/app/src/shared/preferences.ts";
import { safeJsonParse } from "../../lib/http.ts";
import type { AuditEntry, HarnessRecord } from "../../types.ts";

const ROLE_SORT_WEIGHT: Record<LocusRole, number> = {
  prime: 0,
  acting_prime: 1,
  shadow: 2,
  standby: 3,
  fork: 4,
  draining: 5,
  retired: 6,
};

export interface AuditInput {
  actorType: string;
  actorId: string;
  action: string;
  targetHarnessId?: string | null;
  channel?: string | null;
  outcome: "allow" | "deny" | "error";
  detail?: Record<string, unknown>;
}

export class RegistryStore {
  readonly sql: SqlStorage;
  private initialized = false;
  private auditWriteCount = 0;

  constructor(sql: SqlStorage) {
    this.sql = sql;
  }

  ensureSchema(): void {
    if (this.initialized) return;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS harnesses (
        harness_id         TEXT PRIMARY KEY,
        display_name       TEXT NOT NULL,
        channel            TEXT NOT NULL CHECK (channel IN ('dev', 'stable')),
        key_id             TEXT NOT NULL,
        ed25519_pubkey_b64 TEXT NOT NULL,
        agent_card_json    TEXT,
        card_etag          TEXT,
        health_json        TEXT,
        agents_json        TEXT,
        noema_json         TEXT,
        status             TEXT NOT NULL DEFAULT 'offline' CHECK (status IN ('online', 'offline', 'draining')),
        last_seen_at       INTEGER,
        active_epoch       INTEGER NOT NULL DEFAULT 0,
        created_at         INTEGER NOT NULL,
        revoked_at         INTEGER
      );
    `);
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS enrollment_tokens (
        token_hash         TEXT PRIMARY KEY,
        suggested_id       TEXT,
        allowed_channel    TEXT NOT NULL CHECK (allowed_channel IN ('dev', 'stable')),
        created_by_sub     TEXT NOT NULL,
        expires_at         INTEGER NOT NULL,
        consumed_at        INTEGER
      );
    `);
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS harness_acl (
        caller_harness_id   TEXT NOT NULL,
        target_harness_id   TEXT NOT NULL,
        allowed_skills_json TEXT NOT NULL,
        allowed_ops_json    TEXT NOT NULL DEFAULT '[]',
        created_at          INTEGER NOT NULL,
        PRIMARY KEY (caller_harness_id, target_harness_id)
      );
    `);
    this.sql.exec(`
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
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS replay_jtis (
        jti_hash           TEXT PRIMARY KEY,
        caller_harness_id  TEXT NOT NULL,
        expires_at         INTEGER NOT NULL
      );
    `);
    this.sql.exec(`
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
    this.sql.exec(`
      CREATE INDEX IF NOT EXISTS idx_audit_logs_ts ON audit_logs(ts DESC);
    `);
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS ui_preferences (
        principal_id       TEXT PRIMARY KEY,
        prefs_json         TEXT NOT NULL,
        updated_at         TEXT NOT NULL
      );
    `);
    // Safe zero-downtime migration for pre-v0.2.0 / pre-v0.3.0 RegistryDO SQLite databases
    const cols = this.sql.exec(`PRAGMA table_info(harnesses)`).toArray();
    const hasAgentsCol = cols.some(
      (c) => String((c as Record<string, unknown>).name) === "agents_json",
    );
    if (!hasAgentsCol) {
      this.sql.exec(`ALTER TABLE harnesses ADD COLUMN agents_json TEXT`);
    }
    const hasNoemaCol = cols.some(
      (c) => String((c as Record<string, unknown>).name) === "noema_json",
    );
    if (!hasNoemaCol) {
      this.sql.exec(`ALTER TABLE harnesses ADD COLUMN noema_json TEXT`);
    }
    this.initialized = true;
  }

  recordAudit(entry: AuditInput): void {
    const id = crypto.randomUUID();
    const ts = Date.now();
    this.sql.exec(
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
    this.auditWriteCount += 1;
    // Periodically prune audit logs to bounded 1000 rows using indexed `ts DESC`
    if (this.auditWriteCount % 25 === 0) {
      this.sql.exec(
        `DELETE FROM audit_logs WHERE id NOT IN (SELECT id FROM audit_logs ORDER BY ts DESC LIMIT 1000)`,
      );
    }
  }

  listAudit(limit: number): AuditEntry[] {
    const bounded = Math.min(Math.max(limit, 1), 200);
    const rows = this.sql
      .exec(`SELECT * FROM audit_logs ORDER BY ts DESC LIMIT ?`, bounded)
      .toArray();
    return rows.map((r) => {
      const row = r as Record<string, unknown>;
      return {
        id: String(row.id),
        ts: Number(row.ts),
        actorType: String(row.actor_type),
        actorId: String(row.actor_id),
        action: String(row.action),
        targetHarnessId: row.target_harness_id ? String(row.target_harness_id) : null,
        channel: row.channel ? String(row.channel) : null,
        outcome: row.outcome === "allow" || row.outcome === "deny" ? row.outcome : "error",
        detail: safeJsonParse<Record<string, unknown>>(String(row.detail_json || "{}"), {}),
      };
    });
  }

  rowToHarness(row: Record<string, unknown>): HarnessRecord {
    const harnessId = String(row.harness_id);
    const healthJson = typeof row.health_json === "string" ? row.health_json : null;
    const health = safeJsonParse<HarnessHealth | null>(healthJson, null);
    const agentsJson = typeof row.agents_json === "string" ? row.agents_json : null;
    const rawAgents = safeJsonParse<unknown[]>(agentsJson, []);
    const agents = normalizeMeshAgents(harnessId, rawAgents, health?.daemonVersion ?? "0.4.1");
    const noemaJson = typeof row.noema_json === "string" ? row.noema_json : null;
    const rawNoema = safeJsonParse<unknown>(noemaJson, null);
    const noema = normalizeNoemaHostSnapshot(
      harnessId,
      rawNoema,
      health?.daemonVersion ?? "0.4.1",
      typeof row.last_seen_at === "number" ? row.last_seen_at : Date.now(),
    );
    return {
      harnessId,
      displayName: String(row.display_name),
      channel: row.channel === "dev" ? "dev" : "stable",
      keyId: String(row.key_id),
      ed25519PubkeyB64: String(row.ed25519_pubkey_b64),
      agentCardJson: typeof row.agent_card_json === "string" ? row.agent_card_json : null,
      cardEtag: typeof row.card_etag === "string" ? row.card_etag : null,
      healthJson,
      health,
      agentsJson,
      agents,
      noemaJson,
      noema,
      status: row.status === "online" || row.status === "draining" ? row.status : "offline",
      lastSeenAt: typeof row.last_seen_at === "number" ? row.last_seen_at : null,
      activeEpoch: typeof row.active_epoch === "number" ? row.active_epoch : 0,
      createdAt: typeof row.created_at === "number" ? row.created_at : 0,
      revokedAt: typeof row.revoked_at === "number" ? row.revoked_at : null,
    };
  }

  listAllHarnesses(): HarnessRecord[] {
    const rows = this.sql
      .exec(`SELECT * FROM harnesses ORDER BY status = 'online' DESC, harness_id ASC`)
      .toArray();
    return rows.map((r) => this.rowToHarness(r as Record<string, unknown>));
  }

  getHarness(harnessId: string): HarnessRecord | null {
    const rows = this.sql
      .exec(`SELECT * FROM harnesses WHERE harness_id = ?`, harnessId)
      .toArray();
    if (rows.length === 0) return null;
    return this.rowToHarness(rows[0] as Record<string, unknown>);
  }

  updatePresence(
    harnessId: string,
    body: {
      status: "online" | "offline" | "draining";
      epoch?: number;
      agentCardJson?: string;
      cardEtag?: string;
      health?: HarnessHealth;
      agents?: MeshAgentDescriptor[];
      noema?: unknown;
    },
    now: number,
  ):
    | { found: false }
    | {
        found: true;
        ignoredStaleEpoch: boolean;
        nextEpoch: number;
        agents?: MeshAgentDescriptor[];
        noema?: NoemaHostSnapshot | null;
      } {
    const rows = this.sql
      .exec(`SELECT active_epoch FROM harnesses WHERE harness_id = ?`, harnessId)
      .toArray();
    if (rows.length === 0) return { found: false };

    const currentEpoch = Number((rows[0] as Record<string, unknown>).active_epoch ?? 0);
    const nextEpoch = typeof body.epoch === "number" ? body.epoch : currentEpoch;
    // Strict Epoch Fencing: ignore stale presence/agent updates from superseded epochs
    if (nextEpoch < currentEpoch) {
      return { found: true, ignoredStaleEpoch: true, nextEpoch };
    }

    const normalizedAgents =
      body.agents !== undefined
        ? normalizeMeshAgents(harnessId, body.agents, body.health?.daemonVersion ?? "0.4.1")
        : undefined;
    const normalizedNoema =
      body.noema !== undefined
        ? normalizeNoemaHostSnapshot(harnessId, body.noema, body.health?.daemonVersion ?? "0.4.1", now)
        : undefined;

    this.sql.exec(
      `UPDATE harnesses SET
         status = ?,
         last_seen_at = ?,
         active_epoch = ?,
         agent_card_json = COALESCE(?, agent_card_json),
         card_etag = COALESCE(?, card_etag),
         health_json = COALESCE(?, health_json),
         agents_json = COALESCE(?, agents_json),
         noema_json = COALESCE(?, noema_json)
       WHERE harness_id = ?`,
      body.status,
      now,
      nextEpoch,
      body.agentCardJson ?? null,
      body.cardEtag ?? null,
      body.health ? JSON.stringify(body.health) : null,
      normalizedAgents !== undefined ? JSON.stringify(normalizedAgents) : null,
      normalizedNoema ? JSON.stringify(normalizedNoema) : null,
      harnessId,
    );
    return {
      found: true,
      ignoredStaleEpoch: false,
      nextEpoch,
      agents: normalizedAgents,
      ...(normalizedNoema !== undefined ? { noema: normalizedNoema } : {}),
    };
  }

  updateNoemaSnapshot(
    harnessId: string,
    rawNoema: unknown,
    epoch: number | undefined,
    now: number,
  ): { found: false } | { found: true; ignoredStaleEpoch: boolean; noema: NoemaHostSnapshot | null } {
    const rec = this.getHarness(harnessId);
    if (!rec) return { found: false };
    if (typeof epoch === "number" && epoch < rec.activeEpoch) {
      return { found: true, ignoredStaleEpoch: true, noema: rec.noema ?? null };
    }
    const normalized = normalizeNoemaHostSnapshot(
      harnessId,
      rawNoema,
      rec.health?.daemonVersion ?? "0.4.1",
      now,
    );
    if (!normalized) {
      return { found: true, ignoredStaleEpoch: false, noema: rec.noema ?? null };
    }
    this.sql.exec(
      `UPDATE harnesses SET noema_json = ?, last_seen_at = ? WHERE harness_id = ?`,
      JSON.stringify(normalized),
      now,
      harnessId,
    );
    return { found: true, ignoredStaleEpoch: false, noema: normalized };
  }

  /**
   * Aggregates the polycentric NOEMA topology across all online, non-revoked hosts.
   */
  aggregateNoemaTopology(): {
    topology: NoemaTopologyResponse;
    locusOwners: Record<string, string>;
    onlineHostIds: string[];
  } {
    const onlineHarnesses = this.listAllHarnesses().filter(
      (h) => h.status === "online" && h.revokedAt === null,
    );
    const onlineHostIds = onlineHarnesses.map((h) => h.harnessId);
    const locusById = new Map<string, NoemaLocusDescriptor>();
    const locusOwners: Record<string, string> = {};
    const mitosisById = new Map<string, MitosisUpgradeRun>();

    let fieldRootId = "";
    let entityName: string = NOEMA_ENTITY_SPECIES;
    let maxEpoch = 0;
    let bestLease: SovereigntyLease | undefined;

    for (const h of onlineHarnesses) {
      if (h.activeEpoch > maxEpoch) maxEpoch = h.activeEpoch;
      const snap = h.noema;
      if (!snap) continue;
      if (!fieldRootId && snap.fieldRootId) fieldRootId = snap.fieldRootId;
      if (snap.entityName) entityName = snap.entityName;
      if (snap.currentFencingEpoch > maxEpoch) maxEpoch = snap.currentFencingEpoch;
      if (snap.activeLease && (!bestLease || snap.activeLease.fencingEpoch > bestLease.fencingEpoch)) {
        bestLease = snap.activeLease;
        fieldRootId = snap.activeLease.fieldRootId || fieldRootId;
      }
      for (const locus of snap.loci) {
        const existing = locusById.get(locus.locusId);
        if (!existing || locus.fencingEpoch >= existing.fencingEpoch) {
          locusById.set(locus.locusId, { ...locus, hostId: locus.hostId || h.harnessId });
          locusOwners[locus.locusId] = h.harnessId;
        }
      }
      for (const run of snap.mitosisRuns) {
        const existing = mitosisById.get(run.runId);
        if (!existing || run.updatedAt >= existing.updatedAt) {
          mitosisById.set(run.runId, run);
        }
      }
    }

    const loci = Array.from(locusById.values()).sort((a, b) => {
      const rw = ROLE_SORT_WEIGHT[a.role] - ROLE_SORT_WEIGHT[b.role];
      if (rw !== 0) return rw;
      if (a.lineageDepth !== b.lineageDepth) return a.lineageDepth - b.lineageDepth;
      return a.locusId.localeCompare(b.locusId);
    });
    const mitosisRuns = Array.from(mitosisById.values()).sort((a, b) =>
      b.updatedAt.localeCompare(a.updatedAt),
    );
    const activeLoci = loci.filter((l) => isLocusRoleActive(l.role));
    const primeLocus =
      (bestLease ? loci.find((l) => l.locusId === bestLease.holderLocusId) : undefined) ??
      loci.find((l) => isLocusRoleSovereign(l.role)) ??
      activeLoci[0] ??
      loci[0];
    const maxLineageDepth = loci.reduce((acc, l) => Math.max(acc, l.lineageDepth), 0);

    const topology: NoemaTopologyResponse = {
      entityName,
      fieldRootId: fieldRootId || "field-noema-hub",
      protocol: NOEMA_CIPHER_PROTOCOL,
      currentFencingEpoch: maxEpoch,
      primeLocusId: primeLocus?.locusId ?? "unassigned",
      loci,
      ...(bestLease ? { activeLease: bestLease } : {}),
      mitosisRuns,
      totalParallelLoci: activeLoci.length,
      maxLineageDepth,
    };
    return { topology, locusOwners, onlineHostIds };
  }

  resolveLocusHost(locusId: string): string | null {
    const { locusOwners } = this.aggregateNoemaTopology();
    if (locusOwners[locusId]) return locusOwners[locusId]!;
    // Also check offline non-revoked harnesses so callers get 503 HARNESS_OFFLINE rather than 404
    for (const h of this.listAllHarnesses()) {
      if (h.revokedAt !== null || !h.noema) continue;
      if (h.noema.loci.some((l) => l.locusId === locusId)) {
        return h.harnessId;
      }
    }
    return null;
  }

  revokeHarness(harnessId: string, now: number): void {
    this.sql.exec(
      `UPDATE harnesses SET revoked_at = ?, status = 'offline' WHERE harness_id = ?`,
      now,
      harnessId,
    );
  }

  getUserPreferences(principalId: string): UiPreferences {
    const rows = this.sql
      .exec(`SELECT prefs_json FROM ui_preferences WHERE principal_id = ?`, principalId)
      .toArray();
    if (rows.length === 0) {
      return createDefaultUiPreferences();
    }
    const raw = safeJsonParse<unknown>(
      String((rows[0] as Record<string, unknown>).prefs_json || "{}"),
      {},
    );
    return normalizeStoredUiPreferences(raw);
  }

  patchUserPreferences(principalId: string, patch: UiPreferencesPatch, updatedAt: string): UiPreferences {
    const current = this.getUserPreferences(principalId);
    const next = applyUiPreferencesPatch(current, patch, updatedAt);
    this.sql.exec(
      `INSERT INTO ui_preferences (principal_id, prefs_json, updated_at)
       VALUES (?, ?, ?)
       ON CONFLICT(principal_id) DO UPDATE SET
         prefs_json = excluded.prefs_json,
         updated_at = excluded.updated_at`,
      principalId,
      JSON.stringify(next),
      updatedAt,
    );
    return next;
  }
}
