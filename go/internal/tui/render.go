package tui

import (
	"fmt"
	"strings"

	"github.com/veritaswiki/animus/go/internal/flywheel"
)

func RenderFrame(state State, width, height int) string {
	if width < 1 {
		width = 1
	}
	if height < 1 {
		height = 1
	}
	state = ClampSelection(state)

	lines := make([]string, 0, height)
	headerRows := 2
	footerRows := 2
	if state.PendingConfirm != nil && height >= 7 {
		footerRows = 3
	}
	if height < 6 {
		headerRows = 1
		footerRows = 1
	}
	if height == 1 {
		headerRows = 0
		footerRows = 1
	}
	bodyHeight := height - headerRows - footerRows
	if bodyHeight < 0 {
		bodyHeight = 0
	}

	if headerRows >= 1 {
		lines = append(lines, PadANSI(renderHeaderLine1(state), width))
	}
	if headerRows >= 2 {
		lines = append(lines, PadANSI(renderHeaderLine2(state), width))
	}

	if bodyHeight > 0 {
		var body []string
		if state.ShowHelp && bodyHeight >= 4 {
			body = renderHelpPane(width, bodyHeight)
		} else if width >= 80 && bodyHeight >= 8 {
			body = renderSplitWorkspace(state, width, bodyHeight)
		} else {
			body = renderCompactWorkspace(state, width, bodyHeight)
		}
		for _, ln := range body {
			if len(lines) >= height-footerRows {
				break
			}
			lines = append(lines, PadANSI(ln, width))
		}
		for len(lines) < height-footerRows {
			lines = append(lines, strings.Repeat(" ", width))
		}
	}

	if footerRows == 3 && state.PendingConfirm != nil {
		banner := fmt.Sprintf("%s%s[RED-LIGHT CONFIRM] %s (y/Enter=confirm, n/Esc=cancel)%s",
			ansiBold, ansiRed, SanitizeText(state.PendingConfirm.Prompt), ansiReset)
		lines = append(lines, PadANSI(banner, width))
	}
	if footerRows >= 2 {
		lines = append(lines, PadANSI(renderStatusLine(state), width))
	}
	if footerRows >= 1 {
		lines = append(lines, PadANSI(renderPromptLine(state), width))
	}

	for len(lines) < height {
		lines = append(lines, strings.Repeat(" ", width))
	}
	if len(lines) > height {
		lines = lines[:height]
	}
	return strings.Join(lines, "\n")
}

func renderHeaderLine1(state State) string {
	var b strings.Builder
	b.WriteString(ansiBold)
	b.WriteString(ansiCyan)
	b.WriteString("ANIMUS HARNESS")
	b.WriteString(ansiReset)
	b.WriteString(" | ")
	rings := state.Overview.Rings
	if len(rings) == 0 {
		b.WriteString(ansiDim + "R1:-- R2:-- R3:-- R4:--" + ansiReset)
		return b.String()
	}
	for idx, r := range rings {
		if idx > 0 {
			b.WriteByte(' ')
		}
		color, tag := ringBadge(r.Status)
		b.WriteString(fmt.Sprintf("%sR%d:%s%s", color, r.Ring, tag, ansiReset))
	}
	return b.String()
}

func ringBadge(status string) (string, string) {
	switch strings.ToLower(strings.TrimSpace(status)) {
	case "healthy", "ok":
		return ansiGreen, "OK"
	case "degraded", "warn", "warning":
		return ansiYellow, "DEG"
	case "halted", "fail", "failed", "error":
		return ansiRed, "HALT"
	default:
		return ansiDim, "--"
	}
}

func renderHeaderLine2(state State) string {
	ex := state.Overview.Executor
	m := state.Overview.Metrics
	circuit := SanitizeText(ex.CircuitState)
	if circuit == "" {
		circuit = "unconfigured"
	}
	circuitColor := ansiGreen
	switch strings.ToLower(circuit) {
	case "open", "halted", "tripped":
		circuitColor = ansiRed
	case "degraded", "half_open":
		circuitColor = ansiYellow
	case "unconfigured":
		circuitColor = ansiDim
	}
	slots := fmt.Sprintf("%d", ex.ActiveCount)
	if ex.MaxSlots > 0 {
		slots = fmt.Sprintf("%d/%d", ex.ActiveCount, ex.MaxSlots)
	}
	return fmt.Sprintf("%sEXEC%s %s q:%d %s[%s]%s | %sLOCKS%s:%d | %sTASKS%s:%d/%d | %sSEQ%s:%d | %sRED%s:%d",
		ansiBold, ansiReset, slots, ex.QueuedCount, circuitColor, circuit, ansiReset,
		ansiBold, ansiReset, m.ActiveWriteLocks,
		ansiBold, ansiReset, m.ActiveTasks, m.TotalTasks,
		ansiBold, ansiReset, m.LastSeq,
		ansiYellow, ansiReset, m.PendingApprovals,
	)
}

