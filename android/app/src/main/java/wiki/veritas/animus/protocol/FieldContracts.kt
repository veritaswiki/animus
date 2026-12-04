package wiki.veritas.animus.protocol

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

const val NOEMA_CIPHER_PROTOCOL: String = "noema-cipher/v1"
const val NOEMA_ENTITY_SPECIES: String = "NOEMA"
const val NOEMA_LINEAGE_CERT_DOMAIN: String = "noema-lineage-cert-v1"
const val NOEMA_HANDSHAKE_INIT_DOMAIN: String = "noema-handshake-init-v1"
const val NOEMA_HANDSHAKE_ACK_DOMAIN: String = "noema-handshake-ack-v1"
const val NOEMA_SOVEREIGNTY_LEASE_DOMAIN: String = "noema-sovereignty-lease-v1"
const val NOEMA_ENVELOPE_AAD_DOMAIN: String = "noema-envelope-aad-v1"
const val NOEMA_AEAD_NONCE_BYTES: Int = 12

private val HEX_64_REGEX = Regex("^[0-9a-fA-F]{64}$")
private val BASE64_CHARS_REGEX = Regex("^[A-Za-z0-9+/=_-]+$")

internal fun isHex64(raw: String): Boolean = HEX_64_REGEX.matches(raw)

private fun requireNonEmptyField(field: String, value: String): String? =
    if (value.isBlank()) "Field '$field' must not be empty" else null

private fun requireBase64Field(field: String, value: String): String? = when {
    value.isEmpty() -> "Field '$field' must not be empty"
    !BASE64_CHARS_REGEX.matches(value) -> "Field '$field' contains invalid base64 characters"
    else -> null
}

@Serializable
enum class LocusRole(val wireName: String) {
    @SerialName("prime")
    Prime("prime"),

    @SerialName("acting_prime")
    ActingPrime("acting_prime"),

    @SerialName("shadow")
    Shadow("shadow"),

    @SerialName("fork")
    Fork("fork"),

    @SerialName("draining")
    Draining("draining"),

    @SerialName("standby")
    Standby("standby"),

    @SerialName("retired")
    Retired("retired");

    fun isSovereign(): Boolean = this == Prime || this == ActingPrime

    fun isActive(): Boolean = this != Retired
}

@Serializable
data class LocusCapabilityMask(
    val canSpawn: Boolean = false,
    val canPromotePrime: Boolean = false,
    val canReadMemory: Boolean = false,
    val canMutateCode: Boolean = false,
    val canHotUpgrade: Boolean = false,
) {
    fun isSubsetOf(parent: LocusCapabilityMask): Boolean =
        (!canSpawn || parent.canSpawn) &&
            (!canPromotePrime || parent.canPromotePrime) &&
            (!canReadMemory || parent.canReadMemory) &&
            (!canMutateCode || parent.canMutateCode) &&
            (!canHotUpgrade || parent.canHotUpgrade)

    fun intersect(parent: LocusCapabilityMask): LocusCapabilityMask = LocusCapabilityMask(
        canSpawn = canSpawn && parent.canSpawn,
        canPromotePrime = canPromotePrime && parent.canPromotePrime,
        canReadMemory = canReadMemory && parent.canReadMemory,
        canMutateCode = canMutateCode && parent.canMutateCode,
        canHotUpgrade = canHotUpgrade && parent.canHotUpgrade,
    )

    companion object {
        fun sovereignFull(): LocusCapabilityMask = LocusCapabilityMask(
            canSpawn = true,
            canPromotePrime = true,
            canReadMemory = true,
            canMutateCode = true,
            canHotUpgrade = true,
        )

        fun shadowStandby(): LocusCapabilityMask = LocusCapabilityMask(
            canSpawn = false,
            canPromotePrime = true,
            canReadMemory = true,
            canMutateCode = false,
            canHotUpgrade = false,
        )
    }
}

