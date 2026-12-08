/**
 * 5-minute single-use Enrollment Token issuance & Ed25519 Proof-of-Possession pairing
 * for `RegistryDO`.
 */

import type { Channel } from "../../../../../../web/app/src/shared/a2a.ts";
import { jsonResponse } from "../../lib/http.ts";
import {
  base64UrlDecode,
  buildEnrollPopTranscript,
  randomBase64Url,
  resolveHubSigner,
  sha256Hex,
  utf8ToBytes,
  verifyEd25519,
} from "../../security/crypto.ts";
import type { Env } from "../../types.ts";
import type { RegistryStore } from "./store.ts";

const ENROLLMENT_TTL_MS = 5 * 60 * 1000;
const HARNESS_ID_RE = /^[a-z0-9][a-z0-9._-]{1,62}$/;

export async function createEnrollmentToken(
  request: Request,
  store: RegistryStore,
): Promise<Response> {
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
    return jsonResponse({ error: "suggestedId must match /^[a-z0-9][a-z0-9._-]{1,62}$/" }, 400);
  }

  const rawToken = randomBase64Url(32);
  const tokenHash = await sha256Hex(rawToken);
  const now = Date.now();
  const expiresAt = now + ENROLLMENT_TTL_MS;

  // Sweep expired enrollment tokens to prevent unbounded SQLite growth
  store.sql.exec(`DELETE FROM enrollment_tokens WHERE expires_at <= ?`, now);
  store.sql.exec(
    `INSERT INTO enrollment_tokens (token_hash, suggested_id, allowed_channel, created_by_sub, expires_at, consumed_at)
     VALUES (?, ?, ?, ?, ?, NULL)`,
    tokenHash,
    body.suggestedId ?? null,
    channel,
    body.createdBySub || "operator",
    expiresAt,
  );
  store.recordAudit({
    actorType: "human",
    actorId: body.createdBySub || "operator",
    action: "enrollment.create",
    targetHarnessId: body.suggestedId ?? null,
    channel,
    outcome: "allow",
    detail: { expiresAt },
  });

  return jsonResponse(
    {
      token: rawToken,
      channel,
      suggestedId: body.suggestedId ?? null,
      expiresAt,
      ttlSeconds: ENROLLMENT_TTL_MS / 1000,
    },
    201,
  );
}

export async function completeEnrollment(
  request: Request,
  env: Env,
  store: RegistryStore,
  broadcastFleetEvent: (event: Record<string, unknown>) => void,
): Promise<Response> {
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

  const now = Date.now();
  const tokenHash = await sha256Hex(body.token);
  const rows = store.sql
    .exec(`SELECT * FROM enrollment_tokens WHERE token_hash = ?`, tokenHash)
    .toArray();
  const tokRow = rows[0] as Record<string, unknown> | undefined;
  if (!tokRow) {
    return jsonResponse({ error: "Invalid enrollment token" }, 401);
  }
  if (tokRow.consumed_at !== null) {
    return jsonResponse({ error: "Enrollment token already consumed" }, 401);
  }
  if (typeof tokRow.expires_at !== "number" || tokRow.expires_at <= now) {
    store.sql.exec(`DELETE FROM enrollment_tokens WHERE expires_at <= ?`, now);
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
    store.recordAudit({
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

  store.sql.exec(
    `UPDATE enrollment_tokens SET consumed_at = ? WHERE token_hash = ? AND consumed_at IS NULL`,
    now,
    tokenHash,
  );

  const displayName = body.displayName?.trim() || `Animus Harness (${body.harnessId})`;
  store.sql.exec(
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

  const hubSigner = await resolveHubSigner(env);
  const hubInfo = hubSigner?.getPublicKeyInfo() ?? null;

  store.recordAudit({
    actorType: "harness",
    actorId: body.harnessId,
    action: "enrollment.complete",
    targetHarnessId: body.harnessId,
    channel: body.channel,
    outcome: "allow",
    detail: { keyId: body.keyId },
  });
  broadcastFleetEvent({
    type: "fleet.harness_enrolled",
    harnessId: body.harnessId,
    channel: body.channel,
  });

  return jsonResponse(
    {
      ok: true,
      harnessId: body.harnessId,
      channel: body.channel,
      keyId: body.keyId,
      hubKeyId: hubInfo?.hubKeyId ?? null,
      hubPubKeyB64: hubInfo?.hubPubKeyB64 ?? null,
    },
    201,
  );
}
