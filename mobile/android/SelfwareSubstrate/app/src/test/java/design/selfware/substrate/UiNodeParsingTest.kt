package design.selfware.substrate

import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.UiNodeKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class UiNodeParsingTest {

    @Test
    fun parsesFullMicroAppBundleCoveringAll15WidgetKinds() {
        val json = """
            {
              "app_id": "offline-workout-log",
              "name": "Offline Workout Log",
              "version": 2,
              "summary": "Encrypted local session builder",
              "previous_versions": [1],
              "state": { "notes": "Warmup complete", "audio_cues": "true" },
              "ui": {
                "id": "root",
                "kind": "VStack",
                "children": [
                  {
                    "id": "hero",
                    "kind": "Card",
                    "title": "Session",
                    "children": [
                      { "id": "txt", "kind": "Text", "text": "100% local state" },
                      { "id": "md", "kind": "Markdown", "text": "**KV:** `RotatedQ4_0`" },
                      {
                        "id": "row",
                        "kind": "HStack",
                        "children": [
                          { "id": "m1", "kind": "Metric", "title": "Sets", "value": "5", "unit": "sets" }
                        ]
                      }
                    ]
                  },
                  {
                    "id": "chart",
                    "kind": "LineChart",
                    "title": "Heart Rate",
                    "unit": "bpm",
                    "points": [
                      { "label": "0m", "value": 112.0 },
                      { "label": "10m", "value": 144.0 }
                    ]
                  },
                  {
                    "id": "history",
                    "kind": "List",
                    "title": "Drills",
                    "items": [{ "id": "i1", "title": "Intervals", "badge": "DONE" }]
                  },
                  {
                    "id": "tbl",
                    "kind": "Table",
                    "title": "Splits",
                    "columns": ["Lap", "Pace"],
                    "rows": [["1", "4:45"]]
                  },
                  {
                    "id": "frm",
                    "kind": "Form",
                    "title": "Log",
                    "action": "commit",
                    "children": [
                      { "id": "in1", "kind": "TextInput", "title": "Notes", "state_key": "notes" },
                      { "id": "tg1", "kind": "Toggle", "title": "Voice Cues", "state_key": "audio_cues" },
                      { "id": "bt1", "kind": "Button", "title": "Save", "action": "save" }
                    ]
                  },
                  { "id": "tmr", "kind": "Timer", "title": "Rest", "duration_seconds": 60 },
                  { "id": "vp", "kind": "VoicePromptButton", "title": "Modify", "prompt": "Add cooldown stretch" }
                ]
              }
            }
        """.trimIndent()

        val bundle = SelfwareJsonParser.parseMicroAppBundle(json)
        assertEquals("offline-workout-log", bundle.appId)
        assertEquals(2, bundle.version)
        assertTrue(bundle.canRollback)
        assertEquals(UiNodeKind.entries.toSet(), bundle.ui.distinctKinds())
        assertEquals(15, bundle.ui.distinctKinds().size)
    }

    @Test
    fun parsesPrivacyLedgerAndVerifiesCAbiConstants() {
        val ledgerJson = """
            {
              "privacy_mode": 0,
              "air_gap_locked": true,
              "cloud_bytes_sent": 0,
              "lan_bytes_sent": 0,
              "kv_precision": 1,
              "kv_cache_bytes": 50331648,
              "kv_compression_ratio": 3.56,
              "vault_encrypted": true,
              "active_models": [
                {
                  "id": "functiongemma-270m",
                  "name": "FunctionGemma 270M UD-Q6_K_XL",
                  "filename": "functiongemma-270m-it-UD-Q6_K_XL.gguf",
                  "role": "router",
                  "quantization": "UD-Q6_K_XL",
                  "size_bytes": 256901120,
                  "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
                  "sha256_verified": true,
                  "loaded": true
                }
              ]
            }
        """.trimIndent()

        val ledger = SelfwareJsonParser.parsePrivacyLedger(ledgerJson)
        assertEquals(PrivacyMode.SOVEREIGN_DEVICE_ONLY, ledger.privacyMode)
        assertEquals(0L, ledger.cloudBytesSent)
        assertEquals(KvPrecision.ROTATED_Q4_0, ledger.kvPrecision)
        assertTrue(ledger.vaultEncrypted)
        assertEquals(1, ledger.activeModels.size)

        assertEquals(0.toByte(), MobileLifecycleEvent.FOREGROUND.wireValue)
        assertEquals(1.toByte(), MobileLifecycleEvent.BACKGROUND.wireValue)
        assertEquals(2.toByte(), MobileLifecycleEvent.MEMORY_WARNING.wireValue)
        assertEquals(3.toByte(), MobileLifecycleEvent.THERMAL_CHANGE.wireValue)

        assertEquals(0.toByte(), MobileThermalLevel.NOMINAL.wireValue)
        assertEquals(1.toByte(), MobileThermalLevel.FAIR.wireValue)
        assertEquals(2.toByte(), MobileThermalLevel.SERIOUS.wireValue)
        assertEquals(3.toByte(), MobileThermalLevel.CRITICAL.wireValue)
    }

    @Test
    fun parsesExactRustFfiEnvelopesFromSelfwareMobile() {
        val rustEnvelope = """
            {
              "ok": true,
              "snapshot_versions": [1],
              "bundle": {
                "id": "hydration_log",
                "title": "Hydration Log",
                "version": 2,
                "description": "Local encrypted water tracker",
                "ui_tree": {
                  "type": "VStack",
                  "id": "root",
                  "children": [
                    {
                      "type": "Table",
                      "id": "tbl",
                      "collection_key": "entries",
                      "columns": [
                        { "key": "time", "label": "Time" },
                        { "key": "ml", "label": "Volume (ml)" }
                      ]
                    }
                  ]
                }
              }
            }
        """.trimIndent()

        val bundle = SelfwareJsonParser.parseMicroAppBundle(rustEnvelope)
        assertEquals("hydration_log", bundle.appId)
        assertEquals(listOf(1), bundle.previousVersions)
        assertEquals(listOf("Time", "Volume (ml)"), bundle.ui.children.first().columns)

        val ledgerEnvelope = """
            {
              "ok": true,
              "airgapped": true,
              "ledger": {
                "privacy_mode": "sovereign_device_only",
                "cloud_bytes_sent": 0,
                "lan_bytes_sent": 0,
                "on_device_voice_only": true,
                "egress_blocks": 3,
                "verified_models": [
                  {
                    "model_id": "lfm3-1.7b-gsq-1gb",
                    "quant_format": "IQ4_XS_RCO",
                    "sha256_verified": true,
                    "size_bytes": 999984736,
                    "kv_precision": "RotatedQ4_0"
                  }
                ]
              }
            }
        """.trimIndent()
        val ledger = SelfwareJsonParser.parsePrivacyLedger(ledgerEnvelope)
        assertTrue(ledger.airGapLocked)
        assertEquals(0L, ledger.cloudBytesSent)
        assertEquals("lfm3-1.7b-gsq-1gb", ledger.activeModels.first().id)
        assertEquals("IQ4_XS_RCO", ledger.activeModels.first().quantization)
    }
}
