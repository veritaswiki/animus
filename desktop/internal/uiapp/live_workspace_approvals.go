package uiapp

import (
	"context"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// deleteSession removes a session locally and sends DELETE /api/v1/sessions/{id} when synced online.
func (s *Studio) deleteSession(idx int) {
	if idx < 0 || idx >= len(s.sessions) {
		return
	}
	loc := s.activeLocale()
	target := s.sessions[idx]
	sessID := target.ID
	synced := target.Synced
	title := target.Title

	if idx == s.activeSessIdx && s.hasActiveTurn() {
		s.stopActiveTurn()
	}

	s.sessions = append(s.sessions[:idx], s.sessions[idx+1:]...)
	if len(s.sessions) == 0 {
		if s.liveSanitized {
			s.sessions = []*SessionRecord{newCleanLiveSession(loc, s.meshLocalHostID, s.selectedMeshProvider)}
		} else {
			s.sessions = []*SessionRecord{newSessionRecord(nextSessionSeqID("sess", 0), i18n.T(loc, "rail.session_default"), protocol.GenUiModePlain)}
		}
		s.activeSessIdx = 0
	} else if s.activeSessIdx >= len(s.sessions) {
		s.activeSessIdx = len(s.sessions) - 1
	} else if idx < s.activeSessIdx {
		s.activeSessIdx--
	}

	s.setNotice(ToneInfo, i18n.T(loc, "notice.session_deleted", title))

	if synced && s.client.Mode() != daemon.ModeOffline && sessID != "" {
		s.runAsync(6*time.Second, func(ctx context.Context) {
			if err := s.client.DeleteSession(ctx, sessID); err != nil && !isHTTPNotFound(err) {
				s.RunOnUI(func() {
					s.setNotice(ToneWarning, i18n.T(s.activeLocale(), "notice.session_delete_failed", err.Error()))
				})
			}
		})
	}
}

// refreshWorkspaceChanges fetches live Git branch and modified files from the UI thread (e.g. button click).
func (s *Studio) refreshWorkspaceChanges() {
	if s.client.Mode() == daemon.ModeOffline {
		return
	}
	sess := s.activeSession()
	sessID := sess.ID
	cwd := sess.Cwd
	s.workspaceChangesLoading = true
	s.runAsync(6*time.Second, func(ctx context.Context) {
		s.fetchAndApplyWorkspaceChanges(ctx, sessID, cwd)
	})
}

// refreshWorkspaceChangesAsync fetches live Git changes safely from a background goroutine.
func (s *Studio) refreshWorkspaceChangesAsync(ctx context.Context) {
	if s.client.Mode() == daemon.ModeOffline {
		return
	}
	var sessID, cwd string
	if !s.RunOnUISync(ctx, func() {
		sess := s.activeSession()
		sessID = sess.ID
		cwd = sess.Cwd
		s.workspaceChangesLoading = true
	}) {
		return
	}
	reqCtx, cancel := context.WithTimeout(ctx, 6*time.Second)
	defer cancel()
	s.fetchAndApplyWorkspaceChanges(reqCtx, sessID, cwd)
}

func (s *Studio) fetchAndApplyWorkspaceChanges(ctx context.Context, sessID, cwd string) {
	resp, err := s.client.GetWorkspaceChanges(ctx, sessID, cwd)
	s.RunOnUI(func() {
		s.workspaceChangesLoading = false
		if err != nil || resp == nil {
			return
		}
		s.workspaceChanges = resp
		if sess := s.activeSession(); sess != nil {
			if resp.Branch != "" {
				sess.Branch = resp.Branch
			}
			if sess.Cwd == "" && resp.Cwd != "" {
				sess.Cwd = resp.Cwd
			}
		}
	})
}

// openOrToggleTerminalDrawer toggles the embedded terminal drawer and auto-starts PTY shell
// when opened in a live native window (avoiding network binary download in headless unit tests).
func (s *Studio) openOrToggleTerminalDrawer() {
	s.showTerminalDrawer = !s.showTerminalDrawer
	if s.showTerminalDrawer && s.term.supported() && !s.term.active() && s.win.Load() != nil {
		s.toggleTerminal()
	}
}

// upsertPendingApprovalsFromDaemon syncs GET /api/v1/approvals records into approvalChallenges,
// cardState, and s.proposals so live ACP tool permission challenges surface inline & in Approvals tab.
func (s *Studio) upsertPendingApprovalsFromDaemon(records []daemon.ApprovalResponse) {
	activePending := map[string]bool{}
	for _, rec := range records {
		if rec.Challenge == nil {
			continue
		}
		ch := *rec.Challenge
		s.approvalChallenges[ch.ApprovalID] = ch
		if ch.TaskID != "" {
			s.approvalChallenges[ch.TaskID] = ch
		}
		preview := ""
		if ch.DiffPreview != nil {
			preview = *ch.DiffPreview
		}
		meta := ApprovalMeta{
			ApprovalID: ch.ApprovalID,
			DiffSHA256: ch.DiffSHA256,
			Nonce:      ch.Nonce,
			FullDiff:   preview,
		}
		s.cardState.SetApprovalMeta(ch.ApprovalID, meta)
		if ch.TaskID != "" {
			s.cardState.SetApprovalMeta(ch.TaskID, meta)
		}

		if rec.Status != "" && rec.Status != "pending" {
			if rec.Status == "approved" || rec.Status == "rejected" {
				s.cardState.SetApprovalVerdict(ch.ApprovalID, rec.Status)
			}
			continue
		}

		activePending[ch.ApprovalID] = true
		matched := false
		for _, prop := range s.proposals {
			propSHA := protocol.SHA256Hex([]byte(prop.UnifiedDiff))
			if prop.ProposalID == ch.ApprovalID || prop.ProposalID == ch.TaskID ||
				(ch.DiffSHA256 != "" && strings.EqualFold(propSHA, ch.DiffSHA256)) ||
				(ch.Summary != "" && prop.Title == ch.Summary) {
				s.approvalChallenges[prop.ProposalID] = ch
				fullDiff := prop.UnifiedDiff
				if fullDiff == "" {
					fullDiff = preview
				}
				s.cardState.SetApprovalMeta(prop.ProposalID, ApprovalMeta{
					ApprovalID: ch.ApprovalID,
					DiffSHA256: ch.DiffSHA256,
					Nonce:      ch.Nonce,
					FullDiff:   fullDiff,
				})
				matched = true
			}
		}
		if !matched {
			title := strings.TrimSpace(ch.Summary)
			if title == "" {
				title = ch.Action
			}
			if title == "" {
				title = ch.ApprovalID
			}
			lane := ch.Lane
			if lane == "" {
				lane = protocol.ApprovalLaneGuarded
			}
			prop := protocol.EvolutionProposal{
				ProposalID:  ch.ApprovalID,
				Component:   protocol.GeneC8,
				Title:       title,
				Rationale:   ch.Action,
				TargetPath:  ch.Action,
				UnifiedDiff: preview,
				Lane:        lane,
				KillDate:    ch.ExpiresAt,
				CreatedAt:   time.Now().UTC(),
			}
			s.proposals = append([]protocol.EvolutionProposal{prop}, s.proposals...)
			s.selectedProposal = 0
		}
	}

	if s.liveSanitized {
		filtered := make([]protocol.EvolutionProposal, 0, len(s.proposals))
		for _, p := range s.proposals {
			if strings.HasPrefix(p.ProposalID, "apr-") && !activePending[p.ProposalID] {
				continue
			}
			filtered = append(filtered, p)
		}
		s.proposals = filtered
		if s.selectedProposal >= len(s.proposals) {
			s.selectedProposal = 0
		}
	}

	if sess := s.activeSession(); sess != nil {
		if s.hasPendingApprovalForSession(sess) {
			sess.Status = "awaiting_approval"
			if it := s.activeTurnItem(sess); it != nil {
				it.PhaseLabel = i18n.T(s.activeLocale(), "canvas.phase_approval")
			}
		} else if sess.Status == "awaiting_approval" && s.hasActiveTurn() {
			sess.Status = "running"
		}
	}
}

func (s *Studio) hasPendingApprovalForSession(sess *SessionRecord) bool {
	return len(s.pendingApprovalsForSession(sess)) > 0
}

// pendingApprovalsForSession returns undecided approvals that should render inline in sess's conversation flow
// (excluding any proposal already rendered as a full TimelineCard DiffApproval in sess).
func (s *Studio) pendingApprovalsForSession(sess *SessionRecord) []protocol.EvolutionProposal {
	if sess == nil || len(s.proposals) == 0 {
		return nil
	}
	renderedInCard := map[string]bool{}
	for _, it := range sess.Items {
		if it.Kind == TimelineCard && it.Card != nil {
			for _, blk := range it.Card.Blocks {
				if blk.Type == protocol.BlockTypeDiffApproval && blk.ProposalID != "" {
					renderedInCard[blk.ProposalID] = true
				}
			}
		}
	}
	var out []protocol.EvolutionProposal
	for _, prop := range s.proposals {
		v := s.cardState.ApprovalVerdict(prop.ProposalID)
		if v == "approved" || v == "rejected" || prop.Lane == protocol.ApprovalLaneClosed {
			continue
		}
		if renderedInCard[prop.ProposalID] {
			continue
		}
		if ch, ok := s.approvalChallenges[prop.ProposalID]; ok && ch.TaskID != "" &&
			ch.TaskID != sess.ID && !strings.HasPrefix(ch.TaskID, "acp-permission") && !s.liveSanitized {
			continue
		}
		out = append(out, prop)
	}
	return out
}