func renderSplitWorkspace(state State, width, height int) []string {
	leftW := (width * 52) / 100
	if leftW < 30 {
		leftW = 30
	}
	rightW := width - leftW - 1
	if rightW < 20 {
		rightW = width - leftW
	}
	topH := (height * 55) / 100
	if topH < 4 {
		topH = 4
	}
	botH := height - topH
	if botH < 3 {
		botH = 3
		topH = height - botH
	}

	var leftLines []string
	if state.ActiveSessionID != "" || state.FocusedPane == PaneSessions {
		leftTopH := (height * 52) / 100
		if leftTopH < 4 {
			leftTopH = 4
		}
		leftBotH := height - leftTopH
		if leftBotH < 4 {
			leftBotH = 4
			leftTopH = height - leftBotH
		}
		leftTop := renderTasksPane(state, leftW, leftTopH)
		leftBot := renderSessionPane(state, leftW, leftBotH)
		leftLines = append(leftTop, leftBot...)
	} else {
		leftLines = renderTasksPane(state, leftW, height)
	}
	topRight := renderEventsPane(state, rightW, topH)
	botRight := renderApprovalsPane(state, rightW, botH)
	rightLines := append(topRight, botRight...)

	out := make([]string, height)
	sep := ansiDim + "│" + ansiReset
	for i := 0; i < height; i++ {
		l := ""
		if i < len(leftLines) {
			l = leftLines[i]
		}
		r := ""
		if i < len(rightLines) {
			r = rightLines[i]
		}
		out[i] = PadANSI(l, leftW) + sep + PadANSI(r, rightW)
	}
	return out
}

func renderCompactWorkspace(state State, width, height int) []string {
	switch state.FocusedPane {
	case PaneEvents:
		return renderEventsPane(state, width, height)
	case PaneApprovals:
		return renderApprovalsPane(state, width, height)
	case PaneSessions:
		return renderSessionPane(state, width, height)
	default:
		return renderTasksPane(state, width, height)
	}
}

func paneTitle(label string, focused bool, width int) string {
	prefix := "  "
	color := ansiDim
	if focused {
		prefix = "* "
		color = ansiBold + ansiCyan
	}
	title := fmt.Sprintf("%s%s[%s]%s", color, prefix, SanitizeText(label), ansiReset)
	return PadANSI(title, width)
}

func renderTasksPane(state State, width, height int) []string {
	lines := make([]string, 0, height)
	if height <= 0 {
		return lines
	}
	title := fmt.Sprintf("ACTIVE TASKS (%d) · SESSIONS (%d)", len(state.Overview.Tasks), len(state.Sessions))
	lines = append(lines, paneTitle(title, state.FocusedPane == PaneTasks, width))
	avail := height - 1
	if avail <= 0 {
		return lines
	}
	tasks := state.Overview.Tasks
	if len(tasks) == 0 && len(state.Sessions) == 0 {
		lines = append(lines, PadANSI(ansiDim+"  no tasks admitted (try /admit <id> <repo> <domain>)"+ansiReset, width))
	} else {
		start := scrollOffset(state.SelectedTask, len(tasks), avail)
		for i := start; i < len(tasks) && len(lines) < height; i++ {
			t := tasks[i]
			marker := "  "
			rowStyle := ""
			if i == state.SelectedTask && state.FocusedPane == PaneTasks {
				marker = "> "
				rowStyle = ansiReverse
			}
			domains := SanitizeText(strings.Join(t.WriteDomains, ","))
			stColor := stateColor(t.State)
			row := fmt.Sprintf("%s%s%-12s %s%-10s%s %s [%s]%s",
				rowStyle, marker, SanitizeText(t.TaskID), stColor, SanitizeText(string(t.State)), ansiReset+rowStyle,
				SanitizeText(t.Repo), domains, ansiReset)
			lines = append(lines, PadANSI(row, width))
		}
		for _, sess := range state.Sessions {
			if len(lines) >= height {
				break
			}
			row := fmt.Sprintf("  %sSESS%s %s (%d turns)", ansiBrightB, ansiReset, SanitizeText(sess.ID), sess.Turns)
			lines = append(lines, PadANSI(row, width))
		}
	}
	for len(lines) < height {
		lines = append(lines, strings.Repeat(" ", width))
	}
	return lines
}

