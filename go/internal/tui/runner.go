package tui

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/signal"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/veritaswiki/animus/go/internal/flywheel"
	"github.com/veritaswiki/animus/go/internal/kguard"
	"github.com/veritaswiki/animus/go/internal/session"
)

const (
	defaultWidth           = 120
	defaultHeight          = 36
	defaultRefreshInterval = 2 * time.Second
	altScreenEnter         = "\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H"
	altScreenExit          = "\x1b[?25h\x1b[?1049l"
)

type Config struct {
	ControlPlane      *flywheel.ControlPlane
	LegacyDir         string
	SessionDir        string
	ControlPlaneOwner string
	ApproverOwner     string
	Width             int
	Height            int
	RefreshInterval   time.Duration
	Snapshot          bool
	In                io.Reader
	Out               io.Writer
	OnPump            func(context.Context) error
}

type Controller struct {
	mu            sync.Mutex
	cp            *flywheel.ControlPlane
	legacyDir     string
	sessionStore  *session.Store
	cpOwner       string
	approverOwner string
	onPump        func(context.Context) error
	state         State
}

func NewController(cfg Config) (*Controller, error) {
	if cfg.ControlPlane == nil {
		return nil, errors.New("control plane is nil")
	}
	cpOwner := strings.TrimSpace(cfg.ControlPlaneOwner)
	if cpOwner == "" {
		cpOwner = "tui-cp"
	}
	appOwner := strings.TrimSpace(cfg.ApproverOwner)
	if appOwner == "" {
		appOwner = "tui-approver"
	}
	var sessStore *session.Store
	if dir := strings.TrimSpace(cfg.SessionDir); dir != "" {
		if st, err := session.NewStore(dir); err == nil {
			sessStore = st
		}
	}
	c := &Controller{
		cp:            cfg.ControlPlane,
		legacyDir:     strings.TrimSpace(cfg.LegacyDir),
		sessionStore:  sessStore,
		cpOwner:       cpOwner,
		approverOwner: appOwner,
		onPump:        cfg.OnPump,
		state:         NewState(flywheel.OverviewResponse{}),
	}
	_ = c.Refresh()
	return c, nil
}

func (c *Controller) State() State {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.state
}

func (c *Controller) Refresh() error {
	ov := c.cp.BuildOverview(c.legacyDir, c.cpOwner, nil)
	var sessions []SessionSummary
	if c.sessionStore != nil {
		if list, err := c.sessionStore.List(); err == nil {
			sessions = make([]SessionSummary, 0, len(list))
			for _, item := range list {
				sessions = append(sessions, SessionSummary{
					ID:        item.ID,
					Turns:     len(item.Turns),
					UpdatedAt: item.UpdatedAt.UTC().Format(time.RFC3339),
				})
			}
		}
	}
	c.mu.Lock()
	c.state.Overview = ov
	c.state.Sessions = sessions
	c.state = ClampSelection(c.state)
	c.mu.Unlock()
	return nil
}

func (c *Controller) HandleKey(key KeyEvent) State {
	c.mu.Lock()
	next, action := HandleKey(c.state, key)
	c.state = next
	c.mu.Unlock()

	switch action.Kind {
	case ActionRefresh:
		_ = c.Refresh()
		c.setStatus("Refreshed flywheel state", false)
	case ActionExecute:
		_, _ = c.ExecuteCommand(action.Command)
	case ActionConfirm:
		_, _ = c.confirmPending()
	case ActionCancel:
		c.setStatus("Red-light action cancelled", false)
	}
	return c.State()
}