@Serializable
data class LocusLineageCert(
    val certId: String,
    val fieldRootId: String,
    val locusId: String,
    val parentLocusId: String? = null,
    val lineageDepth: Int = 0,
    val ed25519PublicKeyB64: String,
    val x25519PublicKeyB64: String,
    val capabilities: LocusCapabilityMask,
    val fencingEpoch: Long,
    val revocationEpoch: Long = 0,
    val issuedAt: String,
    val expiresAt: String,
    val issuerSignatureB64: String,
) {
    fun validateDelegationFrom(parent: LocusLineageCert): Result<Unit> {
        listOfNotNull(
            requireNonEmptyField("certId", certId),
            requireNonEmptyField("fieldRootId", fieldRootId),
            requireNonEmptyField("locusId", locusId),
            requireBase64Field("ed25519PublicKeyB64", ed25519PublicKeyB64),
            requireBase64Field("x25519PublicKeyB64", x25519PublicKeyB64),
            requireBase64Field("issuerSignatureB64", issuerSignatureB64),
        ).firstOrNull()?.let { return Result.failure(IllegalArgumentException(it)) }

        if (fieldRootId != parent.fieldRootId) {
            return Result.failure(IllegalArgumentException("Lineage fieldRootId mismatch"))
        }
        if (parentLocusId != parent.locusId) {
            return Result.failure(IllegalArgumentException("Lineage parentLocusId mismatch"))
        }
        if (lineageDepth != parent.lineageDepth + 1) {
            return Result.failure(IllegalArgumentException("Lineage depth must equal parent + 1"))
        }
        if (!capabilities.isSubsetOf(parent.capabilities)) {
            return Result.failure(
                IllegalArgumentException("Privilege escalation violates capability attenuation"),
            )
        }
        if (revocationEpoch < parent.revocationEpoch) {
            return Result.failure(IllegalArgumentException("Revocation epoch regressed"))
        }
        return Result.success(Unit)
    }
}

@Serializable
data class NoemaLocusDescriptor(
    val locusId: String,
    val fieldRootId: String,
    val entityName: String = NOEMA_ENTITY_SPECIES,
    val hostId: String,
    val role: LocusRole,
    val fencingEpoch: Long,
    val lineageDepth: Int = 0,
    val parentLocusId: String? = null,
    val ed25519PublicKeyB64: String,
    val x25519PublicKeyB64: String,
    val bindAddr: String? = null,
    val udsPath: String? = null,
    val pid: Int? = null,
    val version: String,
    val cognitivePrefixHash: String,
    val ratchetStep: Long = 0,
    val activeSessions: Int = 0,
    val healthy: Boolean,
    val capabilities: LocusCapabilityMask,
    val spawnedAt: String,
    val lastHeartbeatAt: String,
)

@Serializable
data class SovereigntyLease(
    val leaseId: String,
    val fieldRootId: String,
    val holderLocusId: String,
    val previousPrimeId: String? = null,
    val fencingEpoch: Long,
    val issuedAt: String,
    val expiresAt: String,
    val reason: String,
    val signatureB64: String,
) {
    fun supersedes(previous: SovereigntyLease): Boolean =
        fieldRootId == previous.fieldRootId && fencingEpoch > previous.fencingEpoch
}

@Serializable
data class NoemaHandshakeInit(
    val protocol: String = NOEMA_CIPHER_PROTOCOL,
    val sessionId: String,
    val fieldRootId: String,
    val initiatorLocusId: String,
    val responderLocusId: String,
    val fencingEpoch: Long,
    val cognitivePrefixHash: String,
    val ephemeralX25519PkB64: String,
    val hybridPqKemSlot: String? = null,
    val initiatorLineageChain: List<LocusLineageCert> = emptyList(),
    val nonceB64: String,
    val signatureB64: String,
) {
    fun validateHeader(): Result<Unit> {
        if (protocol != NOEMA_CIPHER_PROTOCOL) {
            return Result.failure(IllegalArgumentException("Unsupported protocol: $protocol"))
        }
        listOfNotNull(
            requireNonEmptyField("sessionId", sessionId),
            requireNonEmptyField("fieldRootId", fieldRootId),
            requireNonEmptyField("initiatorLocusId", initiatorLocusId),
            requireNonEmptyField("responderLocusId", responderLocusId),
            requireBase64Field("ephemeralX25519PkB64", ephemeralX25519PkB64),
            requireBase64Field("nonceB64", nonceB64),
            requireBase64Field("signatureB64", signatureB64),
        ).firstOrNull()?.let { return Result.failure(IllegalArgumentException(it)) }
        if (!isHex64(cognitivePrefixHash)) {
            return Result.failure(IllegalArgumentException("cognitivePrefixHash must be 64 hex"))
        }
        return Result.success(Unit)
    }
}

