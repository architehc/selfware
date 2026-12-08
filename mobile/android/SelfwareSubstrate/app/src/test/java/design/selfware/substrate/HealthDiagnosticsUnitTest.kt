package design.selfware.substrate

import design.selfware.substrate.bridge.CalibrationProfile
import design.selfware.substrate.bridge.EvidenceRegulatoryStatus
import design.selfware.substrate.bridge.HealthCalibrationCatalog
import design.selfware.substrate.bridge.HealthInferenceMode
import design.selfware.substrate.bridge.HealthInteractRequest
import design.selfware.substrate.bridge.HealthJsonParser
import design.selfware.substrate.bridge.HealthPersistenceMode
import design.selfware.substrate.bridge.MultimodalAttachmentValidator
import design.selfware.substrate.bridge.WavHeaderParser
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

class HealthDiagnosticsUnitTest {

    @Test
    fun parseAllNineHealthEndpointsAndErrorResponses() {
        val cap = HealthJsonParser.parseCapabilityReport(
            """
            {
              "ok": true,
              "medgemma_e4b_supported": false,
              "reason": "MedGemma 2 E4B requires >6144 MiB total RAM",
              "residency_policy": "UnsupportedInsufficientRam",
              "total_ram_mb": 2478,
              "available_ram_mb": 1400,
              "inference_mode": "deterministic_fallback",
              "hai_def_notice": "Preliminary educational info only.",
              "egress_cloud_bytes": 0
            }
            """.trimIndent()
        )
        assertTrue(cap.ok)
        assertFalse(cap.medgemmaE4bSupported)
        assertEquals("UnsupportedInsufficientRam", cap.residencyPolicy)
        assertEquals(2478L, cap.totalRamMb)
        assertEquals(HealthInferenceMode.DETERMINISTIC_FALLBACK, cap.inferenceMode)
        assertEquals(0L, cap.egressCloudBytes)

        val interact = HealthJsonParser.parseInteractResult(
            """
            {
              "ok": true,
              "interaction_id": "ix_1234",
              "persistence_mode": "encrypted_local_timeline",
              "inference_mode": "neural_live",
              "urgent_escalation": {
                "triggered": true,
                "banner": "Urgent warning signs detected",
                "guidance": ["Call 911"]
              },
              "hai_def_disclaimer": "Educational only",
              "canonical_header": "CALIBRATION[v1]|skipped_all=false",
              "response_text": "Seek immediate care.",
              "evidence_items": [
                {
                  "claim": "Semaglutide is FDA-approved for T2D",
                  "regulatory_status": "fda_approved",
                  "pmid": "PMID:38078585",
                  "nct_id": null,
                  "guideline_citation": "ADA Standards 2026",
                  "educational_discussion_note": "Discuss options with your physician."
                }
              ],
              "burned": false,
              "kv_zeroized": false,
              "record_id": "rec_000001_deadbeef",
              "prefill_tps": 18.4,
              "decode_tps": 7.2,
              "egress_cloud_bytes": 0
            }
            """.trimIndent()
        )
        assertTrue(interact.ok)
        assertEquals(HealthPersistenceMode.ENCRYPTED_LOCAL_TIMELINE, interact.persistenceMode)
        assertEquals(HealthInferenceMode.NEURAL_LIVE, interact.inferenceMode)
        assertTrue(interact.urgentEscalation.triggered)
        assertEquals("rec_000001_deadbeef", interact.recordId)
        assertEquals(1, interact.evidenceItems.size)
        assertEquals(EvidenceRegulatoryStatus.FDA_APPROVED, interact.evidenceItems[0].regulatoryStatus)
        assertEquals("PMID:38078585", interact.evidenceItems[0].pmid)
        assertNull(interact.evidenceItems[0].nctId)
        assertEquals(0L, interact.egressCloudBytes)

        val burn = HealthJsonParser.parseBurnResult(
            """{"ok":true,"burned":true,"kv_zeroized":true,"vault_entries_remaining":2,"egress_cloud_bytes":0}"""
        )
        assertTrue(burn.ok && burn.burned && burn.kvZeroized)
        assertEquals(2L, burn.vaultEntriesRemaining)

        val list = HealthJsonParser.parseTimelineListResult(
            """
            {
              "ok": true,
              "records": [
                {
                  "record_id": "rec_000001_ab12",
                  "seq": 1,
                  "canonical_header": "CALIBRATION[v1]",
                  "prompt_summary": "Headache",
                  "response_summary": "Hydrate and monitor",
                  "urgent_triggered": false,
                  "evidence_items": [],
                  "input_sha256": "abcd"
                }
              ],
              "egress_cloud_bytes": 0
            }
            """.trimIndent()
        )
        assertTrue(list.ok)
        assertEquals(1, list.records.size)
        assertEquals("rec_000001_ab12", list.records[0].recordId)

        val del = HealthJsonParser.parseDeleteResult(
            """{"ok":true,"deleted":true,"remaining_count":0,"egress_cloud_bytes":0}"""
        )
        assertTrue(del.ok && del.deleted)
        assertEquals(0, del.remainingCount)

        val overview = HealthJsonParser.parseOverviewResult(
            """
            {
              "ok": true,
              "overview_text": "Chronological summary",
              "evidence_items": [],
              "record_ids_included": ["rec_000001_ab12"],
              "canonical_input_sha256": "deadbeef",
              "inference_mode": "deterministic_fallback",
              "prefill_tps": 0.0,
              "decode_tps": 0.0,
              "latency_ms": 1.25,
              "egress_cloud_bytes": 0
            }
            """.trimIndent()
        )
        assertTrue(overview.ok)
        assertEquals(HealthInferenceMode.DETERMINISTIC_FALLBACK, overview.inferenceMode)
        assertEquals(1.25, overview.latencyMs, 0.001)

        val wipe = HealthJsonParser.parseWipeResult(
            """{"ok":true,"files_wiped":3,"key_zeroized":true,"kv_zeroized":true,"requires_platform_key_delete":true,"offline_pq_key_notice":"Wiped.","egress_cloud_bytes":0}"""
        )
        assertTrue(wipe.ok && wipe.keyZeroized && wipe.kvZeroized && wipe.requiresPlatformKeyDelete)
        assertEquals(3, wipe.filesWiped)

        val export = HealthJsonParser.parseSnapshotExportResult(
            """{"ok":true,"provider_descriptor":"pq-recovery-trait-v1 (ml-kem-768+ml-dsa-65-ready)","cloud_escrow":false,"record_count":1,"snapshot":"SWPQ1:aa:bb:cc","egress_cloud_bytes":0}"""
        )
        assertTrue(export.ok)
        assertFalse(export.cloudEscrow)
        assertTrue(export.snapshot.startsWith("SWPQ1:"))

        val restore = HealthJsonParser.parseSnapshotRestoreResult(
            """{"ok":true,"restored_count":1,"canonical_input_sha256":"feed","egress_cloud_bytes":0}"""
        )
        assertTrue(restore.ok)
        assertEquals(1, restore.restoredCount)

        val fail = HealthJsonParser.parseInteractResult(
            """{"ok":false,"error":"multimodal encoder unavailable","egress_cloud_bytes":0}"""
        )
        assertFalse(fail.ok)
        assertEquals("multimodal encoder unavailable", fail.error)
        assertEquals(0L, fail.egressCloudBytes)
    }

