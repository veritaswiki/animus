// Package uiapp implements the MyGo v0.9.1 native GPU workbench for Animus:
// de-cluttered left rail, editorial reading canvas with paced streaming and
// 3-layer thinking/tool progressive disclosure, unified composer dock,
// restrained Settings modal, global Cmd+K palette, and 4-panel Context Studio.
package uiapp

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"sync"
	"sync/atomic"
	"time"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/markdown"

	"github.com/veritaswiki/animus/desktop/internal/channel"
	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
	"github.com/veritaswiki/animus/desktop/internal/updater"
	"github.com/veritaswiki/animus/desktop/internal/widget"
)

// Right Context Studio 4-panel indices (single source of truth).
const (
	InspectorTabPulse     = 0
	InspectorTabChanges   = 1
	InspectorTabField     = 2
	InspectorTabApprovals = 3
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

	// Preferences, i18n & layout state
	prefs         protocol.UiPreferences
	themeMode     ThemeMode
	lastUILocale  string
	leftWidth     float32
	centerWidth   float32
	showInspector bool
	inspectorTab  int

	// Overlays, drawers & disclosure toggles
	settingsOpen          bool
	settingsSection       string
	settingsSearch        string
	settingsAdvancedOpen  bool
	cmdPaletteOpen        bool
	cmdPaletteQuery       string
	cmdPaletteSelected    int
	composerTargetOpen    bool
	showTerminalDrawer    bool
	previewArtifactItemID string
	railFilter            string
	showRawMeter          bool
	showEncryptionDetails bool
	showMemorySlots       bool
	expandedStepIDs       map[string]bool
	selectedToolStep      *SelectedToolStep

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
	currentRenderLocale   i18n.Locale
	cardState             *CardRenderState
	draft                 string
	streaming             bool
	notice                *statusNotice

	// Multi-host multi-ACP Agent Mesh state
	meshLocalHostID       string
	meshHosts             []protocol.MeshHostSummary
	meshConnected         bool
	meshTargetLocked      bool
	expandedMeshHostID    string
	selectedMeshHostID    string
	selectedMeshAgentID   string
	selectedMeshProvider  protocol.AcpProviderKind
	selectedMeshAction    protocol.MeshControlAction
	lastDispatchLatencyMs uint64

	// AI Cognitive Memory Fabric state
	memoryFrame     *protocol.AiMemoryFrame
	memoryGraph     *protocol.MemoryGraphResponse
	lastDecayReport *protocol.MemoryDecayReport

	// Delivery & Self-PR state
	selfImproveRuns   []protocol.SelfPrRun
	selectedSelfPrIdx int
	lastHotReload     *protocol.HotReloadReport
	selfPrVerdicts    map[string]string

	// Multi-active NOEMA field & zero-downtime upgrade state
	noemaTopology *protocol.NoemaTopologyResponse
	noemaLive     bool
	noemaBusy     bool
	noemaSeq      int

	// Live runtime, workspace changes & inline approval state
	liveSanitized           bool
	initialCwd              string
	workspaceChanges        *daemon.WorkspaceChangesResponse
	workspaceChangesLoading bool
	expandedApprovalIDs     map[string]bool
	tickSeq                 uint64

	// Approval queue & updater state
	proposals          []protocol.EvolutionProposal
	approvalChallenges map[string]protocol.ApprovalChallenge
	selectedProposal   int
	rollback           updater.RollbackStatus

	// Embedded Ghostty VT terminal (or slim placeholder under -tags animus_no_terminal)
	term       terminalBackend
	termStatus string

	// Lifecycle cancellation for root app context, SSE stream, active turn, live ticker & async tasks
	appCtx              context.Context
	appCancel           context.CancelFunc
	closed              atomic.Bool
	headlessMu          sync.Mutex
	sseMu               sync.Mutex
	sseCancel           context.CancelFunc
	turnMu              sync.Mutex
	turnCancel          context.CancelFunc
	turnGen             uint64
	activeTurnSessionID string
	tickerMu            sync.Mutex
	tickerCancel        context.CancelFunc
	sseBackoffBase      time.Duration
	sseBackoffMax       time.Duration
	asyncWg             sync.WaitGroup
}