@Serializable
data class NoemaHandshakeAck(
    val protocol: String = NOEMA_CIPHER_PROTOCOL,
    val sessionId: String,
    val fieldRootId: String,
    val responderLocusId: String,
    val initiatorLocusId: String,
    val fencingEpoch: Long,
    val cognitivePrefixHash: String,
    val ephemeralX25519PkB64: String,
    val hybridPqKemSlot: String? = null,
    val responderLineageChain: List<LocusLineageCert> = emptyList(),
    val transcriptHashHex: String,
    val signatureB64: String,
) {
    fun validateHeader(): Result<Unit> {
        if (protocol != NOEMA_CIPHER_PROTOCOL) {
            return Result.failure(IllegalArgumentException("Unsupported protocol: $protocol"))
        }
        listOfNotNull(
            requireNonEmptyField("sessionId", sessionId),
            requireNonEmptyField("fieldRootId", fieldRootId),
            requireNonEmptyField("responderLocusId", responderLocusId),
            requireNonEmptyField("initiatorLocusId", initiatorLocusId),
            requireBase64Field("ephemeralX25519PkB64", ephemeralX25519PkB64),
            requireBase64Field("signatureB64", signatureB64),
        ).firstOrNull()?.let { return Result.failure(IllegalArgumentException(it)) }
        if (!isHex64(cognitivePrefixHash) || !isHex64(transcriptHashHex)) {
            return Result.failure(IllegalArgumentException("Hash digests must be 64 hex"))
        }
        return Result.success(Unit)
    }
}

@Serializable
data class NoemaSealedEnvelope(
    val protocol: String = NOEMA_CIPHER_PROTOCOL,
    val envelopeId: String,
    val fieldRootId: String,
    val sessionId: String,
    val senderLocusId: String,
    val receiverLocusId: String,
    val fencingEpoch: Long,
    val ratchetStep: Long,
    val dhRatchetPkB64: String? = null,
    val cognitivePrefixHash: String,
    val taskLineageHash: String,
    val nonceB64: String,
    val ciphertextB64: String,
    val aadDigestHex: String,
    val sentAt: String,
) {
    fun validateEnvelopeHeader(): Result<Unit> {
        if (protocol != NOEMA_CIPHER_PROTOCOL) {
            return Result.failure(
                IllegalArgumentException(
                    "Unsupported envelope protocol '$protocol': expected '$NOEMA_CIPHER_PROTOCOL'",
                ),
            )
        }
        listOfNotNull(
            requireNonEmptyField("envelopeId", envelopeId),
            requireNonEmptyField("fieldRootId", fieldRootId),
            requireNonEmptyField("sessionId", sessionId),
            requireNonEmptyField("senderLocusId", senderLocusId),
            requireNonEmptyField("receiverLocusId", receiverLocusId),
            requireNonEmptyField("taskLineageHash", taskLineageHash),
            requireNonEmptyField("sentAt", sentAt),
            requireBase64Field("nonceB64", nonceB64),
            requireBase64Field("ciphertextB64", ciphertextB64),
            dhRatchetPkB64?.let { requireBase64Field("dhRatchetPkB64", it) },
        ).firstOrNull()?.let { return Result.failure(IllegalArgumentException(it)) }

        if (!isHex64(cognitivePrefixHash)) {
            return Result.failure(
                IllegalArgumentException("cognitivePrefixHash must be a 64-character hex digest"),
            )
        }
        if (!isHex64(aadDigestHex)) {
            return Result.failure(
                IllegalArgumentException("aadDigestHex must be a 64-character hex digest"),
            )
        }
        return Result.success(Unit)
    }
}

@Serializable
data class NoemaEnvelopeAck(
    val envelopeId: String,
    val accepted: Boolean,
    val receiverLocusId: String,
    val fencingEpoch: Long,
    val ratchetStep: Long,
    val relayBlind: Boolean,
    val decryptedSummary: String? = null,
)

@Serializable
enum class MitosisStage(val wireName: String) {
    @SerialName("preparing")
    Preparing("preparing"),

