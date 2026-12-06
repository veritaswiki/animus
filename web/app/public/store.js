/**
 * Central client state store & local preference persistence for the Animus Web Console.
 */

const PREFS_STORAGE_KEY = "animus-prefs";
const PREFS_TS_KEY = "animus-prefs-ts";

export function getLocalPreferencesTimestamp() {
  try {
    if (typeof localStorage === "undefined") return 0;
    const raw = Number(localStorage.getItem(PREFS_TS_KEY) || "0");
    return Number.isFinite(raw) && raw > 0 ? raw : 0;
  } catch {
    return 0;
  }
}

function loadInitialPreferences() {
  const defaults = {
    language: "system",
    thinkingDisplay: "auto_collapse",
    theme: "system",
    inspectorVisible: true,
  };
  try {
    if (typeof localStorage === "undefined") return defaults;
    const raw = localStorage.getItem(PREFS_STORAGE_KEY);
    const legacyTheme = localStorage.getItem("animus-theme");
    const parsed = raw ? JSON.parse(raw) : {};
    return {
      language:
        parsed.language === "zh-CN" || parsed.language === "en" || parsed.language === "system"
          ? parsed.language
          : defaults.language,
      thinkingDisplay:
        parsed.thinkingDisplay === "auto_collapse" ||
        parsed.thinkingDisplay === "always_hide" ||
        parsed.thinkingDisplay === "always_expand"
          ? parsed.thinkingDisplay
          : defaults.thinkingDisplay,
      theme:
        parsed.theme === "dark" || parsed.theme === "light" || parsed.theme === "system"
          ? parsed.theme
          : legacyTheme === "dark" || legacyTheme === "light"
            ? legacyTheme
            : defaults.theme,
      inspectorVisible:
        typeof parsed.inspectorVisible === "boolean"
          ? parsed.inspectorVisible
          : defaults.inspectorVisible,
    };
  } catch {
    return defaults;
  }
}

export function saveLocalPreferences(prefs, { touch = true } = {}) {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.setItem(PREFS_STORAGE_KEY, JSON.stringify(prefs));
    if (touch) {
      localStorage.setItem(PREFS_TS_KEY, String(Date.now()));
    }
    if (prefs.theme === "dark" || prefs.theme === "light") {
      localStorage.setItem("animus-theme", prefs.theme);
    } else {
      localStorage.removeItem("animus-theme");
    }
  } catch {
    // Ignore restricted storage quota contexts
  }
}

export function createEmptyContextMeter() {
  return {
    inputTokens: 0,
    outputTokens: 0,
    cacheReadTokens: 0,
    contextWindowTokens: 200_000,
    memoryFrameBytes: 0,
    memoryFrameLimit: 3_072,
    avgLatencyMs: 0,
    rolloverRecommended: false,
    turn: 0,
  };
}

/**
 * Derives a clean, concise session title from the first user prompt line.
 */
export const cleanLabel = (v) => {
  if (typeof v !== "string") return "";
  const s = v.trim();
  return s && s !== "undefined" && s !== "null" ? s : "";
};

export function deriveSessionTitle(promptText, maxChars = 44) {
  const firstLine = String(promptText || "")
    .split(/\r?\n/)
    .map((line) => line.replace(/^[#>*`\-+\s]+/, "").trim())
    .find(Boolean);
  if (!firstLine) return "";
  const compact = firstLine.replace(/\s+/g, " ");
  if (compact.length <= maxChars) return compact;
  return `${compact.slice(0, maxChars - 1).trimEnd()}…`;
}

export const state = {
  apiMode: "hub",
  demoMode: false,
  stressMode: false,
  channelFilter: "all",
  workbenchTab: "pulse",
  leftCollapsed: false,
  leftDrawerOpen: false,
  rightDrawerOpen: false,
  preferences: loadInitialPreferences(),

  harnesses: [],
  hostAgents: {},
  selectedHarnessId: null,
  selectedAgentId: null,
  selectedProvider: "antigravity",
  composerMode: "prompt",
  activeSessionId: "sess-mesh-001",

  sessions: [],
  messages: [],
  approvals: [],
  selfPrRuns: [],
  aclRules: [],
  noemaTopology: null,
  noemaShowAllLoci: false,
  noemaBusy: false,
  sessionWsHandle: null,
  daemonEventsHandle: null,

  activeRun: null,
  workspaceChanges: null,

  contextMeter: createEmptyContextMeter(),
  touchedFiles: [],
  memoryItems: [],
  selectedToolStep: null,
  streamingActive: false,
  connLabelKey: "conn.connecting",
  connLabelParams: null,
  connOnline: false,
};

let messageSeq = 0;

export const $ = (id) => (typeof document !== "undefined" ? document.getElementById(id) : null);

export function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

export function resolveMessageKey(entry) {
  if (entry.id) return String(entry.id);
  if (entry.turnId) return `turn:${entry.turnId}`;
  if (entry.messageId) return `msg:${entry.messageId}`;
  if (entry.artifactId) return `art:${entry.artifactId}`;
  return `chat-${++messageSeq}`;
}

export function upsertMessage(entry) {
  const key = resolveMessageKey(entry);
  const existingIdx = state.messages.findIndex((m) => m.id === key);
  if (existingIdx >= 0) {
    const merged = { ...state.messages[existingIdx], ...entry, id: key };
    state.messages[existingIdx] = merged;
    return merged;
  }
  const normalized = { ...entry, id: key };
  state.messages.push(normalized);
  return normalized;
}

export function getActiveSession() {
  return state.sessions.find((s) => s.id === state.activeSessionId) || null;
}

export function syncActiveSessionSnapshot() {
  const active = getActiveSession();
  if (!active) return;
  active.messages = state.messages;
  active.touchedFiles = state.touchedFiles;
  active.contextMeter = { ...state.contextMeter };
  active.memoryItems = state.memoryItems;
}
