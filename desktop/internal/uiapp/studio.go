// Package uiapp implements the MyGo v0.9.1 native GPU Studio interface for Animus:
// three-pane layout, Always-On Tier 1 native CardSchema renderer, Tier 2 embedded
// ui.WebView(Untrusted) sandbox cards, 4-tab inspector, and Ghostty VT terminal.
package uiapp

import (
	"context"
	"encoding/json"
	"fmt"
	"sync"
	"sync/atomic"
	"time"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/plugins/terminal"
	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/markdown"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
	"github.com/veritaswiki/animus/desktop/internal/updater"
	"github.com/veritaswiki/animus/desktop/internal/widget"
)

// Studio owns application lifecycle and coordinates UI state for Animus Desktop.
// Invariants:
//   - NEVER stores ui.Element or *ui.Context in struct fields (enforced by `mygo vet`).
//   - Transport mode lives canonically in client.Mode() (no mirrored connMode copy).
//   - GenUiMode and ContextMeter live canonically on each SessionRecord.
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

	// Connection & fleet state
	reconnecting    bool
	connBanner      string
	opsStatus       *daemon.OpsStatusResponse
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
	chatList              ui.ListState
	mdOpts                markdown.Options
	currentMarkdownItemID string
	cardState             *CardRenderState
	draft                 string
	streaming             bool
	notice                *statusNotice

	// Inspector evolution & updater state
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
// isolated offline showcase fixtures, and A2A fleet defaults.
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
		fleetTargets:       defaultFleetTargets(spec),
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

	s.chatList.FollowEnd = true
	s.chatList.FollowAnimation = &ui.Smooth
	s.chatList.Key = func(i int) any {
		items := s.activeSession().Items
		if i >= 0 && i < len(items) {
			return items[i].ID
		}
		return i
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

// AttachWindow binds the live *mygo.Window and promotes any pre-seeded Tier 2 widgets
// into live Untrusted WebViews while preserving UiTemplate vs HtmlWidget kind.
func (s *Studio) AttachWindow(win *mygo.Window) {
	s.win.Store(win)
	s.widgetHost.AttachWindow(win)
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
