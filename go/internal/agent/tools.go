package agent

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"

	"github.com/veritaswiki/animus/go/internal/crypto"
	"github.com/veritaswiki/animus/go/internal/kguard"
)

const (
	defaultMaxToolOutputBytes       = 32 * 1024
	defaultMaxFileReadBytes   int64 = 256 * 1024
	defaultMaxListEntries           = 200
	defaultMaxGrepMatches           = 100
	maxGrepFileBytes          int64 = 1 << 20
)

var (
	ErrWorkspaceEscape         = errors.New("path escapes workspace root")
	ErrUnknownTool             = errors.New("unknown tool")
	ErrApprovalRequired        = errors.New("explicit approval token required for mutating tool")
	ErrMutatingToolGateMissing = errors.New("kguard gate required for mutating tool")
	ErrMutatingToolDenied      = errors.New("kguard denied mutating tool execution")
)

type ToolRisk string

const (
	RiskReadOnly ToolRisk = "read_only"
	RiskMutating ToolRisk = "mutating"
)

type ToolHandler func(ctx context.Context, args json.RawMessage) (string, error)

type ToolDefinition struct {
	Spec    ToolSpec
	Risk    ToolRisk
	Execute ToolHandler
}

type ToolRegistryConfig struct {
	WorkspaceRoot    string
	Gate             *kguard.AxiomReachabilityGate
	Repo             string
	AllowMutating    bool
	MaxOutputBytes   int
	MaxFileReadBytes int64
	MaxListEntries   int
	MaxGrepMatches   int
}

type ToolRegistry struct {
	root             string
	gate             *kguard.AxiomReachabilityGate
	repo             string
	allowMutating    bool
	maxOutputBytes   int
	maxFileReadBytes int64
	maxListEntries   int
	maxGrepMatches   int
	tools            map[string]ToolDefinition
	order            []string
}

func defaultInt(v, fallback int) int {
	if v <= 0 {
		return fallback
	}
	return v
}

func NewWorkspaceToolRegistry(cfg ToolRegistryConfig) (*ToolRegistry, error) {
	rawRoot := strings.TrimSpace(cfg.WorkspaceRoot)
	if rawRoot == "" {
		rawRoot = "."
	}
	absRoot, err := filepath.Abs(rawRoot)
	if err != nil {
		return nil, fmt.Errorf("resolve workspace abs path: %w", err)
	}
	realRoot, err := filepath.EvalSymlinks(absRoot)
	if err != nil {
		return nil, fmt.Errorf("canonicalize workspace root: %w", err)
	}
	info, err := os.Stat(realRoot)
	if err != nil {
		return nil, err
	}
	if !info.IsDir() {
		return nil, fmt.Errorf("workspace root %q is not a directory", realRoot)
	}
	maxRead := cfg.MaxFileReadBytes
	if maxRead <= 0 {
		maxRead = defaultMaxFileReadBytes
	}
	repo := strings.TrimSpace(cfg.Repo)
	if repo == "" {
		repo = "animus"
	}
	r := &ToolRegistry{
		root:             realRoot,
		gate:             cfg.Gate,
		repo:             repo,
		allowMutating:    cfg.AllowMutating,
		maxOutputBytes:   defaultInt(cfg.MaxOutputBytes, defaultMaxToolOutputBytes),
		maxFileReadBytes: maxRead,
		maxListEntries:   defaultInt(cfg.MaxListEntries, defaultMaxListEntries),
		maxGrepMatches:   defaultInt(cfg.MaxGrepMatches, defaultMaxGrepMatches),
		tools:            make(map[string]ToolDefinition),
	}
	r.registerBuiltinWorkspaceTools()
	return r, nil
}

func (r *ToolRegistry) WorkspaceRoot() string {
	return r.root
}