func (c *Controller) ExecuteCommand(raw string) (State, error) {
	cmd, err := ParseSlashCommand(raw)
	if err != nil {
		c.setStatus(err.Error(), true)
		return c.State(), err
	}
	switch cmd.Kind {
	case CmdStatus:
		_ = c.Refresh()
		st := c.State()
		msg := fmt.Sprintf("tasks=%d active=%d locks=%d approvals=%d seq=%d",
			st.Overview.Metrics.TotalTasks,
			st.Overview.Metrics.ActiveTasks,
			st.Overview.Metrics.ActiveWriteLocks,
			st.Overview.Metrics.PendingApprovals,
			st.Overview.Metrics.LastSeq)
		c.setStatus(msg, false)
		return c.State(), nil

	case CmdAdmit:
		verdict := c.cp.EvaluateAdmissionGate(flywheel.AdmitRequest{
			TaskID:       cmd.TaskID,
			Repo:         cmd.Repo,
			Owner:        c.cpOwner,
			WriteDomains: cmd.Domains,
		})
		if !verdict.IsAllow() {
			msg := fmt.Sprintf("KGuard denied [%s]: %s", verdict.Code, verdict.Reason)
			c.setStatus(msg, true)
			return c.State(), errors.New(msg)
		}
		rec, admitErr := c.cp.AdmitTask(cmd.TaskID, cmd.Repo, c.cpOwner, cmd.Domains)
		if admitErr != nil {
			c.setStatus("Admit denied: "+admitErr.Error(), true)
			return c.State(), admitErr
		}
		_ = c.Refresh()
		c.setStatus(fmt.Sprintf("Admitted %s (%s)", rec.TaskID, rec.Repo), false)
		return c.State(), nil

	case CmdApprove:
		rec, ok := c.cp.GetTask(cmd.TaskID)
		if !ok {
			err := fmt.Errorf("task %s not found", cmd.TaskID)
			c.setStatus(err.Error(), true)
			return c.State(), err
		}
		if rec.State != flywheel.StateAwaitingApproval && rec.State != flywheel.StateVerified {
			err := fmt.Errorf("cannot approve %s from state %s", rec.TaskID, rec.State)
			c.setStatus(err.Error(), true)
			return c.State(), err
		}
		c.mu.Lock()
		c.state.PendingConfirm = &PendingConfirm{
			Action: "approve",
			TaskID: rec.TaskID,
			Prompt: fmt.Sprintf("Approve task %s (%s)?", rec.TaskID, rec.Repo),
		}
		c.state.StatusLine = fmt.Sprintf("Confirm red-light approval for %s (press y or /confirm)", rec.TaskID)
		c.state.StatusIsError = false
		c.mu.Unlock()
		return c.State(), nil

	case CmdReject:
		rec, ok := c.cp.GetTask(cmd.TaskID)
		if !ok {
			err := fmt.Errorf("task %s not found", cmd.TaskID)
			c.setStatus(err.Error(), true)
			return c.State(), err
		}
		if flywheel.IsTerminalState(rec.State) {
			err := fmt.Errorf("cannot reject %s in terminal state %s", rec.TaskID, rec.State)
			c.setStatus(err.Error(), true)
			return c.State(), err
		}
		c.mu.Lock()
		c.state.PendingConfirm = &PendingConfirm{
			Action: "reject",
			TaskID: rec.TaskID,
			Reason: cmd.Reason,
			Prompt: fmt.Sprintf("Reject task %s: %s?", rec.TaskID, cmd.Reason),
		}
		c.state.StatusLine = fmt.Sprintf("Confirm red-light rejection for %s (press y or /confirm)", rec.TaskID)
		c.state.StatusIsError = false
		c.mu.Unlock()
		return c.State(), nil

	case CmdConfirm:
		return c.confirmPending()

	case CmdCancel:
		c.mu.Lock()
		c.state.PendingConfirm = nil
		c.state.StatusLine = "Red-light action cancelled"
		c.state.StatusIsError = false
		c.mu.Unlock()
		return c.State(), nil

	case CmdPump:
		if c.onPump != nil {
			if err := c.onPump(context.Background()); err != nil {
				c.setStatus("Pump failed: "+err.Error(), true)
				return c.State(), err
			}
		}
		_ = c.Refresh()
		st := c.State()
		c.setStatus(fmt.Sprintf("Pumped flywheel (seq=%d tasks=%d)", st.Overview.Metrics.LastSeq, st.Overview.Metrics.TotalTasks), false)
		return c.State(), nil

	case CmdHelp:
		c.mu.Lock()
		c.state.ShowHelp = !c.state.ShowHelp
		c.state.StatusLine = "Toggled help overlay (press Esc or /help to close)"
		c.state.StatusIsError = false
		c.mu.Unlock()
		return c.State(), nil

	case CmdQuit:
		c.mu.Lock()
		c.state.QuitRequested = true
		c.state.StatusLine = "Exiting TUI"
		c.state.StatusIsError = false
		c.mu.Unlock()
		return c.State(), nil
	}
	return c.State(), nil
}

