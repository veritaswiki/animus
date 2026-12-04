package uiapp

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
	"github.com/veritaswiki/animus/desktop/internal/widget"
)

func TestFlagshipBilingualDualThemeAndZeroJargonSurface(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	forbidden := []string{
		"A2A v1.0.1",
		"TIER 2 UNTRUSTED WEBVIEW",
		"FreeHand",
		"NSRP",
		"TASK_STATE_",
	}

	tt := ui.NewTester(studio.View, 1360, 860)

	for _, tc := range []struct {
		name  string
		lang  protocol.UiLanguage
		theme protocol.UiThemeMode
		wants []string
	}{
		{
			name:  "en_light",
			lang:  protocol.UiLanguageEn,
			theme: protocol.UiThemeLight,
			wants: []string{"Sessions", "Context & Efficiency", "Pulse", "Changes", "Field", "Approvals", "Send"},
		},
		{
			name:  "en_dark",
			lang:  protocol.UiLanguageEn,
			theme: protocol.UiThemeDark,
			wants: []string{"Sessions", "Context & Efficiency", "Start Context Handoff", "Thinking: Summary"},
		},
		{
			name:  "zh_light",
			lang:  protocol.UiLanguageZhCN,
			theme: protocol.UiThemeLight,
			wants: []string{"会话", "上下文与效率脉冲", "脉冲", "变更", "协作", "审批", "发送"},
		},
		{
			name:  "zh_dark",
			lang:  protocol.UiLanguageZhCN,
			theme: protocol.UiThemeDark,
			wants: []string{"会话", "上下文与效率脉冲", "一键上下文接力", "思考：摘要"},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			studio.setLanguagePreference(tc.lang)
			studio.setThemePreference(tc.theme)
			tt.Frame()

			texts := tt.Texts()
			joined := strings.Join(texts, "\n")
			for _, w := range tc.wants {
				if !tt.HasText(w) {
					t.Errorf("%s: missing localized text %q (got: %v)", tc.name, w, texts)
				}
			}
			for _, bad := range forbidden {
				if strings.Contains(joined, bad) {
					t.Errorf("%s: forbidden engineering jargon %q leaked into primary UI", tc.name, bad)
				}
			}
			if img := tt.Image(); img == nil || img.Bounds().Dx() != 1360 {
				t.Fatalf("%s: rasterizer failed", tc.name)
			}
		})
	}
}

func TestFlagshipSettingsModalShortcutsSearchAndPersistence(t *testing.T) {
	home := filepath.Join(t.TempDir(), "home")
	spec, err := channel.DeriveSpec(channel.Dev, home)
	if err != nil {
		t.Fatalf("DeriveSpec: %v", err)
	}

	studio := NewStudio(spec, "0.3.0-test", "abc", daemon.NewClient(spec), widget.NewHost())
	defer studio.Close()
	studio.setLanguagePreference(protocol.UiLanguageEn)

	tt := ui.NewTester(studio.View, 1360, 860)

	// Open Settings via Cmd+, shortcut.
	tt.Key(ui.Super, ui.KeyComma)
	if !studio.settingsOpen {
		t.Fatal("expected Settings modal opened via Cmd+,")
	}
	for _, sec := range []string{"Appearance & Language", "Output & Thinking", "Connection & Channel", "Security & Approvals", "Advanced"} {
		if !tt.HasText(sec) {
			t.Fatalf("Settings modal missing section %q", sec)
		}
	}

	// Switch to Advanced section: must be collapsed by default.
	if err := tt.Click("Advanced"); err != nil {
		t.Fatalf("click Advanced section: %v", err)
	}
	if !tt.HasText("Show Advanced Diagnostics") {
		t.Fatalf("expected Advanced diagnostics collapsed by default: %v", tt.Texts())
	}
	if tt.HasText("App Identifier") {
		t.Fatal("Advanced diagnostics details must remain hidden until explicitly expanded")
	}

	// Cross-section search filters strictly to matching items only.
	studio.settingsSearch = "thinking"
	tt.Frame()
	if !tt.HasText("Thinking Display") {
		t.Fatalf("search 'thinking' missing Thinking Display: %v", tt.Texts())
	}
	if tt.HasText("Relay Address") {
		t.Fatal("search 'thinking' must hide non-matching Connection settings")
	}

	// Clear search, switch Language to zh-CN and Thinking to always_hide.
	studio.settingsSearch = ""
	studio.settingsSection = settingsSecAppearance
	tt.Frame()
	if err := tt.Click("简体中文"); err != nil {
		t.Fatalf("click 简体中文: %v", err)
	}
	if !tt.HasText("外观与语言") || !tt.HasText("设置") {
		t.Fatalf("expected immediate live switch to zh-CN without restart: %v", tt.Texts())
	}
	studio.setThinkingDisplayPreference(protocol.ThinkingDisplayAlwaysHide)
	studio.setThemePreference(protocol.UiThemeDark)
	studio.setInspectorVisible(false)

	// Recreate Studio on the same channel profile -> preferences MUST reload automatically.
	restarted := NewStudio(spec, "0.3.0-test", "abc", daemon.NewClient(spec), widget.NewHost())
	defer restarted.Close()
	if restarted.prefs.Language != protocol.UiLanguageZhCN ||
		restarted.prefs.ThinkingDisplay != protocol.ThinkingDisplayAlwaysHide ||
		restarted.prefs.Theme != protocol.UiThemeDark ||
		restarted.showInspector {
		t.Fatalf("restarted Studio failed to restore persisted preferences: %+v showInspector=%v", restarted.prefs, restarted.showInspector)
	}
}

