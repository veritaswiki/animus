package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"strings"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// SubscribeEvents streams Server-Sent Events from GET /api/v1/events (over UDS or HTTP/HTTPS)
// and invokes onEvent for each decoded protocol.DaemonStreamEvent.
// Callers must marshal UI mutations onto the main thread using win.Update(func()).
func (c *Client) SubscribeEvents(ctx context.Context, onEvent func(protocol.DaemonStreamEvent)) error {
	_, sseClient, baseURL, token, mode := c.snapshotHTTP()
	if mode == ModeOffline {
		return errors.New("daemon client is offline")
	}
	token = c.effectiveBearerToken(mode, token)

	req, err := http.NewRequestWithContext(ctx, http.MethodGet, baseURL+"/api/v1/events", nil)
	if err != nil {
		return err
	}
	req.Header.Set("Accept", "text/event-stream")
	req.Header.Set("Cache-Control", "no-cache")
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}

	resp, err := sseClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("SSE /api/v1/events returned HTTP %d", resp.StatusCode)
	}
	return ParseSSEStream(resp.Body, onEvent)
}

// ParseSSEStream reads a standard text/event-stream body and emits decoded DaemonStreamEvents.
func ParseSSEStream(r io.Reader, onEvent func(protocol.DaemonStreamEvent)) error {
	scanner := bufio.NewScanner(r)
	// Allow large GenUI cards / diffs up to 2 MiB per SSE line.
	scanner.Buffer(make([]byte, 64*1024), 2*1024*1024)

	var (
		eventName string
		dataLines []string
	)

	flush := func() {
		if len(dataLines) == 0 {
			eventName = ""
			return
		}
		payload := strings.Join(dataLines, "\n")
		dataLines = dataLines[:0]

		var ev protocol.DaemonStreamEvent
		if err := json.Unmarshal([]byte(payload), &ev); err != nil {
			slog.Warn("ignoring malformed SSE DaemonStreamEvent frame", "err", err)
		} else {
			if ev.Event == "" && eventName != "" {
				ev.Event = protocol.DaemonStreamEventType(eventName)
			}
			if ev.Event != "" && onEvent != nil {
				onEvent(ev)
			}
		}
		eventName = ""
	}

	for scanner.Scan() {
		line := scanner.Text()
		if line == "" {
			flush()
			continue
		}
		if strings.HasPrefix(line, ":") {
			continue // SSE heartbeat comment
		}
		if after, ok := strings.CutPrefix(line, "event:"); ok {
			eventName = strings.TrimSpace(after)
		} else if after, ok := strings.CutPrefix(line, "data:"); ok {
			dataLines = append(dataLines, strings.TrimPrefix(after, " "))
		}
	}
	flush()
	return scanner.Err()
}
