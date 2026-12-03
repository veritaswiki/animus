import assert from "node:assert/strict";
import worker, { A2A_WIRE_VERSION, AGENT_CARD_PATH, buildHubAgentCard } from "../src/worker.mjs";

const card = buildHubAgentCard("https://app.animus.wiki");
assert.equal(card.name, "Animus Relay Hub");
assert.equal(card.capabilities.streaming, true);
assert.equal(card.supportedInterfaces[0].protocolVersion, A2A_WIRE_VERSION);
assert.equal(card.supportedInterfaces[0].protocolBinding, "JSONRPC");

const res = await worker.fetch(new Request(`https://app.animus.wiki${AGENT_CARD_PATH}`));
assert.equal(res.status, 200);
assert.equal(res.headers.get("a2a-version"), "1.0");
const parsed = await res.json();
assert.equal(parsed.supportedInterfaces[0].protocolVersion, "1.0");
console.log("[web/app] A2A v1.0.1 worker contract check passed");