func TestFlagshipCommandPaletteShortcutsAndExecution(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	tt := ui.NewTester(studio.View, 1360, 860)

	// Open Cmd+K palette via global shortcut.
	tt.Key(ui.Super, ui.KeyK)
	if !studio.cmdPaletteOpen {
		t.Fatal("expected Command Palette opened via Cmd+K")
	}
	if !tt.HasText("New Session") || !tt.HasText("Context Handoff (Rollover)") {
		t.Fatalf("Command Palette missing core actions: %v", tt.Texts())
	}

	// Filter for Chinese language switch command and execute.
	studio.cmdPaletteQuery = "简体中文"
	tt.Frame()
	if err := tt.Click("Language: 简体中文 (Chinese)"); err != nil {
		t.Fatalf("click language switch command: %v", err)
	}
	if studio.cmdPaletteOpen {
		t.Fatal("expected Command Palette to close after executing command")
	}
	if studio.prefs.Language != protocol.UiLanguageZhCN {
		t.Fatalf("expected language zh-CN after Cmd+K action, got %q", studio.prefs.Language)
	}

	// Toggle Context Studio via Cmd+Shift+\ global shortcut.
	before := studio.showInspector
	tt.Key(ui.Super|ui.Shift, ui.KeyBackslash)
	if studio.showInspector == before {
		t.Fatal("expected Cmd+Shift+\\ to toggle Context Studio visibility")
	}
}

