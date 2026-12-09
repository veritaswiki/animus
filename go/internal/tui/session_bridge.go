package tui

import (
	"context"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/veritaswiki/animus/go/internal/agent"
	"github.com/veritaswiki/animus/go/internal/flywheel"
	"github.com/veritaswiki/animus/go/internal/session"
)

const (
	tuiSessionStaticPrefix = "animus-tui-session-v1"
	defaultSessionRepo     = "animus"
)

func (c *Controller) loadSessionSnapshots() ([]SessionSummary, []SessionTurnPreview) {
	if c.sessionStore == nil {
		return nil, nil
	}
	list, err := c.sessionStore.List()
	if err != nil {
		return nil, nil
	}
	activeID := c.activeSessionID()
	sessions := make([]SessionSummary, 0, len(list))
	var activeTurns []SessionTurnPreview
	for _, item := range list {
		sessions = append(sessions, SessionSummary{
			ID:        item.ID,
			Turns:     len(item.Turns),
			UpdatedAt: item.UpdatedAt.UTC().Format(time.RFC3339),
		})
		if item.ID == activeID {
			activeTurns = convertTurnPreviews(item.Turns)
		}
	}
	return sessions, activeTurns
}

func convertTurnPreviews(turns []session.TurnRecord) []SessionTurnPreview {
	out := make([]SessionTurnPreview, 0, len(turns))
	for _, tr := range turns {
		out = append(out, SessionTurnPreview{
			Index:     tr.Index,
			Role:      SanitizeTerminalText(tr.Role),
			Content:   SanitizeTerminalText(tr.Content),
			Timestamp: tr.Timestamp.UTC().Format(time.RFC3339),
		})
	}
	return out
}

func (c *Controller) activeSessionID() string {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.state.ActiveSessionID
}

func (c *Controller) listAndFocusSessions() (State, error) {
	_ = c.Refresh()
	c.mu.Lock()
	c.state.FocusedPane = PaneSessions
	count := len(c.state.Sessions)
	active := c.state.ActiveSessionID
	c.mu.Unlock()

	if c.sessionStore == nil {
		c.setStatus("Sessions pane focused (pass --session-dir to enable persistence)", false)
		return c.State(), nil
	}
	if active != "" {
		c.setStatus(fmt.Sprintf("Sessions: %d total (active: %s)", count, SanitizeTerminalText(active)), false)
		return c.State(), nil
	}
	c.setStatus(fmt.Sprintf("Sessions: %d total (use /session new [name] or /session use <id>)", count), false)
	return c.State(), nil
}

func (c *Controller) createAndSelectSession(name string) (State, error) {
	if c.sessionStore == nil {
		err := errors.New("session store not configured (pass --session-dir)")
		c.setStatus(err.Error(), true)
		return c.State(), err
	}
	id := strings.TrimSpace(name)
	if id == "" {
		id = fmt.Sprintf("sess-%d", time.Now().UTC().UnixNano())
	}
	if _, err := c.sessionStore.Load(id); err == nil {
		existsErr := fmt.Errorf("session %q already exists (use /session use %s)", id, id)
		c.setStatus(existsErr.Error(), true)
		return c.State(), existsErr
	}
	sess, err := session.NewSessionState(id, tuiSessionStaticPrefix)
	if err != nil {
		c.setStatus("Create session failed: "+SanitizeTerminalText(err.Error()), true)
		return c.State(), err
	}
	if err := c.sessionStore.Save(sess); err != nil {
		c.setStatus("Save session failed: "+SanitizeTerminalText(err.Error()), true)
		return c.State(), err
	}
	c.mu.Lock()
	c.state.ActiveSessionID = sess.ID
	c.state.FocusedPane = PaneSessions
	c.mu.Unlock()
	_ = c.Refresh()
	c.setStatus(fmt.Sprintf("Created and selected session %s", SanitizeTerminalText(sess.ID)), false)
	return c.State(), nil
}

