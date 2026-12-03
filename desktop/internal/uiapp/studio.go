// Package uiapp implements the MyGo v0.9.1 native GPU Studio interface for Animus:
// three-pane layout, Always-On Tier 1 native CardSchema renderer, Tier 2 embedded
// ui.WebView(Untrusted) sandbox cards, 4-tab inspector, and Ghostty VT terminal.
package uiapp

import (
	"context"
	"encoding/json"
	"fmt"
	"log/slog"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/plugins/terminal"
	mygoupdater "github.com/egoist/mygo/plugins/updater"
	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/markdown"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
	"github.com/veritaswiki/animus/desktop/internal/updater"
	"github.com/veritaswiki/animus/desktop/internal/widget"
)

// TimelineItemKind discriminates items rendered in the center conversation & GenUI canvas.
type TimelineItemKind int

const (
	TimelineMarkdown TimelineItemKind = iota
	TimelineCard
	TimelineWidget
)

// TimelineItem represents one entry inside the center chat & Generative UI list.
type TimelineItem struct {
	ID          string
	Kind        TimelineItemKind
	Author      string
	Timestamp   string
	Markdown    string
	Done        bool
	ArtifactRef *protocol.UiArtifactRef
	Card        *protocol.CardSchema
	WidgetEntry *widget.Entry
}

// SessionRecord tracks one local or daemon-backed conversation session.
type SessionRecord struct {
	ID        string
	Title     string
	GenUiMode protocol.GenUiMode
	Items     []*TimelineItem
}

// Studio owns all persistent UI state for Animus Desktop.
// Invariant enforced by `mygo vet`: NEVER stores ui.Element or *ui.Context in struct fields.
type Studio struct {
	spec       channel.Spec
	version    string
	commit     string
	win        atomic.Pointer[mygo.Window]
	client     *daemon.Client
	widgetHost *widget.Host

	// Layout & theme state
	themeMode     ThemeMode
	leftWidth     float32
	centerWidth   float32
	showInspector bool
	inspectorTab  int

	// Connection & fleet state (transport mode lives canonically in client.Mode())
	reconnecting    bool
	connBanner      string
	relayURL        string
	relayToken      string
	fleetTargets    []daemon.Target
	selectedTarget  string
	fleetPeerIDs    []string
	a2aTarget       string
	a2aPrompt       string
	a2aTasks        []*protocol.Task
	activeAgentCard *protocol.AgentCard

	// Session & conversation state
	sessions              []*SessionRecord
	activeSessIdx         int
	genUiModeIdx          int // 0=StrictGenUI, 1=Compact, 2=Plain
	chatList              ui.ListState
	mdOpts                markdown.Options
	currentMarkdownItemID string
	cardState             *CardRenderState
	draft                 string
	streaming             bool
	statusNote            string

	// Inspector telemetry & evolution state
	meter              protocol.ContextMeter
	proposals          []protocol.EvolutionProposal
	approvalChallenges map[string]protocol.ApprovalChallenge
	selectedProposal   int
	rollback           updater.RollbackStatus

	// Embedded Ghostty VT terminal
	term       *terminal.Terminal
	termStatus string

	// Lifecycle cancellation for root app context, SSE stream, and derived async tasks
	appCtx         context.Context
	appCancel      context.CancelFunc
	closed         atomic.Bool
	headlessMu     sync.Mutex
	sseMu          sync.Mutex
	sseCancel      context.CancelFunc
	sseBackoffBase time.Duration
	sseBackoffMax  time.Duration
	asyncWg        sync.WaitGroup
}

// NewStudio constructs a Studio pre-populated with channel isolation coordinates,
// offline showcase cards (all 7 Tier 1 CardBlocks + Tier 2 sandbox widget), and A2A fleet defaults.
func NewStudio(spec channel.Spec, version, commit string, client *daemon.Client, host *widget.Host) *Studio {
	if client == nil {
		client = daemon.NewClient(spec)
	}
	if host == nil {
		host = widget.NewHost()
	}

	appCtx, appCancel := context.WithCancel(context.Background())

	s := &Studio{
		spec:               spec,
		version:            version,
		commit:             commit,
		client:             client,
		widgetHost:         host,
		themeMode:          ThemeModeSystem,
		leftWidth:          252,
		centerWidth:        680,
		showInspector:      true,
		inspectorTab:       0,
		connBanner:         fmt.Sprintf("Local %s daemon offline — running interactive studio showcase.", spec.Channel),
		relayURL:           spec.DefaultRelayOrigin,
		selectedTarget:     "local-uds",
		fleetPeerIDs:       []string{"dev-ctyun", "stable-macbook", "relay-hub"},
		a2aTarget:          "dev-ctyun",
		cardState:          NewCardRenderState(),
		approvalChallenges: map[string]protocol.ApprovalChallenge{},
		rollback:           updater.InspectRollbackStatus(spec),
		appCtx:             appCtx,
		appCancel:          appCancel,
		sseBackoffBase:     1 * time.Second,
		sseBackoffMax:      30 * time.Second,
	}

	s.fleetTargets = []daemon.Target{
		{
			ID:          "local-uds",
			Name:        "Local Daemon (0600 UDS)",
			Mode:        daemon.ModeUDS,
			Channel:     spec.Channel,
			Address:     spec.UDSSocketPath,
			Description: "Zero-network channel-isolated Unix socket",
		},
		{
			ID:          "local-http",
			Name:        fmt.Sprintf("Local HTTP+SSE (:%d)", spec.HTTPPort),
			Mode:        daemon.ModeHTTP,
			Channel:     spec.Channel,
			Address:     "http://" + spec.HTTPBindAddr,
			Description: "Loopback HTTP/2 + SSE fallback",
		},
		{
			ID:          "relay-app",
			Name:        "app.animus.wiki A2A Relay",
			Mode:        daemon.ModeRelay,
			Channel:     spec.Channel,
			Address:     spec.DefaultRelayOrigin,
			Description: "Cloudflare Durable Objects A2A v1.0.1 hub",
		},
	}

	s.mdOpts = markdown.Options{
		Reveal: &markdown.Reveal{
			Unit:    markdown.ByWord,
			CatchUp: 220 * time.Millisecond,
			Fade:    160 * time.Millisecond,
		},
		Code: map[string]func(*ui.Context, *markdown.CodeBlockView){
			"animus-card": func(c *ui.Context, b *markdown.CodeBlockView) {
				if b.Open {
					markdown.DefaultCodeBlock(c, b)
					return
				}
				var inlineCard protocol.CardSchema
				if err := json.Unmarshal([]byte(b.Code()), &inlineCard); err != nil {
					markdown.DefaultCodeBlock(c, b)
					return
				}
				fenceKey := fmt.Sprintf("fence-%s-%d-L%d", s.currentMarkdownItemID, b.Index, b.SourceLine())
				RenderCardSchema(c, fenceKey, &inlineCard, s.cardState, s.submitApproval, s.handleCardAction)
			},
		},
	}

	s.seedShowcaseSession()
	return s
}

