package uiapp

import (
	"strings"

	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/editor"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

const maxCachedCardEntries = 128

// ApprovalMeta holds authoritative daemon or full-diff metadata for an approval proposal,
// precomputed outside the render loop so 60fps frames never recompute SHA-256.
type ApprovalMeta struct {
	ApprovalID string
	DiffSHA256 string
	Nonce      string
	FullDiff   string
}

type cachedDiff struct {
	state      *editor.DiffState
	diffSHA256 string
	truncated  bool
}

// CardRenderState stores strictly persistent non-Element widget state across frames
// (ListState for CompareTable, DiffState+cached hash for DiffApproval, editor.State for CodeBlock).
type CardRenderState struct {
	tables           map[string]*ui.ListState
	tableOrder       []string
	diffs            map[string]*cachedDiff
	diffOrder        []string
	codeEditors      map[string]*editor.State
	codeOrder        []string
	approvalVerdicts map[string]string
	approvalMeta     map[string]ApprovalMeta
}

func NewCardRenderState() *CardRenderState {
	return &CardRenderState{
		tables:           map[string]*ui.ListState{},
		diffs:            map[string]*cachedDiff{},
		codeEditors:      map[string]*editor.State{},
		approvalVerdicts: map[string]string{},
		approvalMeta:     map[string]ApprovalMeta{},
	}
}

func (st *CardRenderState) tableState(key string) *ui.ListState {
	if ls, ok := st.tables[key]; ok {
		return ls
	}
	if len(st.tableOrder) >= maxCachedCardEntries {
		delete(st.tables, st.tableOrder[0])
		st.tableOrder = st.tableOrder[1:]
	}
	ls := &ui.ListState{}
	st.tables[key] = ls
	st.tableOrder = append(st.tableOrder, key)
	return ls
}

func (st *CardRenderState) codeState(key, filename, language, code string) *editor.State {
	if es, ok := st.codeEditors[key]; ok {
		return es
	}
	if len(st.codeOrder) >= maxCachedCardEntries {
		delete(st.codeEditors, st.codeOrder[0])
		st.codeOrder = st.codeOrder[1:]
	}
	buf := editor.NewBuffer(code)
	langName := filename
	if langName == "" && language != "" {
		langName = "snippet." + language
	}
	if lang := editor.LanguageForText(langName, code); lang != nil {
		buf.SetLanguage(lang)
	}
	es := &editor.State{
		Buffer:          buf,
		ReadOnly:        true,
		FitContent:      true,
		NoScrollPastEnd: true,
		SoftWrap:        true,
	}
	st.codeEditors[key] = es
	st.codeOrder = append(st.codeOrder, key)
	return es
}

// SetApprovalMeta registers precomputed authoritative approval metadata (daemon challenge
// or full UnifiedDiff). Computes SHA-256 at most once here—never during 60fps View() frames.
func (st *CardRenderState) SetApprovalMeta(proposalID string, meta ApprovalMeta) {
	if proposalID == "" {
		return
	}
	if meta.DiffSHA256 == "" && meta.FullDiff != "" {
		meta.DiffSHA256 = protocol.SHA256Hex([]byte(meta.FullDiff))
	}
	st.approvalMeta[proposalID] = meta
	suffix := "-" + proposalID
	for k, entry := range st.diffs {
		if k == "evo-"+proposalID || strings.HasSuffix(k, suffix) {
			if meta.DiffSHA256 != "" {
				entry.diffSHA256 = meta.DiffSHA256
				entry.truncated = false
			}
		}
	}
}

// ApprovalMeta returns precomputed approval metadata for proposalID, if available.
func (st *CardRenderState) ApprovalMeta(proposalID string) (ApprovalMeta, bool) {
	m, ok := st.approvalMeta[proposalID]
	return m, ok
}

func (st *CardRenderState) storeDiff(key string, entry *cachedDiff) {
	if _, exists := st.diffs[key]; !exists {
		if len(st.diffOrder) >= maxCachedCardEntries {
			delete(st.diffs, st.diffOrder[0])
			st.diffOrder = st.diffOrder[1:]
		}
		st.diffOrder = append(st.diffOrder, key)
	}
	st.diffs[key] = entry
}

// diffEntry returns a cached DiffState and precomputed full-diff SHA-256.
// Never hashes truncated previews (ending with "..." or >=2048B) or synthetic placeholders,
// and never recomputes SHA-256 on subsequent frames.
func (st *CardRenderState) diffEntry(key, proposalID, filename, preview string, hasPreview bool) *cachedDiff {
	meta, hasMeta := st.approvalMeta[proposalID]
	if existing, ok := st.diffs[key]; ok {
		if hasMeta && meta.DiffSHA256 != "" && existing.diffSHA256 != meta.DiffSHA256 {
			existing.diffSHA256 = meta.DiffSHA256
			existing.truncated = false
		}
		return existing
	}

	diffText := preview
	if hasMeta && meta.FullDiff != "" {
		diffText = meta.FullDiff
	}
	entry := &cachedDiff{
		state: BuildDiffStateFromUnified(filename, diffText),
	}
	switch {
	case hasMeta && meta.DiffSHA256 != "":
		entry.diffSHA256 = meta.DiffSHA256
	case !hasPreview || isTruncatedDiffPreview(preview):
		entry.truncated = true
	default:
		entry.diffSHA256 = protocol.SHA256Hex([]byte(preview))
	}
	st.storeDiff(key, entry)
	return entry
}

// proposalDiffEntry returns a cached DiffState and precomputed SHA-256 for a full EvolutionProposal diff.
func (st *CardRenderState) proposalDiffEntry(proposalID, filename, fullUnifiedDiff string) *cachedDiff {
	key := "evo-" + proposalID
	meta, hasMeta := st.approvalMeta[proposalID]
	if existing, ok := st.diffs[key]; ok {
		if hasMeta && meta.DiffSHA256 != "" && existing.diffSHA256 != meta.DiffSHA256 {
			existing.diffSHA256 = meta.DiffSHA256
		}
		return existing
	}
	sha := ""
	if hasMeta && meta.DiffSHA256 != "" {
		sha = meta.DiffSHA256
	} else if fullUnifiedDiff != "" {
		sha = protocol.SHA256Hex([]byte(fullUnifiedDiff))
	}
	entry := &cachedDiff{
		state:      BuildDiffStateFromUnified(filename, fullUnifiedDiff),
		diffSHA256: sha,
	}
	st.storeDiff(key, entry)
	return entry
}

func isTruncatedDiffPreview(preview string) bool {
	trimmed := strings.TrimSpace(preview)
	return trimmed == "" || strings.HasSuffix(trimmed, "...") || len(preview) >= 2048
}

func (st *CardRenderState) SetApprovalVerdict(proposalID, verdict string) {
	if verdict == "" {
		delete(st.approvalVerdicts, proposalID)
		return
	}
	st.approvalVerdicts[proposalID] = verdict
}

func (st *CardRenderState) ApprovalVerdict(proposalID string) string {
	return st.approvalVerdicts[proposalID]
}

// BuildDiffStateFromUnified converts a unified diff preview into a syntax-highlighted
// editor.DiffState with live HunkActions enabled for agent change review.
func BuildDiffStateFromUnified(filename, unifiedDiff string) *editor.DiffState {
	oldLines, newLines := splitUnifiedDiff(unifiedDiff)
	oldBuf := editor.NewBuffer(strings.Join(oldLines, "\n"))
	newBuf := editor.NewBuffer(strings.Join(newLines, "\n"))
	if lang := editor.LanguageFor(filename); lang != nil {
		oldBuf.SetLanguage(lang)
		newBuf.SetLanguage(lang)
	}
	return &editor.DiffState{
		Old:             oldBuf,
		New:             newBuf,
		Layout:          editor.DiffUnified,
		Inline:          editor.DiffInlineWordAlt,
		Editable:        false,
		HunkActions:     true,
		ExpandUnchanged: true,
		RenderHunkActions: func(c *ui.Context, bar ui.Element, a *editor.DiffHunkActions) {
			bar.Gap(SpaceXS).Children(func() {
				if ui.Button(c.Key("hunk-revert"), "Revert").Clicked() {
					a.Revert()
				}
				if ui.PrimaryButton(c.Key("hunk-keep"), "Keep").Clicked() {
					a.Keep()
				}
			})
		},
	}
}

func splitUnifiedDiff(raw string) (oldLines, newLines []string) {
	if strings.TrimSpace(raw) == "" {
		return []string{"// (no preview lines provided)"}, []string{"// (no preview lines provided)"}
	}
	for _, line := range strings.Split(raw, "\n") {
		switch {
		case strings.HasPrefix(line, "--- "), strings.HasPrefix(line, "+++ "), strings.HasPrefix(line, "@@"), strings.HasPrefix(line, "diff --git"):
			continue
		case strings.HasPrefix(line, "-"):
			oldLines = append(oldLines, strings.TrimPrefix(line, "-"))
		case strings.HasPrefix(line, "+"):
			newLines = append(newLines, strings.TrimPrefix(line, "+"))
		case strings.HasPrefix(line, " "):
			txt := strings.TrimPrefix(line, " ")
			oldLines = append(oldLines, txt)
			newLines = append(newLines, txt)
		default:
			oldLines = append(oldLines, line)
			newLines = append(newLines, line)
		}
	}
	if len(oldLines) == 0 && len(newLines) == 0 {
		return []string{raw}, []string{raw}
	}
	return oldLines, newLines
}
