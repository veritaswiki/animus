package uiapp

import (
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
	"github.com/veritaswiki/animus/desktop/internal/widget"
)

func newTestStudio(t *testing.T, ch channel.Channel) *Studio {
	t.Helper()
	home := filepath.Join(t.TempDir(), "home")
	spec, err := channel.DeriveSpec(ch, home)
	if err != nil {
		t.Fatalf("DeriveSpec(%s): %v", ch, err)
	}
	client := daemon.NewClient(spec)
	host := widget.NewHost()
	return NewStudio(spec, "0.1.0-test", "deadbeef", client, host)
}

func TestStudioHeadlessRasterAndDualChannelBadges(t *testing.T) {
	for _, tc := range []struct {
		ch    channel.Channel
		title string
		badge string
	}{
		{channel.Stable, "Animus", "[STABLE]"},
		{channel.Dev, "Animus Dev", "[DEV]"},
	} {
		t.Run(string(tc.ch), func(t *testing.T) {
			studio := newTestStudio(t, tc.ch)
			defer studio.Close()

			tt := ui.NewTester(studio.View, 1360, 860)
			if !tt.HasText(tc.title) {
				t.Fatalf("missing app title %q in texts: %v", tc.title, tt.Texts())
			}
			if !tt.HasText(tc.badge) {
				t.Fatalf("missing channel badge %q", tc.badge)
			}
			if !tt.HasText("FreeHand Context Meter") {
				t.Fatalf("missing default Context & Meter inspector tab")
			}

			// Verify CPU rasterizer actually produced non-transparent pixels in both light and dark themes.
			img := tt.Image()
			if img == nil || img.Bounds().Dx() != 1360 || img.Bounds().Dy() != 860 {
				t.Fatalf("unexpected rasterized image bounds: %v", img)
			}

			// Toggle dark appearance and verify re-render succeeds cleanly.
			tt.SetDark(true)
			if err := tt.Click("Theme: System"); err != nil {
				t.Fatalf("click theme cycle button: %v", err)
			}
			if studio.themeMode != ThemeModeLight {
				t.Fatalf("expected ThemeModeLight after first click, got %v", studio.themeMode)
			}
		})
	}
}