func (s *Studio) seedShowcaseSession() {
	now := time.Now().UTC()
	sevSuccess := protocol.SeveritySuccess
	sampleDiff := strings.Join([]string{
		"--- a/crates/animus-hook/src/stop.rs",
		"+++ b/crates/animus-hook/src/stop.rs",
		"@@ -14,5 +14,8 @@ pub fn evaluate_stop(ctx: &StopInput) -> StopDecision {",
		"     if ctx.continuation_active {",
		"         return StopDecision::Allow;",
		"     }",
		"-    StopDecision::Allow",
		"+    if ctx.genui_mode != GenUiMode::Plain && !ctx.ui_emitted {",
		"+        return StopDecision::Continue(\"Emit Tier 1 CardSchema via animus_render_ui\");",
		"+    }",
		"+    StopDecision::Allow",
		" }",
	}, "\n")

	showcaseCard := &protocol.CardSchema{
		SchemaVersion: "1.0",
		Title:         protocol.Ptr("Animus Studio · Always-On Generative UI"),
		Subtitle:      protocol.Ptr(fmt.Sprintf("Channel %s (%s) · Native GPU Tier 1 Showcase", s.spec.Channel, s.spec.MacOSBundleID)),
		Blocks: []protocol.CardBlock{
			{
				Type:     protocol.BlockTypeSummary,
				Headline: "Dual-Channel Native GPU Shell Ready",
				Body:     "Zero-CGO MyGo v0.9.1 UI bound exclusively to this channel's isolated profile, UDS socket, and release tag prefix.",
				Severity: &sevSuccess,
				Badges:   []string{string(s.spec.Channel), s.spec.MacOSBundleID, "strict_genui"},
			},
			{
				Type: protocol.BlockTypeKpiRow,
				Items: []protocol.KpiItem{
					{Label: "Channel Port", Value: fmt.Sprintf(":%d", s.spec.HTTPPort), Delta: protocol.Ptr("isolated"), Tone: protocol.KpiTonePositive},
					{Label: "KV Cache Hit", Value: "86.4%", Delta: protocol.Ptr("+4.2%"), Tone: protocol.KpiTonePositive},
					{Label: "Revert Rate", Value: "4.0%", Delta: protocol.Ptr("<=15% gate"), Tone: protocol.KpiToneNeutral},
					{Label: "Tier 1 Budget", Value: "142 tok", Delta: protocol.Ptr("native GPU"), Tone: protocol.KpiTonePositive},
				},
			},
			{
				Type:            protocol.BlockTypeCompareTable,
				Caption:         protocol.Ptr("Hard Dual-Channel Isolation Matrix"),
				Columns:         []string{"Dimension", "Dev Channel", "Stable Channel"},
				HighlightColumn: protocol.Ptr(1),
				Rows: [][]string{
					{"Profile Dir", "~/.animus-dev", "~/.animus"},
					{"Loopback Port", "127.0.0.1:17421", "127.0.0.1:17420"},
					{"Bundle ID", "wiki.veritas.animus.dev", "wiki.veritas.animus"},
					{"Release Prefix", "desktop-dev-v*", "desktop-v*"},
				},
			},
			{
				Type:            protocol.BlockTypeDiffApproval,
				ProposalID:      "evo-stop-001",
				Title:           "Enforce Stop Hook GenUI Continuation Guard",
				Summary:         "Requires Tier 1 CardSchema emission in strict_genui mode when terminationReason == NO_TOOL_CALL.",
				Lane:            protocol.ApprovalLaneGuarded,
				ApproveActionID: "approve:evo-stop-001",
				RejectActionID:  "reject:evo-stop-001",
				Files: []protocol.DiffFileSummary{
					{
						Path:      "crates/animus-hook/src/stop.rs",
						Additions: 4,
						Deletions: 1,
						Preview:   protocol.Ptr(sampleDiff),
					},
				},
			},
			{
				Type:               protocol.BlockTypeDagStatus,
				DagID:              "dag-release-01",
				ActiveReworkRounds: 0,
				Nodes: []protocol.DagNodeView{
					{NodeID: "n1", Label: "privacy-gate", Kind: protocol.DagNodeKindCode, State: protocol.DagNodeStateSucceeded, ReworkRound: 0},
					{NodeID: "n2", Label: "mygo-vet-check", Kind: protocol.DagNodeKindCode, State: protocol.DagNodeStateSucceeded, ReworkRound: 0},
					{NodeID: "n3", Label: "acp-review", Kind: protocol.DagNodeKindAgent, State: protocol.DagNodeStateRunning, ReworkRound: 1},
				},
			},
			{
				Type:     protocol.BlockTypeCodeBlock,
				Language: protocol.Ptr("go"),
				Filename: protocol.Ptr("internal/channel/isolation.go"),
				Code:     fmt.Sprintf("// Active channel spec\nconst BundleID = %q\nconst HTTPBind = %q\n", s.spec.MacOSBundleID, s.spec.HTTPBindAddr),
				MaxLines: protocol.Ptr(6),
			},
			{
				Type: protocol.BlockTypeActionBar,
				Actions: []protocol.ActionButton{
					{ID: "reconnect-daemon", Label: "Probe Local UDS", Style: protocol.ActionStylePrimary},
					{ID: "trigger-rollover", Label: "Context Rollover", Style: protocol.ActionStyleSecondary},
					{ID: "inspect-fleet", Label: "Open A2A Fleet", Style: protocol.ActionStyleGhost},
				},
			},
		},
	}

	// Pre-register one safe Tier 2 Untrusted HTML sparkline widget (offline SVG, zero external CDN).
	sparkHTML := `<div style="display:flex;flex-direction:column;gap:8px;">
  <div style="display:flex;justify-content:space-between;align-items:center;">
    <strong style="font-size:13px;">ACP Turn Latency Sparkline (Offline SVG)</strong>
    <span style="font-size:11px;opacity:0.75;">p99 14.2 ms · Untrusted Sandbox</span>
  </div>
  <svg viewBox="0 0 360 72" style="width:100%;height:72px;">
    <polyline fill="none" stroke="#0891b2" stroke-width="2.5" points="4,56 52,44 104,48 156,28 208,32 260,18 312,24 356,14"/>
    <circle cx="356" cy="14" r="4" fill="#38bdf8"/>
  </svg>
  <button onclick="fetch('/_animus/action',{method:'POST',body:JSON.stringify({cmd:'refresh_metrics'})})"
    style="align-self:flex-start;padding:5px 10px;border-radius:6px;border:1px solid #0891b2;background:#0891b2;color:#fff;cursor:pointer;font-size:12px;">
    Emit Action to Host
  </button>
</div>`
	widgetEntry, _ := s.widgetHost.Spawn("w-latency-sparkline", protocol.Tier2Widget{
		Kind:        protocol.Tier2KindHtmlWidget,
		Title:       "Tier 2 Sandbox · Turn Latency Sparkline",
		HTML:        sparkHTML,
		MaxHeightPx: protocol.Ptr(uint32(170)),
		Summary:     "Offline SVG latency sparkline rendered in PageOptions{Untrusted: true}",
	}, s.handleWidgetAction)

	artKindCard := protocol.UiArtifactKindCardSchema
	artKindHtml := protocol.UiArtifactKindHtmlWidget
	s.sessions = []*SessionRecord{
		{
			ID:        "sess-welcome",
			Title:     "Workspace Bootstrap & GenUI",
			GenUiMode: protocol.GenUiModeStrict,
			Items: []*TimelineItem{
				{
					ID:        "msg-intro",
					Kind:      TimelineMarkdown,
					Author:    "Animus",
					Timestamp: now.Format("15:04"),
					Markdown:  fmt.Sprintf("### Welcome to **%s** (`%s`)\n\nConnected to native GPU compositor (`package ui`, `CGO_ENABLED=0`). Every turn emits declarative **Tier 1 `CardSchema`** cards natively and isolates bespoke **Tier 2 widgets** inside `ui.WebView(Untrusted)` over `widget://<id>/`.", s.spec.DisplayName, s.spec.Channel),
					Done:      true,
				},
				{
					ID:        "card-showcase",
					Kind:      TimelineCard,
					Author:    "Animus",
					Timestamp: now.Format("15:04"),
					ArtifactRef: &protocol.UiArtifactRef{
						UiArtifactID: "ui-card-showcase",
						Summary:      "All 7 Tier 1 native CardBlock primitives",
						Kind:         &artKindCard,
					},
					Card: showcaseCard,
					Done: true,
				},
				{
					ID:        "widget-showcase",
					Kind:      TimelineWidget,
					Author:    "Animus",
					Timestamp: now.Format("15:04"),
					ArtifactRef: &protocol.UiArtifactRef{
						UiArtifactID: "w-latency-sparkline",
						Summary:      "Offline SVG latency sparkline (HTML never stored in trajectory)",
						Kind:         &artKindHtml,
					},
					WidgetEntry: widgetEntry,
					Done:        true,
				},
			},
		},
	}

	s.meter = protocol.ContextMeter{
		SessionID:           "sess-welcome",
		Turn:                4,
		InputTokens:         148_200,
		OutputTokens:        6_420,
		CacheReadTokens:     128_040,
		ContextWindowTokens: 1_000_000,
		RolloverRecommended: false,
	}

	s.proposals = []protocol.EvolutionProposal{
		{
			ProposalID:     "evo-stop-001",
			Component:      protocol.GeneC8,
			Title:          "Stop Hook GenUI Gate",
			Rationale:      "Ensures strict_genui turns never finish with plain prose alone while respecting continuationActive to prevent loops.",
			TargetPath:     "crates/animus-hook/src/stop.rs",
			UnifiedDiff:    sampleDiff,
			Lane:           protocol.ApprovalLaneGuarded,
			Verdict:        protocol.VerdictAttributed,
			Experimental:   true,
			QuantifiedGoal: "0% missed Tier 1 card turns over 50 sessions",
			KillDate:       now.Add(14 * 24 * time.Hour),
			RevertRate:     0.04,
			ParentCASHash:  "sha256:9f2a10c4",
			CandidateCASHash: protocol.Ptr("sha256:c81e44b9"),
			CreatedAt:      now,
		},
	}
	s.cardState.SetApprovalMeta("evo-stop-001", ApprovalMeta{
		ApprovalID: "evo-stop-001",
		FullDiff:   sampleDiff,
	})

	s.activeAgentCard = &protocol.AgentCard{
		Name:        fmt.Sprintf("Animus Harness (%s)", s.spec.Channel),
		Description: "Self-evolving Antigravity ACP + Always-On Generative UI Harness",
		Version:     s.version,
		SupportedInterfaces: []protocol.AgentInterface{
			{URL: "http://" + s.spec.HTTPBindAddr + "/a2a", ProtocolBinding: "JSONRPC", ProtocolVersion: protocol.A2AWireVersion},
			{URL: s.spec.DefaultRelayOrigin + "/a2a/" + string(s.spec.Channel), ProtocolBinding: "HTTP+JSON", ProtocolVersion: protocol.A2AWireVersion},
		},
		Capabilities: protocol.AgentCapabilities{
			Streaming:         protocol.Ptr(true),
			ExtendedAgentCard: protocol.Ptr(true),
			Extensions: []protocol.AgentExtension{
				{URI: protocol.ExtGenUIV1, Description: protocol.Ptr("Tier 1/2 Always-On GenUI")},
				{URI: protocol.ExtGuardedApproval, Description: protocol.Ptr("HITL Diff Approval")},
				{URI: protocol.ExtOpsControlV1, Description: protocol.Ptr("Channel-Isolated Ops Control")},
			},
		},
		DefaultInputModes:  []string{"text/plain", "application/json"},
		DefaultOutputModes: []string{"text/plain", protocol.MediaTypeCard},
	}
}

