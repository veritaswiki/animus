/**
 * 30-second single-use browser WebSocket ticket issuance & atomic scope-checked consumption
 * for `RegistryDO`.
 */

import { jsonResponse, safeJsonParse } from "../../lib/http.ts";
import { randomBase64Url, sha256Hex } from "../../security/crypto.ts";
import type { RegistryStore } from "./store.ts";

const WS_TICKET_TTL_MS = 30 * 1000;

export async function issueWsTicket(request: Request, store: RegistryStore): Promise<Response> {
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

  store.sql.exec(`DELETE FROM ws_tickets WHERE expires_at <= ?`, now);
  store.sql.exec(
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

export async function consumeWsTicket(request: Request, store: RegistryStore): Promise<Response> {
  const body = (await request.json()) as { ticket?: string; requiredScope?: string };
  if (!body.ticket) {
    return jsonResponse({ ok: false, reason: "Missing ticket" }, 401);
  }
  const ticketHash = await sha256Hex(body.ticket);
  const now = Date.now();
  const rows = store.sql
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

  store.sql.exec(
    `UPDATE ws_tickets SET consumed_at = ? WHERE ticket_hash = ? AND consumed_at IS NULL`,
    now,
    ticketHash,
  );
  return jsonResponse({
    ok: true,
    principalType: String(row.principal_type),
    principalId: String(row.principal_id),
    targetScope: String(row.target_scope),
    scopes: safeJsonParse<string[]>(String(row.scopes_json), []),
    authIat: Number(row.auth_iat),
    expiresAt: Number(row.expires_at),
  });
}