func (r *ToolRegistry) Register(def ToolDefinition) error {
	name := strings.TrimSpace(def.Spec.Function.Name)
	if name == "" || def.Execute == nil {
		return errors.New("tool definition requires name and executor")
	}
	if def.Spec.Type == "" {
		def.Spec.Type = "function"
	}
	if def.Risk == "" {
		def.Risk = RiskMutating
	}
	if _, exists := r.tools[name]; !exists {
		r.order = append(r.order, name)
	}
	r.tools[name] = def
	return nil
}

func (r *ToolRegistry) Specs() []ToolSpec {
	out := make([]ToolSpec, 0, len(r.order))
	for _, name := range r.order {
		out = append(out, r.tools[name].Spec)
	}
	return out
}

func (r *ToolRegistry) Execute(ctx context.Context, name string, rawArgs json.RawMessage, approvalToken string) (string, error) {
	def, ok := r.tools[strings.TrimSpace(name)]
	if !ok {
		return "", fmt.Errorf("%w: %s", ErrUnknownTool, name)
	}
	if def.Risk == RiskMutating {
		if err := r.authorizeMutatingTool(name, rawArgs, approvalToken); err != nil {
			return "", err
		}
	}
	out, err := def.Execute(ctx, rawArgs)
	if err != nil {
		redactedErr, _ := crypto.RedactSensitive(err.Error())
		return "", errors.New(redactedErr)
	}
	return r.scrubAndCap(out), nil
}

func (r *ToolRegistry) authorizeMutatingTool(name string, rawArgs json.RawMessage, approvalToken string) error {
	if r.gate == nil {
		return fmt.Errorf("%w: %s", ErrMutatingToolGateMissing, name)
	}
	if !r.allowMutating && strings.TrimSpace(approvalToken) == "" {
		return fmt.Errorf("%w: %s", ErrApprovalRequired, name)
	}
	var parsed map[string]any
	_ = json.Unmarshal(rawArgs, &parsed)
	var modifiedPaths []string
	if p, ok := parsed["path"].(string); ok && strings.TrimSpace(p) != "" {
		modifiedPaths = append(modifiedPaths, strings.TrimSpace(p))
	}
	var argv []string
	if rawArgv, ok := parsed["argv"].([]any); ok {
		for _, item := range rawArgv {
			if s, ok := item.(string); ok {
				argv = append(argv, s)
			}
		}
	}
	verdict := r.gate.Evaluate(kguard.PolicyEvaluationRequest{
		Repo:          r.repo,
		ModifiedPaths: modifiedPaths,
		InlineText:    string(rawArgs),
		Argv:          argv,
		NowUTC:        time.Now().UTC().Format(time.RFC3339),
	})
	if !verdict.IsAllow() {
		return fmt.Errorf("%w [%s]: %s", ErrMutatingToolDenied, verdict.Code, verdict.Reason)
	}
	return nil
}

func (r *ToolRegistry) scrubAndCap(raw string) string {
	redacted, _ := crypto.RedactSensitive(raw)
	if len(redacted) <= r.maxOutputBytes {
		return redacted
	}
	suffix := "\n[truncated]"
	cut := max(r.maxOutputBytes-len(suffix), 0)
	return redacted[:cut] + suffix
}

func ResolveWorkspacePath(canonicalRoot, rawPath string) (string, error) {
	if strings.ContainsRune(rawPath, '\x00') {
		return "", fmt.Errorf("%w: null byte forbidden", ErrWorkspaceEscape)
	}
	trimmed := strings.TrimSpace(rawPath)
	if trimmed == "" || trimmed == "." {
		return canonicalRoot, nil
	}
	candidate := filepath.Clean(trimmed)
	if !filepath.IsAbs(trimmed) {
		candidate = filepath.Join(canonicalRoot, candidate)
	}
	if !isWithinRoot(canonicalRoot, candidate) {
		return "", fmt.Errorf("%w: %s", ErrWorkspaceEscape, trimmed)
	}
	realPath, err := filepath.EvalSymlinks(candidate)
	if err != nil {
		return "", err
	}
	if !isWithinRoot(canonicalRoot, realPath) {
		return "", fmt.Errorf("%w: symlink target outside workspace", ErrWorkspaceEscape)
	}
	return realPath, nil
}

