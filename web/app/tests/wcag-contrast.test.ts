import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace("#", "");
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ];
}

function relativeLuminance(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map((c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  });
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

function contrastRatio(fg: string, bg: string): number {
  const l1 = relativeLuminance(fg);
  const l2 = relativeLuminance(bg);
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

test("web/shared/tokens.css satisfies WCAG AA >= 4.5:1 across dark and light surfaces", () => {
  const tokensPath = path.resolve(import.meta.dirname, "../../shared/tokens.css");
  const css = fs.readFileSync(tokensPath, "utf8");

  const tokenRegex = /(--[a-z0-9-]+):\s*light-dark\((#[0-9a-fA-F]{6}),\s*(#[0-9a-fA-F]{6})\)/g;
  const light = new Map<string, string>();
  const dark = new Map<string, string>();
  for (const m of css.matchAll(tokenRegex)) {
    light.set(m[1]!, m[2]!);
    dark.set(m[1]!, m[3]!);
  }

  assert.ok(light.size >= 15, "vacuous truth guard: must parse at least 15 light-dark tokens");

  const fgTokens = [
    "--text",
    "--text-muted",
    "--text-subtle",
    "--accent",
    "--status-online",
    "--status-offline",
    "--danger-fg",
    "--warn-fg",
    "--ok-fg",
  ];
  const bgTokens = ["--bg", "--surface", "--surface-2", "--surface-3", "--selected-row-bg"];

  let checkedPairs = 0;
  for (const [modeName, map] of [
    ["light", light],
    ["dark", dark],
  ] as const) {
    for (const fgKey of fgTokens) {
      for (const bgKey of bgTokens) {
        const fg = map.get(fgKey);
        const bg = map.get(bgKey);
        assert.ok(fg && bg, `missing token ${fgKey} or ${bgKey} in ${modeName}`);
        const ratio = contrastRatio(fg, bg);
        assert.ok(
          ratio >= 4.5,
          `WCAG AA violation in ${modeName}: ${fgKey}(${fg}) on ${bgKey}(${bg}) = ${ratio.toFixed(2)}:1 (< 4.5:1)`,
        );
        checkedPairs += 1;
      }
    }
  }
  assert.equal(checkedPairs, fgTokens.length * bgTokens.length * 2);
});