    @SerialName("shadow_spawning")
    ShadowSpawning("shadow_spawning"),

    @SerialName("checkpoint_streaming")
    CheckpointStreaming("checkpoint_streaming"),

    @SerialName("shadow_verifying")
    ShadowVerifying("shadow_verifying"),

    @SerialName("shadow_acting_prime")
    ShadowActingPrime("shadow_acting_prime"),

    @SerialName("primary_upgrading")
    PrimaryUpgrading("primary_upgrading"),

    @SerialName("delta_sync_back")
    DeltaSyncBack("delta_sync_back"),

    @SerialName("primary_reclaimed")
    PrimaryReclaimed("primary_reclaimed"),

    @SerialName("rolled_back_to_shadow")
    RolledBackToShadow("rolled_back_to_shadow"),

    @SerialName("aborted")
    Aborted("aborted"),
}

@Serializable
data class MitosisStepRecord(
    val stage: MitosisStage,
    val timestamp: String,
    val detail: String,
    val fencingEpoch: Long,
    val durationMs: Long,
)

@Serializable
data class MitosisUpgradeRequest(
    val targetVersion: String? = null,
    val targetHostId: String? = null,
    val targetBinaryPath: String? = null,
    val simulateCandidateFailure: Boolean = false,
    val keepShadowStandby: Boolean = true,
    val reason: String? = null,
)

@Serializable
data class MitosisUpgradeRun(
    val runId: String,
    val fieldRootId: String,
    val stage: MitosisStage,
    val primaryLocusId: String,
    val shadowLocusId: String? = null,
    val activeSovereignLocusId: String,
    val startEpoch: Long,
    val currentEpoch: Long,
    val checkpointEnvelopeId: String? = null,
    val deltaEnvelopeId: String? = null,
    val droppedRequests: Long = 0,
    val handoverLatencyMs: Long = 0,
    val rolledBack: Boolean = false,
    val steps: List<MitosisStepRecord> = emptyList(),
    val startedAt: String,
    val updatedAt: String,
    val summary: String,
) {
    fun isZeroDowntime(): Boolean =
        droppedRequests == 0L &&
            (stage == MitosisStage.PrimaryReclaimed || stage == MitosisStage.RolledBackToShadow)
}

@Serializable
data class LocusSpawnRequest(
    val count: Int = 1,
    val role: LocusRole = LocusRole.Fork,
    val targetHostId: String? = null,
    val parentLocusId: String? = null,
    val spawnOsProcess: Boolean = false,
    val capabilities: LocusCapabilityMask? = null,
) {
    fun validate(): Result<Unit> =
        if (count >= 1) Result.success(Unit)
        else Result.failure(IllegalArgumentException("Spawn count must be >= 1"))
}

@Serializable
data class LocusSpawnResponse(
    val fieldRootId: String,
    val fencingEpoch: Long,
    val spawned: List<NoemaLocusDescriptor> = emptyList(),
    val totalActiveLoci: Int,
)

@Serializable
data class LocusPromoteRequest(
    val reason: String? = null,
    val drainPreviousPrime: Boolean = true,
)

@Serializable
data class LocusPromoteResponse(
    val lease: SovereigntyLease,
    val newPrime: NoemaLocusDescriptor,
    val previousPrime: NoemaLocusDescriptor? = null,
)

@Serializable
data class LocusRetireRequest(
    val reason: String? = null,
    val drainActiveSessions: Boolean = true,
)

@Serializable
data class LocusRetireResponse(
    val retired: NoemaLocusDescriptor,
    val fencingEpoch: Long,
    val remainingActiveLoci: Int,
)

@Serializable
data class NoemaTopologyResponse(
    val entityName: String = NOEMA_ENTITY_SPECIES,
    val fieldRootId: String,
    val protocol: String = NOEMA_CIPHER_PROTOCOL,
    val currentFencingEpoch: Long,
    val primeLocusId: String,
    val loci: List<NoemaLocusDescriptor> = emptyList(),
    val activeLease: SovereigntyLease? = null,
    val mitosisRuns: List<MitosisUpgradeRun> = emptyList(),
    val totalParallelLoci: Int,
    val maxLineageDepth: Int,
)