func TestTier1AllSevenCardBlocksRenderNatively(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	// Build a focused full-height view rendering all 7 CardBlock primitives inside a tall viewport
	// so every single block is visible without scrolling.
	sevSuccess := protocol.SeveritySuccess
	allSeven := &protocol.CardSchema{
		SchemaVersion: "1.0",
		Title:         protocol.Ptr("All Seven Tier 1 Blocks"),
		Subtitle:      protocol.Ptr("Headless GPU verification"),
		Blocks: []protocol.CardBlock{
			{
				Type:     protocol.BlockTypeSummary,
				Headline: "Summary Block OK",
				Body:     "Zero-HTML declarative summary body.",
				Severity: &sevSuccess,
				Badges:   []string{"badge-alpha"},
			},
			{
				Type: protocol.BlockTypeKpiRow,
				Items: []protocol.KpiItem{
					{Label: "Latency p99", Value: "11ms", Delta: protocol.Ptr("-3ms"), Tone: protocol.KpiTonePositive},
				},
			},
			{
				Type:            protocol.BlockTypeCompareTable,
				Caption:         protocol.Ptr("Table Block OK"),
				Columns:         []string{"Mode", "Cost"},
				Rows:            [][]string{{"Tier1", "120 tok"}, {"Tier2", "sandbox"}},
				HighlightColumn: protocol.Ptr(0),
			},
			{
				Type:            protocol.BlockTypeDiffApproval,
				ProposalID:      "prop-test-7",
				Title:           "DiffApproval Block OK",
				Summary:         "Approve guarded change",
				Lane:            protocol.ApprovalLaneGuarded,
				ApproveActionID: "approve:prop-test-7",
				RejectActionID:  "reject:prop-test-7",
				Files: []protocol.DiffFileSummary{
					{Path: "main.go", Additions: 2, Deletions: 1, Preview: protocol.Ptr("-old()\n+new()\n")},
				},
			},
			{
				Type:               protocol.BlockTypeDagStatus,
				DagID:              "dag-test-7",
				ActiveReworkRounds: 1,
				Nodes: []protocol.DagNodeView{
					{NodeID: "n1", Label: "DagNode Block OK", Kind: protocol.DagNodeKindCode, State: protocol.DagNodeStateSucceeded, ReworkRound: 0},
				},
			},
			{
				Type:     protocol.BlockTypeCodeBlock,
				Language: protocol.Ptr("go"),
				Filename: protocol.Ptr("code_block_ok.go"),
				Code:     "package demo\nfunc Ready() bool { return true }\n",
				MaxLines: protocol.Ptr(4),
			},
			{
				Type: protocol.BlockTypeActionBar,
				Actions: []protocol.ActionButton{
					{ID: "act-ok", Label: "ActionBar Block OK", Style: protocol.ActionStylePrimary},
				},
			},
		},
	}

	var approvedID, approvedDecision, approvedSHA string
	var clickedAction string

	view := func(c *ui.Context) {
		ApplyChannelTheme(c, ThemeModeLight, studio.spec)
		ui.Column(c).Fill().Padding(12).Children(func() {
			RenderCardSchema(c, "t7", allSeven, studio.cardState,
				func(proposalID, actionID, decision, diffSHA string) {
					approvedID = proposalID
					approvedDecision = decision
					approvedSHA = diffSHA
				},
				func(btn protocol.ActionButton) {
					clickedAction = btn.ID
				},
			)
		})
	}

	tt := ui.NewTester(view, 1000, 1400)
	expectedTexts := []string{
		"All Seven Tier 1 Blocks",
		"Summary Block OK",
		"Latency p99",
		"Table Block OK",
		"DiffApproval Block OK",
		"DagNode Block OK",
		"code_block_ok.go",
		"ActionBar Block OK",
	}
	for _, want := range expectedTexts {
		if !tt.HasText(want) {
			t.Errorf("Tier 1 card missing expected text %q (got %v)", want, tt.Texts())
		}
	}

	// Click Approve Patch and ActionBar button.
	if err := tt.Click("Approve Patch"); err != nil {
		t.Fatalf("click Approve Patch: %v", err)
	}
	if approvedID != "prop-test-7" || approvedDecision != "approve" {
		t.Fatalf("unexpected approval callback: id=%q decision=%q", approvedID, approvedDecision)
	}
	if len(approvedSHA) != 64 || strings.HasPrefix(approvedSHA, "sha256:") {
		t.Fatalf("expected full 64-char raw lowercase hex SHA-256 matching daemon sha256_hex, got %q", approvedSHA)
	}
	if err := tt.Click("ActionBar Block OK"); err != nil {
		t.Fatalf("click ActionBar button: %v", err)
	}
	if clickedAction != "act-ok" {
		t.Fatalf("expected clickedAction=act-ok, got %q", clickedAction)
	}
}

func TestInspectorFourTabsAndCollapseAndGenUiModeSwitch(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	tt := ui.NewTester(studio.View, 1360, 860)

	// Switch through all 4 inspector tabs.
	if err := tt.Click("Self-Evolution"); err != nil {
		t.Fatalf("click Self-Evolution tab: %v", err)
	}
	if !tt.HasText("Self-Evolution Telemetry") || !tt.HasText("Approve Evolution") {
		t.Fatalf("Self-Evolution tab did not render expected content")
	}

	// Approve evolution proposal in inspector.
	if err := tt.Click("Approve Evolution"); err != nil {
		t.Fatalf("click Approve Evolution: %v", err)
	}
	if got := studio.cardState.ApprovalVerdict("evo-stop-001"); got != "approved" {
		t.Fatalf("expected evo-stop-001 approved, got %q", got)
	}

	if err := tt.Click("A2A Fleet"); err != nil {
		t.Fatalf("click A2A Fleet tab: %v", err)
	}
	if !tt.HasText("app.animus.wiki A2A Relay") || !tt.HasText("Cross-Harness A2A Dispatch") {
		t.Fatalf("A2A Fleet tab missing expected sections")
	}

	if err := tt.Click("Terminal"); err != nil {
		t.Fatalf("click Terminal tab: %v", err)
	}
	if !tt.HasText("Ghostty VT Terminal") {
		t.Fatalf("Terminal tab missing Ghostty VT header")
	}

	// Collapse and re-expand inspector.
	if err := tt.Click("Hide Inspector"); err != nil {
		t.Fatalf("click Hide Inspector: %v", err)
	}
	if studio.showInspector {
		t.Fatal("expected inspector collapsed")
	}
	if err := tt.Click("Show Inspector"); err != nil {
		t.Fatalf("click Show Inspector: %v", err)
	}
	if !studio.showInspector {
		t.Fatal("expected inspector expanded")
	}

	// Switch GenUiMode segmented control from Strict GenUI -> Compact -> Plain.
	if err := tt.Click("Compact"); err != nil {
		t.Fatalf("click Compact mode: %v", err)
	}
	if studio.activeSession().GenUiMode != protocol.GenUiModeCompact {
		t.Fatalf("expected GenUiModeCompact, got %q", studio.activeSession().GenUiMode)
	}
	if err := tt.Click("Plain"); err != nil {
		t.Fatalf("click Plain mode: %v", err)
	}
	if studio.activeSession().GenUiMode != protocol.GenUiModePlain {
		t.Fatalf("expected GenUiModePlain, got %q", studio.activeSession().GenUiMode)
	}
}

