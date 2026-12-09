package swarm

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"regexp"
	"sort"
	"strconv"
	"strings"
)

const MaxAxiomPackBytes = 4096

const (
	VerdictPass = "PASS"
	VerdictFail = "FAIL"
)

type AxiomItem struct {
	ID       string   `json:"id"`
	Title    string   `json:"title"`
	Rule     string   `json:"rule"`
	Private  bool     `json:"private,omitempty"`
	Bindings []string `json:"bindings,omitempty"`
}

type CompiledAxiomPack struct {
	Bytes         []byte
	SHA256        string
	AxiomIDs      []string
	PublicRepo    bool
	RedactedCount int
}

type AxiomReceipt struct {
	AxiomID  string
	Anchor   string
	Command  string
	ExitCode int
}

type AdherenceProof struct {
	PackSHA256 string
	Receipts   []AxiomReceipt
}

type BinaryVerdict struct {
	Status  string
	Reasons []string
}

type compiledPayload struct {
	PublicRepo bool        `json:"public_repo"`
	Axioms     []AxiomItem `json:"axioms"`
}

var (
	redactionPatterns = []*regexp.Regexp{
		regexp.MustCompile(`\bsk-(?:proj-|ant-)?[A-Za-z0-9_-]{20,}\b`),
		regexp.MustCompile(`\bgh[pousr]_[A-Za-z0-9]{30,}\b`),
		regexp.MustCompile(`\bgithub_pat_[A-Za-z0-9_]{30,}\b`),
		regexp.MustCompile(`\bAIza[0-9A-Za-z_-]{35}\b`),
		regexp.MustCompile(`\bAKIA[0-9A-Z]{16}\b`),
		regexp.MustCompile(`\bBearer\s+[A-Za-z0-9._~+/=-]{16,}\b`),
		regexp.MustCompile(`\b100\.(?:6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])\.(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])\b`),
		regexp.MustCompile(`(?i)\b(?:internal|private|local)::[A-Za-z0-9._/-]+`),
		regexp.MustCompile(`(?i)\b[A-Za-z0-9._%+-]+@local\b`),
		regexp.MustCompile(`/(?:home|Users)/[A-Za-z0-9._-]+(?:/[^\s"'` + "`" + `]*)?`),
		regexp.MustCompile(`[A-Za-z]:\\Users\\[A-Za-z0-9._-]+(?:\\[^\s"'` + "`" + `]*)?`),
	}
)

func sanitizeForPublic(input string) (string, int) {
	out := input
	redactions := 0
	for _, re := range redactionPatterns {
		matches := re.FindAllStringIndex(out, -1)
		if len(matches) > 0 {
			redactions += len(matches)
			out = re.ReplaceAllString(out, "[REDACTED]")
		}
	}
	return out, redactions
}

func CompileAxiomPack(items []AxiomItem, publicRepo bool) (CompiledAxiomPack, error) {
	seen := make(map[string]struct{}, len(items))
	normalized := make([]AxiomItem, 0, len(items))
	redactedCount := 0

	for _, item := range items {
		id := strings.TrimSpace(item.ID)
		if id == "" {
			return CompiledAxiomPack{}, errors.New("axiom item ID must not be empty")
		}
		if _, dup := seen[id]; dup {
			return CompiledAxiomPack{}, errors.New("duplicate axiom item ID: " + id)
		}
		seen[id] = struct{}{}

		title := strings.TrimSpace(item.Title)
		rule := strings.TrimSpace(item.Rule)
		bindings := make([]string, 0, len(item.Bindings))
		for _, b := range item.Bindings {
			tb := strings.TrimSpace(b)
			if tb != "" {
				bindings = append(bindings, tb)
			}
		}
		sort.Strings(bindings)

		if publicRepo {
			if item.Private {
				title = "[REDACTED]"
				rule = "[REDACTED]"
				bindings = nil
				redactedCount++
			} else {
				var c int
				title, c = sanitizeForPublic(title)
				redactedCount += c
				rule, c = sanitizeForPublic(rule)
				redactedCount += c
				for i := range bindings {
					bindings[i], c = sanitizeForPublic(bindings[i])
					redactedCount += c
				}
			}
		}

		normalized = append(normalized, AxiomItem{
			ID:       id,
			Title:    title,
			Rule:     rule,
			Private:  !publicRepo && item.Private,
			Bindings: bindings,
		})
	}

	sort.Slice(normalized, func(i, j int) bool {
		return normalized[i].ID < normalized[j].ID
	})

	payload := compiledPayload{
		PublicRepo: publicRepo,
		Axioms:     normalized,
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return CompiledAxiomPack{}, err
	}
	if len(raw) > MaxAxiomPackBytes {
		return CompiledAxiomPack{}, errors.New("compiled axiom pack exceeds 4096 bytes limit")
	}

	sum := sha256.Sum256(raw)
	ids := make([]string, len(normalized))
	for i, item := range normalized {
		ids[i] = item.ID
	}

	return CompiledAxiomPack{
		Bytes:         raw,
		SHA256:        hex.EncodeToString(sum[:]),
		AxiomIDs:      ids,
		PublicRepo:    publicRepo,
		RedactedCount: redactedCount,
	}, nil
}

func isValidFileLineAnchor(anchor string) bool {
	trimmed := strings.TrimSpace(anchor)
	idx := strings.LastIndex(trimmed, ":")
	if idx <= 0 || idx >= len(trimmed)-1 {
		return false
	}
	filePart := strings.TrimSpace(trimmed[:idx])
	linePart := strings.TrimSpace(trimmed[idx+1:])
	if filePart == "" || strings.ContainsAny(filePart, " \t\r\n") {
		return false
	}
	lineNum, err := strconv.Atoi(linePart)
	return err == nil && lineNum > 0
}

func VerifyAdherence(pack CompiledAxiomPack, proof AdherenceProof) BinaryVerdict {
	var reasons []string
	if len(pack.AxiomIDs) == 0 {
		return BinaryVerdict{
			Status:  VerdictFail,
			Reasons: []string{"compiled axiom pack has no bound axioms"},
		}
	}
	if strings.TrimSpace(proof.PackSHA256) != "" && proof.PackSHA256 != pack.SHA256 {
		reasons = append(reasons, "adherence proof SHA-256 digest does not match compiled axiom pack")
	}

	receiptsByID := make(map[string]AxiomReceipt, len(proof.Receipts))
	for _, r := range proof.Receipts {
		receiptsByID[strings.TrimSpace(r.AxiomID)] = r
	}

	for _, id := range pack.AxiomIDs {
		r, ok := receiptsByID[id]
		if !ok {
			reasons = append(reasons, "missing receipt for axiom "+id)
			continue
		}
		if !isValidFileLineAnchor(r.Anchor) {
			reasons = append(reasons, "invalid file:line anchor for axiom "+id)
		}
		if strings.TrimSpace(r.Command) == "" {
			reasons = append(reasons, "missing verification command for axiom "+id)
		}
		if r.ExitCode != 0 {
			reasons = append(reasons, "non-zero exit code for axiom "+id)
		}
	}

	if len(reasons) > 0 {
		return BinaryVerdict{
			Status:  VerdictFail,
			Reasons: reasons,
		}
	}
	return BinaryVerdict{Status: VerdictPass}
}