// NewStudio constructs a Studio hydrated with channel-isolated preferences,
// offline showcase fixtures, and multi-host collaboration defaults.
func NewStudio(spec channel.Spec, version, commit string, client *daemon.Client, host *widget.Host) *Studio {
	if client == nil {
		client = daemon.NewClient(spec)
	}
	if host == nil {
		host = widget.NewHost()
	}
	appCtx, appCancel := context.WithCancel(context.Background())

	prefs, err := daemon.LoadLocalPreferences(spec)
	if err != nil {
		prefs = protocol.DefaultUiPreferences()
	}
	initLocale := i18n.ResolveLocale(i18n.Locale(prefs.Language), "")
	initCwd, _ := os.Getwd()

	s := &Studio{
		spec:                 spec,
		version:              version,
		commit:               commit,
		client:               client,
		widgetHost:           host,
		prefs:                prefs,
		themeMode:            themeModeFromPref(prefs.Theme),
		leftWidth:            252,
		centerWidth:          640,
		showInspector:        prefs.InspectorVisible,
		inspectorTab:         InspectorTabPulse,
		settingsSection:      settingsSecAppearance,
		expandedStepIDs:      map[string]bool{},
		expandedApprovalIDs:  map[string]bool{},
		initialCwd:           initCwd,
		connBanner:           i18n.T(initLocale, "notice.conn_offline_init", string(spec.Channel)),
		relayURL:             spec.DefaultRelayOrigin,
		fleetTargets:         defaultFleetTargets(spec),
		selectedTarget:       "local-uds",
		fleetPeerIDs:         []string{"dev-ctyun", "stable-macbook", "relay-hub"},
		a2aTarget:            "dev-ctyun",
		selectedMeshProvider: protocol.AcpProviderAntigravity,
		selectedMeshAction:   protocol.MeshActionPrompt,
		currentRenderLocale:  initLocale,
		cardState:            NewCardRenderState(),
		approvalChallenges:   map[string]protocol.ApprovalChallenge{},
		selfPrVerdicts:       map[string]string{},
		rollback:             updater.InspectRollbackStatus(spec),
		appCtx:               appCtx,
		appCancel:            appCancel,
		sseBackoffBase:       1 * time.Second,
		sseBackoffMax:        30 * time.Second,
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
				RenderCardSchema(c, fenceKey, s.currentRenderLocale, &inlineCard, s.cardState, s.submitApproval, s.handleCardAction)
			},
		},
	}

	s.seedShowcaseSession()
	return s
}

// AttachWindow binds the live *mygo.Window, syncs theme source, and promotes pre-seeded
// Tier 2 widgets into live Untrusted WebViews.
func (s *Studio) AttachWindow(win *mygo.Window) {
	s.win.Store(win)
	s.widgetHost.AttachWindow(win)
	SyncNativeThemeSource(s.themeMode)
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

// RunOnUISync marshals fn onto the main UI thread and waits until it finishes (or ctx/appCtx cancels).
func (s *Studio) RunOnUISync(ctx context.Context, fn func()) bool {
	if s.closed.Load() {
		return false
	}
	if win := s.win.Load(); win != nil {
		done := make(chan struct{})
		win.Update(func() {
			defer close(done)
			if !s.closed.Load() {
				fn()
			}
		})
		select {
		case <-done:
			return true
		case <-ctx.Done():
			return false
		case <-s.appCtx.Done():
			return false
		}
	}
	s.headlessMu.Lock()
	defer s.headlessMu.Unlock()
	if s.closed.Load() {
		return false
	}
	fn()
	return true
}

// Close releases active SSE loops, live ticker, in-flight turns, Ghostty terminals, and embedded WebViews.
func (s *Studio) Close() {
	s.closed.Store(true)
	s.win.Store(nil)
	s.stopLiveTicker()
	s.cancelActiveTurnRequest()
	s.cancelSSE()
	if s.appCancel != nil {
		s.appCancel()
	}
	waitDone := make(chan struct{})
	go func() {
		s.asyncWg.Wait()
		close(waitDone)
	}()
	select {
	case <-waitDone:
	case <-time.After(2 * time.Second):
	}
	s.term.close()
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

	loc := s.localeFor(c)
	s.currentRenderLocale = loc
	t := ApplyChannelTheme(c, s.themeMode, s.spec)

	// Global keyboard shortcuts (Cmd on macOS + Ctrl on Linux/Windows).
	s.registerWindowShortcuts(c)

	ui.Column(c.Key("studio-root")).Fill().Background(t.Background).Children(func() {
		s.renderTitleBar(c, loc)

		// Main workspace: De-Cluttered Left Rail | Editorial Main Canvas | Collapsible 4-Panel Context Studio
		ui.Split(c.Key("split-left"), &s.leftWidth, func() {
			s.renderLeftRail(c, loc)
		}, func() {
			if s.showInspector || s.previewArtifactItemID != "" {
				ui.Split(c.Key("split-right"), &s.centerWidth, func() {
					s.renderCenterCanvas(c, loc)
				}, func() {
					s.renderInspector(c, loc)
				}).Fill()
			} else {
				s.renderCenterCanvas(c, loc)
			}
		}).Grow(1).FillWidth()

		if s.settingsOpen {
			s.renderSettingsModal(c, loc)
		}
		if s.cmdPaletteOpen {
			s.renderCommandPaletteModal(c, loc)
		}
	})
}

func (s *Studio) registerWindowShortcuts(c *ui.Context) {
	for _, mod := range []ui.Modifiers{ui.Super, ui.Ctrl} {
		m := mod
		c.OnWindowShortcut(m, ui.KeyComma, func() {
			s.toggleSettingsModal()
		})
		c.OnWindowShortcut(m, ui.KeyK, func() {
			s.toggleCommandPalette()
		})
		c.OnWindowShortcut(m|ui.Shift, ui.KeyBackslash, func() {
			s.toggleInspectorVisible()
		})
	}
	c.OnWindowShortcut(0, ui.KeyEscape, func() {
		if s.cmdPaletteOpen {
			s.cmdPaletteOpen = false
			return
		}
		if s.settingsOpen {
			s.settingsOpen = false
			return
		}
		if s.composerTargetOpen {
			s.composerTargetOpen = false
			return
		}
		if s.previewArtifactItemID != "" {
			s.previewArtifactItemID = ""
			return
		}
		if s.hasActiveTurn() {
			s.stopActiveTurn()
		}
	})
}
