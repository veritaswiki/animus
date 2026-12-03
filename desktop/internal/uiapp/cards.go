package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/editor"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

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

	renderCard(c, keyPrefix+"-card", cardOpts{
		Surface:  true,
		Padding:  SpaceLG,
		Gap:      SpaceMD,
		Radius:   RadiusLG,
		Elevated: true,
	}, func() {
		if (card.Title != nil && *card.Title != "") || (card.Subtitle != nil && *card.Subtitle != "") {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceMD).Children(func() {
				ui.Column(c).Gap(SpaceXXS).Children(func() {
					if card.Title != nil && *card.Title != "" {
						ui.Text(c, *card.Title).Bold().FontSize(FontTitle)
					}
					if card.Subtitle != nil && *card.Subtitle != "" {
						ui.Text(c, *card.Subtitle).FontSize(FontCaption).TextColor(t.TextMuted)
					}
				})
				renderBadge(c, "", "TIER 1 GPU", ToneAccent)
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
	tone := severityTone(blk.Severity)
	accent := toneColor(t, tone)

	ui.Column(c.Key(key)).
		FillWidth().
		Padding(SpaceMD, SpaceLG).
		Gap(SpaceSM).
		Radius(RadiusMD).
		Background(accent.Alpha(AlphaTint)).
		BorderWidth(1, 1, 1, 3).
		BorderColor(accent).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceMD).Wrap().Children(func() {
				ui.Text(c, blk.Headline).Bold().FontSize(FontSubhead)
				if len(blk.Badges) > 0 {
					ui.Row(c).Gap(SpaceXS).Wrap().Children(func() {
						for j, badge := range blk.Badges {
							renderBadge(c, fmt.Sprintf("%s-badge-%d", key, j), badge, tone)
						}
					})
				}
			})
			if blk.Body != "" {
				ui.Text(c, blk.Body).FontSize(FontBody).TextColor(t.Text).Selectable()
			}
		})
}

