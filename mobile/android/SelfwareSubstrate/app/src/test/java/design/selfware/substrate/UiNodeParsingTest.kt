package design.selfware.substrate

import design.selfware.substrate.bridge.AppLayoutTemplate
import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.ResponsiveColumns
import design.selfware.substrate.bridge.ResponsiveSpan
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.bridge.ViewportClass
import design.selfware.substrate.ui.cleanDisplayUnit
import design.selfware.substrate.ui.formatNumericValueWithUnit
import design.selfware.substrate.ui.isPrefixCurrencyUnit
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UiNodeParsingTest {

    @Test
    fun parsesFullMicroAppBundleCoveringAll25WidgetKinds() {
        val json = """
            {
              "app_id": "offline-migraine-workout-log",
              "name": "Offline Migraine & Habit Lab",
              "version": 3,
              "accent_hex": "#7C3AED",
              "layout_template": "dashboard_grid",
              "summary": "Encrypted local voice-morphed app covering all 25 widgets",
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
                    "type": "Grid",
                    "id": "kpi-grid",
                    "columns": { "compact": 1, "flagship": 2, "foldable": 3, "tablet": 4 },
                    "min_item_width": 150,
                    "spacing": 12,
                    "spans": [
                      { "compact": 1, "flagship": 2 },
                      1
                    ],
                    "children": [
                      { "id": "gm1", "type": "Metric", "title": "Streak", "value": "7", "unit": "days" },
                      { "id": "gm2", "type": "Metric", "title": "Hydration", "value": "1800", "unit": "ml" }
                    ]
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
        assertEquals(AppLayoutTemplate.DASHBOARD_GRID, bundle.layoutTemplate)
        assertTrue(bundle.canRollback)
        assertEquals(UiNodeKind.entries.toSet(), bundle.ui.distinctKinds())
        assertEquals(25, bundle.ui.distinctKinds().size)

        val searchBar = bundle.ui.children[0]
        assertEquals(UiNodeKind.SearchBar, searchBar.kind)
        assertEquals("entries", searchBar.collection)
        assertEquals(listOf("title", "notes"), searchBar.filterFields)

        val grid = bundle.ui.children[1]
        assertEquals(UiNodeKind.Grid, grid.kind)
        assertEquals(ResponsiveColumns(1, 2, 3, 4), grid.gridColumns)
        assertEquals(150f, grid.minItemWidth ?: 0f, 0.01f)
        assertEquals(12f, grid.spacing ?: 0f, 0.01f)
        assertEquals(listOf(ResponsiveSpan(1, 2, 2, 2), ResponsiveSpan.fixed(1)), grid.spans)
        assertTrue(grid.columns.isEmpty())

        val tabGroup = bundle.ui.children[2]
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

    @Test
    fun parsesNestedRustFfiLoadedModelsReportAndLegacyFlatJson() {
        // Exact Rust `sw_mobile_load_models` envelope: router loaded in RAM, builder verified on disk (lazy-loaded).
        val rustNestedJson = """
            {
              "ok": true,
              "report": {
                "models_dir": "/data/user/0/design.selfware.substrate/no_backup/models",
                "residency_policy": "dual_resident",
                "router_loaded": true,
                "router_model_id": "functiongemma-270m-it",
                "router_backend": "cpu-simd",
                "builder_available": true,
                "builder_loaded": false,
                "builder_model_id": "lfm3-1.7b-gsq-1gb",
                "builder_backend": null,
                "kv_precision": "RotatedQ4_0",
                "builder_max_context": 4096,
                "verified_badges": [
                  {
                    "model_id": "functiongemma-270m-it",
                    "quant_format": "UD-Q6_K_XL",
                    "sha256_verified": true,
                    "size_bytes": 286162144,
                    "kv_precision": "RotatedQ4_0"
                  }
                ],
                "warnings": []
              },
              "verified_models": [
                {
                  "model_id": "functiongemma-270m-it",
                  "quant_format": "UD-Q6_K_XL",
                  "sha256_verified": true,
                  "size_bytes": 286162144,
                  "kv_precision": "RotatedQ4_0"
                },
                {
                  "model_id": "lfm3-1.7b-gsq-1gb",
                  "quant_format": "IQ4_XS_RCO",
                  "sha256_verified": true,
                  "size_bytes": 999984736,
                  "kv_precision": "RotatedQ4_0"
                }
              ]
            }
        """.trimIndent()

        val nested = SelfwareJsonParser.parseLoadedModelsReport(rustNestedJson)
        assertTrue(nested.ok)
        assertTrue(nested.routerReady)
        assertTrue(nested.builderReady)
        assertTrue(nested.isNeuralLiveReady)
        assertEquals("cpu-simd", nested.backend)
        assertEquals("dual_resident", nested.memoryMode)
        assertEquals("dual_resident", nested.residency)
        assertEquals(KvPrecision.ROTATED_Q4_0, nested.kvPrecision)
        assertEquals(2, nested.verifiedModels.size)
        assertEquals("NEURAL LIVE (CPU-SIMD)", nested.computeBackendBadge())

        // Treat literal "null" and blank builder_backend cleanly as unset, falling back to router_backend.
        val stringNullBackendJson = """
            {
              "ok": true,
              "report": {
                "router_loaded": true,
                "builder_loaded": true,
                "router_backend": "cpu-simd",
                "builder_backend": "null",
                "residency": "single_resident_swap",
                "kv_precision": "RotatedQ4_0",
                "verified_badges": [
                  {
                    "model_id": "lfm3-1.7b-gsq-1gb",
                    "quant_format": "IQ4_XS_RCO",
                    "sha256_verified": true,
                    "size_bytes": 999984736
                  }
                ]
              }
            }
        """.trimIndent()
        val stringNull = SelfwareJsonParser.parseLoadedModelsReport(stringNullBackendJson)
        assertTrue(stringNull.isNeuralLiveReady)
        assertEquals("cpu-simd", stringNull.backend)
        assertEquals("single_resident_swap", stringNull.residency)
        assertEquals(1, stringNull.verifiedModels.size)

        // Prefer builder_backend over router_backend when both are set.
        val builderBackendPreferredJson = """
            {
              "ok": true,
              "report": {
                "router_loaded": true,
                "builder_loaded": true,
                "router_backend": "cpu-simd",
                "builder_backend": "vulkan",
                "residency_policy": "dual_resident",
                "kv_precision": "RotatedQ4_0"
              }
            }
        """.trimIndent()
        val preferred = SelfwareJsonParser.parseLoadedModelsReport(builderBackendPreferredJson)
        assertEquals("vulkan", preferred.backend)
        assertEquals("NEURAL LIVE (VULKAN)", preferred.computeBackendBadge())

        // Router only (no builder available/loaded) must NOT report Neural Live ready.
        val routerOnlyJson = """
            {
              "ok": true,
              "report": {
                "router_loaded": true,
                "builder_loaded": false,
                "builder_available": false,
                "router_backend": "cpu-simd",
                "builder_backend": "   ",
                "residency_policy": "single_resident_swap",
                "kv_precision": "RotatedQ4_0"
              }
            }
        """.trimIndent()
        val routerOnly = SelfwareJsonParser.parseLoadedModelsReport(routerOnlyJson)
        assertTrue(routerOnly.routerReady)
        assertFalse(routerOnly.builderReady)
        assertFalse(routerOnly.isNeuralLiveReady)
        assertEquals("OFFLINE DETERMINISTIC", routerOnly.computeBackendBadge())

        // Legacy flat JSON backwards compatibility.
        val legacyFlatJson = """
            {
              "ok": true,
              "models_dir": "/data/models",
              "router_ready": true,
              "builder_ready": true,
              "backend": "cpu-simd",
              "kv_precision": "RotatedQ4_0",
              "verified_models": ["functiongemma-270m-it-UD-Q6_K_XL.gguf"],
              "memory_mode": "co_resident"
            }
        """.trimIndent()
        val legacy = SelfwareJsonParser.parseLoadedModelsReport(legacyFlatJson)
        assertTrue(legacy.ok)
        assertTrue(legacy.routerReady)
        assertTrue(legacy.builderReady)
        assertTrue(legacy.isNeuralLiveReady)
        assertEquals("cpu-simd", legacy.backend)
        assertEquals("co_resident", legacy.memoryMode)

        // Honest badge formatting helper edge cases.
        assertEquals("NEURAL LIVE", InferenceMode.formatComputeBadge(InferenceMode.NEURAL_LIVE, null))
        assertEquals("NEURAL LIVE", InferenceMode.formatComputeBadge(InferenceMode.NEURAL_LIVE, "  "))
        assertEquals("NEURAL LIVE", InferenceMode.formatComputeBadge(InferenceMode.NEURAL_LIVE, "null"))
        assertEquals("NEURAL LIVE (CPU-SIMD)", InferenceMode.formatComputeBadge(InferenceMode.NEURAL_LIVE, "cpu-simd"))
        assertEquals("NEURAL LIVE (METAL)", InferenceMode.formatComputeBadge(InferenceMode.NEURAL_LIVE, "apple-metal"))
        assertEquals("OFFLINE DETERMINISTIC", InferenceMode.formatComputeBadge(InferenceMode.OFFLINE_DETERMINISTIC, "cpu-simd"))

        // Nested Rust `sw_mobile_dispatch_action` and `sw_mobile_voice_command` telemetry envelopes.
        val rustDispatchEnvelope = """
            {
              "ok": true,
              "result": {
                "app_id": "migraine_tracker",
                "action_id": "append_entry"
              },
              "rendered_state": {
                "app_id": "migraine_tracker",
                "version": 1,
                "metrics": { "avg_severity": "7" },
                "record_counts": { "daily_logs": 1 }
              },
              "spoken_reply": "Logged severity 7."
            }
        """.trimIndent()
        val dispatchRes = SelfwareJsonParser.parseActionDispatchResult(rustDispatchEnvelope)
        assertTrue(dispatchRes.ok)
        assertEquals("migraine_tracker", dispatchRes.appId)
        assertEquals("append_entry", dispatchRes.actionId)
        assertEquals("Logged severity 7.", dispatchRes.spokenReply)

        val rustVoiceTelemetry = """
            {
              "ok": true,
              "tool": "create_micro_app",
              "inference_mode": "neural_live",
              "router_telemetry": { "prefill_ms": 12.0, "decode_ms": 10.5 },
              "builder_telemetry": { "prefill_ms": 110.0, "decode_ms": 400.0 },
              "rendered_state": {
                "app_id": "migraine_tracker",
                "version": 1
              }
            }
        """.trimIndent()
        val voiceRes = SelfwareJsonParser.parseVoiceCommandResult(rustVoiceTelemetry)
        assertEquals("migraine_tracker", voiceRes.activeAppId)
        assertEquals(22.5, voiceRes.timingsMs["route_ms"] ?: 0.0, 0.01)
        assertEquals(510.0, voiceRes.timingsMs["build_ms"] ?: 0.0, 0.01)
        assertEquals(532.5, voiceRes.timingsMs["total_ms"] ?: 0.0, 0.01)
    }

    @Test
    fun formatsNumericValuesWithUnitsCleanlyAcrossAllCategories() {
        // Sentinels and blanks suppressed cleanly (fixes "1none").
        val sentinels = listOf(null, "", "   ", "none", "None", "NONE", " none ", "null", "NULL", "n/a", "N/A", "unitless", "Unitless")
        for (sentinel in sentinels) {
            assertNull("Expected sentinel '$sentinel' to be suppressed", cleanDisplayUnit(sentinel))
            assertEquals("1", formatNumericValueWithUnit("1", sentinel))
        }

        // Compact symbols attach directly.
        assertEquals("7/10", formatNumericValueWithUnit("7", "/10"))
        assertEquals("95%", formatNumericValueWithUnit("95", "%"))
        assertEquals("37°", formatNumericValueWithUnit("37", "°"))
        assertEquals("37°C", formatNumericValueWithUnit("37", "°C"))
        assertEquals("3×", formatNumericValueWithUnit("3", "×"))
        assertEquals("3x", formatNumericValueWithUnit("3", "x"))
        assertEquals("3x10", formatNumericValueWithUnit("3", "x10"))

        // Leading currency symbols prefix cleanly.
        assertTrue(isPrefixCurrencyUnit("$"))
        assertTrue(isPrefixCurrencyUnit("€"))
        assertTrue(isPrefixCurrencyUnit("£"))
        assertFalse(isPrefixCurrencyUnit("$/hr"))
        assertEquals("$12", formatNumericValueWithUnit("12", "$"))
        assertEquals("€45", formatNumericValueWithUnit("45", "€"))
        assertEquals("£9.99", formatNumericValueWithUnit("9.99", "£"))
        assertEquals("-$12", formatNumericValueWithUnit("-12", "$"))
        assertEquals("$12", formatNumericValueWithUnit("$12", "$"))
        assertEquals("12 $/hr", formatNumericValueWithUnit("12", "$/hr"))

        // Ranges and word units insert a single space (fixes "71-10").
        assertEquals("7 1-10", formatNumericValueWithUnit("7", "1-10"))
        assertEquals("500 mg", formatNumericValueWithUnit("500", "mg"))
        assertEquals("250 ml", formatNumericValueWithUnit("250", "  ml  "))
        assertEquals("25 min", formatNumericValueWithUnit("25", "min"))
        assertEquals("72 bpm", formatNumericValueWithUnit("72", "bpm"))
        assertEquals("8 hrs", formatNumericValueWithUnit("8", "hrs"))
    }

    @Test
    fun parsesResponsiveGridColumnsSpansHStackWrapAndAllSixLayoutTemplates() {
        assertEquals(ViewportClass.COMPACT, ViewportClass.fromWidth(Float.NaN))
        assertEquals(ViewportClass.COMPACT, ViewportClass.fromWidth(360f))
        assertEquals(ViewportClass.COMPACT, ViewportClass.fromWidth(389.9f))
        assertEquals(ViewportClass.FLAGSHIP, ViewportClass.fromWidth(390f))
        assertEquals(ViewportClass.FLAGSHIP, ViewportClass.fromWidth(599.9f))
        assertEquals(ViewportClass.FOLDABLE, ViewportClass.fromWidth(600f))
        assertEquals(ViewportClass.FOLDABLE, ViewportClass.fromWidth(839.9f))
        assertEquals(ViewportClass.TABLET, ViewportClass.fromWidth(840f))

        // ResponsiveColumns tolerant decoding
        assertEquals(ResponsiveColumns.fixed(3), ResponsiveColumns.fromJsonAny(3))
        assertEquals(ResponsiveColumns.fixed(12), ResponsiveColumns.fromJsonAny(99))
        val partialCols = ResponsiveColumns.fromJsonAny(JSONObject("""{"compact": 1, "tablet": 6}"""))
        assertEquals(ResponsiveColumns(1, 2, 3, 6), partialCols)
        val clampedCols = ResponsiveColumns.fromJsonAny(JSONObject("""{"compact": 0, "flagship": 2, "foldable": 3, "tablet": 15}"""))
        assertEquals(ResponsiveColumns(1, 2, 3, 12), clampedCols)

        // ResponsiveSpan narrower -> wider cascade
        assertEquals(ResponsiveSpan.fixed(2), ResponsiveSpan.fromJsonAny(2))
        assertEquals(
            ResponsiveSpan(1, 1, 3, 3),
            ResponsiveSpan.fromJsonAny(JSONObject("""{"compact": 1, "foldable": 3}"""))
        )
        assertEquals(
            ResponsiveSpan(1, 2, 2, 2),
            ResponsiveSpan.fromJsonAny(JSONObject("""{"flagship": 2}"""))
        )

        // Integer shorthand columns + wrap_on_compact on HStack + Table columns preserved
        val wireBundle = """
            {
              "app_id": "grid-and-table",
              "name": "Grid & Table",
              "version": 1,
              "layout_template": "master_detail_split",
              "ui_tree": {
                "id": "root",
                "type": "VStack",
                "children": [
                  {
                    "id": "g1",
                    "type": "Grid",
                    "columns": 2,
                    "spans": [2, { "compact": 1, "tablet": 2 }],
                    "children": [
                      { "id": "c1", "type": "Text", "text": "One" },
                      { "id": "c2", "type": "Text", "text": "Two" }
                    ]
                  },
                  {
                    "id": "hs",
                    "type": "HStack",
                    "wrap_on_compact": true,
                    "children": [
                      { "id": "h1", "type": "Text", "text": "Left" },
                      { "id": "h2", "type": "Text", "text": "Right" }
                    ]
                  },
                  {
                    "id": "tbl",
                    "type": "Table",
                    "columns": ["ColA", "ColB"],
                    "rows": [["1", "2"]]
                  }
                ]
              },
              "rendered_state": {
                "app_id": "grid-and-table",
                "version": 1,
                "layout_template": "master_detail_split"
              }
            }
        """.trimIndent()
        val parsed = SelfwareJsonParser.parseMicroAppBundle(wireBundle)
        assertEquals(AppLayoutTemplate.MASTER_DETAIL_SPLIT, parsed.layoutTemplate)
        assertEquals(AppLayoutTemplate.MASTER_DETAIL_SPLIT, parsed.renderedState?.layoutTemplate)
        val gridNode = parsed.ui.children[0]
        assertEquals(ResponsiveColumns.fixed(2), gridNode.gridColumns)
        assertTrue(gridNode.columns.isEmpty())
        assertEquals(listOf(ResponsiveSpan.fixed(2), ResponsiveSpan(1, 1, 1, 2)), gridNode.spans)
        val hstackNode = parsed.ui.children[1]
        assertEquals(true, hstackNode.wrapOnCompact)
        val tableNode = parsed.ui.children[2]
        assertEquals(listOf("ColA", "ColB"), tableNode.columns)
        assertNull(tableNode.gridColumns)

        // All 6 AppLayoutTemplate wire values roundtrip cleanly
        val expectedTemplates = listOf(
            "dashboard_grid" to AppLayoutTemplate.DASHBOARD_GRID,
            "master_detail_split" to AppLayoutTemplate.MASTER_DETAIL_SPLIT,
            "focus_stage" to AppLayoutTemplate.FOCUS_STAGE,
            "tracker_log" to AppLayoutTemplate.TRACKER_LOG,
            "feed_journal" to AppLayoutTemplate.FEED_JOURNAL,
            "hardware_console" to AppLayoutTemplate.HARDWARE_CONSOLE
        )
        assertEquals(6, AppLayoutTemplate.entries.size)
        for ((wire, expected) in expectedTemplates) {
            assertEquals(expected, AppLayoutTemplate.fromWire(wire))
            assertEquals(wire, expected.wireName)
        }
    }
}