    @Test
    fun calibrationNormalizationDeduplicatesSortsAndPreservesUrgentOnSkip() {
        val profile = CalibrationProfile(
            skippedAll = false,
            ageGroup = "30-44",
            physiologicalContext = "female",
            primaryGoals = listOf("preventive_wellness", "new_symptom_check", "preventive_wellness"),
            urgency = "calm_routine",
            baselineContext = listOf("migraine_neuro", "allergies_other", "migraine_neuro")
        ).normalizeAndValidate()

        assertEquals(listOf("new_symptom_check", "preventive_wellness"), profile.primaryGoals)
        assertEquals(listOf("allergies_other", "migraine_neuro"), profile.baselineContext)

        val skippedUrgent = CalibrationProfile(
            skippedAll = true,
            ageGroup = "30-44",
            physiologicalContext = "female",
            primaryGoals = listOf("new_symptom_check"),
            urgency = HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE,
            baselineContext = listOf("migraine_neuro")
        ).normalizeAndValidate()

        assertTrue(skippedUrgent.skippedAll)
        assertNull(skippedUrgent.ageGroup)
        assertNull(skippedUrgent.physiologicalContext)
        assertTrue(skippedUrgent.primaryGoals.isEmpty())
        assertTrue(skippedUrgent.baselineContext.isEmpty())
        assertEquals(HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE, skippedUrgent.urgency)
    }

    @Test(expected = IllegalArgumentException::class)
    fun calibrationRejectsUnknownAgeGroup() {
        CalibrationProfile(ageGroup = "999").normalizeAndValidate()
    }