func isWithinRoot(canonicalRoot, target string) bool {
	rel, err := filepath.Rel(canonicalRoot, target)
	if err != nil {
		return false
	}
	return rel == "." || (rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) && !filepath.IsAbs(rel))
}

func makeToolSpec(name, desc string, props map[string]any, req []string) ToolSpec {
	params := map[string]any{"type": "object", "properties": props}
	if len(req) > 0 {
		params["required"] = req
	}
	return ToolSpec{Type: "function", Function: ToolFunctionSpec{Name: name, Description: desc, Parameters: params}}
}

func (r *ToolRegistry) registerBuiltinWorkspaceTools() {
	strProp := map[string]any{"type": "string"}
	intProp := map[string]any{"type": "integer"}
	_ = r.Register(ToolDefinition{
		Risk:    RiskReadOnly,
		Spec:    makeToolSpec("read_file", "Read a UTF-8 file inside the workspace with optional 1-based line range.", map[string]any{"path": strProp, "start_line": intProp, "end_line": intProp}, []string{"path"}),
		Execute: r.execReadFile,
	})
	_ = r.Register(ToolDefinition{
		Risk:    RiskReadOnly,
		Spec:    makeToolSpec("list_files", "List relative file paths inside a workspace subdirectory.", map[string]any{"dir": strProp, "max_entries": intProp}, nil),
		Execute: r.execListFiles,
	})
	_ = r.Register(ToolDefinition{
		Risk:    RiskReadOnly,
		Spec:    makeToolSpec("grep_files", "Search text files in the workspace matching a regular expression.", map[string]any{"pattern": strProp, "dir": strProp, "max_matches": intProp}, []string{"pattern"}),
		Execute: r.execGrepFiles,
	})
}

type readFileArgs struct {
	Path      string `json:"path"`
	StartLine int    `json:"start_line"`
	EndLine   int    `json:"end_line"`
}

func (r *ToolRegistry) execReadFile(_ context.Context, rawArgs json.RawMessage) (string, error) {
	var args readFileArgs
	if err := json.Unmarshal(rawArgs, &args); err != nil {
		return "", fmt.Errorf("invalid read_file arguments: %w", err)
	}
	if strings.TrimSpace(args.Path) == "" {
		return "", errors.New("read_file requires path")
	}
	realPath, err := ResolveWorkspacePath(r.root, args.Path)
	if err != nil {
		return "", err
	}
	info, err := os.Stat(realPath)
	if err != nil {
		return "", err
	}
	if !info.Mode().IsRegular() {
		return "", errors.New("read_file target is not a regular file")
	}
	f, err := os.Open(realPath)
	if err != nil {
		return "", err
	}
	defer func() { _ = f.Close() }()

	raw, err := io.ReadAll(io.LimitReader(f, r.maxFileReadBytes+1))
	if err != nil {
		return "", err
	}
	truncated := int64(len(raw)) > r.maxFileReadBytes
	if truncated {
		raw = raw[:r.maxFileReadBytes]
	}
	text := string(raw)
	if args.StartLine > 0 || args.EndLine > 0 {
		text = sliceLines(text, args.StartLine, args.EndLine)
	}
	if truncated {
		text += "\n[file truncated]"
	}
	return text, nil
}

func sliceLines(text string, startLine, endLine int) string {
	lines := strings.Split(text, "\n")
	start := max(startLine, 1)
	end := endLine
	if end <= 0 || end > len(lines) {
		end = len(lines)
	}
	if start > len(lines) || start > end {
		return ""
	}
	return strings.Join(lines[start-1:end], "\n")
}

type listFilesArgs struct {
	Dir        string `json:"dir"`
	MaxEntries int    `json:"max_entries"`
}