// AttachWindow binds the live *mygo.Window and promotes any pre-seeded Tier 2 widgets into live Untrusted WebViews.
func (s *Studio) AttachWindow(win *mygo.Window) {
	s.win.Store(win)
	s.widgetHost.AttachWindow(win)
	// Upgrade pre-seeded showcase widgets to real embedded ui.WebView(Untrusted), preserving UiTemplate vs HtmlWidget kind.
	for _, sess := range s.sessions {
		for _, item := range sess.Items {
			if item.Kind == TimelineWidget && item.WidgetEntry != nil && item.WidgetEntry.View == nil {
				old := item.WidgetEntry
				upgraded, err := s.widgetHost.Spawn(old.ArtifactID, old.OriginalWidget(), s.handleWidgetAction)
				if err == nil {
					item.WidgetEntry = upgraded
				}
			}
		}
	}
	if win != nil {
		win.Invalidate()
	}
}

// RunOnUI marshals state mutations safely onto the main UI thread via win.Update when a window is active.
// In headless test mode (win == nil), headlessMu serializes concurrent background callbacks safely.
func (s *Studio) RunOnUI(fn func()) {
	if s.closed.Load() {
		return
	}
	if win := s.win.Load(); win != nil {
		win.Update(func() {
			if !s.closed.Load() {
				fn()
			}
		})
		return
	}
	s.headlessMu.Lock()
	defer s.headlessMu.Unlock()
	if !s.closed.Load() {
		fn()
	}
}

// Close releases active SSE loops, derived async goroutines, Ghostty terminals, and embedded WebViews.
func (s *Studio) Close() {
	s.closed.Store(true)
	s.win.Store(nil)
	s.cancelSSE()
	if s.appCancel != nil {
		s.appCancel()
	}
	if s.term != nil {
		_ = s.term.Close()
		s.term = nil
	}
	s.widgetHost.DestroyAll()
}

func (s *Studio) cancelSSE() {
	s.sseMu.Lock()
	cancel := s.sseCancel
	s.sseCancel = nil
	s.sseMu.Unlock()
	if cancel != nil {
		cancel()
	}
}

func (s *Studio) runAsync(timeout time.Duration, fn func(ctx context.Context)) {
	if s.closed.Load() {
		return
	}
	s.asyncWg.Add(1)
	go func() {
		defer s.asyncWg.Done()
		var (
			ctx    context.Context
			cancel context.CancelFunc
		)
		if timeout > 0 {
			ctx, cancel = context.WithTimeout(s.appCtx, timeout)
		} else {
			ctx, cancel = context.WithCancel(s.appCtx)
		}
		defer cancel()
		fn(ctx)
	}()
}

// StartBackgroundConnect probes the channel-isolated daemon (0600 UDS -> localhost HTTP)
// and begins streaming SSE events into the GPU UI with exponential backoff reconnect.
func (s *Studio) StartBackgroundConnect() {
	s.startSSELoop(true)
}

func (s *Studio) startSSELoop(autoDiscover bool) {
	if s.closed.Load() {
		return
	}
	s.cancelSSE()

	sseCtx, cancel := context.WithCancel(s.appCtx)
	s.sseMu.Lock()
	s.sseCancel = cancel
	s.sseMu.Unlock()

	baseBackoff := s.sseBackoffBase
	if baseBackoff <= 0 {
		baseBackoff = 1 * time.Second
	}
	maxBackoff := s.sseBackoffMax
	if maxBackoff < baseBackoff {
		maxBackoff = 30 * time.Second
	}

	s.asyncWg.Add(1)
	go func() {
		defer s.asyncWg.Done()
		backoff := baseBackoff
		connectedOnce := false

		for {
			if sseCtx.Err() != nil {
				return
			}

			probeCtx, probeCancel := context.WithTimeout(sseCtx, 3*time.Second)
			var (
				mode   daemon.TransportMode
				health *daemon.HealthResponse
				err    error
			)
			if autoDiscover {
				mode, health, err = s.client.AutoDiscover(probeCtx)
			} else {
				health, err = s.client.Health(probeCtx)
				if err == nil {
					mode = s.client.Mode()
				}
			}
			probeCancel()

			if sseCtx.Err() != nil {
				return
			}

			if err != nil || mode == daemon.ModeOffline {
				s.RunOnUI(func() {
					if connectedOnce {
						s.reconnecting = true
						s.connBanner = fmt.Sprintf("Daemon disconnected — retrying in %s...", backoff.Round(time.Millisecond))
					} else {
						s.reconnecting = false
						s.connBanner = fmt.Sprintf("Local %s daemon not reachable at %s — offline showcase active.", s.spec.Channel, s.spec.UDSSocketPath)
					}
				})
				if !connectedOnce && autoDiscover {
					// Initial boot with no local daemon running: stay in interactive offline showcase without noisy loop.
					return
				}
				if !sleepContext(sseCtx, backoff) {
					return
				}
				backoff = min(backoff*2, maxBackoff)
				continue
			}

			// Connected & verified: reset backoff and sync metadata.
			connectedOnce = true
			backoff = baseBackoff
			s.RunOnUI(func() {
				s.reconnecting = false
				ver := ""
				if health != nil {
					ver = health.Version
				}
				s.connBanner = fmt.Sprintf("Connected via %s (%s %s)", strings.ToUpper(string(mode)), s.spec.Channel, ver)
			})

			if card, cErr := s.client.FetchAgentCard(sseCtx, ""); cErr == nil && card != nil {
				s.RunOnUI(func() {
					s.activeAgentCard = card
				})
			}
			s.syncPendingApprovals(sseCtx)

			subErr := s.client.SubscribeEvents(sseCtx, func(ev protocol.DaemonStreamEvent) {
				s.RunOnUI(func() {
					s.ApplyStreamEvent(ev)
				})
			})
			if sseCtx.Err() != nil {
				return
			}

			// SSE stream ended unexpectedly (daemon restart / EOF / network drop): drop green state and reconnect with backoff.
			slog.Warn("daemon SSE stream disconnected; scheduling reconnect", "err", subErr, "backoff", backoff)
			if autoDiscover {
				s.client.SetOffline()
			}
			s.RunOnUI(func() {
				s.reconnecting = true
				s.streaming = false
				s.connBanner = fmt.Sprintf("Daemon stream lost — reconnecting in %s...", backoff.Round(time.Millisecond))
				s.statusNote = fmt.Sprintf("SSE disconnected; reconnecting in %s", backoff.Round(time.Millisecond))
			})
			if !sleepContext(sseCtx, backoff) {
				return
			}
			backoff = min(backoff*2, maxBackoff)
		}
	}()
}

