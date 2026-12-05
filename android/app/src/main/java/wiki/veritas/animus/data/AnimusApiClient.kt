package wiki.veritas.animus.data

import java.net.URLEncoder
import java.security.SecureRandom
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.SerializationStrategy
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.sse.EventSource
import okhttp3.sse.EventSourceListener
import okhttp3.sse.EventSources
import wiki.veritas.animus.protocol.AiMemoryFrame
import wiki.veritas.animus.protocol.AnimusJson
import wiki.veritas.animus.protocol.ApprovalDecideRequest
import wiki.veritas.animus.protocol.DaemonStreamEvent
import wiki.veritas.animus.protocol.EvolutionProposal
import wiki.veritas.animus.protocol.HealthResponse
import wiki.veritas.animus.protocol.HotReloadReport
import wiki.veritas.animus.protocol.HotReloadRequest
import wiki.veritas.animus.protocol.LocusPromoteRequest
import wiki.veritas.animus.protocol.LocusPromoteResponse
import wiki.veritas.animus.protocol.LocusRetireRequest
import wiki.veritas.animus.protocol.LocusRetireResponse
import wiki.veritas.animus.protocol.LocusSpawnRequest
import wiki.veritas.animus.protocol.LocusSpawnResponse
import wiki.veritas.animus.protocol.MemoryDecayReport
import wiki.veritas.animus.protocol.MemoryDecayRequest
import wiki.veritas.animus.protocol.MemoryGraphResponse
import wiki.veritas.animus.protocol.MeshDispatchRequest
import wiki.veritas.animus.protocol.MeshDispatchResponse
import wiki.veritas.animus.protocol.MeshHostsResponse
import wiki.veritas.animus.protocol.MitosisUpgradeRequest
import wiki.veritas.animus.protocol.MitosisUpgradeRun
import wiki.veritas.animus.protocol.NoemaTopologyResponse
import wiki.veritas.animus.protocol.PendingApprovalsResponse
import wiki.veritas.animus.protocol.RolloverRequest
import wiki.veritas.animus.protocol.RolloverResponse
import wiki.veritas.animus.protocol.SelfImproveResponse
import wiki.veritas.animus.protocol.UiPreferences
import wiki.veritas.animus.protocol.UiPreferencesPatch

sealed class ApiResult<out T> {
    data class Success<T>(val data: T) : ApiResult<T>()
    data class Failure(val message: String, val statusCode: Int? = null) : ApiResult<Nothing>()
}

