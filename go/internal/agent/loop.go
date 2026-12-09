package agent

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/veritaswiki/animus/go/internal/crypto"
	"github.com/veritaswiki/animus/go/internal/session"
)

const (
	DefaultStaticSystemPrefix = "You are Animus, a deterministic terminal coding agent. Use provided workspace tools accurately, keep responses concise, and never fabricate file contents."
	defaultMaxAgentSteps      = 8
	hardMaxAgentSteps         = 32
)

var (
	ErrEmptyPrompt      = errors.New("agent prompt is required")
	ErrMaxStepsExceeded = errors.New("agent turn exceeded maximum tool steps")
)

type EventKind string

const (
	EventDelta      EventKind = "delta"
	EventToolCall   EventKind = "tool_call"
	EventToolResult EventKind = "tool_result"
	EventTurnDone   EventKind = "turn_done"
)

type TurnEvent struct {
	Kind      EventKind
	Step      int
	Delta     string
	ToolName  string
	ToolArgs  string
	ToolOut   string
	ToolError string
}

type TurnRequest struct {
	Prompt        string
	SessionID     string
	SystemPrefix  string
	MaxSteps      int
	ApprovalToken string
	OnEvent       func(TurnEvent)
}

type TurnResult struct {
	SessionID         string `json:"sessionId,omitempty"`
	Model             string `json:"model"`
	StaticPrefixHash  string `json:"staticPrefixHash"`
	FinalText         string `json:"finalText"`
	Steps             int    `json:"steps"`
	ToolCallsExecuted int    `json:"toolCallsExecuted"`
}

type Runner struct {
	client       *Client
	tools        *ToolRegistry
	store        *session.Store
	staticPrefix string
}

func NewRunner(client *Client, tools *ToolRegistry, store *session.Store, staticPrefix string) (*Runner, error) {
	if client == nil {
		return nil, errors.New("agent client is required")
	}
	prefix := strings.TrimSpace(staticPrefix)
	if prefix == "" {
		prefix = DefaultStaticSystemPrefix
	}
	return &Runner{
		client:       client,
		tools:        tools,
		store:        store,
		staticPrefix: prefix,
	}, nil
}

func (r *Runner) StaticPrefix() string {
	return r.staticPrefix
}

