package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/editor"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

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
	diffs            map[string]*cachedDiff
	codeEditors      map[string]*editor.State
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
	ls := &ui.ListState{}
	st.tables[key] = ls
	return ls
}

func (st *CardRenderState) codeState(key, filename, language, code string) *editor.State {
	if es, ok := st.codeEditors[key]; ok {
		return es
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
	// Update any already-cached diff entries belonging to this proposal without rebuilding buffers.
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
		// Refuse to hash truncated or synthetic diff previews; daemon challenge supplies authoritative hash.
		entry.truncated = true
	default:
		entry.diffSHA256 = protocol.SHA256Hex([]byte(preview))
	}
	st.diffs[key] = entry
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
	st.diffs[key] = entry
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
			bar.Gap(4).Children(func() {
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

// RenderCardSchema renders a full Tier 1 declarative CardSchema natively on GPU (zero HTML).
func RenderCardSchema(
	c *ui.Context,
	keyPrefix string,
	card *protocol.CardSchema,
	state *CardRenderState,
	onApprove func(proposalID, actionID, decision, diffSHA string),
	onAction func(btn protocol.ActionButton),
) {
	if card == nil {
		return
	}
	t := c.Theme()

	ui.Column(c.Key(keyPrefix+"-card")).
		FillWidth().
		Padding(14).
		Gap(10).
		Radius(10).
		Background(t.Surface).
		Border(1, t.Border).
		Shadow(0, 1, 3, 0, ui.RGBA(0, 0, 0, 0.06)).
		Children(func() {
			if (card.Title != nil && *card.Title != "") || (card.Subtitle != nil && *card.Subtitle != "") {
				ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(8).Children(func() {
					ui.Column(c).Gap(2).Children(func() {
						if card.Title != nil && *card.Title != "" {
							ui.Text(c, *card.Title).Bold().FontSize(14)
						}
						if card.Subtitle != nil && *card.Subtitle != "" {
							ui.Text(c, *card.Subtitle).FontSize(11).TextColor(t.TextMuted)
						}
					})
					ui.Badge(c, "TIER 1 GPU").Background(t.Accent.Alpha(0.16)).TextColor(t.Accent)
				})
				ui.Divider(c)
			}

			for i := range card.Blocks {
				blk := card.Blocks[i]
				blkKey := fmt.Sprintf("%s-b%d", keyPrefix, i)
				switch blk.Type {
				case protocol.BlockTypeSummary:
					renderSummaryBlock(c, blkKey, blk)
				case protocol.BlockTypeKpiRow:
					renderKpiRowBlock(c, blkKey, blk)
				case protocol.BlockTypeCompareTable:
					renderCompareTableBlock(c, blkKey, blk, state)
				case protocol.BlockTypeDiffApproval:
					renderDiffApprovalBlock(c, blkKey, blk, state, onApprove)
				case protocol.BlockTypeDagStatus:
					renderDagStatusBlock(c, blkKey, blk)
				case protocol.BlockTypeCodeBlock:
					renderCodeBlock(c, blkKey, blk, state)
				case protocol.BlockTypeActionBar:
					renderActionBarBlock(c, blkKey, blk, onAction)
				}
			}
		})
}

func renderSummaryBlock(c *ui.Context, key string, blk protocol.CardBlock) {
	t := c.Theme()
	accent := severityColor(t, blk.Severity)

	ui.Column(c.Key(key)).
		FillWidth().
		Padding(10, 12).
		Gap(6).
		Radius(8).
		Background(accent.Alpha(0.08)).
		BorderWidth(1, 1, 1, 3).
		BorderColor(accent).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(8).Wrap().Children(func() {
				ui.Text(c, blk.Headline).Bold().FontSize(13)
				if len(blk.Badges) > 0 {
					ui.Row(c).Gap(4).Wrap().Children(func() {
						for j, badge := range blk.Badges {
							ui.Badge(c.Key(fmt.Sprintf("%s-badge-%d", key, j)), badge).
								Background(accent.Alpha(0.18)).
								TextColor(accent)
						}
					})
				}
			})
			if blk.Body != "" {
				ui.Text(c, blk.Body).FontSize(12.5).TextColor(t.Text).Selectable()
			}
		})
}

func renderKpiRowBlock(c *ui.Context, key string, blk protocol.CardBlock) {
	t := c.Theme()
	ui.Row(c.Key(key)).FillWidth().Gap(8).Wrap().Children(func() {
		for j, item := range blk.Items {
			toneCol := kpiToneColor(t, item.Tone)
			ui.Column(c.Key(fmt.Sprintf("%s-kpi-%d", key, j))).
				MinWidth(130).
				Grow(1).
				Padding(10, 12).
				Gap(4).
				Radius(8).
				Background(t.Background).
				Border(1, t.Border).
				Children(func() {
					ui.Text(c, item.Label).FontSize(11).TextColor(t.TextMuted).SingleLine()
					ui.Row(c).AlignItems(ui.Baseline).Gap(6).Children(func() {
						ui.Text(c, item.Value).Bold().FontSize(17)
						if item.Delta != nil && *item.Delta != "" {
							ui.Badge(c, *item.Delta).Background(toneCol.Alpha(0.16)).TextColor(toneCol)
						}
					})
				})
		}
	})
}

func renderCompareTableBlock(c *ui.Context, key string, blk protocol.CardBlock, state *CardRenderState) {
	t := c.Theme()
	ls := state.tableState(key)

	cols := make([]ui.TableColumn, len(blk.Columns))
	for j, title := range blk.Columns {
		cols[j] = ui.TableColumn{
			Title:    title,
			ID:       fmt.Sprintf("col-%d", j),
			Sortable: true,
			MinWidth: 72,
		}
	}

	tableH := float32(38 + len(blk.Rows)*32)
	if tableH < 96 {
		tableH = 96
	}
	if tableH > 260 {
		tableH = 260
	}

	ui.Column(c.Key(key)).FillWidth().Gap(4).Children(func() {
		if blk.Caption != nil && *blk.Caption != "" {
			ui.Text(c, *blk.Caption).FontSize(11).TextColor(t.TextMuted)
		}
		ui.Table(c.Key(key+"-tbl"), ls, cols, len(blk.Rows), func(row, col int) {
			val := ""
			if row < len(blk.Rows) && col < len(blk.Rows[row]) {
				val = blk.Rows[row][col]
			}
			txt := ui.Text(c, val).SingleLine().FontSize(12)
			if blk.HighlightColumn != nil && *blk.HighlightColumn == col {
				txt.Bold().TextColor(t.Accent)
			}
		}).FillWidth().Height(tableH).Radius(8).Border(1, t.Border)
	})
}

func renderDiffApprovalBlock(
	c *ui.Context,
	key string,
	blk protocol.CardBlock,
	state *CardRenderState,
	onApprove func(proposalID, actionID, decision, diffSHA string),
) {
	t := c.Theme()
	laneBg, laneFg := laneColors(t, blk.Lane)
	verdict := state.ApprovalVerdict(blk.ProposalID)

	// Build combined unified diff preview from files for editor.DiffView.
	primaryFile := "patch.diff"
	var previewParts []string
	var totalAdd, totalDel uint32
	for _, f := range blk.Files {
		if primaryFile == "patch.diff" && f.Path != "" {
			primaryFile = f.Path
		}
		totalAdd += f.Additions
		totalDel += f.Deletions
		if f.Preview != nil && strings.TrimSpace(*f.Preview) != "" {
			previewParts = append(previewParts, *f.Preview)
		}
	}
	combinedPreview := strings.Join(previewParts, "\n")
	hasPreview := combinedPreview != ""
	if !hasPreview {
		combinedPreview = fmt.Sprintf("- // Pending patch for %s\n+ // Proposal %s (%s): +%d -%d", primaryFile, blk.ProposalID, blk.Title, totalAdd, totalDel)
	}
	cached := state.diffEntry(key+"-"+blk.ProposalID, blk.ProposalID, primaryFile, combinedPreview, hasPreview)
	diffSHA := cached.diffSHA256
	shortSHA := "pending-challenge"
	if len(diffSHA) >= 12 {
		shortSHA = diffSHA[:12]
	}
	ds := cached.state

	ui.Column(c.Key(key)).
		FillWidth().
		Padding(12).
		Gap(8).
		Radius(8).
		Background(t.Background).
		Border(1, laneFg.Alpha(0.55)).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(8).Wrap().Children(func() {
				ui.Column(c).Gap(2).Children(func() {
					ui.Text(c, blk.Title).Bold().FontSize(13.5)
					ui.Text(c, blk.Summary).FontSize(12).TextColor(t.TextMuted)
				})
				ui.Row(c).Gap(6).AlignItems(ui.Center).Children(func() {
					ui.Badge(c, strings.ToUpper(string(blk.Lane))).Background(laneBg).TextColor(laneFg)
					ui.Badge(c, fmt.Sprintf("+%d -%d", totalAdd, totalDel)).Background(t.Surface).TextColor(t.Text)
					if verdict != "" {
						vCol := t.Success
						if verdict == "rejected" {
							vCol = t.Danger
						}
						ui.Badge(c, strings.ToUpper(verdict)).Background(vCol.Alpha(0.18)).TextColor(vCol)
					}
				})
			})

			// File summary chips
			if len(blk.Files) > 0 {
				ui.Row(c).FillWidth().Gap(6).Wrap().Children(func() {
					for j, f := range blk.Files {
						ui.Badge(c.Key(fmt.Sprintf("%s-file-%d", key, j)), fmt.Sprintf("%s (+%d -%d)", f.Path, f.Additions, f.Deletions)).
							Font("monospace").
							Background(t.Surface).
							TextColor(t.TextMuted)
					}
				})
			}

			// Native GPU Zed-style DiffView with HunkActions
			editor.DiffView(c.Key(key+"-diffview"), ds).FillWidth().Height(190).Radius(6).Border(1, t.Border)

			// Action bar: Approve / Reject wired back to Daemon /api/v1/approvals
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(8).Children(func() {
				ui.Textf(c, "Proposal %s · sha256:%s", blk.ProposalID, shortSHA).Font("monospace").FontSize(11).TextColor(t.TextMuted)
				ui.Row(c).Gap(8).Children(func() {
					disabled := verdict == "approved" || verdict == "rejected" || blk.Lane == protocol.ApprovalLaneClosed
					proposalID := blk.ProposalID
					approveAct := blk.ApproveActionID
					rejectAct := blk.RejectActionID

					ui.Button(c.Key(key+"-reject"), "Reject Patch").
						Disabled(disabled).
						OnClick(func() {
							if onApprove != nil {
								onApprove(proposalID, rejectAct, "reject", diffSHA)
							}
						})
					ui.PrimaryButton(c.Key(key+"-approve"), "Approve Patch").
						Disabled(disabled).
						OnClick(func() {
							if onApprove != nil {
								onApprove(proposalID, approveAct, "approve", diffSHA)
							}
						})
				})
			})
		})
}

