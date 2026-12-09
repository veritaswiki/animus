package tui

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/veritaswiki/animus/go/internal/crypto"
	"github.com/veritaswiki/animus/go/internal/flywheel"
)

const (
	defaultExecutorStatusTimeout = 1500 * time.Millisecond
	defaultPumpTimeout           = 15 * time.Second
	defaultDispatchTimeout       = 10 * time.Second
)

type AutoPumpBridge struct {
	pump        *flywheel.AutoPump
	mu          sync.Mutex
	lastReport  *flywheel.PumpReport
	lastSummary string
}

func NewAutoPumpBridge(pump *flywheel.AutoPump) *AutoPumpBridge {
	return &AutoPumpBridge{pump: pump}
}

func (b *AutoPumpBridge) Tick(ctx context.Context) error {
	if b == nil || b.pump == nil {
		return errors.New("autopump is not configured")
	}
	report, err := b.pump.PumpOnce(ctx)
	summary := FormatPumpSummary(report)
	b.mu.Lock()
	repCopy := report
	b.lastReport = &repCopy
	b.lastSummary = summary
	b.mu.Unlock()
	if err != nil {
		return err
	}
	if report.CircuitOpen {
		return flywheel.ErrExecutorCircuitOpen
	}
	return nil
}

func (b *AutoPumpBridge) LastSummary() string {
	if b == nil {
		return ""
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.lastSummary
}

func (b *AutoPumpBridge) LastReport() (flywheel.PumpReport, bool) {
	if b == nil {
		return flywheel.PumpReport{}, false
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.lastReport == nil {
		return flywheel.PumpReport{}, false
	}
	return *b.lastReport, true
}

func FormatPumpSummary(rep flywheel.PumpReport) string {
	mode := ""
	if rep.DryRun {
		mode = " [dry-run]"
	}
	circuit := ""
	if rep.CircuitOpen {
		circuit = " [circuit=open]"
	}
	return fmt.Sprintf(
		"Pumped flywheel%s%s: dispatched=%d skipped=%d blocked=%d slots=%d/%d",
		mode, circuit, len(rep.Dispatched), len(rep.Skipped), len(rep.Blocked), rep.ActiveSlots, rep.MaxSlots,
	)
}

func (c *Controller) executorStatusTimeout() time.Duration {
	if c.executorTimeout > 0 {
		return c.executorTimeout
	}
	return defaultExecutorStatusTimeout
}

func (c *Controller) dispatchTimeout() time.Duration {
	if c.executorTimeout > 0 && c.executorTimeout < defaultDispatchTimeout {
		return c.executorTimeout
	}
	return defaultDispatchTimeout
}

func (c *Controller) fetchExecutorStatus(ctx context.Context) (*flywheel.ExecutorPoolStatus, string) {
	if c.executor == nil {
		return nil, ""
	}
	if ctx == nil {
		ctx = context.Background()
	}
	statusCtx, cancel := context.WithTimeout(ctx, c.executorStatusTimeout())
	defer cancel()

	st, err := c.executor.Status(statusCtx)
	if err != nil {
		cleanErr := sanitizeAndRedact(err.Error())
		return &flywheel.ExecutorPoolStatus{
			CircuitState: flywheel.CircuitOpen,
			Healthy:      false,
		}, cleanErr
	}
	return &st, ""
}

func (c *Controller) executePump(ctx context.Context) (State, error) {
	if ctx == nil {
		ctx = context.Background()
	}
	pumpCtx, cancel := context.WithTimeout(ctx, defaultPumpTimeout)
	defer cancel()

	if c.onPump != nil {
		if err := c.onPump(pumpCtx); err != nil {
			_ = c.RefreshWithContext(ctx)
			cleanErr := sanitizeAndRedact(err.Error())
			if c.pumpBridge != nil && errors.Is(err, flywheel.ErrExecutorCircuitOpen) {
				if summary := c.pumpBridge.LastSummary(); summary != "" {
					c.setStatus(summary, true)
					return c.State(), err
				}
			}
			c.setStatus("Pump failed: "+cleanErr, true)
			return c.State(), err
		}
	}
	_ = c.RefreshWithContext(ctx)
	if c.pumpBridge != nil {
		if summary := c.pumpBridge.LastSummary(); summary != "" {
			c.setStatus(summary, false)
			return c.State(), nil
		}
	}
	st := c.State()
	c.setStatus(fmt.Sprintf("Pumped flywheel (seq=%d tasks=%d)", st.Overview.Metrics.LastSeq, st.Overview.Metrics.TotalTasks), false)
	return c.State(), nil
}

func sanitizeAndRedact(raw string) string {
	redacted, _ := crypto.RedactSensitive(raw)
	return strings.TrimSpace(SanitizeTerminalText(redacted))
}