func (r *Runner) RunTurn(ctx context.Context, req TurnRequest) (TurnResult, error) {
	if ctx == nil {
		ctx = context.Background()
	}
	prompt := strings.TrimSpace(req.Prompt)
	if prompt == "" {
		return TurnResult{}, ErrEmptyPrompt
	}
	if err := ValidateModelID(r.client.Model()); err != nil {
		return TurnResult{}, err
	}

	prefix := r.staticPrefix
	if override := strings.TrimSpace(req.SystemPrefix); override != "" {
		prefix = override
	}
	prefixHash := session.ComputeStaticPrefixHash(prefix)

	maxSteps := req.MaxSteps
	if maxSteps <= 0 {
		maxSteps = defaultMaxAgentSteps
	}
	if maxSteps > hardMaxAgentSteps {
		maxSteps = hardMaxAgentSteps
	}

	var sess *session.SessionState
	messages := []Message{{Role: "system", Content: prefix}}

	sessionID := strings.TrimSpace(req.SessionID)
	if r.store != nil && sessionID != "" {
		loaded, err := r.loadOrCreateSession(sessionID, prefix)
		if err != nil {
			return TurnResult{}, err
		}
		sess = loaded
		for _, turn := range sess.Turns {
			if turn.Role == "user" || turn.Role == "assistant" {
				messages = append(messages, Message{
					Role:    turn.Role,
					Content: turn.Content,
				})
			}
		}
	}

	redactedPrompt, _ := crypto.RedactSensitive(prompt)
	messages = append(messages, Message{Role: "user", Content: redactedPrompt})

	var toolSpecs []ToolSpec
	if r.tools != nil {
		toolSpecs = r.tools.Specs()
	}

	totalToolCalls := 0
	for step := 1; step <= maxSteps; step++ {
		if err := ctx.Err(); err != nil {
			return TurnResult{}, err
		}
		res, err := r.client.StreamChatCompletion(ctx, ChatRequest{
			Model:    r.client.Model(),
			Messages: messages,
			Tools:    toolSpecs,
			Stream:   true,
		}, func(delta StreamDelta) error {
			if req.OnEvent != nil && delta.Content != "" {
				req.OnEvent(TurnEvent{
					Kind:  EventDelta,
					Step:  step,
					Delta: delta.Content,
				})
			}
			return nil
		})
		if err != nil {
			return TurnResult{}, err
		}

		if len(res.ToolCalls) == 0 {
			finalText, _ := crypto.RedactSensitive(res.Content)
			if sess != nil {
				if err := r.persistTurns(sess, prefix, redactedPrompt, finalText); err != nil {
					return TurnResult{}, err
				}
			}
			if req.OnEvent != nil {
				req.OnEvent(TurnEvent{
					Kind:  EventTurnDone,
					Step:  step,
					Delta: finalText,
				})
			}
			return TurnResult{
				SessionID:         sessionID,
				Model:             r.client.Model(),
				StaticPrefixHash:  prefixHash,
				FinalText:         finalText,
				Steps:             step,
				ToolCallsExecuted: totalToolCalls,
			}, nil
		}

		messages = append(messages, Message{
			Role:      "assistant",
			Content:   res.Content,
			ToolCalls: res.ToolCalls,
		})

		for _, tc := range res.ToolCalls {
			totalToolCalls++
			redactedArgs, _ := crypto.RedactSensitive(tc.Function.Arguments)
			if req.OnEvent != nil {
				req.OnEvent(TurnEvent{
					Kind:     EventToolCall,
					Step:     step,
					ToolName: tc.Function.Name,
					ToolArgs: redactedArgs,
				})
			}
			toolOut, toolErr := r.executeToolCall(ctx, tc, req.ApprovalToken)
			errMsg := ""
			if toolErr != nil {
				errMsg = toolErr.Error()
				toolOut = "tool error: " + errMsg
			}
			if req.OnEvent != nil {
				req.OnEvent(TurnEvent{
					Kind:      EventToolResult,
					Step:      step,
					ToolName:  tc.Function.Name,
					ToolOut:   toolOut,
					ToolError: errMsg,
				})
			}
			messages = append(messages, Message{
				Role:       "tool",
				ToolCallID: tc.ID,
				Name:       tc.Function.Name,
				Content:    toolOut,
			})
		}
	}

	return TurnResult{}, fmt.Errorf("%w (%d)", ErrMaxStepsExceeded, maxSteps)
}

func (r *Runner) executeToolCall(ctx context.Context, tc ToolCall, approvalToken string) (string, error) {
	if r.tools == nil {
		return "", fmt.Errorf("%w: no tool registry configured", ErrUnknownTool)
	}
	rawArgs := json.RawMessage(strings.TrimSpace(tc.Function.Arguments))
	if len(rawArgs) == 0 {
		rawArgs = json.RawMessage("{}")
	}
	return r.tools.Execute(ctx, tc.Function.Name, rawArgs, approvalToken)
}

func (r *Runner) loadOrCreateSession(sessionID, prefix string) (*session.SessionState, error) {
	sess, err := r.store.Load(sessionID)
	if err == nil {
		if err := session.VerifyStaticPrefix(sess, prefix); err != nil {
			return nil, err
		}
		return sess, nil
	}
	if !errors.Is(err, session.ErrSessionNotFound) {
		return nil, err
	}
	created, err := session.NewSessionState(sessionID, prefix)
	if err != nil {
		return nil, err
	}
	if err := r.store.Save(created); err != nil {
		return nil, err
	}
	return created, nil
}

func (r *Runner) persistTurns(sess *session.SessionState, prefix, prompt, finalText string) error {
	meta := map[string]string{"model": r.client.Model()}
	if err := session.AppendTurn(sess, "user", prompt, prefix, meta); err != nil {
		return err
	}
	if err := session.AppendTurn(sess, "assistant", finalText, prefix, meta); err != nil {
		return err
	}
	return r.store.Save(sess)
}
