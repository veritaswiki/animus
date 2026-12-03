package uiapp

import (
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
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

// SessionRecord is the single authoritative owner for one conversation session,
// including its stable UI key, GenUiMode, timeline items, and per-session ContextMeter.
type SessionRecord struct {
	Key       string // Immutable UI key (prevents MyGo key jumps when remote daemon assigns session_id)
	ID        string
	Title     string
	GenUiMode protocol.GenUiMode
	Meter     protocol.ContextMeter
	Items     []*TimelineItem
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
}

// ConnectionMode returns the single canonical transport mode owned by daemon.Client.
func (s *Studio) ConnectionMode() daemon.TransportMode {
	return s.client.Mode()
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
		s.sessions = []*SessionRecord{newSessionRecord("sess-1", "New Session", protocol.GenUiModeStrict)}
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

func (s *Studio) statusMessage() string {
	if s.notice == nil {
		return ""
	}
	return s.notice.Message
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

func shortDigest(sha string) string {
	if len(sha) > 12 {
		return sha[:12]
	}
	if sha == "" {
		return "pending-challenge"
	}
	return sha
}

func nextSessionSeqID(prefix string, count int) string {
	return fmt.Sprintf("%s-%d", prefix, count+1)
}

// --- v0.2.0 Mesh, AI Memory & Self-PR State Helpers ---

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
		// Keep currently selected agent if it belongs to this host; otherwise pick best ready agent.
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
	s.meshTargetLocked = true
	s.setNotice(ToneInfo, fmt.Sprintf("Locked Mesh target: %s · %s", hostID, agent.Provider.DisplayLabel()))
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
	// Preserve existing selection when still present in live topology.
	for _, h := range s.meshHosts {
		if h.HostID == s.selectedMeshHostID {
			if s.expandedMeshHostID == "" {
				s.expandedMeshHostID = h.HostID
			}
			return
		}
	}
	// Default to localHostId or first online host.
	pickHost := s.meshHosts[0]
	for _, h := range s.meshHosts {
		if h.HostID == resp.LocalHostID {
			pickHost = h
			break
		}
	}
	s.selectedMeshHostID = pickHost.HostID
	s.expandedMeshHostID = pickHost.HostID
	if len(pickHost.Agents) > 0 {
		s.selectedMeshAgentID = pickHost.Agents[0].AgentID
		s.selectedMeshProvider = pickHost.Agents[0].Provider
	}
}

func (s *Studio) applyHostAgentsResponse(resp *protocol.MeshAgentsResponse) {
	if resp == nil {
		return
	}
	for i := range s.meshHosts {
		if s.meshHosts[i].HostID == resp.HostID {
			s.meshHosts[i].Agents = append([]protocol.MeshAgentDescriptor(nil), resp.Agents...)
			if s.selectedMeshHostID == resp.HostID && len(resp.Agents) > 0 {
				matched := false
				for _, a := range resp.Agents {
					if a.AgentID == s.selectedMeshAgentID {
						matched = true
						break
					}
				}
				if !matched {
					s.selectedMeshAgentID = resp.Agents[0].AgentID
					s.selectedMeshProvider = resp.Agents[0].Provider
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
	s.streaming = false
	s.lastDispatchLatencyMs = resp.LatencyMs
	nowLabel := time.Now().Format("15:04")

	sess := s.activeSession()
	if action == protocol.MeshActionFork && resp.SessionID != "" && resp.SessionID != sess.ID {
		sess = s.findOrCreateSession(resp.SessionID, sess.GenUiMode)
		sess.Title = fmt.Sprintf("Fork · %s (%s)", resp.HostID, resp.Provider.DisplayLabel())
	} else if resp.SessionID != "" && strings.HasPrefix(sess.ID, "sess-") && !strings.HasPrefix(resp.SessionID, "sess-welcome") {
		sess.ID = resp.SessionID
		sess.Meter.SessionID = resp.SessionID
	}

	author := fmt.Sprintf("%s · %s", resp.HostID, resp.Provider.DisplayLabel())
	if resp.Reply != nil && strings.TrimSpace(*resp.Reply) != "" {
		sess.Items = append(sess.Items, &TimelineItem{
			ID:        fmt.Sprintf("mesh-reply-%s-%d", resp.DispatchID, len(sess.Items)),
			Kind:      TimelineMarkdown,
			Author:    author,
			Timestamp: nowLabel,
			Markdown:  *resp.Reply,
			Done:      true,
		})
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
		s.setNotice(ToneDanger, fmt.Sprintf("Mesh %s error (%s): %s", action, resp.HostID, *resp.Error))
		return
	}
	s.setNotice(ToneSuccess, fmt.Sprintf("Mesh %s %s on %s/%s (%dms)", action, resp.Status, resp.HostID, resp.Provider, resp.LatencyMs))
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

// --- v0.3.0 Project NOEMA Field & Living Mitosis State Helpers ---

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

func (s *Studio) noemaStatusSummary() string {
	epoch := uint64(0)
	if s.noemaTopology != nil {
		epoch = s.noemaTopology.CurrentFencingEpoch
	}
	return fmt.Sprintf("NOEMA · Epoch #%d · %d Loci · NSRP E2EE", epoch, s.noemaActiveLocusCount())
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