func stateColor(st flywheel.TaskState) string {
	switch st {
	case flywheel.StateMerged, flywheel.StateVerified:
		return ansiGreen
	case flywheel.StateAwaitingApproval:
		return ansiYellow
	case flywheel.StateRejected, flywheel.StateCircuitBroken:
		return ansiRed
	default:
		return ansiCyan
	}
}

func renderEventsPane(state State, width, height int) []string {
	lines := make([]string, 0, height)
	if height <= 0 {
		return lines
	}
	title := fmt.Sprintf("LIVE EVENTLOG (%d)", len(state.Overview.RecentEvents))
	lines = append(lines, paneTitle(title, state.FocusedPane == PaneEvents, width))
	avail := height - 1
	if avail <= 0 {
		return lines
	}
	events := state.Overview.RecentEvents
	if len(events) == 0 {
		lines = append(lines, PadANSI(ansiDim+"  no events recorded"+ansiReset, width))
	} else {
		start := scrollOffset(state.SelectedEvent, len(events), avail)
		for i := start; i < len(events) && len(lines) < height; i++ {
			ev := events[i]
			marker := "  "
			rowStyle := ""
			if i == state.SelectedEvent && state.FocusedPane == PaneEvents {
				marker = "> "
				rowStyle = ansiReverse
			}
			row := fmt.Sprintf("%s%s#%d %s %s->%s %s%s",
				rowStyle, marker, ev.Seq, SanitizeText(ev.TaskID),
				SanitizeText(string(ev.FromState)), SanitizeText(string(ev.ToState)),
				SanitizeText(ev.Type), ansiReset)
			lines = append(lines, PadANSI(row, width))
		}
	}
	for len(lines) < height {
		lines = append(lines, strings.Repeat(" ", width))
	}
	return lines
}

func renderApprovalsPane(state State, width, height int) []string {
	lines := make([]string, 0, height)
	if height <= 0 {
		return lines
	}
	title := fmt.Sprintf("RED-LIGHT APPROVALS (%d)", len(state.Overview.Approvals))
	lines = append(lines, paneTitle(title, state.FocusedPane == PaneApprovals, width))
	avail := height - 1
	if avail <= 0 {
		return lines
	}
	approvals := state.Overview.Approvals
	if len(approvals) == 0 {
		lines = append(lines, PadANSI(ansiGreen+"  0 pending approvals"+ansiReset, width))
	} else {
		start := scrollOffset(state.SelectedApproval, len(approvals), avail)
		for i := start; i < len(approvals) && len(lines) < height; i++ {
			ap := approvals[i]
			marker := "  "
			rowStyle := ""
			if i == state.SelectedApproval && state.FocusedPane == PaneApprovals {
				marker = "> "
				rowStyle = ansiReverse
			}
			label := SanitizeText(ap.TaskID)
			if label == "" {
				label = SanitizeText(ap.Title)
			}
			badge := "[ALERT]"
			if ap.Actionable {
				badge = "[RED]"
			}
			row := fmt.Sprintf("%s%s%s%s%s %s · %s%s",
				rowStyle, marker, ansiYellow, badge, ansiReset+rowStyle,
				label, SanitizeText(ap.Reason), ansiReset)
			lines = append(lines, PadANSI(row, width))
		}
	}
	for len(lines) < height {
		lines = append(lines, strings.Repeat(" ", width))
	}
	return lines
}