    @Test
    fun healthInteractRequestSerializesValidMultimodalAndRejectsInvalid() {
        val validJson = HealthInteractRequest(
            persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN,
            calibration = CalibrationProfile(ageGroup = "30-44"),
            prompt = "Check lab values",
            hasImage = true,
            imageSoftTokensCount = 280,
            audioSampleRateHz = 16_000,
            audioDurationMs = 4_500
        ).toJsonString()
        val obj = JSONObject(validJson)
        assertEquals("ephemeral_burn", obj.getString("persistence_mode"))
        assertEquals(280, obj.getInt("image_soft_tokens_count"))
        assertEquals(16_000, obj.getInt("audio_sample_rate_hz"))
        assertEquals(4_500, obj.getInt("audio_duration_ms"))

        val invalidSoftTokens = runCatching {
            HealthInteractRequest(
                persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN,
                prompt = "Test",
                hasImage = true,
                imageSoftTokensCount = 300
            ).toJsonString()
        }
        assertTrue(invalidSoftTokens.isFailure)

        val danglingTokens = runCatching {
            HealthInteractRequest(
                persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN,
                prompt = "Test",
                hasImage = false,
                imageSoftTokensCount = 280
            ).toJsonString()
        }
        assertTrue(danglingTokens.isFailure)
    }

    @Test
    fun wavHeaderParserEnforces16KhzAnd30sLimit() {
        val ok2s = buildTestWav(sampleRateHz = 16_000, durationMs = 2_000)
        val meta2s = WavHeaderParser.parseAndValidate(ok2s)
        assertEquals(16_000, meta2s.sampleRateHz)
        assertEquals(2_000, meta2s.durationMs)

        val ok30s = buildTestWav(sampleRateHz = 16_000, durationMs = 30_000)
        val meta30s = WavHeaderParser.parseAndValidate(ok30s)
        assertEquals(30_000, meta30s.durationMs)

        val wrongRate = buildTestWav(sampleRateHz = 44_100, durationMs = 1_000)
        assertTrue(runCatching { WavHeaderParser.parseAndValidate(wrongRate) }.isFailure)

        val tooLong = buildTestWav(sampleRateHz = 16_000, durationMs = 30_500)
        assertTrue(runCatching { WavHeaderParser.parseAndValidate(tooLong) }.isFailure)

        assertTrue(runCatching { WavHeaderParser.parseAndValidate(byteArrayOf(1, 2, 3)) }.isFailure)
    }

    @Test
    fun wavHeaderParserRejectsSpoofedByteRateAndNonPcmAudioFormat() {
        // 60-second 16 kHz 16-bit mono WAV with fmt.byteRate spoofed to 1_000_000 to fake 1.92 s duration.
        val spoofed60s = buildTestWav(
            sampleRateHz = 16_000,
            durationMs = 60_000,
            overrideByteRate = 1_000_000
        )
        assertTrue(runCatching { WavHeaderParser.parse(spoofed60s) }.isFailure)
        assertTrue(runCatching { WavHeaderParser.parseAndValidate(spoofed60s) }.isFailure)

        // IEEE float (audioFormat = 3) must be rejected; Gemma 4 audio spec requires uncompressed PCM (1).
        val ieeeFloatWav = buildTestWav(
            sampleRateHz = 16_000,
            durationMs = 2_000,
            audioFormat = 3
        )
        assertTrue(runCatching { WavHeaderParser.parse(ieeeFloatWav) }.isFailure)
        assertTrue(runCatching { WavHeaderParser.parseAndValidate(ieeeFloatWav) }.isFailure)

        // Non-byte-aligned bitsPerSample (e.g. 12-bit) must be rejected.
        val oddBitsWav = buildTestWav(
            sampleRateHz = 16_000,
            durationMs = 2_000,
            bitsPerSample = 12
        )
        assertTrue(runCatching { WavHeaderParser.parseAndValidate(oddBitsWav) }.isFailure)
    }

    @Test
    fun recoveryKeyHexValidatorRejectsWeakOrMalformedKeys() {
        val valid = "a".repeat(64)
        assertEquals(valid, MultimodalAttachmentValidator.validateRecoveryKeyHex("A".repeat(64)))
        assertEquals("a".repeat(66), MultimodalAttachmentValidator.validateRecoveryKeyHex("A".repeat(66)))
        assertTrue(runCatching { MultimodalAttachmentValidator.validateRecoveryKeyHex("0".repeat(64)) }.isFailure)
        assertTrue(runCatching { MultimodalAttachmentValidator.validateRecoveryKeyHex("a".repeat(62)) }.isFailure)
        assertTrue(runCatching { MultimodalAttachmentValidator.validateRecoveryKeyHex("a".repeat(65)) }.isFailure)
        assertTrue(runCatching { MultimodalAttachmentValidator.validateRecoveryKeyHex("z".repeat(64)) }.isFailure)
    }

