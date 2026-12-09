package tui

import (
	"errors"
	"fmt"
	"strings"
	"unicode/utf8"

	"github.com/veritaswiki/animus/go/internal/flywheel"
)

type PaneID int

const (
	PaneTasks PaneID = iota
	PaneEvents
	PaneApprovals
	PaneSessions
)

const maxInputRunes = 512

type KeyKind int

const (
	KeyRune KeyKind = iota
	KeyEnter
	KeyEscape
	KeyBackspace
	KeyTab
	KeyUp
	KeyDown
	KeyCtrlC
)

type KeyEvent struct {
	Kind KeyKind
	Rune rune
}

type ActionKind int

const (
	ActionNone ActionKind = iota
	ActionRefresh
	ActionExecute
	ActionConfirm
	ActionCancel
	ActionQuit
)

type Action struct {
	Kind    ActionKind
	Command string
}

type CommandKind string

const (
	CmdStatus     CommandKind = "status"
	CmdAdmit      CommandKind = "admit"
	CmdApprove    CommandKind = "approve"
	CmdReject     CommandKind = "reject"
	CmdPump       CommandKind = "pump"
	CmdHelp       CommandKind = "help"
	CmdQuit       CommandKind = "quit"
	CmdConfirm    CommandKind = "confirm"
	CmdCancel     CommandKind = "cancel"
	CmdSessions   CommandKind = "sessions"
	CmdSessionNew CommandKind = "session_new"
	CmdSessionUse CommandKind = "session_use"
	CmdRun        CommandKind = "run"
	CmdAsk        CommandKind = "ask"
)

type SlashCommand struct {
	Kind      CommandKind
	TaskID    string
	Repo      string
	Domains   []string
	Reason    string
	SessionID string
	Prompt    string
	Raw       string
}

type PendingConfirm struct {
	Action string
	TaskID string
	Reason string
	Prompt string
}

type SessionSummary struct {
	ID        string
	Turns     int
	UpdatedAt string
}

type SessionTurnPreview struct {
	Index     int
	Role      string
	Content   string
	Timestamp string
}

type State struct {
	Overview         flywheel.OverviewResponse
	Sessions         []SessionSummary
	ActiveSessionID  string
	ActiveTurns      []SessionTurnPreview
	ExecutorWarning  string
	FocusedPane      PaneID
	SelectedTask     int
	SelectedEvent    int
	SelectedApproval int
	SelectedSession  int
	Input            string
	InputMode        bool
	ShowHelp         bool
	StatusLine       string
	StatusIsError    bool
	PendingConfirm   *PendingConfirm
	QuitRequested    bool
}

func NewState(overview flywheel.OverviewResponse) State {
	return ClampSelection(State{
		Overview:    overview,
		FocusedPane: PaneTasks,
		StatusLine:  "Ready · Tab switch pane · j/k select · / command · r refresh · q quit",
	})
}

func ClampSelection(s State) State {
	s.SelectedTask = clampIndex(s.SelectedTask, len(s.Overview.Tasks))
	s.SelectedEvent = clampIndex(s.SelectedEvent, len(s.Overview.RecentEvents))
	s.SelectedApproval = clampIndex(s.SelectedApproval, len(s.Overview.Approvals))
	s.SelectedSession = clampIndex(s.SelectedSession, len(s.Sessions))
	return s
}

func clampIndex(idx, total int) int {
	if total <= 0 || idx < 0 {
		return 0
	}
	if idx >= total {
		return total - 1
	}
	return idx
}