func renderSessionPane(state State, width, height int) []string {
	lines := make([]string, 0, height)
	if height <= 0 {
		return lines
	}
	title := fmt.Sprintf("SESSIONS (%d)", len(state.Sessions))
	if state.ActiveSessionID != "" {
		title = fmt.Sprintf("SESSION [%s] (%d turns)", SanitizeTerminalText(state.ActiveSessionID), len(state.ActiveTurns))
	}
	lines = append(lines, paneTitle(title, state.FocusedPane == PaneSessions, width))
	avail := height - 1
	if avail <= 0 {
		return lines
	}
	if state.ActiveSessionID != "" {
		turns := state.ActiveTurns
		if len(turns) == 0 {
			lines = append(lines, PadANSI(ansiDim+"  no turns yet (press i for prompt or /run <repo> <domain> <prompt>)"+ansiReset, width))
		} else {
			start := 0
			if len(turns) > avail {
				start = len(turns) - avail
			}
			for i := start; i < len(turns) && len(lines) < height; i++ {
				tr := turns[i]
				roleColor := ansiGreen
				if strings.EqualFold(tr.Role, "user") {
					roleColor = ansiCyan
				}
				row := fmt.Sprintf("  %s[%s]%s %s", roleColor, SanitizeTerminalText(tr.Role), ansiReset, SanitizeTerminalText(tr.Content))
				lines = append(lines, PadANSI(row, width))
			}
		}
	} else if len(state.Sessions) == 0 {
		lines = append(lines, PadANSI(ansiDim+"  no sessions (use /session new [name])"+ansiReset, width))
	} else {
		start := scrollOffset(state.SelectedSession, len(state.Sessions), avail)
		for i := start; i < len(state.Sessions) && len(lines) < height; i++ {
			sess := state.Sessions[i]
			marker := "  "
			rowStyle := ""
			if i == state.SelectedSession && state.FocusedPane == PaneSessions {
				marker = "> "
				rowStyle = ansiReverse
			}
			row := fmt.Sprintf("%s%s%s (%d turns) %s%s", rowStyle, marker, SanitizeTerminalText(sess.ID), sess.Turns, SanitizeTerminalText(sess.UpdatedAt), ansiReset)
			lines = append(lines, PadANSI(row, width))
		}
	}
	for len(lines) < height {
		lines = append(lines, strings.Repeat(" ", width))
	}
	return lines
}

func renderHelpPane(width, height int) []string {
	entries := []string{
		ansiBold + ansiCyan + "ANIMUS TUI COMMANDS & KEYBINDINGS" + ansiReset,
		"  /status                       Refresh & summarize 4-ring flywheel status",
		"  /admit <id> <repo> <domain>   Admit task (KGuard fail-closed check)",
		"  /approve <id>                 Two-step red-light approval (requires receipt)",
		"  /reject <id> <reason>         Two-step red-light rejection with reason",
		"  /pump                         Run live AutoPump tick & reload snapshots",
		"  /sessions                     List & focus persistent agent sessions",
		"  /session new [name]           Create & select a persistent session",
		"  /session use <id>             Switch active session from session.Store",
		"  /run <repo> <domain> <prompt> Gate, dispatch & record turn in session",
		"  /ask <prompt>                 Run native streaming agent turn with tools",
		"  /help | /quit                 Toggle help panel | Exit TUI cleanly",
		"  Keys: j/k select · Tab pane · i prompt · / cmd · r refresh · q quit",
	}
	lines := make([]string, 0, height)
	for i := 0; i < height; i++ {
		if i < len(entries) {
			lines = append(lines, PadANSI(entries[i], width))
		} else {
			lines = append(lines, strings.Repeat(" ", width))
		}
	}
	return lines
}

func renderStatusLine(state State) string {
	msg := SanitizeText(state.StatusLine)
	if msg == "" {
		msg = "Ready"
	}
	if state.StatusIsError {
		return ansiBold + ansiRed + "ERR " + msg + ansiReset
	}
	return ansiGreen + "OK  " + ansiReset + ansiWhite + msg + ansiReset
}

func renderPromptLine(state State) string {
	if state.InputMode {
		return ansiBold + ansiCyan + "> " + ansiReset + SanitizeTerminalText(state.Input) + "_"
	}
	if state.ActiveSessionID != "" {
		return ansiDim + "> [sess:" + SanitizeTerminalText(state.ActiveSessionID) + "] i prompt | /run <repo> <domain> <prompt> | /sessions | /pump | /help | /quit" + ansiReset
	}
	return ansiDim + "> /status | /admit | /approve | /reject | /pump | /sessions | /run | /help | /quit" + ansiReset
}

func scrollOffset(selected, total, visible int) int {
	if visible <= 0 || total <= visible || selected < visible {
		return 0
	}
	offset := selected - visible + 1
	if offset < 0 {
		return 0
	}
	if offset > total-visible {
		return total - visible
	}
	return offset
}