func (c *Controller) selectSession(id string) (State, error) {
	if c.sessionStore == nil {
		err := errors.New("session store not configured (pass --session-dir)")
		c.setStatus(err.Error(), true)
		return c.State(), err
	}
	trimmed := strings.TrimSpace(id)
	sess, err := c.sessionStore.Load(trimmed)
	if err != nil {
		c.setStatus("Load session failed: "+SanitizeTerminalText(err.Error()), true)
		return c.State(), err
	}
	c.mu.Lock()
	c.state.ActiveSessionID = sess.ID
	c.state.FocusedPane = PaneSessions
	c.mu.Unlock()
	_ = c.Refresh()
	c.setStatus(fmt.Sprintf("Switched to session %s (%d turns)", SanitizeTerminalText(sess.ID), len(sess.Turns)), false)
	return c.State(), nil
}

func (c *Controller) executeFreeTextTurn(prompt string) (State, error) {
	activeID := c.activeSessionID()
	if activeID == "" {
		err := errors.New("commands must start with '/' (or select a session via /session new)")
		c.setStatus(err.Error(), true)
		return c.State(), err
	}
	repo := defaultSessionRepo
	turnIdx := c.turnSeq.Add(1)
	domains := []string{"session/" + activeID + "/turn-" + strconv.FormatUint(turnIdx, 10)}
	if c.sessionStore != nil {
		if sess, err := c.sessionStore.Load(activeID); err == nil && sess.Metadata != nil {
			if savedRepo := strings.TrimSpace(sess.Metadata["repo"]); savedRepo != "" {
				repo = savedRepo
			}
		}
	}
	return c.executePromptTurn(repo, domains, prompt)
}