func ParseSlashCommand(raw string) (SlashCommand, error) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return SlashCommand{}, errors.New("empty command")
	}
	if !strings.HasPrefix(trimmed, "/") {
		return SlashCommand{}, errors.New("commands must start with '/' (try /help)")
	}
	fields := strings.Fields(trimmed)
	cmdName := strings.ToLower(fields[0])
	switch cmdName {
	case "/status":
		return SlashCommand{Kind: CmdStatus, Raw: trimmed}, nil
	case "/pump":
		return SlashCommand{Kind: CmdPump, Raw: trimmed}, nil
	case "/help", "/?":
		return SlashCommand{Kind: CmdHelp, Raw: trimmed}, nil
	case "/quit", "/exit":
		return SlashCommand{Kind: CmdQuit, Raw: trimmed}, nil
	case "/confirm":
		return SlashCommand{Kind: CmdConfirm, Raw: trimmed}, nil
	case "/cancel":
		return SlashCommand{Kind: CmdCancel, Raw: trimmed}, nil
	case "/admit":
		if len(fields) < 4 {
			return SlashCommand{}, errors.New("usage: /admit <id> <repo> <domain[,domain2]>")
		}
		domains := parseDomainArgs(fields[3:])
		if len(domains) == 0 {
			return SlashCommand{}, errors.New("usage: /admit <id> <repo> <domain[,domain2]>")
		}
		return SlashCommand{
			Kind:    CmdAdmit,
			TaskID:  fields[1],
			Repo:    fields[2],
			Domains: domains,
			Raw:     trimmed,
		}, nil
	case "/approve":
		if len(fields) != 2 {
			return SlashCommand{}, errors.New("usage: /approve <id>")
		}
		return SlashCommand{
			Kind:   CmdApprove,
			TaskID: fields[1],
			Raw:    trimmed,
		}, nil
	case "/reject":
		if len(fields) < 3 {
			return SlashCommand{}, errors.New("usage: /reject <id> <reason>")
		}
		reason := strings.TrimSpace(strings.Join(fields[2:], " "))
		if reason == "" {
			return SlashCommand{}, errors.New("usage: /reject <id> <reason>")
		}
		return SlashCommand{
			Kind:   CmdReject,
			TaskID: fields[1],
			Reason: reason,
			Raw:    trimmed,
		}, nil
	case "/sessions":
		return SlashCommand{Kind: CmdSessions, Raw: trimmed}, nil
	case "/session":
		if len(fields) < 2 {
			return SlashCommand{}, errors.New("usage: /session <new [name]|use <id>>")
		}
		sub := strings.ToLower(fields[1])
		switch sub {
		case "new":
			name := ""
			if len(fields) >= 3 {
				name = fields[2]
			}
			return SlashCommand{Kind: CmdSessionNew, SessionID: name, Raw: trimmed}, nil
		case "use":
			if len(fields) != 3 {
				return SlashCommand{}, errors.New("usage: /session use <id>")
			}
			return SlashCommand{Kind: CmdSessionUse, SessionID: fields[2], Raw: trimmed}, nil
		default:
			return SlashCommand{}, errors.New("usage: /session <new [name]|use <id>>")
		}
	case "/run":
		if len(fields) < 4 {
			return SlashCommand{}, errors.New("usage: /run <repo> <domain[,domain2]> <prompt>")
		}
		domains := parseDomainArgs([]string{fields[2]})
		prompt := strings.TrimSpace(strings.Join(fields[3:], " "))
		if len(domains) == 0 || prompt == "" {
			return SlashCommand{}, errors.New("usage: /run <repo> <domain[,domain2]> <prompt>")
		}
		return SlashCommand{
			Kind:    CmdRun,
			Repo:    fields[1],
			Domains: domains,
			Prompt:  prompt,
			Raw:     trimmed,
		}, nil
	case "/ask":
		prompt := strings.TrimSpace(strings.Join(fields[1:], " "))
		if prompt == "" {
			return SlashCommand{}, errors.New("usage: /ask <prompt>")
		}
		return SlashCommand{
			Kind:   CmdAsk,
			Prompt: prompt,
			Raw:    trimmed,
		}, nil
	default:
		return SlashCommand{}, fmt.Errorf("unknown command %q (supported: /status, /admit, /approve, /reject, /pump, /sessions, /session, /run, /ask, /help, /quit)", cmdName)
	}
}

func parseDomainArgs(args []string) []string {
	out := make([]string, 0, len(args))
	for _, a := range args {
		for _, part := range strings.Split(a, ",") {
			if p := strings.TrimSpace(part); p != "" {
				out = append(out, p)
			}
		}
	}
	return out
}

