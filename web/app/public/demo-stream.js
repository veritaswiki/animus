/**
 * Lazy-loaded live Paced Semantic Streaming demonstration runner.
 * Exercises real v0.3.0 stream events in sequence:
 *   1. `thinking_delta` with ticking elapsed timer -> `thinking_summary` (auto-collapse)
 *   2. `tool_activity_group` progressing 1/4 -> 4/4 -> auto-collapse summary
 *   3. `text_delta` semantic chunks rendered incrementally via `requestAnimationFrame`
 */

import { getLocale } from "./i18n/index.js";

let activeRunToken = 0;

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export function cancelDemoStream() {
  activeRunToken += 1;
}

export async function runDemoStreamShowcase({ onEvent, onStart, onComplete }) {
  const token = ++activeRunToken;
  const isZh = getLocale() === "zh-CN";
  const turnId = `demo-stream-${Date.now()}`;
  const sessionId = "sess-flagship-01";
  const groupId = `grp-live-${Date.now()}`;

  onStart?.();

  // Phase 1: Thinking deltas with ticking timer
  const thinkChunks = isZh
    ? [
        { phase: "梳理上下文", delta: "检查当前分支变更范围与已加载的语言包状态...\n", ms: 420 },
        { phase: "核验门禁", delta: "确认零外链、零内联样式与增量渲染不重建现有沙箱节点...\n", ms: 960 },
        { phase: "组织输出", delta: "生成结构化验证摘要与代码片段。", ms: 1520 },
      ]
    : [
        { phase: "Inspecting workspace", delta: "Reviewing active branch diffs and loaded locale chunk...\n", ms: 420 },
        { phase: "Checking invariants", delta: "Verifying zero-pill hierarchy and incremental DOM patching...\n", ms: 960 },
        { phase: "Structuring response", delta: "Drafting concise summary with verified metrics.", ms: 1520 },
      ];

  for (const chunk of thinkChunks) {
    if (token !== activeRunToken) return;
    onEvent({
      event: "thinking_delta",
      session_id: sessionId,
      turn_id: turnId,
      phase_label: chunk.phase,
      delta: chunk.delta,
      elapsed_ms: chunk.ms,
    });
    await sleep(220);
  }
  if (token !== activeRunToken) return;

  onEvent({
    event: "thinking_summary",
    session_id: sessionId,
    turn_id: turnId,
    summary: isZh ? "已完成布局、双语与流式渲染核验" : "Verified layout, i18n parity, and streaming cadence",
    duration_ms: 1680,
    full_text_len: 140,
  });

  // Phase 2: Grouped semantic tool activity timeline (1/4 -> 4/4)
  const baseSteps = isZh
    ? [
        { step_id: "s1", category: "read", title: "读取词典清单", target: "web/app/public/i18n/zh-CN.js", duration_ms: 95 },
        { step_id: "s2", category: "read", title: "读取流式渲染模块", target: "web/app/public/views/markdown-stream.js", duration_ms: 110 },
        { step_id: "s3", category: "edit", title: "校准智能滚动吸附阈值", target: "web/app/public/views/streaming.js", diff_summary: "+14 -3", duration_ms: 280 },
        { step_id: "s4", category: "test", title: "运行契约与体积预算测试", target: "web/app/tests/", exit_code: 0, diff_summary: "PASS", duration_ms: 640 },
      ]
    : [
        { step_id: "s1", category: "read", title: "Read locale catalog", target: "web/app/public/i18n/zh-CN.js", duration_ms: 95 },
        { step_id: "s2", category: "read", title: "Inspect streaming renderer", target: "web/app/public/views/markdown-stream.js", duration_ms: 110 },
        { step_id: "s3", category: "edit", title: "Tune sticky scroll threshold", target: "web/app/public/views/streaming.js", diff_summary: "+14 -3", duration_ms: 280 },
        { step_id: "s4", category: "test", title: "Run parity & budget checks", target: "web/app/tests/", exit_code: 0, diff_summary: "PASS", duration_ms: 640 },
      ];

  for (let i = 0; i < baseSteps.length; i += 1) {
    if (token !== activeRunToken) return;
    const runningSteps = baseSteps.slice(0, i + 1).map((s, idx) => ({
      ...s,
      status: idx < i ? "completed" : "running",
    }));
    onEvent({
      event: "tool_activity_group",
      session_id: sessionId,
      turn_id: turnId,
      group_id: groupId,
      status: "running",
      semantic_label: runningSteps[i].title,
      completed_count: i,
      total_count: baseSteps.length,
      duration_ms: (i + 1) * 280,
      steps: runningSteps,
    });
    await sleep(240);
  }
  if (token !== activeRunToken) return;

  onEvent({
    event: "tool_activity_group",
    session_id: sessionId,
    turn_id: turnId,
    group_id: groupId,
    status: "completed",
    semantic_label: isZh
      ? "已完成 4 项操作（读取 2 · 修改 1 · 测试 1）"
      : "Completed 4 actions (2 reads · 1 edit · 1 test)",
    completed_count: 4,
    total_count: 4,
    duration_ms: 1125,
    steps: baseSteps.map((s) => ({ ...s, status: "completed" })),
  });

  // Phase 3: Paced semantic Markdown streaming (try scrolling up mid-stream!)
  const proseChunks = isZh
    ? [
        "### 流式验证报告\n\n",
        "当前回合已演示完整的 **三层信息披露** 与 **节奏化增量渲染**：\n\n",
        "1. 思考块在正文开始后已柔和折叠为单行摘要，可在设置中实时切换为 `始终隐藏` 或 `始终展开`。\n",
        "2. 连续 4 步工具调用自动归组并折叠，点击任意步骤即可查看路径、退出码与变更摘要。\n",
        "3. 输出过程中向上滚动会立即锁定视口绝不回拉，点击右下角「回到底部」即可恢复吸附。\n\n",
        "```ts\n",
        "export function shouldFollowStream(distPx: number): boolean {\n",
        "  return distPx <= 48; // Immediately yields to manual upward scroll\n",
        "}\n",
        "```\n",
      ]
    : [
        "### Streaming Verification Report\n\n",
        "This turn demonstrated full **3-layer progressive disclosure** and **frame-paced incremental Markdown**:\n\n",
        "1. Reasoning collapsed smoothly to a quiet one-line summary once output began (switchable live in Settings).\n",
        "2. Four consecutive tool steps grouped cleanly; expand any step for target path, exit code, and diff details.\n",
        "3. Scrolling upward mid-stream immediately pauses auto-follow and surfaces the Jump to Latest button.\n\n",
        "```ts\n",
        "export function shouldFollowStream(distPx: number): boolean {\n",
        "  return distPx <= 48; // Immediately yields to manual upward scroll\n",
        "}\n",
        "```\n",
      ];

  for (const delta of proseChunks) {
    if (token !== activeRunToken) return;
    onEvent({
      event: "text_delta",
      session_id: sessionId,
      turn_id: turnId,
      delta,
    });
    await sleep(95);
  }

  if (token !== activeRunToken) return;
  onComplete?.(turnId);
}