func TestFlagshipThinking3LayerDisclosureAndToolActivityTimeline(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()
	studio.activeSession().Items = nil

	// 1. Live thinking_delta streams quietly with phase label & elapsed timer.
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event:      protocol.EventThinkingDelta,
		SessionID:  "sess-welcome",
		TurnID:     "sess-welcome:turn-9",
		PhaseLabel: protocol.Ptr("Auditing contracts"),
		Delta:      "Checking camelCase preferences and snake_case stream tags.",
		ElapsedMs:  protocol.Ptr(uint64(420)),
	})

	tt := ui.NewTester(studio.View, 1360, 1000)
	if !tt.HasText("Auditing contracts · 420ms") {
		t.Fatalf("expected live thinking single-line status: %v", tt.Texts())
	}
	if tt.HasText("Checking camelCase preferences") {
		t.Fatal("auto_collapse must keep detailed thinking trace collapsed until expanded")
	}

	// 2. thinking_summary + tool_activity_group + text_delta arrive for same turn.
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event:       protocol.EventThinkingSummary,
		SessionID:   "sess-welcome",
		TurnID:      "sess-welcome:turn-9",
		Summary:     protocol.Ptr("Verified schema alignment"),
		DurationMs:  protocol.Ptr(uint64(3800)),
		FullTextLen: protocol.Ptr(120),
	})
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event:          protocol.EventToolActivityGroup,
		SessionID:      "sess-welcome",
		TurnID:         "sess-welcome:turn-9",
		GroupID:        "grp-9",
		Status:         "completed",
		SemanticLabel:  "Read 1 file, ran 1 test",
		CompletedCount: protocol.Ptr(uint32(2)),
		TotalCount:     protocol.Ptr(uint32(2)),
		DurationMs:     protocol.Ptr(uint64(1900)),
		Steps: []protocol.ToolActivityStep{
			{StepID: "st-read", Category: "read", Title: "Inspect daemon_api.go", Target: protocol.Ptr("desktop/internal/protocol/daemon_api.go"), Status: "completed", DurationMs: 200},
			{StepID: "st-test", Category: "test", Title: "Run golden suite", Target: protocol.Ptr("desktop/internal/protocol"), Status: "completed", ExitCode: protocol.Ptr(0), DiffSummary: protocol.Ptr("+48 -2"), DurationMs: 1700},
		},
	})
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event:     protocol.EventTextDelta,
		SessionID: "sess-welcome",
		TurnID:    "sess-welcome:turn-9",
		Delta:     "All protocol checks passed cleanly.",
	})
	// Tool activity groups MUST NOT spam ephemeral top notices.
	if snap := studio.Snapshot(); snap.StatusMessage != "" {
		t.Fatalf("tool_activity_group must not spam top notice, got %q", snap.StatusMessage)
	}

	tt.Advance(300 * time.Millisecond)

	// Verify auto-collapsed quiet thinking summary (both en & zh-CN).
	if !tt.HasText("Thought for 3.8s · Verified schema alignment") {
		t.Fatalf("expected auto-collapsed thinking summary: %v", tt.Texts())
	}
	// Verify compact collapsed tool group header above reply.
	if !tt.HasText("Completed 2 actions (read 1 · test 1) · 1.9s") {
		t.Fatalf("expected grouped tool activity summary: %v", tt.Texts())
	}
	if tt.HasText("Inspect daemon_api.go") {
		t.Fatal("completed tool group should stay collapsed until clicked")
	}

	// Expand tool group (Layer 2 -> Layer 3) and click a step to inspect target/diff/exit code.
	if err := tt.Click("Completed 2 actions (read 1 · test 1) · 1.9s"); err != nil {
		t.Fatalf("click tool group to expand: %v", err)
	}
	if !tt.HasText("Run golden suite") {
		t.Fatalf("expected expanded tool steps: %v", tt.Texts())
	}
	if err := tt.Click("Run golden suite"); err != nil {
		t.Fatalf("click tool step for Layer-3 detail: %v", err)
	}
	if !tt.HasText("desktop/internal/protocol") || studio.selectedToolStep == nil || studio.selectedToolStep.Step.StepID != "st-test" {
		t.Fatalf("expected Layer-3 step detail expanded and selected: %+v", studio.selectedToolStep)
	}

	// Verify ThinkingDisplay preferences: always_hide vs always_expand.
	studio.setThinkingDisplayPreference(protocol.ThinkingDisplayAlwaysHide)
	tt.Frame()
	if tt.HasText("Thought for 3.8s") {
		t.Fatal("always_hide must completely hide thinking block")
	}

	studio.setThinkingDisplayPreference(protocol.ThinkingDisplayAlwaysExpand)
	tt.Frame()
	if !tt.HasText("Checking camelCase preferences and snake_case stream tags.") {
		t.Fatalf("always_expand must reveal full reasoning trace: %v", tt.Texts())
	}

	// Verify failed tool group auto-expands with attention highlight.
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event:          protocol.EventToolActivityGroup,
		SessionID:      "sess-welcome",
		TurnID:         "sess-welcome:turn-10",
		GroupID:        "grp-fail",
		Status:         "failed",
		SemanticLabel:  "Test failed",
		CompletedCount: protocol.Ptr(uint32(1)),
		TotalCount:     protocol.Ptr(uint32(1)),
		DurationMs:     protocol.Ptr(uint64(540)),
		Steps: []protocol.ToolActivityStep{
			{StepID: "st-fail", Category: "test", Title: "Failed lint check", Status: "failed", ExitCode: protocol.Ptr(1), DurationMs: 540},
		},
	})
	tt.Frame()
	if !tt.HasText("Needs attention") || !tt.HasText("Failed lint check") {
		t.Fatalf("failed tool group must auto-expand and highlight: %v", tt.Texts())
	}
}