func renderDagStatusBlock(c *ui.Context, key string, blk protocol.CardBlock) {
	t := c.Theme()
	ui.Column(c.Key(key)).
		FillWidth().
		Padding(10, 12).
		Gap(8).
		Radius(8).
		Background(t.Background).
		Border(1, t.Border).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
				ui.Textf(c, "DAG Execution · %s", blk.DagID).Bold().FontSize(12.5)
				reworkCol := t.TextMuted
				if blk.ActiveReworkRounds > 0 {
					reworkCol = t.Warning
				}
				if blk.ActiveReworkRounds >= protocol.MaxUnitReworkRounds {
					reworkCol = t.Danger
				}
				ui.Badge(c, fmt.Sprintf("Rework %d/%d", blk.ActiveReworkRounds, protocol.MaxUnitReworkRounds)).
					Background(reworkCol.Alpha(0.16)).
					TextColor(reworkCol)
			})
			ui.Row(c).FillWidth().Gap(8).Wrap().Children(func() {
				for j, node := range blk.Nodes {
					stBg, stFg := dagStateColors(t, node.State)
					kindLabel := "CODE"
					if node.Kind == protocol.DagNodeKindAgent {
						kindLabel = "AGENT"
					}
					ui.Column(c.Key(fmt.Sprintf("%s-node-%d", key, j))).
						MinWidth(155).
						Padding(8, 10).
						Gap(4).
						Radius(6).
						Background(t.Surface).
						Border(1, stFg.Alpha(0.45)).
						Children(func() {
							ui.Row(c).Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(6).Children(func() {
								ui.Text(c, node.Label).Bold().FontSize(12).SingleLine()
								ui.Badge(c, kindLabel).Background(t.Background).TextColor(t.TextMuted)
							})
							ui.Row(c).AlignItems(ui.Center).Gap(6).Children(func() {
								ui.Badge(c, string(node.State)).Background(stBg).TextColor(stFg)
								if node.ReworkRound > 0 {
									ui.Textf(c, "R%d/3", node.ReworkRound).FontSize(11).TextColor(t.Warning)
								}
							})
						})
				}
			})
		})
}

