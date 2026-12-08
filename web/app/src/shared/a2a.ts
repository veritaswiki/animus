/**
 * Google A2A v1.0.1 (wire version "1.0", ProtoJSON ADR-001) & Animus Relay Frame contracts.
 *
 * Strictly aligned 1:1 with `crates/animus-protocol/src/a2a/` and `a2aproject/A2A` v1.0.1.
 */

import {
  A2A_WIRE_VERSION,
  EXTENSIONS,
} from "./a2a/constants.ts";
import type { Channel } from "./a2a/constants.ts";
import type { AgentCard, AgentSkill } from "./a2a/types.ts";

export const ANIMUS_VERSION = "0.7.0";

export * from "./a2a/constants.ts";
export * from "./a2a/types.ts";
export * from "./a2a/protocol.ts";

export function buildHubAgentCard(
  origin: string,
  onlineHarnesses: Array<{ harnessId: string; displayName: string; channel: Channel }> = [],
): AgentCard {
  const skills: AgentSkill[] = [
    {
      id: "harness-relay",
      name: "Multi-Harness A2A v1.0 Relay",
      description:
        "Routes authenticated Google A2A v1.0.1 JSON-RPC and HTTP+JSON+SSE requests to NAT-private Animus harnesses.",
      tags: ["a2a", "relay", "federation", "genui"],
      inputModes: ["text/plain", "application/json"],
      outputModes: ["text/plain", "application/json", EXTENSIONS.MEDIA_TYPE_CARD],
    },
    ...onlineHarnesses.map((h) => ({
      id: `harness:${h.harnessId}`,
      name: `${h.displayName} (${h.channel})`,
      description: `Reachable online harness via ${origin}/a2a/${h.harnessId}`,
      tags: ["harness", h.channel, "online"],
    })),
  ];

  return {
    name: "Animus Relay Hub",
    description:
      "Authenticated Google A2A v1.0.1 multi-harness relay, Guarded HITL approval gateway, and Generative UI control plane.",
    supportedInterfaces: [
      {
        url: origin,
        protocolBinding: "JSONRPC",
        protocolVersion: A2A_WIRE_VERSION,
      },
      {
        url: origin,
        protocolBinding: "HTTP+JSON",
        protocolVersion: A2A_WIRE_VERSION,
      },
    ],
    provider: {
      organization: "Animus Open Source",
      url: "https://animus.wiki",
    },
    version: ANIMUS_VERSION,
    documentationUrl: "https://animus.wiki/docs/a2a",
    capabilities: {
      streaming: true,
      pushNotifications: false,
      extendedAgentCard: true,
      extensions: [
        {
          uri: EXTENSIONS.GENUI_V1,
          description: "Tier 1 CardSchema & Tier 2 sandboxed UiArtifactRef rendering",
          required: false,
          params: {
            tiers: ["card_schema", "ui_template", "html_widget"],
            maxInlineBytes: 65536,
          },
        },
        {
          uri: EXTENSIONS.GUARDED_APPROVAL_V1,
          description: "Cryptographically bound HITL approval over TASK_STATE_INPUT_REQUIRED",
          required: false,
        },
        {
          uri: EXTENSIONS.OPS_CONTROL_V1,
          description: "Channel-isolated deploy, restart, and rollback lifecycle controls",
          required: false,
        },
      ],
    },
    securitySchemes: {
      animusBearer: {
        httpAuthSecurityScheme: {
          description: "Short-lived Ed25519-signed Harness JWT or Cloudflare Zero Trust Access session",
          scheme: "Bearer",
          bearerFormat: "JWT",
        },
      },
    },
    securityRequirements: [{ schemes: { animusBearer: { list: ["a2a:invoke"] } } }],
    defaultInputModes: ["text/plain", "application/json"],
    defaultOutputModes: ["text/plain", "application/json", EXTENSIONS.MEDIA_TYPE_CARD],
    skills,
  };
}