func (c *Controller) confirmPending() (State, error) {
	c.mu.Lock()
	pc := c.state.PendingConfirm
	c.state.PendingConfirm = nil
	c.mu.Unlock()
	if pc == nil {
		err := errors.New("no pending red-light confirmation")
		c.setStatus(err.Error(), true)
		return c.State(), err
	}
	switch pc.Action {
	case "approve":
		rec, ok := c.cp.GetTask(pc.TaskID)
		repo := ""
		if ok {
			repo = rec.Repo
		}
		updated, err := c.cp.ApproveTask(pc.TaskID, c.approverOwner, kguard.PolicyEvaluationRequest{
			Repo:   repo,
			NowUTC: time.Now().UTC().Format(time.RFC3339),
		})
		if err != nil {
			msg := "KGuard approval denied: " + err.Error()
			c.setStatus(msg, true)
			return c.State(), err
		}
		_ = c.Refresh()
		c.setStatus(fmt.Sprintf("Approved %s -> %s", updated.TaskID, updated.State), false)
		return c.State(), nil

	case "reject":
		updated, err := c.cp.Transition(flywheel.Event{
			TaskID:     pc.TaskID,
			Type:       "task.rejected",
			Owner:      c.approverOwner,
			StateClass: flywheel.ClassApprover,
			ToState:    flywheel.StateRejected,
			Reason:     pc.Reason,
		})
		if err != nil {
			c.setStatus("Reject failed: "+err.Error(), true)
			return c.State(), err
		}
		_ = c.Refresh()
		c.setStatus(fmt.Sprintf("Rejected %s (%s)", updated.TaskID, pc.Reason), false)
		return c.State(), nil
	}
	return c.State(), nil
}

func (c *Controller) setStatus(msg string, isErr bool) {
	c.mu.Lock()
	c.state.StatusLine = msg
	c.state.StatusIsError = isErr
	c.mu.Unlock()
}

func Run(ctx context.Context, cfg Config) error {
	ctrl, err := NewController(cfg)
	if err != nil {
		return err
	}
	out := cfg.Out
	if out == nil {
		out = os.Stdout
	}
	in := cfg.In
	if in == nil {
		in = os.Stdin
	}
	width, height := resolveViewportSize(cfg, in)
	if cfg.Snapshot {
		frame := RenderFrame(ctrl.State(), width, height)
		_, writeErr := io.WriteString(out, frame+"\n")
		return writeErr
	}

	sigCtx, stop := signal.NotifyContext(ctx, os.Interrupt, syscall.SIGTERM)
	defer stop()

	restoreTerm := enterTerminalSession(in, out)
	defer func() {
		restoreTerm()
		if r := recover(); r != nil {
			panic(r)
		}
	}()

	winchCh := make(chan os.Signal, 2)
	signal.Notify(winchCh, syscall.SIGWINCH)
	defer signal.Stop(winchCh)

	differ := &FrameDiffer{}
	draw := func() error {
		frame := RenderFrame(ctrl.State(), width, height)
		delta := differ.RenderDiff(frame)
		if delta == "" {
			return nil
		}
		_, wErr := io.WriteString(out, delta)
		return wErr
	}
	if err := draw(); err != nil {
		return err
	}

	keyCh := make(chan KeyEvent, 32)
	eofCh := make(chan struct{})
	go readKeysLoop(sigCtx, in, keyCh, eofCh)

	interval := cfg.RefreshInterval
	if interval <= 0 {
		interval = defaultRefreshInterval
	}
	ticker := time.NewTicker(interval)
	defer ticker.Stop()

	for {
		select {
		case <-sigCtx.Done():
			return nil
		case <-eofCh:
			return nil
		case <-winchCh:
			width, height = resolveViewportSize(cfg, in)
			differ.Reset()
			if err := draw(); err != nil {
				return err
			}
		case <-ticker.C:
			_ = ctrl.Refresh()
			if err := draw(); err != nil {
				return err
			}
		case key := <-keyCh:
			st := ctrl.HandleKey(key)
			if st.QuitRequested {
				return nil
			}
			if err := draw(); err != nil {
				return err
			}
		}
	}
}
