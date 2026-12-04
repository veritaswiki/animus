package uiapp

import (
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
	"github.com/veritaswiki/animus/desktop/internal/widget"
)

// TimelineItemKind discriminates items rendered in the center conversation & GenUI canvas.
type TimelineItemKind int

const (
	TimelineMarkdown TimelineItemKind = iota
	TimelineCard
	TimelineWidget
)

// TimelineItem represents one entry inside the center conversation & Generative UI list.
type TimelineItem struct {
	ID           string
	Kind         TimelineItemKind
	TurnID       string
	Author       string
	IsUser       bool
	IsSystem     bool
	Timestamp    string
	Markdown     string
	Done         bool
	StartedAt    time.Time
	EndedAt      time.Time
	PhaseLabel   string
	ErrorMessage string
	RetryPrompt  string
	Interrupted  bool
	Thinking     *ThinkingBlock
	ToolGroups   []*ToolActivityGroupState
	ArtifactRef  *protocol.UiArtifactRef
	Card         *protocol.CardSchema
	WidgetEntry  *widget.Entry
}

// SessionRecord is the single authoritative owner for one conversation session,
// including its stable UI key, GenUiMode, timeline items, and per-session ContextMeter.
type SessionRecord struct {
	Key        string // Immutable UI key (prevents MyGo key jumps when remote daemon assigns session_id)
	ID         string
	Synced     bool
	Title      string
	AutoTitled bool
	HostLabel  string
	Provider   protocol.AcpProviderKind
	Cwd        string
	Branch     string
	UpdatedAt  string
	Status     string // "idle" | "running" | "awaiting_approval" | "completed" | "error"
	GenUiMode  protocol.GenUiMode
	Meter      protocol.ContextMeter
	Items      []*TimelineItem
}

// StateSnapshot provides a concurrency-safe read-only summary of Studio state.
type StateSnapshot struct {
	ConnMode             daemon.TransportMode
	Reconnecting         bool
	SelectedTarget       string
	SelectedMeshHostID   string
	SelectedMeshAgentID  string
	SelectedMeshProvider protocol.AcpProviderKind
	MeshAction           protocol.MeshControlAction
	MeshConnected        bool
	NoemaEpoch           uint64
	NoemaActiveLoci      int
	NoemaPrimeID         string
	NoemaLive            bool
	ActiveSessionID      string
	StatusMessage        string
	NoticeLevel          Tone
	Streaming            bool
	Closed               bool
	Preferences          protocol.UiPreferences
	SettingsOpen         bool
	CommandPaletteOpen   bool
	InspectorVisible     bool
	InspectorTab         int
}

// ConnectionMode returns the single canonical transport mode owned by daemon.Client.
func (s *Studio) ConnectionMode() daemon.TransportMode {
	return s.client.Mode()
}

// localeFor resolves the active display locale during View() frames using c.Locale() hint.
func (s *Studio) localeFor(c *ui.Context) i18n.Locale {
	hint := ""
	if c != nil {
		hint = c.Locale()
		if hint != "" {
			s.lastUILocale = hint
		}
	}
	return i18n.ResolveLocale(i18n.Locale(s.prefs.Language), hint)
}

// activeLocale resolves the active display locale outside View() (e.g. action notices).
func (s *Studio) activeLocale() i18n.Locale {
	return i18n.ResolveLocale(i18n.Locale(s.prefs.Language), s.lastUILocale)
}