func (s *Studio) syncPendingApprovals(ctx context.Context) {
	reqCtx, cancel := context.WithTimeout(ctx, 4*time.Second)
	defer cancel()
	records, err := s.client.ListApprovals(reqCtx)
	if err != nil {
		return
	}
	s.RunOnUI(func() {
		s.ingestApprovalRecords(records)
	})
}

func (s *Studio) ingestApprovalRecords(records []daemon.ApprovalResponse) {
	for _, rec := range records {
		if rec.Challenge == nil {
			continue
		}
		ch := *rec.Challenge
		s.approvalChallenges[ch.ApprovalID] = ch
		if ch.TaskID != "" {
			s.approvalChallenges[ch.TaskID] = ch
		}
		meta := ApprovalMeta{
			ApprovalID: ch.ApprovalID,
			DiffSHA256: ch.DiffSHA256,
			Nonce:      ch.Nonce,
		}
		s.cardState.SetApprovalMeta(ch.ApprovalID, meta)
		if ch.TaskID != "" {
			s.cardState.SetApprovalMeta(ch.TaskID, meta)
		}
		// Match existing EvolutionProposals by full diff hash or title/summary.
		for _, prop := range s.proposals {
			propSHA := protocol.SHA256Hex([]byte(prop.UnifiedDiff))
			if strings.EqualFold(propSHA, ch.DiffSHA256) || prop.ProposalID == ch.ApprovalID || prop.ProposalID == ch.TaskID || prop.Title == ch.Summary {
				s.approvalChallenges[prop.ProposalID] = ch
				s.cardState.SetApprovalMeta(prop.ProposalID, ApprovalMeta{
					ApprovalID: ch.ApprovalID,
					DiffSHA256: ch.DiffSHA256,
					Nonce:      ch.Nonce,
					FullDiff:   prop.UnifiedDiff,
				})
			}
		}
	}
}

func sleepContext(ctx context.Context, d time.Duration) bool {
	timer := time.NewTimer(d)
	defer timer.Stop()
	select {
	case <-ctx.Done():
		return false
	case <-timer.C:
		return true
	}
}

// ApplyStreamEvent applies one decoded protocol.DaemonStreamEvent to Studio state.
// Must be called on the UI thread (or inside win.Update / unit tests).
func (s *Studio) ApplyStreamEvent(ev protocol.DaemonStreamEvent) {
	sess := s.activeSession()
	nowLabel := time.Now().Format("15:04")

	switch ev.Event {
	case protocol.EventSessionStarted:
		if ev.SessionID != "" {
			sess = s.findOrCreateSession(ev.SessionID, ev.GenUiMode)
			s.syncGenUiModeIndex(ev.GenUiMode)
		}
		s.statusNote = fmt.Sprintf("Session %s started (%s)", ev.SessionID, ev.GenUiMode)

	case protocol.EventTextDelta:
		s.streaming = true
		if len(sess.Items) > 0 {
			last := sess.Items[len(sess.Items)-1]
			if last.Kind == TimelineMarkdown && !last.Done && last.Author == "Animus" {
				last.Markdown += ev.Delta
				return
			}
		}
		sess.Items = append(sess.Items, &TimelineItem{
			ID:        fmt.Sprintf("stream-%d-%d", ev.Turn, len(sess.Items)),
			Kind:      TimelineMarkdown,
			Author:    "Animus",
			Timestamp: nowLabel,
			Markdown:  ev.Delta,
			Done:      false,
		})

	case protocol.EventToolCallStarted:
		s.statusNote = fmt.Sprintf("Running tool %s...", ev.ToolName)

	case protocol.EventToolCallCompleted:
		s.statusNote = fmt.Sprintf("Tool %s completed (ok=%t)", ev.ToolCallID, ev.OK)

	case protocol.EventGenUiCard:
		s.finishStreamingItem(sess)
		s.streaming = false
		if ev.Card != nil {
			id := fmt.Sprintf("card-%d-%d", ev.Turn, len(sess.Items))
			if ev.ArtifactRef != nil && ev.ArtifactRef.UiArtifactID != "" {
				id = ev.ArtifactRef.UiArtifactID
			}
			sess.Items = append(sess.Items, &TimelineItem{
				ID:          id,
				Kind:        TimelineCard,
				Author:      "Animus",
				Timestamp:   nowLabel,
				ArtifactRef: ev.ArtifactRef,
				Card:        ev.Card,
				Done:        true,
			})
		}

	case protocol.EventGenUiWidget:
		s.finishStreamingItem(sess)
		s.streaming = false
		if ev.Widget != nil {
			artID := fmt.Sprintf("w-%d-%d", ev.Turn, len(sess.Items))
			if ev.ArtifactRef != nil && ev.ArtifactRef.UiArtifactID != "" {
				artID = ev.ArtifactRef.UiArtifactID
			}
			entry, err := s.widgetHost.Spawn(artID, *ev.Widget, s.handleWidgetAction)
			if err != nil {
				s.statusNote = "Blocked unsafe Tier 2 widget: " + err.Error()
				return
			}
			sess.Items = append(sess.Items, &TimelineItem{
				ID:          artID,
				Kind:        TimelineWidget,
				Author:      "Animus",
				Timestamp:   nowLabel,
				ArtifactRef: ev.ArtifactRef,
				WidgetEntry: entry,
				Done:        true,
			})
		}

	case protocol.EventContextMeterUpdated:
		if ev.Meter != nil {
			s.meter = *ev.Meter
		}

	case protocol.EventApprovalRequested:
		if ev.Proposal != nil {
			prop := *ev.Proposal
			s.proposals = append([]protocol.EvolutionProposal{prop}, s.proposals...)
			s.selectedProposal = 0
			s.cardState.SetApprovalMeta(prop.ProposalID, ApprovalMeta{
				ApprovalID: prop.ProposalID,
				FullDiff:   prop.UnifiedDiff,
			})
			s.statusNote = fmt.Sprintf("Guarded approval requested: %s", prop.Title)
			if s.client.Mode() != daemon.ModeOffline {
				s.runAsync(4*time.Second, s.syncPendingApprovals)
			}
		}

	case protocol.EventSessionRollover:
		s.finishStreamingItem(sess)
		newSess := s.findOrCreateSession(ev.NewSessionID, sess.GenUiMode)
		newSess.Items = append(newSess.Items, &TimelineItem{
			ID:        "handoff-" + ev.NewSessionID,
			Kind:      TimelineMarkdown,
			Author:    "System",
			Timestamp: nowLabel,
			Markdown:  fmt.Sprintf("**Context Rollover Complete** (`%s` -> `%s`)\n\n%s", ev.OldSessionID, ev.NewSessionID, ev.HandoffSummary),
			Done:      true,
		})
		s.meter.SessionID = ev.NewSessionID
		s.meter.Turn = 1
		s.meter.InputTokens = 2_400
		s.meter.RolloverRecommended = false
		s.statusNote = "Rolled over to fresh session " + ev.NewSessionID

	case protocol.EventError:
		s.streaming = false
		s.statusNote = fmt.Sprintf("Daemon error [%s]: %s", ev.Code, ev.Message)
	}
}

// View renders the complete native GPU Studio tree for the current frame.
func (s *Studio) View(c *ui.Context) {
	if s.win.Load() == nil {
		s.headlessMu.Lock()
		defer s.headlessMu.Unlock()
	}
	t := ApplyChannelTheme(c, s.themeMode, s.spec)

	ui.Column(c.Key("studio-root")).Fill().Background(t.Background).Children(func() {
		s.renderTitleBar(c)

		// Main 3-pane workspace: Left Nav Rail | Center Chat & GenUI Canvas | Right Collapsible Inspector
		ui.Split(c.Key("split-left"), &s.leftWidth, func() {
			s.renderLeftRail(c)
		}, func() {
			if s.showInspector {
				ui.Split(c.Key("split-right"), &s.centerWidth, func() {
					s.renderCenterCanvas(c)
				}, func() {
					s.renderInspector(c)
				}).Fill()
			} else {
				s.renderCenterCanvas(c)
			}
		}).Grow(1).FillWidth()
	})
}

