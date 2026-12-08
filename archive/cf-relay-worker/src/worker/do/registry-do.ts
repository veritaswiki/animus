/**
 * RegistryDO (Global SQLite Durable Object singleton: `env.REGISTRY.idFromName("global")`).
 *
 * Thin Durable Object orchestrator delegating persistence and domain logic to:
 * - `registry/store.ts` (SQLite schema, harnesses, presence, audit logs)
 * - `registry/enrollment.ts` (5-min tokens + Ed25519 PoP pairing)
 * - `registry/acl.ts` (Cross-harness default-deny ACL + `jti` anti-replay)
 * - `registry/tickets.ts` (30s single-use WebSocket tickets)
 */

import type { HarnessHealth } from "../../../../../web/app/src/shared/a2a.ts";
import type { MeshAgentDescriptor } from "../../../../../web/app/src/shared/mesh.ts";
import { parseUiPreferencesPatch } from "../../../../../web/app/src/shared/preferences.ts";
import { jsonResponse, safeJsonParse } from "../lib/http.ts";
import { logSecure } from "../security/logger.ts";
import type { Env, FleetWsAttachment } from "../types.ts";
import {
  createWebSocketPair,
  createWebSocketUpgradeResponse,
  enablePingPongAutoResponse,
  serializeSmallAttachment,
} from "../ws-compat.ts";
import { checkAclAndConsumeJti, deleteAclRule, listAclRules, upsertAclRule } from "./registry/acl.ts";
import { completeEnrollment, createEnrollmentToken } from "./registry/enrollment.ts";
import { RegistryStore, type AuditInput } from "./registry/store.ts";
import { consumeWsTicket, issueWsTicket } from "./registry/tickets.ts";

export class RegistryDO {
  private readonly ctx: DurableObjectState;
  private readonly env: Env;
  private readonly store: RegistryStore;

