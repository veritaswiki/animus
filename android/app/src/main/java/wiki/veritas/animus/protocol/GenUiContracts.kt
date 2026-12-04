package wiki.veritas.animus.protocol

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonClassDiscriminator
import kotlinx.serialization.json.JsonElement

@Serializable
enum class GenUiMode {
    @SerialName("strict_genui")
    StrictGenUi,

    @SerialName("compact")
    Compact,

    @SerialName("plain")
    Plain,
}

@Serializable
enum class Severity {
    @SerialName("info")
    Info,

    @SerialName("success")
    Success,

    @SerialName("warning")
    Warning,

    @SerialName("error")
    Error,
}

@Serializable
enum class KpiTone {
    @SerialName("neutral")
    Neutral,

    @SerialName("positive")
    Positive,

    @SerialName("warning")
    Warning,

    @SerialName("negative")
    Negative,
}

@Serializable
enum class ActionStyle {
    @SerialName("primary")
    Primary,

    @SerialName("secondary")
    Secondary,

    @SerialName("danger")
    Danger,

    @SerialName("ghost")
    Ghost,
}

@Serializable
enum class ApprovalLane {
    @SerialName("open")
    Open,

    @SerialName("guarded")
    Guarded,

    @SerialName("closed")
    Closed,
}

@Serializable
enum class AttributionVerdict {
    @SerialName("attributed")
    Attributed,

    @SerialName("confounded")
    Confounded,

    @SerialName("no_entry")
    NoEntry,
}

@Serializable
enum class GeneComponent {
    @SerialName("c1")
    C1,

    @SerialName("c2")
    C2,

    @SerialName("c3")
    C3,

    @SerialName("c4")
    C4,

    @SerialName("c5")
    C5,

    @SerialName("c6")
    C6,

    @SerialName("c7")
    C7,

    @SerialName("c8")
    C8,
}

@Serializable
enum class DagNodeKind {
    @SerialName("agent")
    Agent,

    @SerialName("code")
    Code,
}

@Serializable
enum class DagNodeState {
    @SerialName("pending")
    Pending,

    @SerialName("running")
    Running,

    @SerialName("gate_failed")
    GateFailed,

    @SerialName("succeeded")
    Succeeded,

    @SerialName("circuit_broken")
    CircuitBroken,

    @SerialName("skipped")
    Skipped,
}

@Serializable
enum class UiArtifactKind {
    @SerialName("card_schema")
    CardSchema,

    @SerialName("ui_template")
    UiTemplate,

    @SerialName("html_widget")
    HtmlWidget,
}

@Serializable
data class KpiItem(
    val label: String,
    val value: String,
    val delta: String? = null,
    val tone: KpiTone = KpiTone.Neutral,
)

@Serializable
data class DiffFileSummary(
    val path: String,
    val additions: Int,
    val deletions: Int,
    val preview: String? = null,
)

@Serializable
data class DagNodeView(
    @SerialName("node_id")
    val nodeId: String,
    val label: String,
    val kind: DagNodeKind,
    val state: DagNodeState,
    @SerialName("rework_round")
    val reworkRound: Int = 0,
)

@Serializable
data class ActionButton(
    val id: String,
    val label: String,
    val style: ActionStyle = ActionStyle.Secondary,
    val payload: JsonElement? = null,
    val confirm: Boolean = false,
)

@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("type")
sealed class CardBlock {
    @Serializable
    @SerialName("summary")
    data class Summary(
        val headline: String,
        val body: String,
        val severity: Severity? = null,
        val badges: List<String> = emptyList(),
    ) : CardBlock()

    @Serializable
    @SerialName("kpi_row")
    data class KpiRow(
        val items: List<KpiItem>,
    ) : CardBlock()

    @Serializable
    @SerialName("compare_table")
    data class CompareTable(
        val columns: List<String>,
        val rows: List<List<String>>,
        @SerialName("highlight_column")
        val highlightColumn: Int? = null,
        val caption: String? = null,
    ) : CardBlock()

    @Serializable
    @SerialName("diff_approval")
    data class DiffApproval(
        @SerialName("proposal_id")
        val proposalId: String,
        val title: String,
        val summary: String,
        val lane: ApprovalLane,
        val files: List<DiffFileSummary> = emptyList(),
        @SerialName("approve_action_id")
        val approveActionId: String,
        @SerialName("reject_action_id")
        val rejectActionId: String,
    ) : CardBlock()

    @Serializable
    @SerialName("dag_status")
    data class DagStatus(
        @SerialName("dag_id")
        val dagId: String,
        val nodes: List<DagNodeView>,
        @SerialName("active_rework_rounds")
        val activeReworkRounds: Int = 0,
    ) : CardBlock()

    @Serializable
    @SerialName("code_block")
    data class CodeBlock(
        val language: String? = null,
        val filename: String? = null,
        val code: String,
        @SerialName("max_lines")
        val maxLines: Int? = null,
    ) : CardBlock()

    @Serializable
    @SerialName("action_bar")
    data class ActionBar(
        val actions: List<ActionButton>,
    ) : CardBlock()
}

@Serializable
data class CardSchema(
    @SerialName("schema_version")
    val schemaVersion: String = "1.0",
    val title: String? = null,
    val subtitle: String? = null,
    val blocks: List<CardBlock> = emptyList(),
)

typealias GenUiCard = CardSchema

@Serializable
data class UiArtifactRef(
    @SerialName("ui_artifact_id")
    val uiArtifactId: String,
    val summary: String,
    val kind: UiArtifactKind? = null,
    @SerialName("content_sha256")
    val contentSha256: String? = null,
)

@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("kind")
sealed class Tier2Widget {
    @Serializable
    @SerialName("ui_template")
    data class UiTemplate(
        @SerialName("template_uri")
        val templateUri: String,
        val title: String,
        @SerialName("structured_content")
        val structuredContent: JsonElement,
        @SerialName("max_height_px")
        val maxHeightPx: Int? = null,
    ) : Tier2Widget()

    @Serializable
    @SerialName("html_widget")
    data class HtmlWidget(
        val title: String,
        val html: String,
        @SerialName("max_height_px")
        val maxHeightPx: Int? = null,
        val summary: String,
    ) : Tier2Widget()
}
