package uiapp

import (
	"fmt"

	"github.com/egoist/mygo/ui"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// renderMemoryTab renders the v0.2.0 AI Cognitive Memory Fabric dashboard:
//   - Hot Working Attention Frame byte budget bar (usedBytes / 3072 B)
//   - KV-Cache prefixHash stability badge & ordered slot breakdown
//   - Top N Causal Memory Graph rules (Symptom -> Invariant + utility + preventedFailures)
//   - Progressive Skill Index & one-click Run Decay (Dry-Run) action
//
// Pure view function: zero goroutines or network I/O.
func (s *Studio) renderMemoryTab(c *ui.Context) {
	t := c.Theme()

	// 1. Hot Working Attention Frame & KV-Cache Prefix Stability Card
	renderCard(c, "mem-frame-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
			ui.Text(c, "Hot Working Attention Frame").Bold().FontSize(FontSubhead)
			ui.Button(c.Key("mem-refresh-btn"), "Refresh").OnClick(func() {
				s.refreshMemoryState()
			})
		})

		if s.memoryFrame == nil {
			renderEmptyState(c, "mem-frame-empty", "No Attention Frame Compiled", "Connect to animus-daemon or click Refresh to compile an AiMemoryFrame.")
		} else {
			frame := *s.memoryFrame
			maxBytes := frame.MaxBytes
			if maxBytes <= 0 {
				maxBytes = protocol.DefaultAiMemoryFrameMaxBytes
			}
			ratio := float64(frame.UsedBytes) / float64(maxBytes)
			budgetOK := frame.ValidateBudget()
			prefixOK := budgetOK && frame.PrefixHash != "" && frame.PrefixHash == frame.ComputeStablePrefixHash()

			barCol := t.Success
			if !budgetOK || ratio >= 0.90 {
				barCol = t.Danger
			} else if ratio >= 0.70 {
				barCol = t.Warning
			}

			ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Wrap().Children(func() {
				if prefixOK {
					renderBadge(c, "kv-prefix-status", "KV-CACHE STABLE", ToneSuccess)
				} else if !budgetOK {
					renderBadge(c, "kv-prefix-status", "BUDGET VIOLATION", ToneDanger)
				} else {
					renderBadge(c, "kv-prefix-status", "PREFIX DRIFT", ToneWarning)
				}
				renderMonoBadge(c, "kv-prefix-hash", "prefix:"+shortDigest(frame.PrefixHash), ToneAccent)
			})

			ui.Column(c).FillWidth().Gap(SpaceXS).Children(func() {
				ui.Row(c).FillWidth().Justify(ui.SpaceBetween).Children(func() {
					ui.Text(c, "Attention Budget").FontSize(FontCaption).TextColor(t.TextMuted)
					ui.Textf(c, "%d / %d B (%.1f%%)", frame.UsedBytes, maxBytes, ratio*100).
						Font("monospace").FontSize(FontCaption).Bold()
				})
				ui.Progress(c.Key("mem-budget-bar"), min(max(ratio, 0), 1)).
					FillWidth().
					Height(SpaceMD).
					TextColor(barCol).
					Label("AI memory attention byte budget")
			})

			ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
				ui.Textf(c, "Frame: %s · %d slots", frame.FrameID, len(frame.Slots)).
					Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
				ui.Textf(c, "Evicted: %d", frame.EvictedCount).
					Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
			})

			if len(frame.Slots) > 0 {
				ui.Row(c.Key("mem-slot-chips")).FillWidth().Gap(SpaceXS).Wrap().Children(func() {
					for i, slot := range frame.Slots {
						prefixTag := "DYN"
						if slot.StablePrefix {
							prefixTag = "LOCKED"
						}
						renderMonoBadge(
							c,
							fmt.Sprintf("mem-slot-%d-%s", i, slot.SlotID),
							fmt.Sprintf("%s %s (%dB)", prefixTag, slot.Kind, slot.ByteLen),
							memorySlotTone(slot.Kind, slot.StablePrefix),
						)
					}
				})
			}
		}

		ui.Row(c).FillWidth().Gap(SpaceSM).Children(func() {
			ui.PrimaryButton(c.Key("mem-decay-dryrun-btn"), "Run Decay (Dry-Run)").
				FillWidth().
				OnClick(func() {
					s.triggerMemoryDecay(true)
				})
		})

		if rep := s.lastDecayReport; rep != nil {
			ui.Column(c.Key("mem-decay-report")).
				FillWidth().
				Padding(SpaceMD).
				Gap(SpaceXXS).
				Radius(RadiusSM).
				Background(t.Surface).
				Border(1, t.Border).
				Children(func() {
					ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Children(func() {
						ui.Text(c, "Last Decay Report").Bold().FontSize(FontCaption)
						if rep.DryRun {
							renderBadge(c, "", "DRY-RUN", ToneAccent)
						} else {
							renderBadge(c, "", "APPLIED", ToneSuccess)
						}
					})
					ui.Textf(c, "Evaluated: %d · Decayed: %d · Pruned: %d · Invariants: %d",
						rep.EvaluatedEdges, rep.DecayedEdges, rep.PrunedEdges, rep.PreservedInvariants).
						Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted)
					ui.Textf(c, "Avg Utility: %.2f -> %.2f", rep.AvgUtilityBefore, rep.AvgUtilityAfter).
						Font("monospace").FontSize(FontMicro).TextColor(t.Success)
				})
		}
	})

	// 2. Causal Memory Graph (Top N High-Value Rules: Symptom -> Invariant)
	renderCard(c, "mem-graph-card", cardOpts{Padding: SpaceLG, Gap: SpaceMD}, func() {
		ui.Row(c).FillWidth().AlignItems(ui.Center).Justify(ui.SpaceBetween).Gap(SpaceSM).Children(func() {
			ui.Text(c, "Causal Memory Graph").Bold().FontSize(FontSubhead)
			if s.memoryGraph != nil {
				renderBadge(
					c,
					"mem-graph-summary",
					fmt.Sprintf("%d rules · %d fed · U %.2f", s.memoryGraph.TotalEdges, s.memoryGraph.FederatedEdges, s.memoryGraph.AvgUtility),
					ToneAccent,
				)
			}
		})

		topEdges := s.sortedCausalEdges(5)
		if len(topEdges) == 0 {
			renderEmptyState(c, "mem-graph-empty", "No Causal Rules Recorded", "Attributed failure lessons and verified invariants will appear here.")
		} else {
			for i, edge := range topEdges {
				ui.Column(c.Key(fmt.Sprintf("causal-edge-%d-%s", i, edge.EdgeID))).
					FillWidth().
					Padding(SpaceMD).
					Gap(SpaceXS).
					Radius(RadiusSM).
					Background(t.Surface).
					Border(1, t.Border).
					Children(func() {
						ui.Row(c).FillWidth().Justify(ui.SpaceBetween).AlignItems(ui.Center).Gap(SpaceXS).Wrap().Children(func() {
							renderMonoBadge(c, "", fmt.Sprintf("U %.2f", edge.UtilityScore), ToneSuccess)
							renderBadge(c, "", fmt.Sprintf("%d prevented", edge.PreventedFailures), ToneAccent)
							renderBadge(c, "", string(edge.AttributionVerdict), verdictTone(edge.AttributionVerdict))
							if edge.PromotedToFederated {
								renderBadge(c, "", "FEDERATED", ToneWarning)
							}
						})
						ui.Textf(c, "Symptom: %s", edge.Symptom).FontSize(FontCaption).TextColor(t.TextMuted)
						ui.Textf(c, "→ %s", edge.Invariant).Bold().FontSize(FontBody).TextColor(t.Text)
						if edge.BlastRadius != "" {
							ui.Textf(c, "%s · %d hits", edge.BlastRadius, edge.HitCount).
								Font("monospace").FontSize(FontMicro).TextColor(t.TextMuted).SingleLine()
						}
					})
			}
		}

		if s.memoryGraph != nil && len(s.memoryGraph.Skills) > 0 {
			ui.Divider(c)
			renderSectionHeader(c, "PROGRESSIVE SKILL INDEX (L0/L1/L2)")
			ui.Row(c.Key("mem-skills-row")).FillWidth().Gap(SpaceXS).Wrap().Children(func() {
				for i, sk := range s.memoryGraph.Skills {
					renderMonoBadge(
						c,
						fmt.Sprintf("mem-skill-%d-%s", i, sk.SkillID),
						fmt.Sprintf("L%d %s (%dx)", sk.TierLoaded, sk.Name, sk.UsageCount),
						ToneNeutral,
					)
				}
			})
		}
	})
}