func (s *Studio) renderTitleBar(c *ui.Context) {
	t := c.Theme()
	bar := c.TitleBar()
	badgeBg, badgeFg := channelBadgeColors(t, s.spec.Channel)

	mode := s.client.Mode()
	connLabel := strings.ToUpper(string(mode))
	connCol := t.TextMuted
	switch {
	case s.reconnecting:
		connLabel = "RECONNECTING"
		connCol = t.Warning
	case mode == daemon.ModeUDS:
		connLabel = "UDS 0600"
		connCol = t.Success
	case mode == daemon.ModeHTTP:
		connLabel = fmt.Sprintf("HTTP :%d", s.spec.HTTPPort)
		connCol = t.Success
	case mode == daemon.ModeRelay:
		connLabel = "A2A RELAY"
		connCol = t.Accent
	default:
		connLabel = "OFFLINE DEMO"
		connCol = t.Warning
	}

	ui.Row(c.Key("titlebar")).
		FillWidth().
		Height(max(bar.Height, 44)).
		Padding(0, bar.Right+12, 0, bar.Left+14).
		Gap(8).
		AlignItems(ui.Center).
		Background(t.Surface).
		BorderWidth(0, 0, 1, 0).
		BorderColor(t.Border).
		DragWindow().
		Children(func() {
			ui.Text(c, s.spec.DisplayName).Bold().FontSize(14)
			ui.Badge(c, s.spec.BadgeText).Background(badgeBg).TextColor(badgeFg)
			ui.Badge(c, "v"+s.version).Background(t.Background).TextColor(t.TextMuted)
			ui.Badge(c, connLabel).Background(connCol.Alpha(0.16)).TextColor(connCol)

			ui.Spacer(c)

			if s.statusNote != "" {
				ui.Text(c, s.statusNote).FontSize(11).TextColor(t.TextMuted).SingleLine().MaxWidth(260)
			}

			ui.Button(c.Key("theme-cycle-btn"), "Theme: "+s.themeMode.Label()).OnClick(func() {
				s.themeMode = s.themeMode.Next()
				if s.win.Load() != nil {
					SyncNativeThemeSource(s.themeMode)
				}
			})
			ui.Button(c.Key("check-updates-top"), "Updates").OnClick(func() {
				s.checkUpdates()
			})
			inspLabel := "Show Inspector"
			if s.showInspector {
				inspLabel = "Hide Inspector"
			}
			ui.Button(c.Key("toggle-inspector-btn"), inspLabel).OnClick(func() {
				s.showInspector = !s.showInspector
			})
		})
}

func (s *Studio) renderLeftRail(c *ui.Context) {
	t := c.Theme()
	badgeBg, badgeFg := channelBadgeColors(t, s.spec.Channel)

	ui.Scroll(c.Key("left-rail-scroll")).
		Fill().
		Background(t.Surface).
		BorderWidth(0, 1, 0, 0).
		BorderColor(t.Border).
		Padding(12).
		Gap(12).
		Children(func() {
			// 1. Channel Isolation Status Badge Card
			ui.Column(c.Key("channel-card")).
				FillWidth().
				Padding(10).
				Gap(4).
				Radius(8).
				Background(t.Background).
				Border(1, badgeFg.Alpha(0.4)).
				Children(func() {
					ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
						ui.Text(c, "Channel Isolation").Bold().FontSize(12)
						ui.Badge(c, s.spec.BadgeText).Background(badgeBg).TextColor(badgeFg)
					})
					ui.Textf(c, "Bundle: %s", s.spec.MacOSBundleID).Font("monospace").FontSize(10.5).TextColor(t.TextMuted)
					ui.Textf(c, "HTTP:   %s", s.spec.HTTPBindAddr).Font("monospace").FontSize(10.5).TextColor(t.TextMuted)
					ui.Textf(c, "Profile: ~/%s", s.spec.Channel.ProfileDirName()).Font("monospace").FontSize(10.5).TextColor(t.TextMuted)
				})

			// 2. Multi-Harness / A2A Fleet Switcher
			ui.Column(c.Key("fleet-switcher")).FillWidth().Gap(6).Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					ui.Text(c, "HARNESS & FLEET").Bold().FontSize(10.5).TextColor(t.TextMuted)
					ui.Button(c.Key("reconnect-btn"), "Probe").OnClick(func() {
						s.StartBackgroundConnect()
					})
				})
				for i := range s.fleetTargets {
					tgt := s.fleetTargets[i]
					active := tgt.ID == s.selectedTarget
					bg := t.Background
					border := t.Border
					if active {
						bg = t.Accent.Alpha(0.12)
						border = t.Accent
					}
					targetCopy := tgt
					ui.ButtonBase(c.Key("target-"+tgt.ID)).
						FillWidth().
						Padding(8, 10).
						Radius(7).
						Background(bg).
						Border(1, border).
						OnClick(func() {
							s.selectFleetTarget(targetCopy)
						}).
						Children(func() {
							ui.Column(c).FillWidth().Gap(2).Children(func() {
								ui.Text(c, tgt.Name).Bold().FontSize(12).SingleLine()
								ui.Text(c, tgt.Description).FontSize(10.5).TextColor(t.TextMuted).SingleLine()
							})
						})
				}
			})

			ui.Divider(c)

			// 3. Session List + New Session
			ui.Column(c.Key("sessions-section")).FillWidth().Gap(6).Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					ui.Text(c, "SESSIONS").Bold().FontSize(10.5).TextColor(t.TextMuted)
					ui.PrimaryButton(c.Key("new-session-btn"), "+ New").OnClick(func() {
						s.createNewSession()
					})
				})
				for i, sess := range s.sessions {
					idx := i
					active := i == s.activeSessIdx
					bg := t.Background
					border := t.Border
					if active {
						bg = t.Accent.Alpha(0.12)
						border = t.Accent
					}
					ui.ButtonBase(c.Key("sess-"+sess.ID)).
						FillWidth().
						Padding(8, 10).
						Radius(7).
						Background(bg).
						Border(1, border).
						OnClick(func() {
							s.activeSessIdx = idx
							s.syncGenUiModeIndex(s.sessions[idx].GenUiMode)
						}).
						Children(func() {
							ui.Column(c).FillWidth().Gap(2).Children(func() {
								ui.Text(c, sess.Title).Bold().FontSize(12).SingleLine()
								ui.Textf(c, "%s · %d items", sess.GenUiMode.DisplayLabel(), len(sess.Items)).
									FontSize(10.5).TextColor(t.TextMuted)
							})
						})
				}
			})

			ui.Divider(c)

			// 4. GenUiMode 3-tier selector (Strict GenUI / Compact / Plain)
			ui.Column(c.Key("genui-mode-section")).FillWidth().Gap(6).Children(func() {
				ui.Text(c, "GENUI ENFORCEMENT").Bold().FontSize(10.5).TextColor(t.TextMuted)
				seg := ui.Segmented(c.Key("genui-mode-seg"), &s.genUiModeIdx, "Strict GenUI", "Compact", "Plain").
					FillWidth().
					Label("Generative UI mode")
				if seg.Changed() {
					mode := s.selectedGenUiMode()
					s.activeSession().GenUiMode = mode
					s.statusNote = "GenUiMode switched to " + string(mode)
					if s.client.Mode() != daemon.ModeOffline {
						sessID := s.activeSession().ID
						s.runAsync(4*time.Second, func(ctx context.Context) {
							if err := s.client.SetGenUiMode(ctx, sessID, mode); err != nil {
								slog.Warn("set genui mode failed", "session", sessID, "err", err)
							}
						})
					}
				}
			})

			ui.Divider(c)

			// 5. Quick Actions
			ui.Column(c.Key("quick-actions")).FillWidth().Gap(6).Children(func() {
				ui.Text(c, "QUICK ACTIONS").Bold().FontSize(10.5).TextColor(t.TextMuted)
				ui.Button(c.Key("qa-rollover"), "Context Rollover").FillWidth().OnClick(func() {
					s.triggerContextRollover()
				})
				ui.Button(c.Key("qa-updates"), "Check for Updates").FillWidth().OnClick(func() {
					s.checkUpdates()
				})
				ui.Button(c.Key("qa-rollback"), "Rollback Status").FillWidth().OnClick(func() {
					s.showInspector = true
					s.inspectorTab = 0
					s.refreshRollbackStatus()
				})
			})
		})
}

