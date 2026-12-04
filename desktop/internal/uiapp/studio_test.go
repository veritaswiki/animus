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
	"github.com/veritaswiki/animus/desktop/internal/i18n"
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
	studio := NewStudio(spec, "0.3.0-test", "deadbeef", client, host)
	// Pin English explicitly in deterministic legacy tests unless testing bilingual switching.
	studio.prefs.Language = protocol.UiLanguageEn
	return studio
}

func TestStudioHeadlessRasterAndDualChannelIdentity(t *testing.T) {
	for _, tc := range []struct {
		ch    channel.Channel
		title string
	}{
		{channel.Stable, "Animus"},
		{channel.Dev, "Animus Dev"},
	} {
		t.Run(string(tc.ch), func(t *testing.T) {
			studio := newTestStudio(t, tc.ch)
			defer studio.Close()

			tt := ui.NewTester(studio.View, 1360, 860)
			if !tt.HasText(tc.title) {
				t.Fatalf("missing app title %q in texts: %v", tc.title, tt.Texts())
			}
			if !tt.HasText("Context & Efficiency") {
				t.Fatalf("missing default Pulse panel in Context Studio: %v", tt.Texts())
			}
			// Verify CPU rasterizer produced full viewport pixels in both light and dark modes.
			img := tt.Image()
			if img == nil || img.Bounds().Dx() != 1360 || img.Bounds().Dy() != 860 {
				t.Fatalf("unexpected rasterized image bounds: %v", img)
			}

			// Switch to Dark via Settings modal and verify theme preference persists cleanly.
			studio.openSettingsModal()
			tt.Frame()
			if err := tt.Click("Dark"); err != nil {
				t.Fatalf("click Dark theme in Settings: %v", err)
			}
			if studio.themeMode != ThemeModeDark || studio.prefs.Theme != protocol.UiThemeDark {
				t.Fatalf("expected ThemeModeDark, got mode=%v pref=%q", studio.themeMode, studio.prefs.Theme)
			}
			if imgDark := tt.Image(); imgDark == nil || imgDark.Bounds().Dx() != 1360 {
				t.Fatalf("unexpected dark raster image: %v", imgDark)
			}
		})
	}
}