// Snapshot captures a thread-safe point-in-time summary of Studio state.
func (s *Studio) Snapshot() StateSnapshot {
	mode := s.client.Mode()
	closed := s.closed.Load()
	if s.win.Load() == nil {
		s.headlessMu.Lock()
		defer s.headlessMu.Unlock()
	}
	snap := StateSnapshot{
		ConnMode:             mode,
		Reconnecting:         s.reconnecting,
		SelectedTarget:       s.selectedTarget,
		SelectedMeshHostID:   s.selectedMeshHostID,
		SelectedMeshAgentID:  s.selectedMeshAgentID,
		SelectedMeshProvider: s.selectedMeshProvider,
		MeshAction:           s.selectedMeshAction,
		MeshConnected:        s.meshConnected,
		NoemaActiveLoci:      s.noemaActiveLocusCount(),
		NoemaLive:            s.noemaLive,
		Streaming:            s.streaming,
		Closed:               closed,
		Preferences:          s.prefs,
		SettingsOpen:         s.settingsOpen,
		CommandPaletteOpen:   s.cmdPaletteOpen,
		InspectorVisible:     s.showInspector,
		InspectorTab:         s.inspectorTab,
	}
	if s.noemaTopology != nil {
		snap.NoemaEpoch = s.noemaTopology.CurrentFencingEpoch
		snap.NoemaPrimeID = s.noemaTopology.PrimeLocusID
	}
	if len(s.sessions) > 0 && s.activeSessIdx >= 0 && s.activeSessIdx < len(s.sessions) {
		snap.ActiveSessionID = s.sessions[s.activeSessIdx].ID
	}
	if s.notice != nil {
		snap.StatusMessage = s.notice.Message
		snap.NoticeLevel = s.notice.Level
	}
	return snap
}

func (s *Studio) activeSession() *SessionRecord {
	if len(s.sessions) == 0 {
		s.sessions = []*SessionRecord{newSessionRecord("sess-1", i18n.T(s.activeLocale(), "rail.session_default"), protocol.GenUiModeStrict)}
		s.activeSessIdx = 0
	}
	if s.activeSessIdx < 0 || s.activeSessIdx >= len(s.sessions) {
		s.activeSessIdx = 0
	}
	return s.sessions[s.activeSessIdx]
}

// activeMeter returns the authoritative ContextMeter for the currently selected session.
func (s *Studio) activeMeter() *protocol.ContextMeter {
	return &s.activeSession().Meter
}

func newSessionRecord(id, title string, mode protocol.GenUiMode) *SessionRecord {
	if mode == "" {
		mode = protocol.GenUiModeStrict
	}
	return &SessionRecord{
		Key:       id,
		ID:        id,
		Title:     title,
		Branch:    "main",
		UpdatedAt: time.Now().Format("15:04"),
		Status:    "idle",
		GenUiMode: mode,
		Meter: protocol.ContextMeter{
			SessionID:           id,
			ContextWindowTokens: 1_000_000,
		},
	}
}

func (s *Studio) findSessionByID(id string) *SessionRecord {
	for _, sess := range s.sessions {
		if sess.ID == id {
			return sess
		}
	}
	return nil
}

func (s *Studio) findOrCreateSession(id string, mode protocol.GenUiMode) *SessionRecord {
	for i, sess := range s.sessions {
		if sess.ID == id {
			s.activeSessIdx = i
			if mode != "" {
				sess.GenUiMode = mode
			}
			return sess
		}
	}
	if mode == "" {
		mode = protocol.GenUiModeStrict
	}
	sess := newSessionRecord(id, "Session "+id, mode)
	sess.HostLabel = s.selectedMeshHostID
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
		last.EndedAt = time.Now()
		last.PhaseLabel = ""
	}
	if last.Thinking != nil && last.Thinking.Active {
		last.Thinking.Active = false
		if last.Thinking.DurationMs == 0 {
			last.Thinking.DurationMs = last.Thinking.ElapsedMs
		}
	}
	if sess.Status == "running" {
		sess.Status = "completed"
	}
}

func (s *Studio) syncSelectedTargetForMode(mode daemon.TransportMode) {
	switch mode {
	case daemon.ModeUDS:
		s.selectedTarget = "local-uds"
	case daemon.ModeHTTP:
		s.selectedTarget = "local-http"
	case daemon.ModeRelay:
		s.selectedTarget = "relay-app"
	}
}