func TestFlagshipSmartStickyScrollAndBreakUIStress(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	// Seed adversarial break-ui payload: 200-char unbroken tokens, 50+ rapid tool steps, mixed CJK/Latin.
	longToken := strings.Repeat("a1b2c3d4e5", 20)
	steps := make([]protocol.ToolActivityStep, 0, 52)
	for i := 0; i < 52; i++ {
		steps = append(steps, protocol.ToolActivityStep{
			StepID:     fmt.Sprintf("stress-step-%02d", i),
			Category:   "read",
			Title:      fmt.Sprintf("Inspect deeply/nested/workspace/module/component_%02d/file.go", i),
			Target:     protocol.Ptr("crates/animus-daemon/src/very/deep/nested/path/" + longToken),
			Status:     "completed",
			DurationMs: uint64(10 + i),
		})
	}

	sess := studio.activeSession()
	sess.Items = nil
	for i := 0; i < 18; i++ {
		sess.Items = append(sess.Items, &TimelineItem{
			ID:        fmt.Sprintf("stress-msg-%d", i),
			Kind:      TimelineMarkdown,
			Author:    "Animus",
			Timestamp: "12:00",
			Markdown:  fmt.Sprintf("### Entry %d — 中文与English混合长标题 %s\n\nDetailed paragraph line 1 for scroll depth testing.\n\nDetailed paragraph line 2 for scroll depth testing.", i, longToken),
			Done:      true,
		})
	}
	sess.Items[len(sess.Items)-1].ToolGroups = []*ToolActivityGroupState{
		{
			GroupID:        "grp-stress",
			Status:         "completed",
			CompletedCount: 52,
			TotalCount:     52,
			DurationMs:     1400,
			Steps:          steps,
		},
	}

	tt := ui.NewTester(studio.View, 1360, 720)
	tt.Advance(200 * time.Millisecond)

	// Scroll upward inside the center conversation canvas -> FollowEnd yields and Jump-to-latest appears.
	for i := 0; i < 8; i++ {
		tt.Scroll(540, 300, 0, -240)
	}
	tt.Advance(100 * time.Millisecond)
	if studio.chatList.AtEnd() {
		t.Fatal("expected upward scroll to detach from bottom without fighting user")
	}
	// New incoming streaming delta while scrolled upward MUST NOT hijack user viewport.
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event:     protocol.EventTextDelta,
		SessionID: "sess-welcome",
		TurnID:    "sess-welcome:turn-stress",
		Delta:     "Streaming new tokens while user reads older messages.",
	})
	tt.Frame()
	tt.Advance(200 * time.Millisecond)
	if studio.chatList.AtEnd() {
		t.Fatal("streaming text_delta hijacked user scroll while detached from bottom")
	}
	if !tt.HasText("Jump to latest") {
		t.Fatalf("expected Jump to latest button when scrolled away from bottom: %v", tt.Texts())
	}

	// Click Jump to latest -> returns cleanly to bottom.
	if err := tt.Click("Jump to latest"); err != nil {
		t.Fatalf("click Jump to latest: %v", err)
	}
	tt.Advance(200 * time.Millisecond)
	if !studio.chatList.AtEnd() {
		t.Fatal("expected Jump to latest click to return chat list to end")
	}

	// Verify narrow viewport + zh-CN + Dark rasterizes cleanly under extreme stress data.
	studio.setLanguagePreference(protocol.UiLanguageZhCN)
	studio.setThemePreference(protocol.UiThemeDark)
	tt.SetSize(960, 640)
	tt.Advance(100 * time.Millisecond)
	if img := tt.Image(); img == nil || img.Bounds().Dx() != 960 || img.Bounds().Dy() != 640 {
		t.Fatalf("stress render at 960x640 failed: %v", img)
	}
}

func TestFlagshipOnlinePreferencesSyncOnConnect(t *testing.T) {
	var (
		mu      sync.Mutex
		patched protocol.UiPreferencesPatch
	)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/preferences":
			_, _ = w.Write([]byte(`{"language":"zh-CN","thinkingDisplay":"always_expand","theme":"dark","inspectorVisible":false}`))
		case r.Method == http.MethodPatch && r.URL.Path == "/api/v1/preferences":
			var p protocol.UiPreferencesPatch
			_ = json.NewDecoder(r.Body).Decode(&p)
			mu.Lock()
			patched = p
			mu.Unlock()
			_, _ = w.Write([]byte(`{"language":"en","thinkingDisplay":"always_expand","theme":"dark","inspectorVisible":false,"updatedAt":"2026-06-01T12:00:00.000Z"}`))
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			_, _ = w.Write([]byte(`{"approvals":[]}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	studio := newTestStudio(t, channel.Dev)
	defer func() {
		studio.Close()
		studio.asyncWg.Wait()
	}()
	studio.client.UseHTTP(srv.URL, daemon.ModeHTTP, "")

	studio.syncConnectedDaemonMetadata(context.Background())
	waitCondition(t, 2*time.Second, "online preferences synced from daemon", func() bool {
		snap := studio.Snapshot()
		return snap.Preferences.Language == protocol.UiLanguageZhCN &&
			snap.Preferences.ThinkingDisplay == protocol.ThinkingDisplayAlwaysExpand &&
			snap.Preferences.Theme == protocol.UiThemeDark &&
			!snap.InspectorVisible
	})

	studio.setLanguagePreference(protocol.UiLanguageEn)
	waitCondition(t, 2*time.Second, "PATCH /api/v1/preferences sent", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return patched.Language != nil && *patched.Language == protocol.UiLanguageEn
	})
}