func (s *Studio) renderCenterCanvas(c *ui.Context) {
	t := c.Theme()
	sess := s.activeSession()

	ui.Column(c.Key("center-canvas")).Fill().Background(t.Background).Children(func() {
		// Graceful Offline Connection Wizard Banner
		if s.client.Mode() == daemon.ModeOffline || s.reconnecting {
			ui.Row(c.Key("offline-wizard")).
				FillWidth().
				Padding(9, 14).
				Gap(10).
				AlignItems(ui.Center).
				Justify(ui.SpaceBetween).
				Background(t.Warning.Alpha(0.11)).
				BorderWidth(0, 0, 1, 0).
				BorderColor(t.Warning.Alpha(0.4)).
				Children(func() {
					ui.Column(c).Grow(1).Gap(2).Children(func() {
						ui.Text(c, "Offline Mode · Built-in GenUI Showcase Active").Bold().FontSize(12)
						ui.Text(c, s.connBanner).FontSize(11).TextColor(t.TextMuted).SingleLine()
					})
					ui.Row(c).Gap(6).Children(func() {
						ui.Button(c.Key("wiz-retry-uds"), "Retry Local UDS").OnClick(func() {
							s.StartBackgroundConnect()
						})
						ui.PrimaryButton(c.Key("wiz-open-relay"), "A2A Relay").OnClick(func() {
							s.showInspector = true
							s.inspectorTab = 2
						})
					})
				})
		}

		// Virtualized Conversation & Always-On GenUI List (FollowEnd: true)
		items := sess.Items
		s.chatList.Key = func(i int) any { return items[i].ID }
		s.chatList.FollowEnd = true
		s.chatList.FollowAnimation = &ui.Smooth

		ui.List(c.Key("chat-list"), &s.chatList, len(items), func(i int) {
			item := items[i]
			s.renderTimelineItem(c, item)
		}).Grow(1).FillWidth().Padding(14, 18).Gap(14)

		// Bottom Composer Bar
		s.renderComposer(c)
	})
}

func (s *Studio) renderTimelineItem(c *ui.Context, item *TimelineItem) {
	t := c.Theme()

	switch item.Kind {
	case TimelineMarkdown:
		bg := t.Surface
		if item.Author == "You" {
			bg = t.Accent.Alpha(0.10)
		}
		ui.Column(c.Key("tl-"+item.ID)).
			FillWidth().
			Padding(12, 14).
			Gap(6).
			Radius(10).
			Background(bg).
			Border(1, t.Border).
			Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
					ui.Text(c, item.Author).Bold().FontSize(12)
					ui.Text(c, item.Timestamp).FontSize(10.5).TextColor(t.TextMuted)
				})
				s.currentMarkdownItemID = item.ID
				var mdEl ui.Element
				if item.Done {
					mdEl = markdown.View(c.Key("md-"+item.ID), item.Markdown, &s.mdOpts)
				} else {
					mdEl = markdown.Stream(c.Key("md-"+item.ID), item.Markdown, &s.mdOpts)
				}
				s.currentMarkdownItemID = ""
				if item.Done && markdown.Revealed(mdEl) && item.ArtifactRef != nil {
					ui.Textf(c, "Artifact: %s", item.ArtifactRef.UiArtifactID).Font("monospace").FontSize(10.5).TextColor(t.TextMuted)
				}
			})

	case TimelineCard:
		RenderCardSchema(c, "tl-"+item.ID, item.Card, s.cardState, s.submitApproval, s.handleCardAction)

	case TimelineWidget:
		s.renderTier2WidgetCard(c, item)
	}
}

func (s *Studio) renderTier2WidgetCard(c *ui.Context, item *TimelineItem) {
	t := c.Theme()
	entry := item.WidgetEntry
	if entry == nil {
		return
	}

	ui.Column(c.Key("tl-w-"+item.ID)).
		FillWidth().
		Padding(12).
		Gap(8).
		Radius(10).
		Background(t.Surface).
		Border(1, t.Accent.Alpha(0.45)).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(8).Wrap().Children(func() {
				ui.Row(c).AlignItems(ui.Center).Gap(6).Children(func() {
					ui.Text(c, entry.Title).Bold().FontSize(13)
					ui.Badge(c, "TIER 2 UNTRUSTED WEBVIEW").Background(t.Warning.Alpha(0.18)).TextColor(t.Warning)
					ui.Badge(c, "widget://"+entry.ID+"/").Font("monospace").Background(t.Background).TextColor(t.TextMuted)
				})
				entryRef := entry
				ui.Row(c).Gap(6).Children(func() {
					ui.Button(c.Key("cap-"+entry.ID), "Capture Self-Check").OnClick(func() {
						res, err := s.widgetHost.CaptureSelfCheck(entryRef)
						if err != nil {
							s.statusNote = "CapturePage failed: " + err.Error()
						} else {
							short := res.SHA256
							if len(short) > 12 {
								short = short[:12]
							}
							s.statusNote = fmt.Sprintf("Captured %s (%d bytes, sha256:%s)", res.WidgetID, res.Bytes, short)
						}
					})
					if entry.View != nil {
						ui.Button(c.Key("reload-"+entry.ID), "Reload").OnClick(func() {
							entryRef.View.Page().Reload()
						})
					}
				})
			})

			if entry.View != nil {
				ui.WebView(c.Key("wv-"+entry.ID), entry.View).
					FillWidth().
					Height(entry.CurrentHeight()).
					Radius(8).
					Border(1, t.Border)
			} else {
				// Headless / pre-window sandbox preview box (preserves full layout for ui.NewTester).
				ui.Column(c.Key("wv-fallback-"+entry.ID)).
					FillWidth().
					Padding(12).
					Gap(4).
					Radius(8).
					Background(t.Background).
					Border(1, t.Border).
					Children(func() {
						ui.Text(c, entry.Summary).FontSize(12)
						ui.Text(c, "Sandbox: PageOptions{Untrusted: true} · ScrollToContainer: true · CSP default-src 'none'").
							Font("monospace").FontSize(10.5).TextColor(t.TextMuted)
					})
			}

			if entry.LastCapture != nil {
				short := entry.LastCapture.SHA256
				if len(short) > 12 {
					short = short[:12]
				}
				ui.Textf(c, "Visual self-check: %d bytes · sha256:%s · %s",
					entry.LastCapture.Bytes, short, entry.LastCapture.CapturedAt.Format("15:04:05")).
					Font("monospace").FontSize(10.5).TextColor(t.Success)
			}
		})
}

func (s *Studio) renderComposer(c *ui.Context) {
	t := c.Theme()

	ui.Column(c.Key("composer-bar")).
		FillWidth().
		Padding(10, 16, 14, 16).
		Gap(8).
		Background(t.Surface).
		BorderWidth(1, 0, 0, 0).
		BorderColor(t.Border).
		Children(func() {
			ui.Row(c).FillWidth().Gap(8).AlignItems(ui.End).Children(func() {
				ui.TextArea(c.Key("composer-input"), &s.draft).
					Grow(1).
					Lines(1, 6).
					Placeholder("Message Animus... (Enter to send, Shift+Enter for newline)").
					OnTextKey(func(k ui.TextKey) bool {
						if k.Key == ui.KeyEnter && k.Mods == 0 && strings.TrimSpace(k.Text()) != "" {
							text := strings.TrimSpace(k.Text())
							k.SetText("")
							s.draft = ""
							s.sendUserMessage(text)
							return true
						}
						return false
					})

				if s.streaming {
					ui.Button(c.Key("stop-btn"), "Stop").
						Background(t.Danger.Alpha(0.16)).
						TextColor(t.Danger).
						OnClick(func() {
							s.streaming = false
							s.finishStreamingItem(s.activeSession())
							s.statusNote = "Stream interrupted"
						})
				}
				ui.PrimaryButton(c.Key("send-btn"), "Send").
					Disabled(strings.TrimSpace(s.draft) == "").
					OnClick(func() {
						text := strings.TrimSpace(s.draft)
						if text == "" {
							return
						}
						s.draft = ""
						s.sendUserMessage(text)
					})
			})
			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
				ui.Textf(c, "Mode: %s · %s", s.activeSession().GenUiMode.DisplayLabel(), s.meter.FormatMeterLine()).
					Font("monospace").FontSize(10.5).TextColor(t.TextMuted).SingleLine()
			})
		})
}

// --- State Actions ---

func (s *Studio) activeSession() *SessionRecord {
	if len(s.sessions) == 0 {
		s.sessions = []*SessionRecord{{ID: "sess-1", Title: "New Session", GenUiMode: protocol.GenUiModeStrict}}
		s.activeSessIdx = 0
	}
	if s.activeSessIdx < 0 || s.activeSessIdx >= len(s.sessions) {
		s.activeSessIdx = 0
	}
	return s.sessions[s.activeSessIdx]
}