func renderKpiRowBlock(c *ui.Context, key string, blk protocol.CardBlock) {
	t := c.Theme()
	ui.Row(c.Key(key)).FillWidth().Gap(SpaceMD).Wrap().Children(func() {
		for j, item := range blk.Items {
			ui.Column(c.Key(fmt.Sprintf("%s-kpi-%d", key, j))).
				MinWidth(130).
				Grow(1).
				Padding(SpaceMD, SpaceLG).
				Gap(SpaceXS).
				Radius(RadiusMD).
				Background(t.Background).
				Border(1, t.Border).
				Children(func() {
					ui.Text(c, item.Label).FontSize(FontCaption).TextColor(t.TextMuted).SingleLine()
					ui.Row(c).AlignItems(ui.Baseline).Gap(SpaceSM).Children(func() {
						ui.Text(c, item.Value).Bold().FontSize(FontMetric)
						if item.Delta != nil && *item.Delta != "" {
							renderBadge(c, "", *item.Delta, kpiTone(item.Tone))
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

	ui.Column(c.Key(key)).FillWidth().Gap(SpaceXS).Children(func() {
		if blk.Caption != nil && *blk.Caption != "" {
			ui.Text(c, *blk.Caption).FontSize(FontCaption).TextColor(t.TextMuted)
		}
		ui.Table(c.Key(key+"-tbl"), ls, cols, len(blk.Rows), func(row, col int) {
			val := ""
			if row < len(blk.Rows) && col < len(blk.Rows[row]) {
				val = blk.Rows[row][col]
			}
			txt := ui.Text(c, val).SingleLine().FontSize(FontBody)
			if blk.HighlightColumn != nil && *blk.HighlightColumn == col {
				txt.Bold().TextColor(t.Accent)
			}
		}).FillWidth().Height(tableH).Radius(RadiusMD).Border(1, t.Border)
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
	lTone := laneTone(blk.Lane)
	laneFg := toneColor(t, lTone)
	verdict := state.ApprovalVerdict(blk.ProposalID)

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
	ds := cached.state

	renderCard(c, key, cardOpts{
		Padding:     SpaceLG,
		Gap:         SpaceMD,
		BorderColor: laneFg.Alpha(AlphaBorder),
		HasBorder:   true,
	}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceMD).Wrap().Children(func() {
			ui.Column(c).Gap(SpaceXXS).Children(func() {
				ui.Text(c, blk.Title).Bold().FontSize(FontSubhead)
				ui.Text(c, blk.Summary).FontSize(FontBody).TextColor(t.TextMuted)
			})
			ui.Row(c).Gap(SpaceSM).AlignItems(ui.Center).Children(func() {
				renderBadge(c, "", strings.ToUpper(string(blk.Lane)), lTone)
				renderBadge(c, "", fmt.Sprintf("+%d -%d", totalAdd, totalDel), ToneNeutral)
				if verdict != "" {
					vTone := ToneSuccess
					if verdict == "rejected" {
						vTone = ToneDanger
					}
					renderBadge(c, "", strings.ToUpper(verdict), vTone)
				}
			})
		})

		if len(blk.Files) > 0 {
			ui.Row(c).FillWidth().Gap(SpaceSM).Wrap().Children(func() {
				for j, f := range blk.Files {
					renderMonoBadge(c, fmt.Sprintf("%s-file-%d", key, j), fmt.Sprintf("%s (+%d -%d)", f.Path, f.Additions, f.Deletions), ToneMuted)
				}
			})
		}

		editor.DiffView(c.Key(key+"-diffview"), ds).FillWidth().Height(190).Radius(RadiusSM).Border(1, t.Border)

		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceMD).Children(func() {
			ui.Textf(c, "Proposal %s · sha256:%s", blk.ProposalID, shortDigest(diffSHA)).Font("monospace").FontSize(FontCaption).TextColor(t.TextMuted)
			ui.Row(c).Gap(SpaceMD).Children(func() {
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
	renderCard(c, key, cardOpts{Padding: SpaceMD, PaddingH: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Textf(c, "DAG Execution · %s", blk.DagID).Bold().FontSize(FontSubhead)
			reworkTone := ToneMuted
			if blk.ActiveReworkRounds > 0 {
				reworkTone = ToneWarning
			}
			if blk.ActiveReworkRounds >= protocol.MaxUnitReworkRounds {
				reworkTone = ToneDanger
			}
			renderBadge(c, "", fmt.Sprintf("Rework %d/%d", blk.ActiveReworkRounds, protocol.MaxUnitReworkRounds), reworkTone)
		})
		ui.Row(c).FillWidth().Gap(SpaceMD).Wrap().Children(func() {
			for j, node := range blk.Nodes {
				stTone := dagStateTone(node.State)
				stFg := toneColor(t, stTone)
				kindLabel := "CODE"
				if node.Kind == protocol.DagNodeKindAgent {
					kindLabel = "AGENT"
				}
				ui.Column(c.Key(fmt.Sprintf("%s-node-%d", key, j))).
					MinWidth(155).
					Padding(SpaceMD, SpaceLG).
					Gap(SpaceXS).
					Radius(RadiusSM).
					Background(t.Surface).
					Border(1, stFg.Alpha(AlphaBorder)).
					Children(func() {
						ui.Row(c).Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
							ui.Text(c, node.Label).Bold().FontSize(FontBody).SingleLine()
							renderBadge(c, "", kindLabel, ToneMuted)
						})
						ui.Row(c).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
							renderBadge(c, "", string(node.State), stTone)
							if node.ReworkRound > 0 {
								ui.Textf(c, "R%d/3", node.ReworkRound).FontSize(FontCaption).TextColor(t.Warning)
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
		Radius(RadiusMD).
		Background(t.Background).
		Border(1, t.Border).
		Clip().
		Children(func() {
			ui.Row(c).FillWidth().Padding(SpaceSM, SpaceLG).AlignItems(ui.Center).Justify(ui.SpaceBetween).
				BorderWidth(0, 0, 1, 0).BorderColor(t.Border).
				Children(func() {
					ui.Text(c, header).Font("monospace").FontSize(FontCaption).TextColor(t.TextMuted)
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
	ui.Row(c.Key(key)).FillWidth().Gap(SpaceMD).Wrap().Children(func() {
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
				renderDangerButton(c, btnKey, action.Label, false, func() {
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