func TestTier1AllSevenCardBlocksRenderNatively(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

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
			RenderCardSchema(c, "t7", i18n.LocaleEn, allSeven, studio.cardState,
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

	if err := tt.Click("Approve Patch"); err != nil {
		t.Fatalf("click Approve Patch: %v", err)
	}
	if approvedID != "prop-test-7" || approvedDecision != "approve" {
		t.Fatalf("unexpected approval callback: id=%q decision=%q", approvedID, approvedDecision)
	}
	if len(approvedSHA) != 64 || strings.HasPrefix(approvedSHA, "sha256:") {
		t.Fatalf("expected full 64-char raw lowercase hex SHA-256, got %q", approvedSHA)
	}
	if err := tt.Click("ActionBar Block OK"); err != nil {
		t.Fatalf("click ActionBar button: %v", err)
	}
	if clickedAction != "act-ok" {
		t.Fatalf("expected clickedAction=act-ok, got %q", clickedAction)
	}
}

func TestInspectorFourPanelsCollapseTerminalDrawerAndGenUiMode(t *testing.T) {
	studio := newTestStudio(t, channel.Dev)
	defer studio.Close()

	tt := ui.NewTester(studio.View, 1360, 1100)

	// 1. Pulse (default) -> Changes -> Field -> Approvals.
	if !tt.HasText("Context & Efficiency") {
		t.Fatalf("Pulse panel missing expected heading")
	}

	if err := tt.Click("Changes"); err != nil {
		t.Fatalf("click Changes tab: %v", err)
	}
	if !tt.HasText("Session Changes") || !tt.HasText("Delivery & Verification") {
		t.Fatalf("Changes panel missing expected content: %v", tt.Texts())
	}

	if err := tt.Click("Field"); err != nil {
		t.Fatalf("click Field tab: %v", err)
	}
	if !tt.HasText("Multi-Active Field") || !tt.HasText("Hosts & Agents") {
		t.Fatalf("Field panel missing expected content: %v", tt.Texts())
	}

	if err := tt.Click("Approvals"); err != nil {
		t.Fatalf("click Approvals tab: %v", err)
	}
	if !tt.HasText("Pending Approvals") || !tt.HasText("Approve Change") {
		t.Fatalf("Approvals panel missing expected content: %v", tt.Texts())
	}

	// Approve evolution proposal directly from pinned Approvals panel.
	if err := tt.Click("Approve Change"); err != nil {
		t.Fatalf("click Approve Change: %v", err)
	}
	if got := studio.cardState.ApprovalVerdict("evo-stop-001"); got != "approved" {
		t.Fatalf("expected evo-stop-001 approved, got %q", got)
	}

	// 2. Toggle on-demand Terminal drawer from topbar.
	if err := tt.Click("Terminal"); err != nil {
		t.Fatalf("click Terminal button: %v", err)
	}
	if !studio.showTerminalDrawer {
		t.Fatal("expected terminal drawer opened")
	}

	// 3. Collapse and re-expand right Context Studio and verify preference persistence.
	if err := tt.Click("Hide Context"); err != nil {
		t.Fatalf("click Hide Context: %v", err)
	}
	if studio.showInspector || studio.prefs.InspectorVisible {
		t.Fatal("expected Context Studio collapsed and persisted")
	}
	if err := tt.Click("Show Context"); err != nil {
		t.Fatalf("click Show Context: %v", err)
	}
	if !studio.showInspector || !studio.prefs.InspectorVisible {
		t.Fatal("expected Context Studio expanded and persisted")
	}

	// 4. Switch GenUiMode inside Settings -> Output & Thinking.
	studio.settingsSection = settingsSecOutput
	studio.openSettingsModal()
	tt.Frame()
	if err := tt.Click("Compact"); err != nil {
		t.Fatalf("click Compact mode in Settings: %v", err)
	}
	if studio.activeSession().GenUiMode != protocol.GenUiModeCompact {
		t.Fatalf("expected GenUiModeCompact, got %q", studio.activeSession().GenUiMode)
	}
	if err := tt.Click("Plain Text"); err != nil {
		t.Fatalf("click Plain Text mode in Settings: %v", err)
	}
	if studio.activeSession().GenUiMode != protocol.GenUiModePlain {
		t.Fatalf("expected GenUiModePlain, got %q", studio.activeSession().GenUiMode)
	}
}

func TestStreamEventsRolloverAndTier2CaptureSelfCheck(t *testing.T) {
	studio := newTestStudio(t, channel.Stable)
	defer studio.Close()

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

	if !tt.HasText("Handoff Advised") {
		t.Fatalf("expected Handoff Advised indicator after high utilization meter event: %v", tt.Texts())
	}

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

	// Open live artifact in independent Right Side Preview and close back cleanly.
	studio.openArtifactPreview("w-live-chart")
	tt.Frame()
	if !tt.HasText("Artifact Preview") || !tt.HasText("Live DAG Topology") {
		t.Fatalf("expected independent Artifact Preview pane: %v", tt.Texts())
	}
	if err := tt.Click("Back to Studio"); err != nil {
		t.Fatalf("click Back to Studio: %v", err)
	}
	if studio.previewArtifactItemID != "" {
		t.Fatal("expected Artifact Preview closed")
	}

	// Trigger Context Handoff (Rollover) via Pulse button.
	if err := tt.Click("Start Context Handoff"); err != nil {
		t.Fatalf("click Start Context Handoff: %v", err)
	}
	if !strings.HasPrefix(studio.activeSession().ID, "sess-r") {
		t.Fatalf("expected rolled-over session ID, got %q", studio.activeSession().ID)
	}
	if studio.activeMeter().RolloverRecommended {
		t.Fatal("expected rollover recommendation reset after rollover")
	}
}