func (s *Studio) findOrCreateSession(id string, mode protocol.GenUiMode) *SessionRecord {
	for i, sess := range s.sessions {
		if sess.ID == id {
			s.activeSessIdx = i
			return sess
		}
	}
	if mode == "" {
		mode = protocol.GenUiModeStrict
	}
	sess := &SessionRecord{
		ID:        id,
		Title:     "Session " + id,
		GenUiMode: mode,
	}
	s.sessions = append([]*SessionRecord{sess}, s.sessions...)
	s.activeSessIdx = 0
	return sess
}

func (s *Studio) finishStreamingItem(sess *SessionRecord) {
	if len(sess.Items) == 0 {
		return
	}
	last := sess.Items[len(sess.Items)-1]
	if last.Kind == TimelineMarkdown && !last.Done {
		last.Done = true
	}
}

func (s *Studio) selectedGenUiMode() protocol.GenUiMode {
	switch s.genUiModeIdx {
	case 1:
		return protocol.GenUiModeCompact
	case 2:
		return protocol.GenUiModePlain
	default:
		return protocol.GenUiModeStrict
	}
}

func (s *Studio) syncGenUiModeIndex(mode protocol.GenUiMode) {
	switch mode {
	case protocol.GenUiModeCompact:
		s.genUiModeIdx = 1
	case protocol.GenUiModePlain:
		s.genUiModeIdx = 2
	default:
		s.genUiModeIdx = 0
	}
}

func (s *Studio) createNewSession() {
	id := fmt.Sprintf("sess-%d", len(s.sessions)+1)
	mode := s.selectedGenUiMode()
	sess := &SessionRecord{
		ID:        id,
		Title:     fmt.Sprintf("Session #%d", len(s.sessions)+1),
		GenUiMode: mode,
		Items: []*TimelineItem{
			{
				ID:        "init-" + id,
				Kind:      TimelineMarkdown,
				Author:    "Animus",
				Timestamp: time.Now().Format("15:04"),
				Markdown:  fmt.Sprintf("Started fresh session `%s` in **%s** mode.", id, mode.DisplayLabel()),
				Done:      true,
			},
		},
	}
	s.sessions = append([]*SessionRecord{sess}, s.sessions...)
	s.activeSessIdx = 0
	s.statusNote = "Created " + id

	if s.client.Mode() != daemon.ModeOffline {
		s.runAsync(5*time.Second, func(ctx context.Context) {
			if created, err := s.client.CreateSession(ctx, mode); err == nil && created != nil && created.SessionID != "" {
				s.RunOnUI(func() {
					sess.ID = created.SessionID
					s.statusNote = "Synced session " + created.SessionID
				})
			}
		})
	}
}

func (s *Studio) sendUserMessage(text string) {
	sess := s.activeSession()
	nowLabel := time.Now().Format("15:04")
	sess.Items = append(sess.Items, &TimelineItem{
		ID:        fmt.Sprintf("user-%d", time.Now().UnixNano()),
		Kind:      TimelineMarkdown,
		Author:    "You",
		Timestamp: nowLabel,
		Markdown:  text,
		Done:      true,
	})
	s.meter.Turn++
	s.meter.InputTokens += uint64(len(text)*4 + 320)

	if s.client.Mode() == daemon.ModeOffline {
		// Deterministic offline response adhering to active GenUiMode.
		sev := protocol.SeverityInfo
		replyCard := &protocol.CardSchema{
			SchemaVersion: "1.0",
			Title:         protocol.Ptr("Offline Echo Card"),
			Blocks: []protocol.CardBlock{
				{
					Type:     protocol.BlockTypeSummary,
					Headline: "Prompt Queued (Local Daemon Offline)",
					Body:     fmt.Sprintf("Captured prompt in `%s` mode: %q. Start `%s` to stream live Antigravity ACP responses.", sess.GenUiMode, text, s.spec.DaemonBinaryName),
					Severity: &sev,
					Badges:   []string{string(s.spec.Channel), string(sess.GenUiMode)},
				},
			},
		}
		if sess.GenUiMode == protocol.GenUiModePlain {
			sess.Items = append(sess.Items, &TimelineItem{
				ID:        fmt.Sprintf("reply-%d", time.Now().UnixNano()),
				Kind:      TimelineMarkdown,
				Author:    "Animus",
				Timestamp: nowLabel,
				Markdown:  fmt.Sprintf("Offline plain response for `%s`. Start `%s` to enable live ACP execution.", text, s.spec.DaemonBinaryName),
				Done:      true,
			})
		} else {
			sess.Items = append(sess.Items, &TimelineItem{
				ID:        fmt.Sprintf("reply-card-%d", time.Now().UnixNano()),
				Kind:      TimelineCard,
				Author:    "Animus",
				Timestamp: nowLabel,
				Card:      replyCard,
				Done:      true,
			})
		}
		return
	}

	s.streaming = true
	sessID := sess.ID
	mode := sess.GenUiMode
	s.runAsync(30*time.Second, func(ctx context.Context) {
		if err := s.client.SendPrompt(ctx, sessID, text, mode); err != nil {
			s.RunOnUI(func() {
				s.streaming = false
				s.statusNote = "Prompt send failed: " + err.Error()
			})
		}
	})
}

func (s *Studio) submitApproval(proposalID, actionID, decision, diffSHA string) {
	verdict := ""
	switch decision {
	case "approve":
		verdict = "approved"
	case "reject":
		verdict = "rejected"
	default:
		s.statusNote = "Invalid approval decision: " + decision
		return
	}

	prevVerdict := s.cardState.ApprovalVerdict(proposalID)
	s.cardState.SetApprovalVerdict(proposalID, verdict)
	s.statusNote = fmt.Sprintf("Proposal %s %s", proposalID, verdict)

	if s.client.Mode() == daemon.ModeOffline {
		return
	}

	// Snapshot known challenge & proposal title on UI thread before spawning async call.
	cachedChallenge, hasChallenge := s.approvalChallenges[proposalID]
	meta, hasMeta := s.cardState.ApprovalMeta(proposalID)
	var proposalTitle string
	for _, prop := range s.proposals {
		if prop.ProposalID == proposalID {
			proposalTitle = prop.Title
			if diffSHA == "" && prop.UnifiedDiff != "" {
				diffSHA = protocol.SHA256Hex([]byte(prop.UnifiedDiff))
			}
			break
		}
	}

	s.runAsync(8*time.Second, func(ctx context.Context) {
		approvalID := proposalID
		resolvedSHA := diffSHA
		nonce := ""

		if hasMeta {
			if meta.ApprovalID != "" {
				approvalID = meta.ApprovalID
			}
			if meta.DiffSHA256 != "" {
				resolvedSHA = meta.DiffSHA256
			}
			if meta.Nonce != "" {
				nonce = meta.Nonce
			}
		}
		if hasChallenge {
			approvalID = cachedChallenge.ApprovalID
			resolvedSHA = cachedChallenge.DiffSHA256
			nonce = cachedChallenge.Nonce
		}

		// If we do not yet have a real daemon approvalId/nonce or full diffSha256,
		// query GET /api/v1/approvals to resolve the authoritative challenge.
		if nonce == "" || resolvedSHA == "" || !strings.HasPrefix(approvalID, "apr-") {
			if records, lErr := s.client.ListApprovals(ctx); lErr == nil {
				s.RunOnUI(func() {
					s.ingestApprovalRecords(records)
				})
				if ch, ok := matchPendingApprovalChallenge(records, proposalID, resolvedSHA, proposalTitle); ok {
					approvalID = ch.ApprovalID
					resolvedSHA = ch.DiffSHA256
					nonce = ch.Nonce
				}
			}
		}

		if resolvedSHA == "" {
			s.RunOnUI(func() {
				s.cardState.SetApprovalVerdict(proposalID, prevVerdict)
				s.statusNote = "Approval error: missing authoritative full-diff sha256 from daemon"
			})
			return
		}

		resp, err := s.client.SubmitApproval(ctx, daemon.ApprovalRequest{
			ApprovalID: approvalID,
			Decision:   decision,
			DiffSHA256: resolvedSHA,
			Nonce:      nonce,
			Approver:   "desktop-operator",
		})
		s.RunOnUI(func() {
			if err != nil {
				s.cardState.SetApprovalVerdict(proposalID, prevVerdict)
				s.statusNote = "Approval error: " + err.Error()
			} else if resp != nil {
				id := approvalID
				if resp.Challenge != nil && resp.Challenge.ApprovalID != "" {
					id = resp.Challenge.ApprovalID
				}
				s.statusNote = fmt.Sprintf("Daemon recorded %s -> %s", id, resp.Status)
			}
		})
	})
}