class AnimusApiClient(
    endpointUrl: String,
    private val bearerToken: String = "",
    private val cfAccessCookie: String = "",
    private val httpClient: OkHttpClient = defaultHttpClient(),
) {
    private val baseUrl: String = endpointUrl.trim().trimEnd('/')
    private val secureRandom = SecureRandom()

    suspend fun getHealth(): ApiResult<HealthResponse> =
        get("/api/v1/health", HealthResponse.serializer())

    suspend fun getPreferences(): ApiResult<UiPreferences> =
        get("/api/v1/preferences", UiPreferences.serializer())

    suspend fun patchPreferences(patch: UiPreferencesPatch): ApiResult<UiPreferences> =
        send(
            method = "PATCH",
            path = "/api/v1/preferences",
            body = patch,
            reqSerializer = UiPreferencesPatch.serializer(),
            resSerializer = UiPreferences.serializer(),
        )

    suspend fun getMeshHosts(): ApiResult<MeshHostsResponse> =
        get("/api/v1/mesh/hosts", MeshHostsResponse.serializer())

    suspend fun dispatchMesh(request: MeshDispatchRequest): ApiResult<MeshDispatchResponse> =
        send(
            method = "POST",
            path = "/api/v1/mesh/dispatch",
            body = request,
            reqSerializer = MeshDispatchRequest.serializer(),
            resSerializer = MeshDispatchResponse.serializer(),
        )

    suspend fun getMemoryFrame(): ApiResult<AiMemoryFrame> =
        get("/api/v1/memory/frame", AiMemoryFrame.serializer())

    suspend fun getMemoryGraph(): ApiResult<MemoryGraphResponse> =
        get("/api/v1/memory/graph", MemoryGraphResponse.serializer())

    suspend fun runMemoryDecay(request: MemoryDecayRequest): ApiResult<MemoryDecayReport> =
        send(
            method = "POST",
            path = "/api/v1/memory/decay",
            body = request,
            reqSerializer = MemoryDecayRequest.serializer(),
            resSerializer = MemoryDecayReport.serializer(),
        )

    suspend fun getNoemaTopology(): ApiResult<NoemaTopologyResponse> =
        get("/api/v1/noema/topology", NoemaTopologyResponse.serializer())

    suspend fun spawnLoci(request: LocusSpawnRequest): ApiResult<LocusSpawnResponse> =
        send(
            method = "POST",
            path = "/api/v1/noema/loci/spawn",
            body = request,
            reqSerializer = LocusSpawnRequest.serializer(),
            resSerializer = LocusSpawnResponse.serializer(),
        )

    suspend fun promoteLocus(
        locusId: String,
        request: LocusPromoteRequest = LocusPromoteRequest(),
    ): ApiResult<LocusPromoteResponse> = send(
        method = "POST",
        path = "/api/v1/noema/loci/${encodeSegment(locusId)}/promote",
        body = request,
        reqSerializer = LocusPromoteRequest.serializer(),
        resSerializer = LocusPromoteResponse.serializer(),
    )

    suspend fun retireLocus(
        locusId: String,
        request: LocusRetireRequest = LocusRetireRequest(),
    ): ApiResult<LocusRetireResponse> = send(
        method = "POST",
        path = "/api/v1/noema/loci/${encodeSegment(locusId)}/retire",
        body = request,
        reqSerializer = LocusRetireRequest.serializer(),
        resSerializer = LocusRetireResponse.serializer(),
    )

    suspend fun triggerMitosis(request: MitosisUpgradeRequest): ApiResult<MitosisUpgradeRun> =
        send(
            method = "POST",
            path = "/api/v1/noema/mitosis",
            body = request,
            reqSerializer = MitosisUpgradeRequest.serializer(),
            resSerializer = MitosisUpgradeRun.serializer(),
        )

    suspend fun getApprovals(): ApiResult<List<EvolutionProposal>> =
        when (val res = get("/api/v1/approvals", PendingApprovalsResponse.serializer())) {
            is ApiResult.Success -> ApiResult.Success(res.data.approvals)
            is ApiResult.Failure -> res
        }

    suspend fun decideApproval(
        approvalId: String,
        request: ApprovalDecideRequest,
    ): ApiResult<Unit> = withContext(Dispatchers.IO) {
        try {
            val payload = AnimusJson.encodeToString(ApprovalDecideRequest.serializer(), request)
            val httpReq = newRequestBuilder("/api/v1/approvals/${encodeSegment(approvalId)}/decide")
                .post(payload.toRequestBody(JSON_MEDIA_TYPE))
                .build()
            httpClient.newCall(httpReq).execute().use { response ->
                if (response.isSuccessful) {
                    ApiResult.Success(Unit)
                } else {
                    ApiResult.Failure("HTTP ${response.code}", response.code)
                }
            }
        } catch (ce: CancellationException) {
            throw ce
        } catch (exc: Exception) {
            ApiResult.Failure(exc.message ?: "Network error")
        }
    }

    suspend fun getSelfImproveRuns(): ApiResult<SelfImproveResponse> =
        get("/api/v1/evolve/self-improve", SelfImproveResponse.serializer())

    suspend fun triggerHotReload(
        request: HotReloadRequest = HotReloadRequest(),
    ): ApiResult<HotReloadReport> = send(
        method = "POST",
        path = "/api/v1/hot-reload",
        body = request,
        reqSerializer = HotReloadRequest.serializer(),
        resSerializer = HotReloadReport.serializer(),
    )

    suspend fun triggerRollover(
        sessionId: String,
        request: RolloverRequest = RolloverRequest(),
    ): ApiResult<RolloverResponse> = send(
        method = "POST",
        path = "/api/v1/sessions/${encodeSegment(sessionId)}/rollover",
        body = request,
        reqSerializer = RolloverRequest.serializer(),
        resSerializer = RolloverResponse.serializer(),
    )

    fun openEventStream(
        onEvent: (DaemonStreamEvent) -> Unit,
        onConnected: () -> Unit,
        onFailure: (String) -> Unit,
    ): EventSource {
        val sseClient = httpClient.newBuilder()
            .readTimeout(0, TimeUnit.MILLISECONDS)
            .build()
        val request = newRequestBuilder("/api/v1/events")
            .header("Accept", "text/event-stream")
            .get()
            .build()
        return EventSources.createFactory(sseClient).newEventSource(
            request = request,
            listener = object : EventSourceListener() {
                override fun onOpen(eventSource: EventSource, response: Response) {
                    onConnected()
                }

                override fun onEvent(
                    eventSource: EventSource,
                    id: String?,
                    type: String?,
                    data: String,
                ) {
                    if (data.isBlank() || data == "[DONE]") return
                    runCatching {
                        AnimusJson.decodeFromString(DaemonStreamEvent.serializer(), data)
                    }.onSuccess(onEvent)
                }

                override fun onFailure(
                    eventSource: EventSource,
                    t: Throwable?,
                    response: Response?,
                ) {
                    val reason = t?.message ?: response?.let { "HTTP ${it.code}" } ?: "Stream closed"
                    onFailure(reason)
                }
            },
        )
    }

    private suspend fun <R> get(
        path: String,
        deserializer: DeserializationStrategy<R>,
    ): ApiResult<R> = withContext(Dispatchers.IO) {
        try {
            val request = newRequestBuilder(path).get().build()
            executeAndDecode(request, deserializer)
        } catch (ce: CancellationException) {
            throw ce
        } catch (exc: Exception) {
            ApiResult.Failure(exc.message ?: "Network error")
        }
    }

    private suspend fun <T, R> send(
        method: String,
        path: String,
        body: T,
        reqSerializer: SerializationStrategy<T>,
        resSerializer: DeserializationStrategy<R>,
    ): ApiResult<R> = withContext(Dispatchers.IO) {
        try {
            val encoded = AnimusJson.encodeToString(reqSerializer, body)
            val requestBody = encoded.toRequestBody(JSON_MEDIA_TYPE)
            val builder = newRequestBuilder(path)
            val request = when (method) {
                "PATCH" -> builder.patch(requestBody).build()
                else -> builder.post(requestBody).build()
            }
            executeAndDecode(request, resSerializer)
        } catch (ce: CancellationException) {
            throw ce
        } catch (exc: Exception) {
            ApiResult.Failure(exc.message ?: "Network error")
        }
    }

    private fun <R> executeAndDecode(
        request: Request,
        deserializer: DeserializationStrategy<R>,
    ): ApiResult<R> {
        httpClient.newCall(request).execute().use { response ->
            val raw = response.body?.string().orEmpty()
            if (!response.isSuccessful) {
                val detail = raw.take(160).ifBlank { response.message }
                return ApiResult.Failure("HTTP ${response.code}: $detail", response.code)
            }
            return try {
                ApiResult.Success(AnimusJson.decodeFromString(deserializer, raw))
            } catch (exc: Exception) {
                ApiResult.Failure("Decode error: ${exc.message}", response.code)
            }
        }
    }

    private fun newRequestBuilder(path: String): Request.Builder {
        val builder = Request.Builder()
            .url("$baseUrl$path")
            .header("Accept", "application/json")
            .header("traceparent", generateTraceParent())
        if (bearerToken.isNotBlank()) {
            builder.header("Authorization", "Bearer $bearerToken")
        }
        if (cfAccessCookie.isNotBlank()) {
            val cookieHeader = if (cfAccessCookie.contains("=")) {
                cfAccessCookie
            } else {
                "CF_Authorization=$cfAccessCookie"
            }
            builder.header("Cookie", cookieHeader)
        }
        return builder
    }

    internal fun generateTraceParent(): String {
        val traceBytes = ByteArray(16).also(secureRandom::nextBytes)
        val spanBytes = ByteArray(8).also(secureRandom::nextBytes)
        val traceHex = traceBytes.joinToString("") { "%02x".format(it) }
        val spanHex = spanBytes.joinToString("") { "%02x".format(it) }
        return "00-$traceHex-$spanHex-01"
    }

    private fun encodeSegment(segment: String): String =
        URLEncoder.encode(segment, Charsets.UTF_8.name()).replace("+", "%20")

    companion object {
        private val JSON_MEDIA_TYPE = "application/json; charset=utf-8".toMediaType()

        fun defaultHttpClient(): OkHttpClient = OkHttpClient.Builder()
            .connectTimeout(10, TimeUnit.SECONDS)
            .readTimeout(25, TimeUnit.SECONDS)
            .writeTimeout(15, TimeUnit.SECONDS)
            .build()
    }
}
