package protocol

import (
	"encoding/json"
	"strings"
	"testing"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
)

func TestCardSchemaRoundtripsAllSevenBlocks(t *testing.T) {
	// Exact Rust-serialized JSON fixture matching crates/animus-protocol/src/genui.rs.
	rustJSON := `{
		"schema_version": "1.0",
		"title": "Release Readiness",
		"subtitle": "Phase 1 Verification",
		"blocks": [
			{"type":"summary","headline":"Workspace Green","body":"All checks passed.","severity":"success","badges":["dev","rust"]},
			{"type":"kpi_row","items":[{"label":"Tests","value":"18/18","delta":"+18","tone":"positive"}]},
			{"type":"compare_table","columns":["Channel","Port"],"rows":[["dev","17421"],["stable","17420"]],"highlight_column":1,"caption":"Port isolation"},
			{"type":"diff_approval","proposal_id":"prop-001","title":"Add Stop Hook","summary":"Enforce GenUI","lane":"guarded","files":[{"path":"crates/animus-hook/src/main.rs","additions":42,"deletions":3}],"approve_action_id":"approve:prop-001","reject_action_id":"reject:prop-001"},
			{"type":"dag_status","dag_id":"dag-001","nodes":[{"node_id":"n1","label":"clippy-gate","kind":"code","state":"succeeded","rework_round":0}],"active_rework_rounds":0},
			{"type":"code_block","language":"rust","filename":"lib.rs","code":"pub fn ok() -> bool { true }","max_lines":20},
			{"type":"action_bar","actions":[{"id":"run-tests","label":"Re-run Suite","style":"primary","payload":{"scope":"workspace"},"confirm":false}]}
		]
	}`

	var card CardSchema
	if err := json.Unmarshal([]byte(rustJSON), &card); err != nil {
		t.Fatalf("unmarshal CardSchema: %v", err)
	}
	if len(card.Blocks) != 7 {
		t.Fatalf("got %d blocks, want 7", len(card.Blocks))
	}
	if card.Blocks[0].Type != BlockTypeSummary || card.Blocks[0].Headline != "Workspace Green" {
		t.Fatalf("unexpected summary block: %+v", card.Blocks[0])
	}
	if card.Blocks[3].Type != BlockTypeDiffApproval || card.Blocks[3].Lane != ApprovalLaneGuarded {
		t.Fatalf("unexpected diff_approval block: %+v", card.Blocks[3])
	}
	if card.Blocks[4].Type != BlockTypeDagStatus || card.Blocks[4].Nodes[0].State != DagNodeStateSucceeded {
		t.Fatalf("unexpected dag_status block: %+v", card.Blocks[4])
	}

	reencoded, err := json.Marshal(card)
	if err != nil {
		t.Fatalf("marshal CardSchema: %v", err)
	}
	var roundtripped CardSchema
	if err := json.Unmarshal(reencoded, &roundtripped); err != nil {
		t.Fatalf("re-unmarshal CardSchema: %v", err)
	}
	if len(roundtripped.Blocks) != 7 {
		t.Fatalf("roundtrip blocks = %d, want 7", len(roundtripped.Blocks))
	}
}

func TestTier2WidgetValidationMatchesRust(t *testing.T) {
	validTpl := Tier2Widget{
		Kind:              Tier2KindUiTemplate,
		TemplateURI:       "ui://animus/dag-view",
		Title:             "DAG Topology",
		StructuredContent: json.RawMessage(`{"nodes":3}`),
		MaxHeightPx:       Ptr(uint32(420)),
	}
	if err := validTpl.Validate(450); err != nil {
		t.Fatalf("expected valid ui_template, got %v", err)
	}

	badTpl := Tier2Widget{
		Kind:        Tier2KindUiTemplate,
		TemplateURI: "https://example.com/bad",
		Title:       "External",
	}
	if err := badTpl.Validate(450); err == nil {
		t.Fatal("expected https ui_template URI to fail")
	}

	unsafeHTML := Tier2Widget{
		Kind:    Tier2KindHtmlWidget,
		Title:   "Bad",
		HTML:    `<div style="height:100vh">oops</div>`,
		Summary: "bad",
	}
	if err := unsafeHTML.Validate(450); err == nil {
		t.Fatal("expected 100vh html_widget to fail")
	}

	safeHTML := Tier2Widget{
		Kind:        Tier2KindHtmlWidget,
		Title:       "Sparkline",
		HTML:        `<svg viewBox="0 0 100 40"><path d="M0 20 L100 10"/></svg>`,
		MaxHeightPx: Ptr(uint32(240)),
		Summary:     "Latency sparkline (p99 < 15ms)",
	}
	if err := safeHTML.Validate(450); err != nil {
		t.Fatalf("expected safe html_widget, got %v", err)
	}
}

func TestContextMeterAndDaemonStreamEvents(t *testing.T) {
	meter := ContextMeter{
		SessionID:           "sess-1",
		Turn:                6,
		InputTokens:         100_000,
		OutputTokens:        4_000,
		CacheReadTokens:     85_000,
		ContextWindowTokens: 1_000_000,
		RolloverRecommended: false,
	}
	wantLine := "[animus-meter] turn=6 in=100000 out=4000 cache_hit=85% ctx=10% rollover=false"
	if got := meter.FormatMeterLine(); got != wantLine {
		t.Fatalf("FormatMeterLine() = %q, want %q", got, wantLine)
	}

	rawEv := `{"event":"session_started","session_id":"s-42","channel":"dev","genui_mode":"strict_genui"}`
	var ev DaemonStreamEvent
	if err := json.Unmarshal([]byte(rawEv), &ev); err != nil {
		t.Fatalf("unmarshal DaemonStreamEvent: %v", err)
	}
	if ev.Event != EventSessionStarted || ev.Channel != channel.Dev || ev.GenUiMode != GenUiModeStrict {
		t.Fatalf("unexpected decoded event: %+v", ev)
	}

	now := time.Now().UTC()
	prop := EvolutionProposal{
		ProposalID:     "ev-1",
		Component:      GeneC8,
		Title:          "Stop hook guard",
		Lane:           ApprovalLaneGuarded,
		Verdict:        VerdictAttributed,
		Experimental:   true,
		KillDate:       now.Add(14 * 24 * time.Hour),
		RevertRate:     0.04,
		CreatedAt:      now,
		ParentCASHash:  "sha256:aaa",
		TargetPath:     "hooks/stop.toml",
		QuantifiedGoal: "0% missed GenUI turns",
	}
	if prop.RequiresPrune(now, 0.15) {
		t.Fatal("fresh low-revert proposal should not require prune")
	}
	if !prop.RequiresPrune(now.Add(15*24*time.Hour), 0.15) {
		t.Fatal("expired experimental proposal must require prune")
	}
}

func TestA2AV101WireFormatConformsToProtoJSON(t *testing.T) {
	msg := Message{
		MessageID: "msg-1",
		Role:      RoleUser,
		Parts:     []Part{TextPart("Check fleet status")},
		Extensions: []string{
			ExtGenUIV1,
			ExtGuardedApproval,
		},
	}
	b, err := json.Marshal(msg)
	if err != nil {
		t.Fatalf("marshal A2A Message: %v", err)
	}
	s := string(b)
	if !strings.Contains(s, `"ROLE_USER"`) || !strings.Contains(s, `"text":"Check fleet status"`) {
		t.Fatalf("unexpected A2A Message JSON: %s", s)
	}
	if strings.Contains(s, `"kind"`) {
		t.Fatalf("A2A v1.0.1 Part must NOT emit deprecated kind field: %s", s)
	}
}
