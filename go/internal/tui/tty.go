package tui

import (
	"bufio"
	"context"
	"io"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"sync"
	"time"
)

func enterTerminalSession(in io.Reader, out io.Writer) func() {
	var restoreStty func()
	if f, ok := in.(*os.File); ok && isTerminalFile(f) {
		restoreStty = enableRawTTY(f)
	}
	_, _ = io.WriteString(out, altScreenEnter)
	var once sync.Once
	return func() {
		once.Do(func() {
			_, _ = io.WriteString(out, altScreenExit)
			if restoreStty != nil {
				restoreStty()
			}
		})
	}
}

func isTerminalFile(f *os.File) bool {
	if f == nil {
		return false
	}
	info, err := f.Stat()
	if err != nil {
		return false
	}
	return info.Mode()&os.ModeCharDevice != 0
}

func enableRawTTY(f *os.File) func() {
	saved, err := runStty(f, "-g")
	if err != nil || strings.TrimSpace(saved) == "" {
		return nil
	}
	if _, err := runStty(f, "raw", "-echo"); err != nil {
		return nil
	}
	state := strings.TrimSpace(saved)
	return func() {
		_, _ = runStty(f, state)
	}
}

func runStty(f *os.File, args ...string) (string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 500*time.Millisecond)
	defer cancel()
	cmd := exec.CommandContext(ctx, "stty", args...)
	cmd.Stdin = f
	out, err := cmd.Output()
	if err != nil {
		return "", err
	}
	return string(out), nil
}

func resolveViewportSize(cfg Config, in io.Reader) (int, int) {
	w, h := cfg.Width, cfg.Height
	if w > 0 && h > 0 {
		return w, h
	}
	if f, ok := in.(*os.File); ok && isTerminalFile(f) {
		if out, err := runStty(f, "size"); err == nil {
			parts := strings.Fields(out)
			if len(parts) == 2 {
				rows, errR := strconv.Atoi(parts[0])
				cols, errC := strconv.Atoi(parts[1])
				if errR == nil && errC == nil && rows > 0 && cols > 0 {
					if w <= 0 {
						w = cols
					}
					if h <= 0 {
						h = rows
					}
				}
			}
		}
	}
	if w <= 0 {
		if cols, err := strconv.Atoi(strings.TrimSpace(os.Getenv("COLUMNS"))); err == nil && cols > 0 {
			w = cols
		} else {
			w = defaultWidth
		}
	}
	if h <= 0 {
		if rows, err := strconv.Atoi(strings.TrimSpace(os.Getenv("LINES"))); err == nil && rows > 0 {
			h = rows
		} else {
			h = defaultHeight
		}
	}
	return w, h
}

func readKeysLoop(ctx context.Context, in io.Reader, keyCh chan<- KeyEvent, eofCh chan<- struct{}) {
	defer close(eofCh)
	if f, ok := in.(*os.File); ok && isTerminalFile(f) {
		buf := make([]byte, 64)
		var pending []byte
		for {
			n, err := f.Read(buf)
			if n > 0 {
				pending = append(pending, buf[:n]...)
				events, consumed := ParseKeyBytes(pending)
				pending = pending[consumed:]
				for _, ev := range events {
					select {
					case keyCh <- ev:
					case <-ctx.Done():
						return
					}
				}
			}
			if err != nil {
				return
			}
		}
	}
	scanner := bufio.NewScanner(in)
	for scanner.Scan() {
		line := scanner.Text()
		events, _ := ParseKeyBytes([]byte(line + "\n"))
		for _, ev := range events {
			select {
			case keyCh <- ev:
			case <-ctx.Done():
				return
			}
		}
	}
}
