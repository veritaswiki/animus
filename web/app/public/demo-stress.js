/**
 * Adversarial `break-ui` stress data generator (lazy-loaded only when `?break_ui=1`
 * or when toggled via ⌘K Command Palette).
 * Tests 200-char unbroken tokens, deeply nested paths, 52 rapid tool steps,
 * mixed CJK/German/English headings, 9,999,999 numbers, and empty optional fields.
 */

export function createBreakUiStressFixtures(baseFixtures) {
  const longToken = `https://artifacts.example.com/v0.3.0/sha256/${"a9f4c2e8b1d70356".repeat(12)}`;
  const deepPath =
    "crates/animus-core/src/self_improve/verification/deeply/nested/extremely_long_module_identifier_without_breaks_v030.rs";
  const longHeading =
    "Systemarchitekturüberprüfungsprotokoll · 超长无空格连续工作区标题边界溢出压力测试验证极限宽度表现";

  const stressSteps = [];
  const cats = ["read", "edit", "exec", "test", "search", "mesh"];
  for (let i = 1; i <= 52; i += 1) {
    stressSteps.push({
      step_id: `stress-step-${String(i).padStart(2, "0")}`,
      category: cats[i % cats.length],
      title: i === 51 ? "Failed check with unbroken diagnostic payload" : `Verify segment #${i} (${deepPath})`,
      target: i % 5 === 0 ? null : `${deepPath}#L${i * 17}`,
      status: i === 51 ? "failed" : "completed",
      exit_code: i === 51 ? 2 : 0,
      diff_summary: i % 3 === 0 ? "+9,999 -1,234" : undefined,
      duration_ms: i * 37,
    });
  }

  const stressSession = {
    id: "sess-break-ui-stress-9999999",
    title: longHeading,
    hostId: "cloud-dev",
    channel: "dev",
    branch: "feat/extremely-long-branch-name-for-overflow-boundary-verification-2026",
    status: "error",
    updatedAt: Date.now(),
    contextMeter: {
      inputTokens: 9_999_999,
      outputTokens: 1_234_567,
      cacheReadTokens: 9_890_000,
      contextWindowTokens: 10_000_000,
      memoryFrameBytes: 3_070,
      memoryFrameLimit: 3_072,
      avgLatencyMs: 999_999,
      rolloverRecommended: true,
      turn: 999,
    },
    touchedFiles: [
      {
        path: deepPath,
        additions: 9_999_999,
        deletions: 888_888,
        expanded: true,
        diff: `@@ -1,2 +1,2 @@\n-${longToken}\n+${longToken}_patched`,
      },
    ],
    memoryItems: [
      {
        title: longHeading,
        source: "stress-fixture",
        content: `${longToken} — empty-field tolerance verified.`,
      },
    ],
    messages: [
      {
        id: "stress-msg-1",
        role: "ROLE_USER",
        authorLabel: "Operator",
        text: `${longHeading}\n\n${longToken}`,
        ts: Date.now() - 5_000,
      },
      {
        id: "stress-msg-2",
        role: "ROLE_AGENT",
        authorLabel: "Antigravity · cloud-dev",
        state: "TASK_STATE_WORKING",
        thinking: {
          status: "summarized",
          summary: longHeading,
          durationMs: 123_456,
          text: `Stress reasoning trace with unbroken URI:\n${longToken}`,
        },
        toolGroups: [
          {
            group_id: "grp-stress-52",
            status: "failed",
            semantic_label: "52 rapid operations (1 failure highlighted)",
            completed_count: 51,
            total_count: 52,
            duration_ms: 99_999,
            steps: stressSteps,
          },
        ],
        text: `## ${longHeading}\n\nUnbroken URL wrap test: ${longToken}\n\n| Metric | Value | Notes |\n|---|---|---|\n| Total Tokens | 9,999,999 | Tabular alignment |\n| Deep Path | \`${deepPath}\` | Zero horizontal overflow |`,
        ts: Date.now() - 1_000,
      },
    ],
  };

  return {
    ...baseFixtures,
    sessions: [stressSession, ...baseFixtures.sessions],
    messages: stressSession.messages,
    touchedFiles: stressSession.touchedFiles,
    memoryItems: stressSession.memoryItems,
    contextMeter: stressSession.contextMeter,
  };
}
