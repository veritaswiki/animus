/**
 * Canonical UI Preferences contract (`GET /api/v1/preferences`, `PATCH /api/v1/preferences`).
 * Matches `crates/animus-protocol/src/daemon_api.rs` and `contracts/golden/daemon-api.json`.
 */

export const UI_LANGUAGES = ["system", "zh-CN", "en"] as const;
export type UiLanguage = (typeof UI_LANGUAGES)[number];

export const THINKING_DISPLAY_MODES = [
  "auto_collapse",
  "always_hide",
  "always_expand",
] as const;
export type ThinkingDisplayMode = (typeof THINKING_DISPLAY_MODES)[number];

export const UI_THEME_MODES = ["system", "dark", "light"] as const;
export type UiThemeMode = (typeof UI_THEME_MODES)[number];

export interface UiPreferences {
  language: UiLanguage;
  thinkingDisplay: ThinkingDisplayMode;
  theme: UiThemeMode;
  inspectorVisible: boolean;
  updatedAt?: string;
}

export interface UiPreferencesPatch {
  language?: UiLanguage;
  thinkingDisplay?: ThinkingDisplayMode;
  theme?: UiThemeMode;
  inspectorVisible?: boolean;
}

export function createDefaultUiPreferences(): UiPreferences {
  return {
    language: "system",
    thinkingDisplay: "auto_collapse",
    theme: "system",
    inspectorVisible: true,
  };
}

function isOneOf<T extends readonly string[]>(arr: T, value: unknown): value is T[number] {
  return typeof value === "string" && (arr as readonly string[]).includes(value);
}

export function parseUiPreferencesPatch(
  raw: unknown,
): { ok: true; patch: UiPreferencesPatch } | { ok: false; error: string } {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return { ok: false, error: "Preferences patch must be a JSON object" };
  }
  const obj = raw as Record<string, unknown>;
  const patch: UiPreferencesPatch = {};

  if (obj.language !== undefined) {
    if (!isOneOf(UI_LANGUAGES, obj.language)) {
      return {
        ok: false,
        error: `Invalid language '${String(obj.language)}' (expected one of ${UI_LANGUAGES.join(", ")})`,
      };
    }
    patch.language = obj.language;
  }

  if (obj.thinkingDisplay !== undefined) {
    if (!isOneOf(THINKING_DISPLAY_MODES, obj.thinkingDisplay)) {
      return {
        ok: false,
        error: `Invalid thinkingDisplay '${String(obj.thinkingDisplay)}' (expected one of ${THINKING_DISPLAY_MODES.join(", ")})`,
      };
    }
    patch.thinkingDisplay = obj.thinkingDisplay;
  }

  if (obj.theme !== undefined) {
    if (!isOneOf(UI_THEME_MODES, obj.theme)) {
      return {
        ok: false,
        error: `Invalid theme '${String(obj.theme)}' (expected one of ${UI_THEME_MODES.join(", ")})`,
      };
    }
    patch.theme = obj.theme;
  }

  if (obj.inspectorVisible !== undefined) {
    if (typeof obj.inspectorVisible !== "boolean") {
      return { ok: false, error: "inspectorVisible must be a boolean" };
    }
    patch.inspectorVisible = obj.inspectorVisible;
  }

  return { ok: true, patch };
}

export function applyUiPreferencesPatch(
  base: UiPreferences,
  patch: UiPreferencesPatch,
  updatedAt: string,
): UiPreferences {
  return {
    language: patch.language ?? base.language,
    thinkingDisplay: patch.thinkingDisplay ?? base.thinkingDisplay,
    theme: patch.theme ?? base.theme,
    inspectorVisible:
      patch.inspectorVisible !== undefined ? patch.inspectorVisible : base.inspectorVisible,
    updatedAt,
  };
}

export function normalizeStoredUiPreferences(raw: unknown): UiPreferences {
  const defaults = createDefaultUiPreferences();
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return defaults;
  }
  const obj = raw as Record<string, unknown>;
  return {
    language: isOneOf(UI_LANGUAGES, obj.language) ? obj.language : defaults.language,
    thinkingDisplay: isOneOf(THINKING_DISPLAY_MODES, obj.thinkingDisplay)
      ? obj.thinkingDisplay
      : defaults.thinkingDisplay,
    theme: isOneOf(UI_THEME_MODES, obj.theme) ? obj.theme : defaults.theme,
    inspectorVisible:
      typeof obj.inspectorVisible === "boolean" ? obj.inspectorVisible : defaults.inspectorVisible,
    ...(typeof obj.updatedAt === "string" ? { updatedAt: obj.updatedAt } : {}),
  };
}
