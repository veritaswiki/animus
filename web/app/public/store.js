/**
 * Central client state store for the Animus Web Console SPA.
 */

export const state = {
  demoMode: false,
  channelFilter: "all",
  mobileView: "fleet",
  inspectorTab: "approvals",
  harnesses: [],
  hostAgents: {},
  selectedHarnessId: null,
  selectedAgentId: null,
  selectedProvider: "antigravity",
  composerMode: "prompt",
  activeSessionId: "sess-mesh-001",
  approvals: [],
  selfPrRuns: [],
  aclRules: [],
  messages: [],
  noemaTopology: null,
  noemaShowAllLoci: false,
  noemaBusy: false,
  sessionWsHandle: null,
};

let messageSeq = 0;

export const $ = (id) => document.getElementById(id);

export function resolveMessageKey(entry) {
  if (entry.id) return String(entry.id);
  if (entry.messageId) return `msg:${entry.messageId}`;
  if (entry.artifactId) return `art:${entry.artifactId}`;
  return `chat-${++messageSeq}`;
}

export function upsertMessage(entry) {
  const key = resolveMessageKey(entry);
  const normalized = { ...entry, id: key };
  const existingIdx = state.messages.findIndex((m) => m.id === key);
  if (existingIdx >= 0) {
    state.messages[existingIdx] = normalized;
  } else {
    state.messages.push(normalized);
  }
  return normalized;
}