func matchPendingApprovalChallenge(records []daemon.ApprovalResponse, proposalID, diffSHA, title string) (protocol.ApprovalChallenge, bool) {
	for _, rec := range records {
		if rec.Challenge == nil || (rec.Status != "" && rec.Status != "pending") {
			continue
		}
		ch := *rec.Challenge
		if ch.ApprovalID == proposalID || ch.TaskID == proposalID {
			return ch, true
		}
		if diffSHA != "" && strings.EqualFold(ch.DiffSHA256, diffSHA) {
			return ch, true
		}
		if title != "" && ch.Summary == title {
			return ch, true
		}
	}
	return protocol.ApprovalChallenge{}, false
}

func (s *Studio) handleCardAction(btn protocol.ActionButton) {
	switch btn.ID {
	case "reconnect-daemon":
		s.StartBackgroundConnect()
	case "trigger-rollover":
		s.triggerContextRollover()
	case "inspect-fleet":
		s.showInspector = true
		s.inspectorTab = 2
	default:
		s.statusNote = "Triggered action: " + btn.Label
	}
}

func (s *Studio) handleWidgetAction(artifactID string, payload []byte) {
	payloadCopy := append([]byte(nil), payload...)
	s.RunOnUI(func() {
		s.statusNote = fmt.Sprintf("Widget %s action (%d bytes)", artifactID, len(payloadCopy))
	})
	if s.client.Mode() != daemon.ModeOffline {
		s.runAsync(6*time.Second, func(ctx context.Context) {
			if _, err := s.client.SubmitWidgetAction(ctx, artifactID, "", json.RawMessage(payloadCopy)); err != nil {
				slog.Warn("submit widget action failed", "artifact_id", artifactID, "err", err)
			}
		})
	}
}

func (s *Studio) triggerContextRollover() {
	oldID := s.activeSession().ID
	if s.client.Mode() == daemon.ModeOffline {
		newID := fmt.Sprintf("sess-r%d", len(s.sessions)+1)
		s.ApplyStreamEvent(protocol.DaemonStreamEvent{
			Event:          protocol.EventSessionRollover,
			OldSessionID:   oldID,
			NewSessionID:   newID,
			HandoffSummary: "Compacted working_context.md and reset KV prompt prefix cleanly.",
		})
		return
	}
	s.runAsync(10*time.Second, func(ctx context.Context) {
		res, err := s.client.TriggerRollover(ctx, oldID)
		s.RunOnUI(func() {
			if err != nil {
				s.statusNote = "Rollover failed: " + err.Error()
				return
			}
			if res != nil {
				s.ApplyStreamEvent(protocol.DaemonStreamEvent{
					Event:          protocol.EventSessionRollover,
					OldSessionID:   res.OldSessionID,
					NewSessionID:   res.NewSessionID,
					HandoffSummary: res.HandoffSummary,
				})
			}
		})
	})
}

func (s *Studio) selectFleetTarget(tgt daemon.Target) {
	s.selectedTarget = tgt.ID
	s.cancelSSE()
	switch tgt.Mode {
	case daemon.ModeUDS:
		s.StartBackgroundConnect()
	case daemon.ModeHTTP:
		s.client.UseHTTP(tgt.Address, daemon.ModeHTTP, "")
		s.reconnecting = false
		s.connBanner = "Targeting local HTTP+SSE " + tgt.Address
		s.statusNote = "Switched to " + tgt.Address
		s.startSSELoop(false)
	case daemon.ModeRelay:
		s.relayURL = tgt.Address
		s.showInspector = true
		s.inspectorTab = 2
		s.connectRelay()
	}
}

func (s *Studio) connectRelay() {
	s.cancelSSE()
	url := strings.TrimSpace(s.relayURL)
	if url == "" {
		url = s.spec.DefaultRelayOrigin
	}
	s.client.UseHTTP(url, daemon.ModeRelay, s.relayToken)
	s.reconnecting = false
	s.connBanner = "Connected to A2A Relay " + url
	s.statusNote = "Relay target set: " + url
	s.fetchActiveAgentCard()
}

func (s *Studio) fetchActiveAgentCard() {
	endpoint := strings.TrimSpace(s.relayURL)
	if s.client.Mode() != daemon.ModeRelay {
		endpoint = ""
	}
	s.runAsync(6*time.Second, func(ctx context.Context) {
		card, err := s.client.FetchAgentCard(ctx, endpoint)
		s.RunOnUI(func() {
			if err != nil {
				s.statusNote = "AgentCard fetch: " + err.Error()
				return
			}
			s.activeAgentCard = card
			s.statusNote = "Loaded AgentCard: " + card.Name
		})
	})
}

func (s *Studio) dispatchA2ATask() {
	prompt := strings.TrimSpace(s.a2aPrompt)
	if prompt == "" {
		s.statusNote = "Enter a task prompt before dispatching A2A"
		return
	}
	target := s.a2aTarget
	s.a2aPrompt = ""

	mode := s.client.Mode()
	if mode == daemon.ModeOffline {
		tk := &protocol.Task{
			ID: fmt.Sprintf("a2a-%s-%d", target, len(s.a2aTasks)+1),
			Status: protocol.TaskStatus{
				State: protocol.TaskStateSubmitted,
			},
		}
		s.a2aTasks = append(s.a2aTasks, tk)
		s.statusNote = fmt.Sprintf("Queued offline A2A task %s -> %s", tk.ID, target)
		return
	}

	endpoint := ""
	targetParam := ""
	switch mode {
	case daemon.ModeRelay:
		endpoint = s.relayURL
		targetParam = target
	case daemon.ModeHTTP:
		endpoint = "http://" + s.spec.HTTPBindAddr
	case daemon.ModeUDS:
		// Keep endpoint empty so SendA2AMessage dials the UDS base URL + "/a2a".
	}
	s.runAsync(15*time.Second, func(ctx context.Context) {
		tk, err := s.client.SendA2AMessage(ctx, endpoint, targetParam, prompt, []string{protocol.ExtGenUIV1, protocol.ExtGuardedApproval})
		s.RunOnUI(func() {
			if err != nil {
				s.statusNote = "A2A dispatch failed: " + err.Error()
				return
			}
			s.a2aTasks = append(s.a2aTasks, tk)
			s.statusNote = fmt.Sprintf("A2A task %s -> %s", tk.ID, tk.Status.State)
		})
	})
}

func (s *Studio) checkUpdates() {
	if !mygo.Updater.Enabled() {
		s.statusNote = fmt.Sprintf("Updater channel=%s prefix=%s (enabled in signed builds)", s.spec.Channel, s.spec.UpdateTagPrefix)
		return
	}
	mygoupdater.CheckForUpdates()
	s.statusNote = "Checking updates for " + s.spec.UpdateTagPrefix + "*"
}

func (s *Studio) refreshRollbackStatus() {
	s.rollback = updater.InspectRollbackStatus(s.spec)
	s.statusNote = "Refreshed rollback status"
}

func (s *Studio) toggleTerminal() {
	if s.term != nil {
		_ = s.term.Close()
		s.term = nil
		s.termStatus = "Terminal closed."
		return
	}
	if err := terminal.Load(); err != nil {
		s.termStatus = "Ghostty VT unavailable in this environment: " + err.Error()
		return
	}
	term, err := terminal.New(terminal.Options{
		Env: []string{
			channel.EnvChannel + "=" + string(s.spec.Channel),
			channel.EnvProfileDir + "=" + s.spec.ProfileDir,
		},
	})
	if err != nil {
		s.termStatus = "Terminal spawn failed: " + err.Error()
		return
	}
	s.term = term
	s.termStatus = fmt.Sprintf("Ghostty VT active (%s channel env injected)", s.spec.Channel)
}

func (s *Studio) aggregateRevertRate() float64 {
	if len(s.proposals) == 0 {
		return 0
	}
	var sum float64
	for _, p := range s.proposals {
		sum += p.RevertRate
	}
	return sum / float64(len(s.proposals))
}