    @Test
    fun calibrationSkippedAllPreservesUrgentWarningSignsAndClearsCalm() {
        val urgentSkipped = CalibrationProfile(
            skippedAll = true,
            ageGroup = "60-74",
            physiologicalContext = "male",
            primaryGoals = listOf("new_symptom_check"),
            urgency = HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE,
            baselineContext = listOf("cardiovascular_bp")
        ).normalizeAndValidate()
        assertTrue(urgentSkipped.skippedAll)
        assertEquals(HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE, urgentSkipped.urgency)
        assertNull(urgentSkipped.ageGroup)
        assertNull(urgentSkipped.physiologicalContext)
        assertTrue(urgentSkipped.primaryGoals.isEmpty())
        assertTrue(urgentSkipped.baselineContext.isEmpty())

        val calmSkipped = CalibrationProfile(
            skippedAll = true,
            urgency = "calm_routine"
        ).normalizeAndValidate()
        assertTrue(calmSkipped.skippedAll)
        assertNull(calmSkipped.urgency)
    }

    @Test
    fun persistenceModeParseStrictRejectsWhitespaceAndUnknownValues() {
        assertEquals(
            HealthPersistenceMode.EPHEMERAL_BURN,
            HealthPersistenceMode.parseStrict("ephemeral_burn")
        )
        assertEquals(
            HealthPersistenceMode.ENCRYPTED_LOCAL_TIMELINE,
            HealthPersistenceMode.parseStrict("encrypted_local_timeline")
        )
        assertTrue(runCatching { HealthPersistenceMode.parseStrict(" encrypted_local_timeline \n") }.isFailure)
        assertTrue(runCatching { HealthPersistenceMode.parseStrict("ephemeral_burn ") }.isFailure)
        assertTrue(runCatching { HealthPersistenceMode.parseStrict("cloud_sync") }.isFailure)
    }

    @Test
    fun parseInteractResultPreservesUrgentEscalationOnFailClosedError() {
        val failWithUrgent = HealthJsonParser.parseInteractResult(
            """
            {
              "ok": false,
              "error": "multimodal vision/audio encoder weights not loaded for MedGemma 2 E4B",
              "urgent_escalation": {
                "triggered": true,
                "banner": "Urgent warning signs detected — please seek immediate emergency medical care.",
                "guidance": ["Call 911 immediately."]
              },
              "egress_cloud_bytes": 0
            }
            """.trimIndent()
        )
        assertFalse(failWithUrgent.ok)
        assertTrue(failWithUrgent.urgentEscalation.triggered)
        assertEquals(listOf("Call 911 immediately."), failWithUrgent.urgentEscalation.guidance)
        assertEquals(0L, failWithUrgent.egressCloudBytes)
    }

    private fun buildTestWav(
        sampleRateHz: Int,
        durationMs: Int,
        audioFormat: Int = 1,
        bitsPerSample: Int = 16,
        overrideByteRate: Int? = null
    ): ByteArray {
        val channels = 1
        val computedByteRate = sampleRateHz * channels * (bitsPerSample / 8)
        val headerByteRate = overrideByteRate ?: computedByteRate
        val dataBytes = ((computedByteRate.toLong() * durationMs.toLong()) / 1000L).toInt()
        val buf = ByteBuffer.allocate(44 + dataBytes).order(ByteOrder.LITTLE_ENDIAN)
        buf.put("RIFF".toByteArray(Charsets.US_ASCII))
        buf.putInt(36 + dataBytes)
        buf.put("WAVE".toByteArray(Charsets.US_ASCII))
        buf.put("fmt ".toByteArray(Charsets.US_ASCII))
        buf.putInt(16)
        buf.putShort(audioFormat.toShort())
        buf.putShort(channels.toShort())
        buf.putInt(sampleRateHz)
        buf.putInt(headerByteRate)
        buf.putShort((channels * (bitsPerSample / 8)).toShort())
        buf.putShort(bitsPerSample.toShort())
        buf.put("data".toByteArray(Charsets.US_ASCII))
        buf.putInt(dataBytes)
        return buf.array()
    }
}