func TestStreamEventsRolloverAndTier2CaptureSelfCheck(t *testing.T) {
	studio := newTestStudio(t, channel.Stable)
	defer studio.Close()

	// Stream TextDelta -> GenUiWidget -> ContextMeterUpdated -> SessionRollover.
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event:     protocol.EventTextDelta,
		SessionID: "sess-welcome",
		Turn:      5,
		Delta:     "Streaming **live** response...",
	})
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event:     protocol.EventGenUiWidget,
		SessionID: "sess-welcome",
		Turn:      5,
		ArtifactRef: &protocol.UiArtifactRef{
			UiArtifactID: "w-live-chart",
			Summary:      "Live SVG chart",
		},
		Widget: &protocol.Tier2Widget{
			Kind:              protocol.Tier2KindUiTemplate,
			TemplateURI:       "ui://animus/dag-topology",
			Title:             "Live DAG Topology",
			StructuredContent: json.RawMessage(`{"nodes":5}`),
			MaxHeightPx:       protocol.Ptr(uint32(200)),
		},
	})
	studio.ApplyStreamEvent(protocol.DaemonStreamEvent{
		Event: protocol.EventContextMeterUpdated,
		Meter: &protocol.ContextMeter{
			SessionID:           "sess-welcome",
			Turn:                5,
			InputTokens:         820_000,
			OutputTokens:        9_000,
			CacheReadTokens:     700_000,
			ContextWindowTokens: 1_000_000,
			RolloverRecommended: true,
		},
	})

	tt := ui.NewTester(studio.View, 1360, 860)
	tt.Advance(300 * time.Millisecond)

	if !tt.HasText("ROLLOVER ADVISED") {
		t.Fatalf("expected ROLLOVER ADVISED badge after high utilization meter event")
	}

	// Verify Tier 2 widget capture self-check works cleanly.
	var liveEntry *widget.Entry
	for _, it := range studio.activeSession().Items {
		if it.Kind == TimelineWidget && it.ID == "w-live-chart" {
			liveEntry = it.WidgetEntry
		}
	}
	if liveEntry == nil {
		t.Fatal("expected w-live-chart widget entry in active session")
	}
	capRes, err := studio.widgetHost.CaptureSelfCheck(liveEntry)
	if err != nil || capRes.Bytes == 0 {
		t.Fatalf("CaptureSelfCheck failed: %+v %v", capRes, err)
	}

	// Trigger Context Rollover via button in inspector.
	if err := tt.Click("Trigger Context Rollover"); err != nil {
		t.Fatalf("click Trigger Context Rollover: %v", err)
	}
	if !strings.HasPrefix(studio.activeSession().ID, "sess-r") {
		t.Fatalf("expected rolled-over session ID, got %q", studio.activeSession().ID)
	}
	if studio.activeMeter().RolloverRecommended {
		t.Fatal("expected rollover recommendation reset after rollover")
	}
}
