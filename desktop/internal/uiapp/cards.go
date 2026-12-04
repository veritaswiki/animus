package uiapp

import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"
	"github.com/egoist/mygo/ui/editor"

	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// RenderCardSchema renders a full Tier 1 declarative CardSchema natively on GPU (zero HTML).
// Pure view function: zero goroutines or network I/O; zero ui.Hex() literals.
func RenderCardSchema(
	c *ui.Context,
	keyPrefix string,
	loc i18n.Locale,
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
		Surface: true,
		Padding: SpaceLG,
		Gap:     SpaceMD,
		Radius:  RadiusLG,
	}, func() {
		if (card.Title != nil && *card.Title != "") || (card.Subtitle != nil && *card.Subtitle != "") {
			ui.Column(c).FillWidth().Gap(SpaceXXS).Children(func() {
				if card.Title != nil && *card.Title != "" {
					ui.Text(c, *card.Title).Bold().FontSize(FontSubhead)
				}
				if card.Subtitle != nil && *card.Subtitle != "" {
					ui.Text(c, *card.Subtitle).FontSize(FontCaption).TextColor(t.TextMuted)
				}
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
				renderDiffApprovalBlock(c, blkKey, loc, blk, state, onApprove)
			case protocol.BlockTypeDagStatus:
				renderDagStatusBlock(c, blkKey, loc, blk)
			case protocol.BlockTypeCodeBlock:
				renderCodeBlock(c, blkKey, loc, blk, state)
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
		Gap(SpaceXS).
		Radius(RadiusMD).
		Background(accent.Alpha(AlphaSubtle)).
		BorderWidth(1, 1, 1, 3).
		BorderColor(accent.Alpha(AlphaBorder)).
		Children(func() {
			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceMD).Wrap().Children(func() {
				ui.Text(c, blk.Headline).Bold().FontSize(FontBody)
				if len(blk.Badges) > 0 {
					ui.Text(c, strings.Join(blk.Badges, " · ")).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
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
							ui.Text(c, *item.Delta).Font("monospace").FontSize(FontMicro).TextColor(toneColor(t, kpiTone(item.Tone)))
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
	loc i18n.Locale,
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
				renderStatusDot(c, lTone)
				ui.Text(c, localizedApprovalLane(loc, blk.Lane)).FontSize(FontMicro).TextColor(laneFg)
				ui.Textf(c, "+%d -%d", totalAdd, totalDel).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
				if verdict != "" {
					vTone := ToneSuccess
					vText := i18n.T(loc, "cards.approved")
					if verdict == "rejected" {
						vTone = ToneDanger
						vText = i18n.T(loc, "cards.rejected")
					}
					renderBadge(c, "", vText, vTone)
				}
			})
		})

		if len(blk.Files) > 0 {
			fileSummaries := make([]string, 0, len(blk.Files))
			for _, f := range blk.Files {
				fileSummaries = append(fileSummaries, fmt.Sprintf("%s (+%d -%d)", f.Path, f.Additions, f.Deletions))
			}
			ui.Text(c, strings.Join(fileSummaries, " · ")).Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
		}

		editor.DiffView(c.Key(key+"-diffview"), ds).FillWidth().Height(190).Radius(RadiusSM).Border(1, t.Border)

		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceMD).Children(func() {
			ui.Text(c, i18n.T(loc, "cards.proposal_digest", blk.ProposalID, shortDigest(diffSHA))).
				Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
			ui.Row(c).Gap(SpaceSM).Children(func() {
				disabled := verdict == "approved" || verdict == "rejected" || blk.Lane == protocol.ApprovalLaneClosed
				proposalID := blk.ProposalID
				approveAct := blk.ApproveActionID
				rejectAct := blk.RejectActionID

				ui.Button(c.Key(key+"-reject"), i18n.T(loc, "cards.reject_patch")).
					Disabled(disabled).
					OnClick(func() {
						if onApprove != nil {
							onApprove(proposalID, rejectAct, "reject", diffSHA)
						}
					})
				ui.PrimaryButton(c.Key(key+"-approve"), i18n.T(loc, "cards.approve_patch")).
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

func renderDagStatusBlock(c *ui.Context, key string, loc i18n.Locale, blk protocol.CardBlock) {
	t := c.Theme()
	renderCard(c, key, cardOpts{Padding: SpaceMD, PaddingH: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Children(func() {
			ui.Text(c, i18n.T(loc, "cards.workflow_execution", blk.DagID)).Bold().FontSize(FontSubhead)
			reworkTone := ToneMuted
			if blk.ActiveReworkRounds > 0 {
				reworkTone = ToneWarning
			}
			if blk.ActiveReworkRounds >= protocol.MaxUnitReworkRounds {
				reworkTone = ToneDanger
			}
			ui.Text(c, i18n.T(loc, "cards.rework_ratio", blk.ActiveReworkRounds, protocol.MaxUnitReworkRounds)).
				Font("monospace").FontSize(FontMicro).TextColor(toneColor(t, reworkTone))
		})
		ui.Row(c).FillWidth().Gap(SpaceMD).Wrap().Children(func() {
			for j, node := range blk.Nodes {
				stTone := dagStateTone(node.State)
				kindLabel := i18n.T(loc, "cards.kind_code")
				if node.Kind == protocol.DagNodeKindAgent {
					kindLabel = i18n.T(loc, "cards.kind_agent")
				}
				ui.Column(c.Key(fmt.Sprintf("%s-node-%d", key, j))).
					MinWidth(155).
					Padding(SpaceMD, SpaceLG).
					Gap(SpaceXS).
					Radius(RadiusSM).
					Background(t.Surface).
					Border(1, t.Border).
					Children(func() {
						ui.Row(c).Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceSM).Children(func() {
							ui.Text(c, node.Label).Bold().FontSize(FontBody).SingleLine()
							ui.Text(c, kindLabel).FontSize(FontMicro).TextColor(t.TextMuted)
						})
						ui.Row(c).AlignItems(ui.Center).Gap(SpaceXS).Children(func() {
							renderStatusDot(c, stTone)
							ui.Text(c, string(node.State)).Font("monospace").FontSize(FontMicro).TextColor(toneColor(t, stTone))
							if node.ReworkRound > 0 {
								ui.Textf(c, "R%d/3", node.ReworkRound).FontSize(FontMicro).TextColor(t.Warning)
							}
						})
					})
			}
		})
	})
}

func renderCodeBlock(c *ui.Context, key string, loc i18n.Locale, blk protocol.CardBlock, state *CardRenderState) {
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
					ui.Button(c.Key(key+"-copy"), i18n.T(loc, "common.copy")).OnClick(func() {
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

func localizedApprovalLane(loc i18n.Locale, lane protocol.ApprovalLane) string {
	switch lane {
	case protocol.ApprovalLaneOpen:
		return i18n.T(loc, "cards.lane_open")
	case protocol.ApprovalLaneClosed:
		return i18n.T(loc, "cards.lane_closed")
	default:
		return i18n.T(loc, "cards.lane_guarded")
	}
}