func HandleKey(s State, key KeyEvent) (State, Action) {
	if key.Kind == KeyCtrlC {
		s.QuitRequested = true
		return s, Action{Kind: ActionQuit}
	}
	if s.InputMode {
		return handleInputKey(s, key)
	}
	if s.PendingConfirm != nil {
		switch key.Kind {
		case KeyEnter:
			return s, Action{Kind: ActionConfirm}
		case KeyEscape:
			s.PendingConfirm = nil
			s.StatusLine = "Red-light confirmation cancelled"
			s.StatusIsError = false
			return s, Action{Kind: ActionCancel}
		case KeyRune:
			if key.Rune == 'y' || key.Rune == 'Y' {
				return s, Action{Kind: ActionConfirm}
			}
			if key.Rune == 'n' || key.Rune == 'N' {
				s.PendingConfirm = nil
				s.StatusLine = "Red-light confirmation cancelled"
				s.StatusIsError = false
				return s, Action{Kind: ActionCancel}
			}
			if key.Rune == '/' {
				s.InputMode = true
				s.Input = "/"
				return s, Action{Kind: ActionNone}
			}
		}
		return s, Action{Kind: ActionNone}
	}

	switch key.Kind {
	case KeyTab:
		s.FocusedPane = (s.FocusedPane + 1) % 4
		return s, Action{Kind: ActionNone}
	case KeyDown:
		return moveSelection(s, 1), Action{Kind: ActionNone}
	case KeyUp:
		return moveSelection(s, -1), Action{Kind: ActionNone}
	case KeyEscape:
		if s.ShowHelp {
			s.ShowHelp = false
		}
		return s, Action{Kind: ActionNone}
	case KeyRune:
		switch key.Rune {
		case 'j':
			return moveSelection(s, 1), Action{Kind: ActionNone}
		case 'k':
			return moveSelection(s, -1), Action{Kind: ActionNone}
		case 'r':
			return s, Action{Kind: ActionRefresh}
		case 'q':
			s.QuitRequested = true
			return s, Action{Kind: ActionQuit}
		case '/', ':':
			s.InputMode = true
			s.Input = "/"
			return s, Action{Kind: ActionNone}
		case 'i':
			s.InputMode = true
			s.Input = ""
			return s, Action{Kind: ActionNone}
		case '?':
			s.ShowHelp = !s.ShowHelp
			return s, Action{Kind: ActionNone}
		}
	}
	return s, Action{Kind: ActionNone}
}

func handleInputKey(s State, key KeyEvent) (State, Action) {
	switch key.Kind {
	case KeyEscape:
		s.InputMode = false
		s.Input = ""
		return s, Action{Kind: ActionNone}
	case KeyEnter:
		cmd := strings.TrimSpace(s.Input)
		s.InputMode = false
		s.Input = ""
		if cmd == "" {
			return s, Action{Kind: ActionNone}
		}
		return s, Action{Kind: ActionExecute, Command: cmd}
	case KeyBackspace:
		if s.Input != "" {
			_, size := utf8.DecodeLastRuneInString(s.Input)
			if size > 0 {
				s.Input = s.Input[:len(s.Input)-size]
			}
		}
		return s, Action{Kind: ActionNone}
	case KeyRune:
		if key.Rune >= 0x20 && key.Rune != 0x7f && utf8.RuneCountInString(s.Input) < maxInputRunes {
			s.Input += string(key.Rune)
		}
		return s, Action{Kind: ActionNone}
	}
	return s, Action{Kind: ActionNone}
}

func moveSelection(s State, delta int) State {
	switch s.FocusedPane {
	case PaneTasks:
		s.SelectedTask += delta
	case PaneEvents:
		s.SelectedEvent += delta
	case PaneApprovals:
		s.SelectedApproval += delta
	case PaneSessions:
		s.SelectedSession += delta
	}
	return ClampSelection(s)
}

func ParseKeyBytes(buf []byte) ([]KeyEvent, int) {
	events := make([]KeyEvent, 0, 4)
	i := 0
	for i < len(buf) {
		b := buf[i]
		switch b {
		case 0x03:
			events = append(events, KeyEvent{Kind: KeyCtrlC})
			i++
		case '\r', '\n':
			events = append(events, KeyEvent{Kind: KeyEnter})
			i++
		case '\t':
			events = append(events, KeyEvent{Kind: KeyTab})
			i++
		case 0x7f, 0x08:
			events = append(events, KeyEvent{Kind: KeyBackspace})
			i++
		case 0x1b:
			if i+2 < len(buf) && (buf[i+1] == '[' || buf[i+1] == 'O') {
				switch buf[i+2] {
				case 'A':
					events = append(events, KeyEvent{Kind: KeyUp})
					i += 3
					continue
				case 'B':
					events = append(events, KeyEvent{Kind: KeyDown})
					i += 3
					continue
				case 'Z':
					events = append(events, KeyEvent{Kind: KeyTab})
					i += 3
					continue
				}
				j := i + 2
				for j < len(buf) && (buf[j] < 0x40 || buf[j] > 0x7e) {
					j++
				}
				if j < len(buf) {
					i = j + 1
					continue
				}
				return events, i
			}
			events = append(events, KeyEvent{Kind: KeyEscape})
			i++
		default:
			if b < 0x20 {
				i++
				continue
			}
			r, size := utf8.DecodeRune(buf[i:])
			if r == utf8.RuneError && size == 1 {
				if !utf8.FullRune(buf[i:]) {
					return events, i
				}
				i++
				continue
			}
			events = append(events, KeyEvent{Kind: KeyRune, Rune: r})
			i += size
		}
	}
	return events, i
}
