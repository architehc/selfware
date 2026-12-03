package design.selfware.substrate

import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.UiNodeKind
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class UiNodeParsingTest {

    @Test
    fun parsesFullMicroAppBundleCoveringAll24WidgetKinds() {
        val json = """
            {
              "app_id": "offline-migraine-workout-log",
              "name": "Offline Migraine & Habit Lab",
              "version": 3,
              "accent_hex": "#7C3AED",
              "summary": "Encrypted local voice-morphed app covering all 24 widgets",
              "previous_versions": [1, 2],
              "state": { "notes": "Warmup complete", "audio_cues": "true", "severity": "6" },
              "ui": {
                "id": "root",
                "type": "VStack",
                "children": [
                  {
                    "type": "SearchBar",
                    "id": "search-1",
                    "placeholder": "Search logs...",
                    "target_collection": "entries",
                    "filter_fields": ["title", "notes"]
                  },
                  {
                    "type": "TabGroup",
                    "id": "tabs-1",
                    "active_tab_id": "overview",
                    "tabs": [
                      {
                        "id": "overview",
                        "title": "Overview",
                        "icon": "dashboard",
                        "content": {
                          "id": "ov-stack",
                          "type": "VStack",
                          "children": [
                            {
                              "id": "hero",
                              "type": "Card",
                              "title": "Session",
                              "children": [
                                { "id": "txt", "type": "Text", "text": "100% local state" },
                                { "id": "md", "type": "Markdown", "text": "**KV:** `RotatedQ4_0`" },
                                {
                                  "id": "row",
                                  "type": "HStack",
                                  "children": [
                                    { "id": "m1", "type": "Metric", "title": "Avg Pain", "value_key": "avg_pain", "value": "6.0", "unit": "/10" }
                                  ]
                                },
                                {
                                  "type": "ProgressBar",
                                  "id": "pb1",
                                  "label": "Daily Goal",
                                  "value_key": "daily_goal",
                                  "goal": 100,
                                  "unit": "%",
                                  "accent_hex": "#10B981"
                                }
                              ]
                            },
                            {
                              "id": "chart",
                              "type": "LineChart",
                              "title": "Heart Rate",
                              "unit": "bpm",
                              "points": [
                                { "label": "0m", "value": 112.0 },
                                { "label": "10m", "value": 144.0 }
                              ]
                            },
                            {
                              "type": "BarChart",
                              "id": "bars-1",
                              "title": "14-Day Severity",
                              "collection": "entries",
                              "x_field": "date",
                              "y_field": "severity",
                              "max_bars": 14
                            }
                          ]
                        }
                      },
                      {
                        "id": "log",
                        "title": "Log",
                        "icon": "checklist",
                        "content": {
                          "id": "log-stack",
                          "type": "VStack",
                          "children": [
                            {
                              "id": "frm",
                              "type": "Form",
                              "title": "Log",
                              "action_id": "commit",
                              "children": [
                                {
                                  "type": "Slider",
                                  "id": "sl1",
                                  "label": "Severity",
                                  "field": "severity",
                                  "min": 1,
                                  "max": 10,
                                  "step": 1,
                                  "value": 6,
                                  "unit": "/10",
                                  "action_id": "set_severity"
                                },
                                {
                                  "type": "NumberInput",
                                  "id": "ni1",
                                  "label": "Dose",
                                  "field": "dose_mg",
                                  "placeholder": "200",
                                  "min": 0,
                                  "max": 2000,
                                  "step": 50,
                                  "unit": "mg"
                                },
                                {
                                  "type": "SegmentedControl",
                                  "id": "sc1",
                                  "label": "Aura",
                                  "field": "aura",
                                  "options": ["Low", "Med", "High"],
                                  "selected": "Med",
                                  "action_id": "set_aura"
                                },
                                {
                                  "type": "DatePicker",
                                  "id": "dp1",
                                  "label": "Onset",
                                  "field": "onset_at",
                                  "include_time": true
                                },
                                { "id": "in1", "type": "TextInput", "title": "Notes", "state_key": "notes" },
                                { "id": "tg1", "type": "Toggle", "title": "Voice Cues", "state_key": "audio_cues" },
                                { "id": "bt1", "type": "Button", "title": "Save", "action_id": "save" }
                              ]
                            },
                            {
                              "type": "Checklist",
                              "id": "chk1",
                              "title": "Daily Habits",
                              "collection": "habits",
                              "label_field": "label",
                              "checked_field": "done",
                              "toggle_action_id": "toggle_habit",
                              "add_action_id": "add_habit"
                            }
                          ]
                        }
                      }
                    ]
                  },
                  {
                    "id": "history",
                    "type": "List",
                    "title": "Drills",
                    "items": [{ "id": "i1", "title": "Intervals", "badge": "DONE" }]
                  },
                  {
                    "id": "tbl",
                    "type": "Table",
                    "title": "Splits",
                    "columns": ["Lap", "Pace"],
                    "rows": [["1", "4:45"]]
                  },
                  { "id": "tmr", "type": "Timer", "title": "Rest", "duration_seconds": 60 },
                  { "id": "vp", "type": "VoicePromptButton", "title": "Modify", "prompt": "Add cooldown stretch" }
                ]
              }
            }
        """.trimIndent()

        val bundle = SelfwareJsonParser.parseMicroAppBundle(json)
        assertEquals("offline-migraine-workout-log", bundle.appId)
        assertEquals(3, bundle.version)
        assertEquals("#7C3AED", bundle.accentHex)
        assertTrue(bundle.canRollback)
        assertEquals(UiNodeKind.entries.toSet(), bundle.ui.distinctKinds())
        assertEquals(24, bundle.ui.distinctKinds().size)

        val searchBar = bundle.ui.children[0]
        assertEquals(UiNodeKind.SearchBar, searchBar.kind)
        assertEquals("entries", searchBar.collection)
        assertEquals(listOf("title", "notes"), searchBar.filterFields)

        val tabGroup = bundle.ui.children[1]
        assertEquals(UiNodeKind.TabGroup, tabGroup.kind)
        assertEquals("overview", tabGroup.activeTabId)
        assertEquals(2, tabGroup.tabs.size)
        val form = tabGroup.tabs[1].content.children[0]
        val slider = form.children[0]
        assertEquals(UiNodeKind.Slider, slider.kind)
        assertEquals(1.0, slider.minValue ?: 0.0, 0.001)
        assertEquals(10.0, slider.maxValue ?: 0.0, 0.001)
        assertEquals("/10", slider.unit)
    }

    @Test
    fun parsesRenderedAppStateVoiceCommandDispatchAndLoadedModels() {
        val stateJson = """
            {
              "app_id": "migraine_tracker",
              "version": 1,
              "accent_hex": "#7C3AED",
              "active_tab_id": "overview",
              "metrics": { "avg_pain": "6.0", "total_entries": "3" },
              "progress": { "daily_goal": 0.75 },
              "collections": {
                "entries": [
                  { "id": "e1", "severity": 6, "trigger": "screens" }
                ]
              },
              "state_values": { "severity": 6 },
              "record_counts": { "entries": 3 }
            }
        """.trimIndent()

        val rendered = SelfwareJsonParser.parseRenderedAppState(stateJson)
        assertEquals("migraine_tracker", rendered.appId)
        assertEquals("#7C3AED", rendered.accentHex)
        assertEquals("overview", rendered.activeTabId)
        assertEquals("6.0", rendered.metrics["avg_pain"])
        assertEquals(0.75, rendered.progress["daily_goal"] ?: 0.0, 0.0001)
        assertEquals(1, rendered.collections["entries"]?.size)
        assertEquals("screens", rendered.collections["entries"]?.first()?.get("trigger"))
        assertEquals("6", rendered.stringStateValues["severity"])
        assertEquals(3, rendered.recordCounts["entries"])

        val voiceJson = """
            {
              "ok": true,
              "inference_mode": "neural_live",
              "tool_name": "create_micro_app",
              "spoken_reply": "Built Migraine Tracker version 1.",
              "active_app_id": "migraine_tracker",
              "bundle": {
                "id": "migraine_tracker",
                "title": "Migraine Tracker",
                "version": 1,
                "accent_hex": "#7C3AED",
                "description": "Local migraine journal",
                "ui_tree": { "type": "VStack", "id": "root", "children": [] }
              },
              "rendered_state": $stateJson,
              "timings_ms": { "route_ms": 31.5, "build_ms": 590.0, "total_ms": 621.5 }
            }
        """.trimIndent()
        val voiceResult = SelfwareJsonParser.parseVoiceCommandResult(voiceJson)
        assertTrue(voiceResult.ok)
        assertEquals(InferenceMode.NEURAL_LIVE, voiceResult.inferenceMode)
        assertEquals("create_micro_app", voiceResult.toolName)
        assertEquals("migraine_tracker", voiceResult.activeAppId)
        assertEquals("6.0", voiceResult.renderedState?.metrics?.get("avg_pain"))
        assertEquals(621.5, voiceResult.timingsMs["total_ms"] ?: 0.0, 0.01)

        val dispatchJson = """
            {
              "ok": true,
              "app_id": "migraine_tracker",
              "action_id": "log_entry",
              "rendered_state": $stateJson,
              "spoken_reply": "Logged entry.",
              "export_path": "/data/local/export.json"
            }
        """.trimIndent()
        val dispatchResult = SelfwareJsonParser.parseActionDispatchResult(dispatchJson)
        assertTrue(dispatchResult.ok)
        assertEquals("log_entry", dispatchResult.actionId)
        assertEquals(3, dispatchResult.renderedState.recordCounts["entries"])
        assertEquals("/data/local/export.json", dispatchResult.exportPath)

        val encodedPayload = SelfwareJsonParser.encodeActionPayload(
            actionId = "log_entry",
            inputs = mapOf("severity" to 6, "trigger" to "screens"),
            searchQuery = "screens",
            activeTab = "overview"
        )
        val payloadObj = JSONObject(encodedPayload)
        assertEquals("log_entry", payloadObj.getString("action_id"))
        assertEquals("screens", payloadObj.getString("search_query"))
        assertEquals("overview", payloadObj.getString("active_tab"))
        assertEquals(6, payloadObj.getJSONObject("inputs").getInt("severity"))

        val modelsJson = """
            {
              "ok": true,
              "models_dir": "/data/models",
              "router_ready": true,
              "builder_ready": true,
              "backend": "vulkan",
              "kv_precision": "RotatedQ4_0",
              "verified_models": ["functiongemma-270m-it-UD-Q6_K_XL.gguf"],
              "memory_mode": "co_resident"
            }
        """.trimIndent()
        val report = SelfwareJsonParser.parseLoadedModelsReport(modelsJson)
        assertTrue(report.ok)
        assertTrue(report.isNeuralLiveReady)
        assertEquals("vulkan", report.backend)
        assertEquals(1, report.verifiedModels.size)

        // HexColor safety and fallback
        assertEquals(0xFF7C3AEDL, HexColor.parseArgb("#7C3AED"))
        assertEquals("#10B981", HexColor.normalize("10b981"))
        assertEquals(HexColor.AMBER_ARGB, HexColor.parseArgb(null))
        assertEquals(HexColor.AMBER_ARGB, HexColor.parseArgb("not-a-color"))
        assertEquals(HexColor.AMBER_HEX, HexColor.normalize("#12345"))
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
        assertEquals(listOf("time", "ml"), bundle.ui.children.first().columnKeys)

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