func (r *ToolRegistry) execListFiles(ctx context.Context, rawArgs json.RawMessage) (string, error) {
	var args listFilesArgs
	if len(bytes.TrimSpace(rawArgs)) > 0 {
		if err := json.Unmarshal(rawArgs, &args); err != nil {
			return "", fmt.Errorf("invalid list_files arguments: %w", err)
		}
	}
	realDir, err := ResolveWorkspacePath(r.root, args.Dir)
	if err != nil {
		return "", err
	}
	limit := min(defaultInt(args.MaxEntries, r.maxListEntries), r.maxListEntries)
	var entries []string
	walkErr := filepath.WalkDir(realDir, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return nil
		}
		if ctx.Err() != nil {
			return ctx.Err()
		}
		if d.IsDir() && d.Name() == ".git" {
			return filepath.SkipDir
		}
		if d.Type()&os.ModeSymlink != 0 {
			if _, resErr := ResolveWorkspacePath(r.root, p); resErr != nil {
				return nil
			}
		}
		if d.IsDir() {
			return nil
		}
		rel, relErr := filepath.Rel(r.root, p)
		if relErr != nil || !isWithinRoot(r.root, p) {
			return nil
		}
		entries = append(entries, filepath.ToSlash(rel))
		if len(entries) >= limit {
			return io.EOF
		}
		return nil
	})
	if walkErr != nil && !errors.Is(walkErr, io.EOF) {
		return "", walkErr
	}
	sort.Strings(entries)
	return strings.Join(entries, "\n"), nil
}

type grepFilesArgs struct {
	Pattern    string `json:"pattern"`
	Dir        string `json:"dir"`
	MaxMatches int    `json:"max_matches"`
}

func (r *ToolRegistry) execGrepFiles(ctx context.Context, rawArgs json.RawMessage) (string, error) {
	var args grepFilesArgs
	if err := json.Unmarshal(rawArgs, &args); err != nil {
		return "", fmt.Errorf("invalid grep_files arguments: %w", err)
	}
	if strings.TrimSpace(args.Pattern) == "" {
		return "", errors.New("grep_files requires pattern")
	}
	re, err := regexp.Compile(args.Pattern)
	if err != nil {
		return "", fmt.Errorf("invalid grep regex: %w", err)
	}
	realDir, err := ResolveWorkspacePath(r.root, args.Dir)
	if err != nil {
		return "", err
	}
	limit := min(defaultInt(args.MaxMatches, r.maxGrepMatches), r.maxGrepMatches)
	var matches []string
	walkErr := filepath.WalkDir(realDir, func(p string, d fs.DirEntry, err error) error {
		if err != nil || d.Type()&os.ModeSymlink != 0 {
			return nil
		}
		if ctx.Err() != nil {
			return ctx.Err()
		}
		if d.IsDir() {
			if d.Name() == ".git" {
				return filepath.SkipDir
			}
			return nil
		}
		info, statErr := d.Info()
		if statErr != nil || !info.Mode().IsRegular() || info.Size() > maxGrepFileBytes {
			return nil
		}
		rel, relErr := filepath.Rel(r.root, p)
		if relErr != nil || !isWithinRoot(r.root, p) {
			return nil
		}
		matches = append(matches, grepSingleFile(p, filepath.ToSlash(rel), re, limit-len(matches))...)
		if len(matches) >= limit {
			return io.EOF
		}
		return nil
	})
	if walkErr != nil && !errors.Is(walkErr, io.EOF) {
		return "", walkErr
	}
	return strings.Join(matches, "\n"), nil
}

func grepSingleFile(fullPath, relPath string, re *regexp.Regexp, remaining int) []string {
	if remaining <= 0 {
		return nil
	}
	f, err := os.Open(fullPath)
	if err != nil {
		return nil
	}
	defer func() { _ = f.Close() }()

	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 4096), 64*1024)
	var out []string
	lineNum := 0
	for sc.Scan() {
		lineNum++
		line := sc.Text()
		if strings.IndexByte(line, 0) >= 0 {
			return nil
		}
		if re.MatchString(line) {
			out = append(out, fmt.Sprintf("%s:%d:%s", relPath, lineNum, line))
			if len(out) >= remaining {
				break
			}
		}
	}
	return out
}
