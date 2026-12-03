export const AGENT_CARD_PATH = "/.well-known/agent-card.json";
export const A2A_WIRE_VERSION = "1.0";
export const A2A_MEDIA_TYPE = "application/a2a+json";

export function buildHubAgentCard(origin = "https://app.animus.wiki") {
  return {
    name: "Animus Relay Hub",
    description:
      "Authenticated Google A2A v1.0 multi-harness relay and Generative UI web console",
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
    version: "0.1.0",
    capabilities: {
      streaming: true,
      pushNotifications: false,
      extendedAgentCard: true,
      extensions: [
        {
          uri: "https://animus.wiki/extensions/genui/v1",
          description: "Tier 1 CardSchema & Tier 2 sandboxed UiArtifactRef rendering",
          required: false,
        },
        {
          uri: "https://animus.wiki/extensions/guarded-approval/v1",
          description: "HITL Diff Approval over TASK_STATE_INPUT_REQUIRED",
          required: false,
        },
        {
          uri: "https://animus.wiki/extensions/ops-control/v1",
          description: "Channel-isolated deploy, restart, and rollback controls",
          required: false,
        },
      ],
    },
    defaultInputModes: ["text/plain", "application/json"],
    defaultOutputModes: [
      "text/plain",
      "application/json",
      "application/vnd.animus.card+json",
    ],
    skills: [
      {
        id: "harness-relay",
        name: "Multi-Harness A2A Relay",
        description: "Routes standard A2A v1.0 requests to authenticated online Animus harnesses",
        tags: ["a2a", "relay", "genui"],
      },
    ],
  };
}

export default {
  async fetch(request) {
    const url = new URL(request.url);
    if (url.pathname === AGENT_CARD_PATH) {
      return new Response(JSON.stringify(buildHubAgentCard(url.origin)), {
        headers: {
          "content-type": `${A2A_MEDIA_TYPE}; charset=utf-8`,
          "a2a-version": A2A_WIRE_VERSION,
          "cache-control": "public, max-age=300",
        },
      });
    }
    if (url.pathname === "/healthz") {
      return new Response(JSON.stringify({ ok: true, service: "animus-relay-hub" }), {
        headers: { "content-type": "application/json; charset=utf-8" },
      });
    }
    return new Response("Animus Relay Hub skeleton ready (Stage 2 Durable Objects A2A Relay).", {
      headers: { "content-type": "text/plain; charset=utf-8" },
    });
  },
};