func renderCodeBlock(c *ui.Context, key string, blk protocol.CardBlock, state *CardRenderState) {
	t := c.Theme()
	filename := ""
	if blk.Filename != nil {
		filename = *blk.Filename
	}
	lang := ""
	if blk.Language != nil {
		lang = *blk.Language
	}
	header := filename
	if header == "" {
		header = lang
	}
	if header == "" {
		header = "code"
	}

	es := state.codeState(key, filename, lang, blk.Code)
	lines := strings.Count(blk.Code, "\n") + 1
	maxVis := 14
	if blk.MaxLines != nil && *blk.MaxLines > 0 && *blk.MaxLines < maxVis {
		maxVis = *blk.MaxLines
	}
	if lines < maxVis {
		maxVis = lines
	}
	if maxVis < 2 {
		maxVis = 2
	}
	edHeight := float32(maxVis*21 + 16)

	ui.Column(c.Key(key)).
		FillWidth().
		Radius(8).
		Background(t.Background).
		Border(1, t.Border).
		Clip().
		Children(func() {
			ui.Row(c).FillWidth().Padding(6, 10).AlignItems(ui.Center).Justify(ui.SpaceBetween).
				BorderWidth(0, 0, 1, 0).BorderColor(t.Border).
				Children(func() {
					ui.Text(c, header).Font("monospace").FontSize(11.5).TextColor(t.TextMuted)
					codeCopy := blk.Code
					svc := c.Services()
					ui.Button(c.Key(key+"-copy"), "Copy").OnClick(func() {
						svc.WriteClipboard(codeCopy)
					})
				})
			editor.View(c.Key(key+"-ed"), es).FillWidth().Height(edHeight)
		})
}

func renderActionBarBlock(c *ui.Context, key string, blk protocol.CardBlock, onAction func(protocol.ActionButton)) {
	t := c.Theme()
	ui.Row(c.Key(key)).FillWidth().Gap(8).Wrap().Children(func() {
		for j, act := range blk.Actions {
			action := act
			btnKey := fmt.Sprintf("%s-act-%d-%s", key, j, action.ID)
			switch action.Style {
			case protocol.ActionStylePrimary:
				ui.PrimaryButton(c.Key(btnKey), action.Label).OnClick(func() {
					if onAction != nil {
						onAction(action)
					}
				})
			case protocol.ActionStyleDanger:
				ui.Button(c.Key(btnKey), action.Label).
					Background(t.Danger.Alpha(0.14)).
					TextColor(t.Danger).
					Border(1, t.Danger.Alpha(0.5)).
					OnClick(func() {
						if onAction != nil {
							onAction(action)
						}
					})
			default:
				ui.Button(c.Key(btnKey), action.Label).OnClick(func() {
					if onAction != nil {
						onAction(action)
					}
				})
			}
		}
	})
}