func (c *Controller) executePromptTurn(repo string, domains []string, prompt string) (State, error) {
	cleanRepo := strings.TrimSpace(repo)
	cleanPrompt := strings.TrimSpace(prompt)
	if cleanRepo == "" || len(domains) == 0 || cleanPrompt == "" {
		err := errors.New("usage: /run <repo> <domain> <prompt>")
		c.setStatus(err.Error(), true)
		return c.State(), err
	}

	sess, err := c.ensureSessionForTurn(cleanRepo, domains)
	if err != nil {
		c.setStatus("Session error: "+SanitizeTerminalText(err.Error()), true)
		return c.State(), err
	}

	safePrompt := sanitizeAndRedact(cleanPrompt)
	turnMeta := map[string]string{
		"repo":    SanitizeTerminalText(cleanRepo),
		"domains": SanitizeTerminalText(strings.Join(domains, ",")),
	}
	if err := c.appendAndSaveTurn(sess, "user", safePrompt, turnMeta); err != nil {
		c.setStatus("Persist user turn failed: "+SanitizeTerminalText(err.Error()), true)
		return c.State(), err
	}

	sessTag := "adhoc"
	if sess != nil {
		sessTag = sess.ID
	}
	taskID := fmt.Sprintf("tui-%s-%d", sessTag, c.turnSeq.Add(1))

	verdict := c.cp.EvaluateAdmissionGate(flywheel.AdmitRequest{
		TaskID:       taskID,
		Repo:         cleanRepo,
		Owner:        c.cpOwner,
		WriteDomains: domains,
		InlineText:   cleanPrompt,
	})
	if !verdict.IsAllow() {
		receipt := fmt.Sprintf("[DENIED:%s] %s", SanitizeTerminalText(verdict.Code), sanitizeAndRedact(verdict.Reason))
		_ = c.appendAndSaveTurn(sess, "assistant", receipt, map[string]string{"verdict": verdict.Code})
		_ = c.Refresh()
		msg := fmt.Sprintf("KGuard denied [%s]: %s", verdict.Code, sanitizeAndRedact(verdict.Reason))
		c.setStatus(msg, true)
		return c.State(), errors.New(msg)
	}

	if c.dryRun {
		receipt := fmt.Sprintf("[DRY-RUN] gated ok for %s [%s]", SanitizeTerminalText(cleanRepo), SanitizeTerminalText(strings.Join(domains, ",")))
		_ = c.appendAndSaveTurn(sess, "assistant", receipt, map[string]string{"mode": "dry-run"})
		_ = c.Refresh()
		c.setStatus(receipt, false)
		return c.State(), nil
	}

	if c.executor == nil {
		receipt := fmt.Sprintf("[FAIL-CLOSED] no live executor configured for %s", SanitizeTerminalText(cleanRepo))
		_ = c.appendAndSaveTurn(sess, "assistant", receipt, map[string]string{"status": "unconfigured"})
		_ = c.Refresh()
		err := errors.New("executor not configured (pass --executor-url or --dry-run)")
		c.setStatus(err.Error(), true)
		return c.State(), err
	}

	rec, admitErr := c.cp.AdmitTask(taskID, cleanRepo, c.cpOwner, domains)
	if admitErr != nil {
		cleanErr := sanitizeAndRedact(admitErr.Error())
		_ = c.appendAndSaveTurn(sess, "assistant", "[ADMIT-DENIED] "+cleanErr, map[string]string{"status": "admit_denied"})
		_ = c.Refresh()
		c.setStatus("Admit denied: "+cleanErr, true)
		return c.State(), admitErr
	}

	dispatchCtx, cancel := context.WithTimeout(context.Background(), c.dispatchTimeout())
	defer cancel()
	handle, dispatchErr := c.executor.Submit(dispatchCtx, flywheel.ExecutionSpec{
		TaskID:       rec.TaskID,
		Repo:         cleanRepo,
		WriteDomains: domains,
		Env: map[string]string{
			"ANIMUS_PROMPT":     safePrompt,
			"ANIMUS_SESSION_ID": sessTag,
		},
	})
	if dispatchErr != nil {
		cleanErr := sanitizeAndRedact(dispatchErr.Error())
		toState := flywheel.StateRejected
		evType := "task.dispatch_failed"
		if errors.Is(dispatchErr, flywheel.ErrExecutorCircuitOpen) {
			toState = flywheel.StateCircuitBroken
			evType = "task.circuit_broken"
		}
		_, _ = c.cp.Transition(flywheel.Event{
			TaskID:     rec.TaskID,
			Repo:       cleanRepo,
			Type:       evType,
			Owner:      c.cpOwner,
			StateClass: flywheel.ClassControlPlane,
			ToState:    toState,
			Reason:     cleanErr,
		})
		_ = c.appendAndSaveTurn(sess, "assistant", "[DISPATCH-FAILED] "+cleanErr, map[string]string{"taskId": rec.TaskID, "status": string(toState)})
		_ = c.Refresh()
		c.setStatus("Dispatch failed: "+cleanErr, true)
		return c.State(), dispatchErr
	}

	cleanRemote := sanitizeAndRedact(handle.RemoteID)
	cleanStatus := sanitizeAndRedact(handle.Status)
	if cleanStatus == "" {
		cleanStatus = "dispatched"
	}
	_, _ = c.cp.Transition(flywheel.Event{
		TaskID:     rec.TaskID,
		Repo:       cleanRepo,
		Type:       "task.dispatched",
		Owner:      c.cpOwner,
		StateClass: flywheel.ClassControlPlane,
		ToState:    flywheel.StateDispatched,
		Payload:    map[string]string{"remoteId": cleanRemote},
	})
	receipt := fmt.Sprintf("[DISPATCHED] task=%s remote=%s status=%s", SanitizeTerminalText(rec.TaskID), cleanRemote, cleanStatus)
	_ = c.appendAndSaveTurn(sess, "assistant", receipt, map[string]string{"taskId": rec.TaskID, "remoteId": cleanRemote})
	_ = c.Refresh()
	c.setStatus(fmt.Sprintf("Dispatched %s (remote=%s)", SanitizeTerminalText(rec.TaskID), cleanRemote), false)
	return c.State(), nil
}