  constructor(ctx: DurableObjectState, env: Env) {
    this.ctx = ctx;
    this.env = env;
    this.store = new RegistryStore(ctx.storage.sql);
    enablePingPongAutoResponse(this.ctx);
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
    this.store.ensureSchema();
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
            harnesses: this.store.listAllHarnesses().map((h) => ({
              ...h,
              agentCard: safeJsonParse<unknown>(h.agentCardJson, null),
            })),
          }),
        );
        return createWebSocketUpgradeResponse(client, {
          "sec-websocket-protocol": "animus-v1",
        });
      }

      if (method === "POST" && path === "/internal/enrollments") {
        return createEnrollmentToken(request, this.store);
      }

      if (method === "POST" && path === "/internal/enroll") {
        return completeEnrollment(request, this.env, this.store, (ev) =>
          this.broadcastFleetEvent(ev),
        );
      }

      if (method === "GET" && path === "/internal/harnesses") {
        return jsonResponse({ harnesses: this.store.listAllHarnesses() });
      }

      const harnessMatch = path.match(/^\/internal\/harnesses\/([^/]+)(?:\/(presence|revoke|agents|noema))?$/);
      if (harnessMatch) {
        const harnessId = decodeURIComponent(harnessMatch[1]!);
        const subAction = harnessMatch[2];

        if (method === "GET" && !subAction) {
          const harness = this.store.getHarness(harnessId);
          if (!harness) return jsonResponse({ error: "Harness not found" }, 404);
          return jsonResponse({ harness });
        }

        if (method === "GET" && subAction === "agents") {
          const harness = this.store.getHarness(harnessId);
          if (!harness) return jsonResponse({ error: "Harness not found" }, 404);
          const agents =
            harness.status === "online"
              ? harness.agents
              : harness.agents.map((a) => ({
                  ...a,
                  available: false,
                  status: "offline" as const,
                }));
          return jsonResponse({
            hostId: harness.harnessId,
            status: harness.status,
            activeEpoch: harness.activeEpoch,
            agents,
          });
        }

        if (method === "POST" && subAction === "presence") {
          const body = (await request.json()) as {
            status: "online" | "offline" | "draining";
            epoch?: number;
            agentCardJson?: string;
            cardEtag?: string;
            health?: HarnessHealth;
            agents?: MeshAgentDescriptor[];
            noema?: unknown;
          };
          const now = Date.now();
          const res = this.store.updatePresence(harnessId, body, now);
          if (!res.found) return jsonResponse({ error: "Harness not found" }, 404);
          if (res.ignoredStaleEpoch) return jsonResponse({ ok: true, ignoredStaleEpoch: true });
          this.broadcastFleetEvent({
            type: "fleet.presence",
            harnessId,
            status: body.status,
            epoch: res.nextEpoch,
            lastSeenAt: now,
            health: body.health ?? null,
            ...(res.agents !== undefined ? { agents: res.agents } : {}),
            ...(res.noema ? { noema: res.noema } : {}),
          });
          return jsonResponse({ ok: true, agentsCount: res.agents?.length });
        }

        if (method === "POST" && subAction === "noema") {
          const body = (await request.json()) as { epoch?: number; noema?: unknown };
          const now = Date.now();
          const res = this.store.updateNoemaSnapshot(harnessId, body.noema, body.epoch, now);
          if (!res.found) return jsonResponse({ error: "Harness not found" }, 404);
          if (res.ignoredStaleEpoch) return jsonResponse({ ok: true, ignoredStaleEpoch: true });
          if (res.noema) {
            this.broadcastFleetEvent({
              type: "fleet.noema",
              harnessId,
              noema: res.noema,
              lastSeenAt: now,
            });
          }
          return jsonResponse({ ok: true, noema: res.noema });
        }

        if (method === "POST" && subAction === "revoke") {
          const body = (await request.json().catch(() => ({}))) as { actorId?: string };
          const now = Date.now();
          this.store.revokeHarness(harnessId, now);
          this.store.recordAudit({
            actorType: "human",
            actorId: body.actorId || "operator",
            action: "harness.revoke",
            targetHarnessId: harnessId,
            outcome: "allow",
            detail: { revokedAt: now },
          });
          this.broadcastFleetEvent({ type: "fleet.revoked", harnessId, revokedAt: now });
          return jsonResponse({ ok: true, harnessId, revokedAt: now });
        }
      }

      if (method === "GET" && path === "/internal/noema/topology") {
        return jsonResponse(this.store.aggregateNoemaTopology());
      }

      const locusHostMatch = path.match(/^\/internal\/noema\/loci\/([^/]+)\/host$/);
      if (method === "GET" && locusHostMatch) {
        const locusId = decodeURIComponent(locusHostMatch[1]!);
        const hostId = this.store.resolveLocusHost(locusId);
        if (!hostId) return jsonResponse({ error: "Locus not found" }, 404);
        return jsonResponse({ locusId, hostId });
      }

      if (path === "/internal/acl") {
        if (method === "GET") return listAclRules(this.store);
        if (method === "PUT") return upsertAclRule(request, this.store);
        if (method === "DELETE") return deleteAclRule(url, this.store);
      }

      if (method === "POST" && path === "/internal/acl/check") {
        return checkAclAndConsumeJti(request, this.store);
      }

      if (method === "POST" && path === "/internal/ws-tickets") {
        return issueWsTicket(request, this.store);
      }

      if (method === "POST" && path === "/internal/ws-tickets/consume") {
        return consumeWsTicket(request, this.store);
      }

      if (method === "POST" && path === "/internal/audit") {
        const body = (await request.json()) as AuditInput;
        this.store.recordAudit(body);
        return jsonResponse({ ok: true });
      }

      if (method === "GET" && path === "/internal/audit") {
        const limit = Number(url.searchParams.get("limit") || 50);
        return jsonResponse({ entries: this.store.listAudit(limit) });
      }

      if (path === "/internal/preferences") {
        const principalId = url.searchParams.get("principalId")?.trim() || "operator";
        if (method === "GET") {
          return jsonResponse(this.store.getUserPreferences(principalId));
        }
        if (method === "PATCH") {
          const rawBody = await request.json().catch(() => null);
          const parsed = parseUiPreferencesPatch(rawBody);
          if (!parsed.ok) {
            return jsonResponse({ error: parsed.error }, 400);
          }
          const updatedAt = new Date().toISOString();
          const next = this.store.patchUserPreferences(principalId, parsed.patch, updatedAt);
          return jsonResponse(next);
        }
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