func (s *Studio) setNotice(level Tone, msg string) {
	s.notice = &statusNotice{Level: level, Message: msg}
}

func (s *Studio) setRetryNotice(level Tone, msg, retryLabel string, onRetry func()) {
	s.notice = &statusNotice{
		Level:      level,
		Message:    msg,
		RetryLabel: retryLabel,
		OnRetry:    onRetry,
	}
}

func (s *Studio) clearNotice() {
	s.notice = nil
}

func (s *Studio) ingestApprovalRecords(records []daemon.ApprovalResponse) {
	s.upsertPendingApprovalsFromDaemon(records)
}

func (s *Studio) pendingApprovalCount() int {
	count := 0
	for _, prop := range s.proposals {
		v := s.cardState.ApprovalVerdict(prop.ProposalID)
		if v != "approved" && v != "rejected" && prop.Lane != protocol.ApprovalLaneClosed {
			count++
		}
	}
	return count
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

func (s *Studio) findTimelineItemByID(id string) *TimelineItem {
	if id == "" {
		return nil
	}
	for _, item := range s.activeSession().Items {
		if item.ID == id {
			return item
		}
	}
	return nil
}

func genUiModeToIndex(mode protocol.GenUiMode) int {
	switch mode {
	case protocol.GenUiModeCompact:
		return 1
	case protocol.GenUiModePlain:
		return 2
	default:
		return 0
	}
}

func indexToGenUiMode(idx int) protocol.GenUiMode {
	switch idx {
	case 1:
		return protocol.GenUiModeCompact
	case 2:
		return protocol.GenUiModePlain
	default:
		return protocol.GenUiModeStrict
	}
}

func localizedGenUiMode(loc i18n.Locale, mode protocol.GenUiMode) string {
	switch mode {
	case protocol.GenUiModeCompact:
		return i18n.T(loc, "settings.density_compact")
	case protocol.GenUiModePlain:
		return i18n.T(loc, "settings.density_plain")
	default:
		return i18n.T(loc, "settings.density_strict")
	}
}

func shortDigest(sha string) string {
	if len(sha) > 12 {
		return sha[:12]
	}
	if sha == "" {
		return "pending"
	}
	return sha
}

func nextSessionSeqID(prefix string, count int) string {
	return fmt.Sprintf("%s-%d", prefix, count+1)
}

// --- Multi-Host Mesh, Memory & Self-PR State Helpers ---

func (s *Studio) meshTotals() (onlineHosts, totalAgents int) {
	for _, h := range s.meshHosts {
		if h.Online {
			onlineHosts++
		}
		totalAgents += len(h.Agents)
	}
	return onlineHosts, totalAgents
}

func (s *Studio) activeMeshHost() *protocol.MeshHostSummary {
	for i := range s.meshHosts {
		if s.meshHosts[i].HostID == s.selectedMeshHostID {
			return &s.meshHosts[i]
		}
	}
	if len(s.meshHosts) > 0 {
		return &s.meshHosts[0]
	}
	return nil
}

func (s *Studio) activeMeshAgent() *protocol.MeshAgentDescriptor {
	host := s.activeMeshHost()
	if host == nil {
		return nil
	}
	for i := range host.Agents {
		if host.Agents[i].AgentID == s.selectedMeshAgentID {
			return &host.Agents[i]
		}
	}
	for i := range host.Agents {
		if host.Agents[i].Provider == s.selectedMeshProvider {
			return &host.Agents[i]
		}
	}
	if len(host.Agents) > 0 {
		return &host.Agents[0]
	}
	return nil
}

func (s *Studio) selectMeshHost(hostID string) {
	for i := range s.meshHosts {
		h := &s.meshHosts[i]
		if h.HostID != hostID {
			continue
		}
		s.expandedMeshHostID = h.HostID
		s.selectedMeshHostID = h.HostID
		s.meshTargetLocked = true
		found := false
		for _, a := range h.Agents {
			if a.AgentID == s.selectedMeshAgentID {
				s.selectedMeshProvider = a.Provider
				found = true
				break
			}
		}
		if !found && len(h.Agents) > 0 {
			pick := h.Agents[0]
			for _, a := range h.Agents {
				if a.Available && a.Status == protocol.MeshAgentReady {
					pick = a
					break
				}
			}
			s.selectedMeshAgentID = pick.AgentID
			s.selectedMeshProvider = pick.Provider
		}
		return
	}
}

func (s *Studio) selectMeshAgent(hostID string, agent protocol.MeshAgentDescriptor) {
	s.expandedMeshHostID = hostID
	s.selectedMeshHostID = hostID
	s.selectedMeshAgentID = agent.AgentID
	s.selectedMeshProvider = agent.Provider
	isRemote := s.meshLocalHostID != "" && hostID != "" && hostID != s.meshLocalHostID && !strings.EqualFold(hostID, "local")
	if isRemote || s.client.Mode() == daemon.ModeOffline {
		s.meshTargetLocked = true
	} else {
		s.meshTargetLocked = false
	}
	if sess := s.activeSession(); sess != nil {
		sess.Provider = agent.Provider
	}
	s.setNotice(ToneInfo, i18n.T(s.activeLocale(), "notice.target_locked", hostID, agent.Provider.DisplayLabel()))
}

func pickPreferredHostAgent(
	agents []protocol.MeshAgentDescriptor,
	currentAgentID string,
	currentProvider protocol.AcpProviderKind,
) (protocol.MeshAgentDescriptor, bool) {
	if len(agents) == 0 {
		return protocol.MeshAgentDescriptor{}, false
	}
	// 1. Keep currently selected agent if it is available and Ready.
	for _, a := range agents {
		if a.AgentID == currentAgentID && a.Available && a.Status == protocol.MeshAgentReady {
			return a, true
		}
	}
	// 2. Keep currently selected provider if it is available and Ready.
	for _, a := range agents {
		if a.Provider == currentProvider && a.Available && a.Status == protocol.MeshAgentReady {
			return a, true
		}
	}
	// 3. Auto-switch to the first available Ready agent (e.g. Pi or Codex when Antigravity is degraded).
	for _, a := range agents {
		if a.Available && a.Status == protocol.MeshAgentReady {
			return a, true
		}
	}
	// 4. Fallback: preserve matching ID/provider or pick the first agent.
	for _, a := range agents {
		if a.AgentID == currentAgentID {
			return a, true
		}
	}
	return agents[0], true
}

func (s *Studio) applyMeshHostsResponse(resp *protocol.MeshHostsResponse) {
	if resp == nil {
		return
	}
	s.meshLocalHostID = resp.LocalHostID
	s.meshHosts = append([]protocol.MeshHostSummary(nil), resp.Hosts...)
	if len(s.meshHosts) == 0 {
		return
	}
	var pickHost *protocol.MeshHostSummary
	for i := range s.meshHosts {
		if s.meshHosts[i].HostID == s.selectedMeshHostID {
			pickHost = &s.meshHosts[i]
			break
		}
	}
	if pickHost == nil {
		pickHost = &s.meshHosts[0]
		for i := range s.meshHosts {
			if s.meshHosts[i].HostID == resp.LocalHostID {
				pickHost = &s.meshHosts[i]
				break
			}
		}
		s.selectedMeshHostID = pickHost.HostID
	}
	if s.expandedMeshHostID == "" {
		s.expandedMeshHostID = pickHost.HostID
	}
	if ag, ok := pickPreferredHostAgent(pickHost.Agents, s.selectedMeshAgentID, s.selectedMeshProvider); ok {
		s.selectedMeshAgentID = ag.AgentID
		s.selectedMeshProvider = ag.Provider
	}
}

func (s *Studio) applyHostAgentsResponse(resp *protocol.MeshAgentsResponse) {
	if resp == nil {
		return
	}
	for i := range s.meshHosts {
		if s.meshHosts[i].HostID == resp.HostID {
			s.meshHosts[i].Agents = append([]protocol.MeshAgentDescriptor(nil), resp.Agents...)
			if s.selectedMeshHostID == resp.HostID {
				if ag, ok := pickPreferredHostAgent(resp.Agents, s.selectedMeshAgentID, s.selectedMeshProvider); ok {
					s.selectedMeshAgentID = ag.AgentID
					s.selectedMeshProvider = ag.Provider
				}
			}
			return
		}
	}
}

func (s *Studio) applyMeshDispatchResponse(action protocol.MeshControlAction, resp *protocol.MeshDispatchResponse) {
	if resp == nil {
		return
	}
	loc := s.activeLocale()
	s.streaming = false
	s.lastDispatchLatencyMs = resp.LatencyMs
	nowLabel := time.Now().Format("15:04")

	sess := s.activeSession()
	if action == protocol.MeshActionFork && resp.SessionID != "" && resp.SessionID != sess.ID {
		sess = s.findOrCreateSession(resp.SessionID, sess.GenUiMode)
		sess.Title = i18n.T(loc, "rail.session_fork_title", resp.HostID, resp.Provider.DisplayLabel())
		sess.HostLabel = resp.HostID
	} else if resp.SessionID != "" && strings.HasPrefix(sess.ID, "sess-") && !strings.HasPrefix(resp.SessionID, "sess-welcome") {
		sess.ID = resp.SessionID
		sess.Meter.SessionID = resp.SessionID
	}
	sess.UpdatedAt = nowLabel
	sess.Status = "completed"

	author := fmt.Sprintf("%s · %s", resp.HostID, resp.Provider.DisplayLabel())
	activeItem := s.activeTurnItem(sess)
	if resp.Reply != nil && strings.TrimSpace(*resp.Reply) != "" {
		if activeItem != nil {
			activeItem.Author = author
			activeItem.Markdown = *resp.Reply
			activeItem.Done = true
			activeItem.EndedAt = time.Now()
			activeItem.PhaseLabel = ""
		} else {
			sess.Items = append(sess.Items, &TimelineItem{
				ID:        fmt.Sprintf("mesh-reply-%s-%d", resp.DispatchID, len(sess.Items)),
				Kind:      TimelineMarkdown,
				Author:    author,
				Timestamp: nowLabel,
				Markdown:  *resp.Reply,
				Done:      true,
			})
		}
	} else if activeItem != nil {
		if len(resp.GenUiCards) > 0 && strings.TrimSpace(activeItem.Markdown) == "" && len(activeItem.ToolGroups) == 0 && activeItem.Thinking == nil && (resp.Error == nil || strings.TrimSpace(*resp.Error) == "") {
			// Drop empty placeholder when reply arrived purely as a GenUI card.
			if len(sess.Items) > 0 && sess.Items[len(sess.Items)-1] == activeItem {
				sess.Items = sess.Items[:len(sess.Items)-1]
			}
		} else {
			activeItem.Done = true
			activeItem.EndedAt = time.Now()
			activeItem.PhaseLabel = ""
		}
	}
	for i := range resp.GenUiCards {
		cardCopy := resp.GenUiCards[i]
		sess.Items = append(sess.Items, &TimelineItem{
			ID:        fmt.Sprintf("mesh-card-%s-%d-%d", resp.DispatchID, i, len(sess.Items)),
			Kind:      TimelineCard,
			Author:    author,
			Timestamp: nowLabel,
			Card:      &cardCopy,
			Done:      true,
		})
	}
	if resp.Error != nil && strings.TrimSpace(*resp.Error) != "" {
		sess.Status = "error"
		if activeItem != nil {
			activeItem.ErrorMessage = *resp.Error
		}
		s.setNotice(ToneDanger, i18n.T(loc, "notice.mesh_failed", string(action), *resp.Error))
		s.maybeStopLiveTicker()
		return
	}
	s.setNotice(ToneSuccess, i18n.T(loc, "notice.mesh_done", string(action), resp.HostID, resp.LatencyMs))
	s.maybeStopLiveTicker()
}

func (s *Studio) sortedCausalEdges(limit int) []protocol.CausalMemoryEdge {
	if s.memoryGraph == nil || len(s.memoryGraph.Edges) == 0 {
		return nil
	}
	edges := append([]protocol.CausalMemoryEdge(nil), s.memoryGraph.Edges...)
	sort.SliceStable(edges, func(i, j int) bool {
		if edges[i].UtilityScore != edges[j].UtilityScore {
			return edges[i].UtilityScore > edges[j].UtilityScore
		}
		return edges[i].PreventedFailures > edges[j].PreventedFailures
	})
	if limit > 0 && len(edges) > limit {
		edges = edges[:limit]
	}
	return edges
}

func (s *Studio) selectedSelfPrRun() *protocol.SelfPrRun {
	if len(s.selfImproveRuns) == 0 {
		return nil
	}
	if s.selectedSelfPrIdx < 0 || s.selectedSelfPrIdx >= len(s.selfImproveRuns) {
		s.selectedSelfPrIdx = 0
	}
	return &s.selfImproveRuns[s.selectedSelfPrIdx]
}

// --- Multi-Active NOEMA Field & Living Mitosis State Helpers ---

func (s *Studio) noemaActiveLocusCount() int {
	if s.noemaTopology == nil {
		return 0
	}
	active := 0
	for _, loc := range s.noemaTopology.Loci {
		if loc.Role.IsActive() {
			active++
		}
	}
	if active == 0 && s.noemaTopology.TotalParallelLoci > 0 {
		return s.noemaTopology.TotalParallelLoci
	}
	return active
}

func (s *Studio) noemaLatestMitosisRun() *protocol.MitosisUpgradeRun {
	if s.noemaTopology == nil || len(s.noemaTopology.MitosisRuns) == 0 {
		return nil
	}
	return &s.noemaTopology.MitosisRuns[0]
}

func (s *Studio) applyNoemaTopology(resp *protocol.NoemaTopologyResponse) {
	if resp == nil {
		return
	}
	cp := *resp
	cp.Loci = append([]protocol.NoemaLocusDescriptor(nil), resp.Loci...)
	cp.MitosisRuns = append([]protocol.MitosisUpgradeRun(nil), resp.MitosisRuns...)
	if resp.ActiveLease != nil {
		leaseCopy := *resp.ActiveLease
		cp.ActiveLease = &leaseCopy
	}
	s.noemaTopology = &cp
}

func (s *Studio) orderedNoemaLoci() []protocol.NoemaLocusDescriptor {
	if s.noemaTopology == nil || len(s.noemaTopology.Loci) == 0 {
		return nil
	}
	loci := append([]protocol.NoemaLocusDescriptor(nil), s.noemaTopology.Loci...)
	roleRank := func(r protocol.LocusRole) int {
		switch r {
		case protocol.LocusRolePrime:
			return 0
		case protocol.LocusRoleActingPrime:
			return 1
		case protocol.LocusRoleShadow:
			return 2
		case protocol.LocusRoleStandby:
			return 3
		case protocol.LocusRoleFork:
			return 4
		case protocol.LocusRoleDraining:
			return 5
		default:
			return 6
		}
	}
	sort.SliceStable(loci, func(i, j int) bool {
		ri, rj := roleRank(loci[i].Role), roleRank(loci[j].Role)
		if ri != rj {
			return ri < rj
		}
		if loci[i].LineageDepth != loci[j].LineageDepth {
			return loci[i].LineageDepth < loci[j].LineageDepth
		}
		return loci[i].LocusID < loci[j].LocusID
	})
	return loci
}