func (c *Controller) ensureSessionForTurn(repo string, domains []string) (*session.SessionState, error) {
	if c.sessionStore == nil {
		return nil, nil
	}
	activeID := c.activeSessionID()
	var sess *session.SessionState
	if activeID != "" {
		loaded, err := c.sessionStore.Load(activeID)
		if err != nil {
			return nil, err
		}
		sess = loaded
	} else {
		newID := fmt.Sprintf("sess-%d", time.Now().UTC().UnixNano())
		created, err := session.NewSessionState(newID, tuiSessionStaticPrefix)
		if err != nil {
			return nil, err
		}
		if err := c.sessionStore.Save(created); err != nil {
			return nil, err
		}
		c.mu.Lock()
		c.state.ActiveSessionID = created.ID
		c.mu.Unlock()
		sess = created
	}
	if sess.Metadata == nil {
		sess.Metadata = make(map[string]string)
	}
	sess.Metadata["repo"] = SanitizeTerminalText(repo)
	sess.Metadata["domains"] = SanitizeTerminalText(strings.Join(domains, ","))
	return sess, nil
}

func (c *Controller) appendAndSaveTurn(sess *session.SessionState, role, content string, meta map[string]string) error {
	if sess == nil || c.sessionStore == nil {
		return nil
	}
	if err := session.AppendTurn(sess, role, content, tuiSessionStaticPrefix, meta); err != nil {
		return err
	}
	return c.sessionStore.Save(sess)
}

func (c *Controller) executeAskTurn(prompt string) (State, error) {
	cleanPrompt := strings.TrimSpace(prompt)
	if cleanPrompt == "" {
		err := errors.New("usage: /ask <prompt>")
		c.setStatus(err.Error(), true)
		return c.State(), err
	}
	if c.agentRunner == nil {
		err := errors.New("agent not configured (pass --model-url and --model)")
		c.setStatus(err.Error(), true)
		return c.State(), err
	}
	sess, err := c.ensureSessionForTurn(defaultSessionRepo, []string{"agent/ask"})
	if err != nil {
		c.setStatus("Session error: "+SanitizeTerminalText(err.Error()), true)
		return c.State(), err
	}
	safePrompt := sanitizeAndRedact(cleanPrompt)
	if err := c.appendAndSaveTurn(sess, "user", safePrompt, map[string]string{"mode": "ask"}); err != nil {
		c.setStatus("Persist user turn failed: "+SanitizeTerminalText(err.Error()), true)
		return c.State(), err
	}

	askCtx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()

	res, runErr := c.agentRunner.RunTurn(askCtx, agent.TurnRequest{
		Prompt: cleanPrompt,
	})
	if runErr != nil {
		cleanErr := sanitizeAndRedact(runErr.Error())
		_ = c.appendAndSaveTurn(sess, "assistant", "[ASK-FAILED] "+cleanErr, map[string]string{"mode": "ask", "status": "error"})
		_ = c.Refresh()
		c.setStatus("Ask failed: "+cleanErr, true)
		return c.State(), runErr
	}

	safeAnswer := sanitizeAndRedact(res.FinalText)
	if safeAnswer == "" {
		safeAnswer = "[empty response]"
	}
	_ = c.appendAndSaveTurn(sess, "assistant", safeAnswer, map[string]string{
		"mode":  "ask",
		"model": SanitizeTerminalText(res.Model),
		"steps": strconv.Itoa(res.Steps),
	})
	_ = c.Refresh()
	c.setStatus(fmt.Sprintf("Ask [%s] (%d steps): %s", SanitizeTerminalText(res.Model), res.Steps, safeAnswer), false)
	return c.State(), nil
}
