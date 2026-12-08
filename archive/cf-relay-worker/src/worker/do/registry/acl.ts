/**
 * Cross-Harness A2A ACL (default-deny; `ops-control` permanently forbidden for peer harnesses)
 * and atomic JWT `jti` anti-replay verification for `RegistryDO`.
 */

import { jsonResponse, safeJsonParse } from "../../lib/http.ts";
import { sha256Hex } from "../../security/crypto.ts";
import type { AclRule } from "../../types.ts";
import type { RegistryStore } from "./store.ts";

export function listAclRules(store: RegistryStore): Response {
  const rows = store.sql.exec(`SELECT * FROM harness_acl ORDER BY created_at DESC`).toArray();
  const rules: AclRule[] = rows.map((r) => {
    const row = r as Record<string, unknown>;
    return {
      callerHarnessId: String(row.caller_harness_id),
      targetHarnessId: String(row.target_harness_id),
      allowedSkills: safeJsonParse<string[]>(String(row.allowed_skills_json), []),
      allowedOps: safeJsonParse<string[]>(String(row.allowed_ops_json), []),
      createdAt: Number(row.created_at),
    };
  });
  return jsonResponse({ rules });
}

export async function upsertAclRule(request: Request, store: RegistryStore): Promise<Response> {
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
    store.recordAudit({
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
  store.sql.exec(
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
  store.recordAudit({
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

export function deleteAclRule(url: URL, store: RegistryStore): Response {
  const caller = url.searchParams.get("callerHarnessId");
  const target = url.searchParams.get("targetHarnessId");
  const actorId = url.searchParams.get("actorId")?.trim() || "operator";
  if (!caller || !target) {
    return jsonResponse({ error: "callerHarnessId and targetHarnessId query params required" }, 400);
  }
  store.sql.exec(
    `DELETE FROM harness_acl WHERE caller_harness_id = ? AND target_harness_id = ?`,
    caller,
    target,
  );
  store.recordAudit({
    actorType: "human",
    actorId,
    action: "acl.delete",
    targetHarnessId: target,
    outcome: "allow",
    detail: { callerHarnessId: caller },
  });
  return jsonResponse({ ok: true });
}

export async function checkAclAndConsumeJti(
  request: Request,
  store: RegistryStore,
): Promise<Response> {
  const body = (await request.json()) as {
    callerHarnessId: string;
    targetHarnessId: string;
    requestedSkill?: string;
    jti?: string;
    expSec?: number;
  };
  const now = Date.now();
  store.sql.exec(`DELETE FROM replay_jtis WHERE expires_at <= ?`, now);

  if (body.jti) {
    const jtiHash = await sha256Hex(`${body.callerHarnessId}:${body.jti}`);
    const existing = store.sql
      .exec(`SELECT jti_hash FROM replay_jtis WHERE jti_hash = ?`, jtiHash)
      .toArray();
    if (existing.length > 0) {
      store.recordAudit({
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
    store.sql.exec(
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

  const rows = store.sql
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
    store.recordAudit({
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
  const allowedSkills = safeJsonParse<string[]>(String(rule.allowed_skills_json), []);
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

  store.recordAudit({
    actorType: "harness",
    actorId: body.callerHarnessId,
    action: "a2a.peer_invoke",
    targetHarnessId: body.targetHarnessId,
    outcome: "allow",
    detail: { skill: body.requestedSkill ?? "default" },
  });
  return jsonResponse({ allowed: true, allowedSkills });
}
