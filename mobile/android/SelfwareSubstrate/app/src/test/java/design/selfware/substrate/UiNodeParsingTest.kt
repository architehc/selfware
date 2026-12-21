package design.selfware.substrate

import androidx.biometric.BiometricManager
import design.selfware.substrate.bridge.AppLayoutTemplate
import design.selfware.substrate.bridge.DeviceConditionBridge
import design.selfware.substrate.bridge.DeviceConditionSnapshot
import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.RenderedAppState
import design.selfware.substrate.bridge.ResponsiveColumns
import design.selfware.substrate.bridge.ResponsiveSpan
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.UiNode
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.bridge.ViewportClass
import design.selfware.substrate.ui.AndroidModelCatalogEntry
import design.selfware.substrate.ui.ExtractionRuleEntry
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.ModelDownloadState
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.cleanDisplayUnit
import design.selfware.substrate.ui.evaluateVaultExcludedInExtractionRules
import design.selfware.substrate.ui.formatKvCompressionRow
import design.selfware.substrate.ui.formatNumericValueWithUnit
import design.selfware.substrate.ui.isPrefixCurrencyUnit
import design.selfware.substrate.ui.normalizeKanbanColumns
import design.selfware.substrate.ui.parseVaultCipherAttested
import design.selfware.substrate.ui.recoverInterruptedModelInstallIfNeeded
import design.selfware.substrate.ui.resolveAndroidCloudBackupBadge
import design.selfware.substrate.ui.resolveDeviceConditionStatusLevel
import design.selfware.substrate.ui.resolveDeviceConditionsDisplay
import design.selfware.substrate.ui.resolveKvTelemetryBadge
import design.selfware.substrate.ui.resolveSuggestionChips
import design.selfware.substrate.ui.resolveSuggestionChipsSourceKey
import design.selfware.substrate.ui.resolveThermalValueColor
import design.selfware.substrate.ui.resolveVaultCipherBadge
import design.selfware.substrate.ui.verifyAndInstallDownloadedPartFile
import java.io.File
import java.io.IOException
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.security.MessageDigest
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UiNodeParsingTest {

    @Test
    fun parsesFullMicroAppBundleCoveringAll28WidgetKinds() {
        val json = """
            {
              "app_id": "offline-migraine-workout-log",
              "name": "Offline Migraine & Habit Lab",
              "version": 3,
              "accent_hex": "#7C3AED",
              "layout_template": "dashboard_grid",
              "summary": "Encrypted local voice-morphed app covering all 28 widgets",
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
                  { "id": "vp", "type": "VoicePromptButton", "title": "Modify", "prompt": "Add cooldown stretch" },
                  {
                    "id": "chips-1",
                    "type": "SuggestionChips",
                    "title": "Next Actions",
                    "source_key": "proactive_chips",
                    "max_chips": 3,
                    "action_id": "apply_chip"
                  },
                  {
                    "id": "kanban-1",
                    "type": "KanbanBoard",
                    "title": "Recovery Board",
                    "collection": "tasks",
                    "title_field": "title",
                    "status_field": "status",
                    "columns": ["To Do", "In Progress", "Done"],
                    "move_action_id": "move_task",
                    "add_action_id": "add_task"
                  },
                  {
                    "id": "deck-1",
                    "type": "FlashcardDeck",
                    "title": "Trigger Drills",
                    "collection": "cards",
                    "front_field": "front",
                    "back_field": "back",
                    "stability_field": "stability_days",
                    "difficulty_field": "difficulty",
                    "due_field": "due_day",
                    "review_action_id": "review_card"
                  }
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
        assertEquals(28, bundle.ui.distinctKinds().size)
        assertEquals(UiNodeKind.entries.toSet(), MainActivity.build27WidgetSeedBundle().ui.distinctKinds())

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

        val chips = bundle.ui.children[7]
        assertEquals(UiNodeKind.SuggestionChips, chips.kind)
        assertEquals("proactive_chips", chips.sourceKey)
        assertEquals(3, chips.maxChips)
        assertEquals("apply_chip", chips.action)

        val kanban = bundle.ui.children[8]
        assertEquals(UiNodeKind.KanbanBoard, kanban.kind)
        assertEquals("tasks", kanban.collection)
        assertEquals("title", kanban.titleField)
        assertEquals("status", kanban.statusField)
        assertEquals(listOf("To Do", "In Progress", "Done"), kanban.columns)
        assertEquals("move_task", kanban.moveActionId)
        assertEquals("add_task", kanban.addActionId)

        val deck = bundle.ui.children[9]
        assertEquals(UiNodeKind.FlashcardDeck, deck.kind)
        assertEquals("cards", deck.collection)
        assertEquals("front", deck.frontField)
        assertEquals("back", deck.backField)
        assertEquals("stability_days", deck.stabilityField)
        assertEquals("difficulty", deck.difficultyField)
        assertEquals("due_day", deck.dueField)
        assertEquals("review_card", deck.reviewActionId)
    }

    @Test
    fun parsesAdaptiveWidgetCamelCaseAndGrammarAliases() {
        val json = """
            {
              "app_id": "alias-test",
              "name": "Alias Test",
              "version": 1,
              "ui_tree": {
                "id": "root",
                "type": "VStack",
                "children": [
                  {
                    "id": "c1",
                    "type": "SuggestionChips",
                    "key": "quick_replies",
                    "maxChips": 4,
                    "action": "run_chip"
                  },
                  {
                    "id": "k1",
                    "type": "KanbanBoard",
                    "collection_key": "board_cards",
                    "titleField": "headline",
                    "statusField": "lane",
                    "columns": ["Backlog", "Doing", "Shipped"],
                    "moveActionId": "shift_card",
                    "addActionId": "create_card"
                  },
                  {
                    "id": "f1",
                    "type": "FlashcardDeck",
                    "series_key": "srs_deck",
                    "frontField": "prompt",
                    "backField": "answer",
                    "stabilityField": "s",
                    "difficultyField": "d",
                    "dueField": "next_due",
                    "reviewActionId": "grade_card"
                  }
                ]
              }
            }
        """.trimIndent()
        val bundle = SelfwareJsonParser.parseMicroAppBundle(json)
        val chips = bundle.ui.children[0]
        assertEquals("quick_replies", chips.sourceKey)
        assertEquals(4, chips.maxChips)
        assertEquals("run_chip", chips.action)

        val kanban = bundle.ui.children[1]
        assertEquals("board_cards", kanban.collection)
        assertEquals("headline", kanban.titleField)
        assertEquals("lane", kanban.statusField)
        assertEquals("shift_card", kanban.moveActionId)
        assertEquals("create_card", kanban.addActionId)

        val deck = bundle.ui.children[2]
        assertEquals("srs_deck", deck.collection)
        assertEquals("prompt", deck.frontField)
        assertEquals("answer", deck.backField)
        assertEquals("s", deck.stabilityField)
        assertEquals("d", deck.difficultyField)
        assertEquals("next_due", deck.dueField)
        assertEquals("grade_card", deck.reviewActionId)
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
        assertEquals(50_331_648L, ledger.kvCacheBytes)
        assertEquals(3.56, ledger.kvCompressionRatio ?: Double.NaN, 0.001)
        assertEquals(true, ledger.vaultEncrypted)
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
    fun parsesSuggestionChipsValueKeyAndRejectsNonIntegerMaxChips() {
        val json = """
            {
              "app_id": "chips-edge-test",
              "name": "Chips Edge Test",
              "version": 1,
              "ui_tree": {
                "id": "root",
                "type": "VStack",
                "children": [
                  {
                    "id": "chips_camel",
                    "type": "SuggestionChips",
                    "valueKey": "jepa_next_steps",
                    "max_chips": "abc"
                  },
                  {
                    "id": "chips_bool",
                    "type": "SuggestionChips",
                    "maxChips": true
                  },
                  {
                    "id": "chips_float",
                    "type": "SuggestionChips",
                    "max_chips": 3.5
                  },
                  {
                    "id": "chips_obj",
                    "type": "SuggestionChips",
                    "max_chips": { "bad": 1 }
                  },
                  {
                    "id": "chips_arr",
                    "type": "SuggestionChips",
                    "max_chips": [1, 2]
                  },
                  {
                    "id": "chips_null",
                    "type": "SuggestionChips",
                    "max_chips": null
                  },
                  {
                    "id": "chips_str_int",
                    "type": "SuggestionChips",
                    "max_chips": "4"
                  },
                  {
                    "id": "timer_bad_dur",
                    "type": "Timer",
                    "title": "Bad Timer",
                    "duration_seconds": "not-a-number"
                  }
                ]
              }
            }
        """.trimIndent()

        val bundle = SelfwareJsonParser.parseMicroAppBundle(json)
        val camel = bundle.ui.children[0]
        assertEquals("jepa_next_steps", camel.sourceKey)
        assertNull("Invalid string max_chips must return null, not 0", camel.maxChips)

        assertNull("Boolean maxChips must return null", bundle.ui.children[1].maxChips)
        assertNull("Non-integral Double max_chips must return null", bundle.ui.children[2].maxChips)
        assertNull("JSONObject max_chips must return null", bundle.ui.children[3].maxChips)
        assertNull("JSONArray max_chips must return null", bundle.ui.children[4].maxChips)
        assertNull("JSON null max_chips must return null", bundle.ui.children[5].maxChips)
        assertEquals(4, bundle.ui.children[6].maxChips)
        assertNull("Invalid string duration_seconds must return null", bundle.ui.children[7].durationSeconds)
    }

    @Test
    fun resolvesSuggestionChipsWithChipLabelAndSourceKeyFallbacks() {
        val valueKeyNode = UiNode(id = "c1", kind = UiNodeKind.SuggestionChips, valueKey = "vk_chips")
        assertEquals("vk_chips", resolveSuggestionChipsSourceKey(valueKeyNode))

        val stateKeyNode = UiNode(id = "c2", kind = UiNodeKind.SuggestionChips, stateKey = "sk_chips")
        assertEquals("sk_chips", resolveSuggestionChipsSourceKey(stateKeyNode))

        val defaultNode = UiNode(id = "c3", kind = UiNodeKind.SuggestionChips)
        assertEquals("proactive_chips", resolveSuggestionChipsSourceKey(defaultNode))

        val rendered = RenderedAppState(
            appId = "jepa-test",
            stateValues = mapOf(
                "vk_chips" to listOf(
                    mapOf("chip_label" to "Add Trend", "voice_prompt" to "Add a 7-day trend chart"),
                    mapOf("chip_label" to "   ", "label" to "Fallback Label"),
                    mapOf("voice_prompt" to "Summarize today"),
                    mapOf("prompt" to "Export encrypted backup")
                )
            )
        )
        val resolved = resolveSuggestionChips(valueKeyNode, "vk_chips", rendered, emptyMap())
        assertEquals(
            listOf("Add Trend", "Fallback Label", "Summarize today", "Export encrypted backup"),
            resolved
        )
    }

    @Test
    fun normalizesKanbanColumnsToRustGrammarBounds() {
        assertEquals(listOf("To Do", "In Progress", "Done"), normalizeKanbanColumns(emptyList()))
        assertEquals(listOf("To Do", "In Progress", "Done"), normalizeKanbanColumns(listOf("", "   ", "\t")))
        assertEquals(
            listOf("Backlog", "Active"),
            normalizeKanbanColumns(listOf("  Backlog ", "", "Active", "  "))
        )
        val tenCols = (1..10).map { "Lane $it" }
        assertEquals((1..8).map { "Lane $it" }, normalizeKanbanColumns(tenCols))
    }

    @Test
    fun validatesSimulatedDeviceConditionOverrides() {
        // GPS coordinate validation
        val validGps = DeviceConditionBridge.parseSimulatedGpsCoords("37.7749, -122.4194")
        assertEquals(37.7749 to -122.4194, validGps)
        assertEquals(-90.0 to 180.0, DeviceConditionBridge.parseSimulatedGpsCoords("-90, 180"))
        assertNull(DeviceConditionBridge.parseSimulatedGpsCoords("90.1, 0"))
        assertNull(DeviceConditionBridge.parseSimulatedGpsCoords("0, -180.1"))
        assertNull(DeviceConditionBridge.parseSimulatedGpsCoords("NaN, 0"))
        assertNull(DeviceConditionBridge.parseSimulatedGpsCoords("0, Infinity"))
        assertNull(DeviceConditionBridge.parseSimulatedGpsCoords("bad"))
        assertFalse(DeviceConditionBridge.isValidSimulatedGpsCoords(Double.NaN, 0.0))
        assertFalse(DeviceConditionBridge.isValidSimulatedGpsCoords(0.0, Double.POSITIVE_INFINITY))
        assertFalse(DeviceConditionBridge.isValidSimulatedGpsCoords(999.0, -999.0))

        // Biometrics consistency across matched/pass and failed/fail
        assertEquals("enrolled_ready", DeviceConditionBridge.resolveSimulatedBiometricStatusLabel("matched"))
        assertEquals("enrolled_ready", DeviceConditionBridge.resolveSimulatedBiometricStatusLabel("pass"))
        assertEquals("none_enrolled", DeviceConditionBridge.resolveSimulatedBiometricStatusLabel("failed"))
        assertEquals("none_enrolled", DeviceConditionBridge.resolveSimulatedBiometricStatusLabel("fail"))
        assertEquals(true to "authenticated", DeviceConditionBridge.resolveSimulatedBiometricAuthResult("matched"))
        assertEquals(true to "authenticated", DeviceConditionBridge.resolveSimulatedBiometricAuthResult("pass"))
        assertEquals(false to "failed:override_rejected", DeviceConditionBridge.resolveSimulatedBiometricAuthResult("failed"))
        assertEquals(false to "failed:override_rejected", DeviceConditionBridge.resolveSimulatedBiometricAuthResult("fail"))

        // Network tokens & reset & honest unknown handling
        assertNull(DeviceConditionBridge.normalizeSimulatedNetworkToken("reset"))
        assertNull(DeviceConditionBridge.normalizeSimulatedNetworkToken("   "))
        assertEquals("2g-gprs-lossy", DeviceConditionBridge.normalizeSimulatedNetworkToken(" 2G-GPRS-LOSSY "))

        val twoG = DeviceConditionBridge.resolveSimulatedNetworkTelemetry("2g-gprs-lossy")
        assertEquals("cellular", twoG.transport)
        assertEquals("2g", twoG.generation)
        assertEquals(50, twoG.downstreamKbps)

        val threeG = DeviceConditionBridge.resolveSimulatedNetworkTelemetry("3g-umts-good")
        assertEquals("3g", threeG.generation)
        assertEquals(1500, threeG.downstreamKbps)

        val fourG = DeviceConditionBridge.resolveSimulatedNetworkTelemetry("4g-lte-advanced-good")
        assertEquals("4g", fourG.generation)
        assertEquals(25000, fourG.downstreamKbps)

        val fiveG = DeviceConditionBridge.resolveSimulatedNetworkTelemetry("5g")
        assertEquals("5g", fiveG.generation)
        assertEquals(100000, fiveG.downstreamKbps)

        val offline = DeviceConditionBridge.resolveSimulatedNetworkTelemetry("offline")
        assertEquals("offline", offline.transport)
        assertFalse(offline.validated)
        assertEquals(0, offline.downstreamKbps)

        val wifi = DeviceConditionBridge.resolveSimulatedNetworkTelemetry("wifi")
        assertEquals("wifi", wifi.transport)
        assertTrue(wifi.validated)

        val unknown = DeviceConditionBridge.resolveSimulatedNetworkTelemetry("6g-magic")
        assertEquals("unknown", unknown.transport)
        assertEquals("unknown", unknown.generation)
        assertFalse(unknown.validated)
        assertEquals(0, unknown.downstreamKbps)
    }

    @Test
    fun kvPrecisionAndUnmeasuredVaultTelemetryReturnNullWithoutFabricatedDefaults() {
        assertNull(KvPrecision.fromWireOrNull(-1))
        assertNull(KvPrecision.fromWireOrNull(99))
        assertEquals(KvPrecision.Q8_0, KvPrecision.fromWireOrNull(2))

        for (raw in listOf(null, JSONObject.NULL, "unknown_kv", "", true, 99, -1, 1.5, JSONObject(), JSONArray())) {
            assertNull("Expected fromJsonAnyOrNull($raw) == null", KvPrecision.fromJsonAnyOrNull(raw))
        }
        assertEquals(KvPrecision.AUTO, KvPrecision.fromJsonAnyOrNull("auto"))
        assertEquals(KvPrecision.ROTATED_Q4_0, KvPrecision.fromJsonAnyOrNull("RotatedQ4_0"))
        assertEquals(KvPrecision.ROTATED_Q4_0, KvPrecision.fromJsonAnyOrNull("rotated_q4_0"))
        assertEquals(KvPrecision.RotatedQ4K2V, KvPrecision.fromJsonAnyOrNull("rotated_q4k2v"))
        assertEquals(KvPrecision.ROTATED_Q4K2V, KvPrecision.fromJsonAnyOrNull("rotatedq4k2v"))
        assertNotEquals(KvPrecision.ROTATED_Q4_0, KvPrecision.fromJsonAnyOrNull("rotated_q4k2v"))
        assertEquals(KvPrecision.Q4_0, KvPrecision.fromJsonAnyOrNull("q4_0"))
        assertNotEquals(KvPrecision.ROTATED_Q4_0, KvPrecision.fromJsonAnyOrNull("q4_0"))
        assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.fromJsonAnyOrNull("gsq_q4_0"))
        assertEquals(KvPrecision.Q8_0, KvPrecision.fromJsonAnyOrNull(2))
        assertEquals(KvPrecision.F16, KvPrecision.fromJsonAnyOrNull("fp16"))

        // Missing telemetry (exact Rust privacy_ledger shape) decodes as null.
        val minimalLedgerJson = """
            {
              "privacy_mode": "sovereign_device_only",
              "cloud_bytes_sent": 0,
              "lan_bytes_sent": 0,
              "on_device_voice_only": true,
              "egress_blocks": 0,
              "verified_models": []
            }
        """.trimIndent()
        val minimal = SelfwareJsonParser.parsePrivacyLedger(minimalLedgerJson)
        assertNull(minimal.kvPrecision)
        assertNull(minimal.kvCacheBytes)
        assertNull(minimal.kvCompressionRatio)
        assertNull(minimal.vaultEncrypted)

        // Unknown / null / invalid-type telemetry must decode as null (strict boolean/number checks).
        val bogusLedgerJson = """
            {
              "privacy_mode": 0,
              "cloud_bytes_sent": 0,
              "lan_bytes_sent": 0,
              "kv_precision": "bogus_kv",
              "kv_cache_bytes": -5,
              "kv_compression_ratio": "not-a-double",
              "vault_encrypted": "yes"
            }
        """.trimIndent()
        val bogus = SelfwareJsonParser.parsePrivacyLedger(bogusLedgerJson)
        assertNull(bogus.kvPrecision)
        assertNull(bogus.kvCacheBytes)
        assertNull(bogus.kvCompressionRatio)
        assertNull(bogus.vaultEncrypted)

        val intBoolLedgerJson = """
            {
              "privacy_mode": 0,
              "cloud_bytes_sent": 0,
              "lan_bytes_sent": 0,
              "kv_cache_bytes": true,
              "kv_compression_ratio": null,
              "vault_encrypted": 1
            }
        """.trimIndent()
        val intBool = SelfwareJsonParser.parsePrivacyLedger(intBoolLedgerJson)
        assertNull(intBool.kvCacheBytes)
        assertNull(intBool.kvCompressionRatio)
        assertNull(intBool.vaultEncrypted)

        // Rule 5 siblings: DeviceProbeReport & LoadedModelsReport nullable KV precision.
        val probeUnknownKv = SelfwareJsonParser.parseDeviceProbeReport(
            """
            {
              "total_ram_bytes": 6442450944,
              "available_ram_bytes": 3221225472,
              "device_tier": "6 GB",
              "recommended_kv_precision": "unknown_kv",
              "recommended_max_context": 4096,
              "gpu_backend": "Vulkan"
            }
            """.trimIndent()
        )
        assertNull(probeUnknownKv.recommendedKvPrecision)

        val modelsUnknownKv = SelfwareJsonParser.parseLoadedModelsReport(
            """
            {
              "ok": true,
              "report": {
                "models_dir": "/data/models",
                "residency_policy": "dual_resident",
                "router_loaded": true,
                "builder_loaded": true,
                "kv_precision": "bogus"
              }
            }
            """.trimIndent()
        )
        assertNull(modelsUnknownKv.kvPrecision)

        // Honest UI badge resolvers for KV telemetry & Vault cipher.
        val kvUnmeasured = resolveKvTelemetryBadge(null)
        assertEquals("KV UNMEASURED", kvUnmeasured.label)
        assertEquals(HonestStatusLevel.PARTIAL, kvUnmeasured.level)

        val kvRotated = resolveKvTelemetryBadge(KvPrecision.ROTATED_Q4_0)
        assertEquals("4-BIT FWHT ACTIVE", kvRotated.label)
        assertEquals(HonestStatusLevel.VERIFIED, kvRotated.level)

        val kvK2v = resolveKvTelemetryBadge(KvPrecision.ROTATED_Q4K2V)
        assertEquals("K4/V2 TURBOQUANT", kvK2v.label)
        assertEquals(HonestStatusLevel.INFO, kvK2v.level)
        assertNotEquals(HonestStatusLevel.VERIFIED, kvK2v.level)
        assertFalse(kvK2v.label.contains("FWHT"))

        val kvPlainQ4 = resolveKvTelemetryBadge(KvPrecision.Q4_0)
        assertEquals("4-BIT Q4_0", kvPlainQ4.label)
        assertEquals(HonestStatusLevel.INFO, kvPlainQ4.level)
        assertNotEquals(HonestStatusLevel.VERIFIED, kvPlainQ4.level)
        assertFalse(kvPlainQ4.label.contains("FWHT"))

        val kvGsqQ4 = resolveKvTelemetryBadge(KvPrecision.GSQ_Q4_0)
        assertEquals("4-BIT GSQ Q4_0", kvGsqQ4.label)
        assertEquals(HonestStatusLevel.INFO, kvGsqQ4.level)
        assertNotEquals(HonestStatusLevel.VERIFIED, kvGsqQ4.level)

        val kvQ8 = resolveKvTelemetryBadge(KvPrecision.Q8_0)
        assertEquals(KvPrecision.Q8_0.label, kvQ8.label)
        assertEquals(HonestStatusLevel.INFO, kvQ8.level)

        assertEquals("UNMEASURED", formatKvCompressionRow(null, KvPrecision.ROTATED_Q4_0))
        assertEquals("3.56x (18B / 32-elem block)", formatKvCompressionRow(3.56, KvPrecision.ROTATED_Q4_0))
        assertEquals("3.56x (18B / 32-elem block)", formatKvCompressionRow(3.56, KvPrecision.Q4_0))
        assertEquals("1.88x", formatKvCompressionRow(1.88, KvPrecision.Q8_0))
        assertEquals("1.00x", formatKvCompressionRow(1.00, KvPrecision.F16))
        assertEquals("5.12x", formatKvCompressionRow(5.12, KvPrecision.ROTATED_Q4K2V))
        assertEquals("3.56x", formatKvCompressionRow(3.56, null))

        val vaultUnmeasured = resolveVaultCipherBadge(null)
        assertEquals("UNMEASURED", vaultUnmeasured.label)
        assertEquals(HonestStatusLevel.PARTIAL, vaultUnmeasured.level)

        val vaultUnencrypted = resolveVaultCipherBadge(false)
        assertEquals("UNENCRYPTED", vaultUnencrypted.label)
        assertEquals(HonestStatusLevel.BLOCKED, vaultUnencrypted.level)

        val vaultEncrypted = resolveVaultCipherBadge(true)
        assertEquals("ENCRYPTED", vaultEncrypted.label)
        assertEquals(HonestStatusLevel.PARTIAL, vaultEncrypted.level)

        val vaultUnattestedString = resolveVaultCipherBadge(true, vaultCipherAttested = "AES-256-GCM")
        assertEquals("ENCRYPTED", vaultUnattestedString.label)
        assertEquals(HonestStatusLevel.PARTIAL, vaultUnattestedString.level)

        val attestedCipher = parseVaultCipherAttested(
            """{"vault_encrypted": true, "vault_cipher_attested": "SWMV-AES-256-GCM"}"""
        )
        assertEquals("SWMV-AES-256-GCM", attestedCipher)
        val vaultAttested = resolveVaultCipherBadge(true, vaultCipherAttested = attestedCipher)
        assertEquals("AES-256-GCM", vaultAttested.label)
        assertEquals(HonestStatusLevel.VERIFIED, vaultAttested.level)

        assertEquals(
            HonestStatusLevel.BLOCKED,
            resolveVaultCipherBadge(false, vaultCipherAttested = "SWMV-AES-256-GCM").level
        )
        assertEquals(
            HonestStatusLevel.PARTIAL,
            resolveVaultCipherBadge(null, vaultCipherAttested = "SWMV-AES-256-GCM").level
        )
    }

    @Test
    fun androidCloudBackupBadgeAndExtractionRulesRequireRuntimeMeasurement() {
        val unmeasured = resolveAndroidCloudBackupBadge(
            allowBackupFlagSet = null,
            vaultExcludedInExtractionRules = true,
            sdkInt = 35
        )
        assertEquals("UNMEASURED", unmeasured.label)
        assertNotEquals(HonestStatusLevel.VERIFIED, unmeasured.level)
        assertEquals(HonestStatusLevel.PARTIAL, unmeasured.level)

        val enabled = resolveAndroidCloudBackupBadge(
            allowBackupFlagSet = true,
            vaultExcludedInExtractionRules = true,
            sdkInt = 35
        )
        assertEquals("Enabled (allowBackup=true)", enabled.label)
        assertNotEquals(HonestStatusLevel.VERIFIED, enabled.level)

        val api30Disabled = resolveAndroidCloudBackupBadge(
            allowBackupFlagSet = false,
            vaultExcludedInExtractionRules = null,
            sdkInt = 30
        )
        assertEquals("Disabled (allowBackup=false)", api30Disabled.label)
        assertEquals(HonestStatusLevel.VERIFIED, api30Disabled.level)

        val api35RulesUnmeasured = resolveAndroidCloudBackupBadge(
            allowBackupFlagSet = false,
            vaultExcludedInExtractionRules = null,
            sdkInt = 35
        )
        assertEquals("allowBackup=false (extraction rules unmeasured)", api35RulesUnmeasured.label)
        assertEquals(HonestStatusLevel.PARTIAL, api35RulesUnmeasured.level)

        val api35RulesMissing = resolveAndroidCloudBackupBadge(
            allowBackupFlagSet = false,
            vaultExcludedInExtractionRules = false,
            sdkInt = 35
        )
        assertNotEquals(HonestStatusLevel.VERIFIED, api35RulesMissing.level)

        val api35Verified = resolveAndroidCloudBackupBadge(
            allowBackupFlagSet = false,
            vaultExcludedInExtractionRules = true,
            sdkInt = 35
        )
        assertEquals("Disabled (allowBackup=false)", api35Verified.label)
        assertEquals(HonestStatusLevel.VERIFIED, api35Verified.level)

        val validRules = listOf(
            ExtractionRuleEntry("cloud-backup", "exclude", "root", "."),
            ExtractionRuleEntry("cloud-backup", "exclude", "file", "."),
            ExtractionRuleEntry("device-transfer", "exclude", "root", "."),
            ExtractionRuleEntry("device-transfer", "exclude", "file", ".")
        )
        assertTrue(evaluateVaultExcludedInExtractionRules(validRules))
        assertFalse(evaluateVaultExcludedInExtractionRules(emptyList()))
        assertFalse(
            "Missing device-transfer exclusion must fail closed",
            evaluateVaultExcludedInExtractionRules(
                listOf(ExtractionRuleEntry("cloud-backup", "exclude", "root", "."))
            )
        )
        assertFalse(
            "Conflicting include rule must fail closed",
            evaluateVaultExcludedInExtractionRules(
                validRules + ExtractionRuleEntry("cloud-backup", "include", "root", "no_backup")
            )
        )
    }

    @Test
    fun deviceConditionsCardHonorsOverrideActiveAndSimulatedProvidersWithoutVerifiedColors() {
        assertEquals(
            "SIMULATED" to HonestStatusLevel.PARTIAL,
            resolveDeviceConditionStatusLevel(overrideActive = true, isSimulatedProvider = false, rawVerified = true)
        )
        assertEquals(
            "SIMULATED" to HonestStatusLevel.PARTIAL,
            resolveDeviceConditionStatusLevel(overrideActive = false, isSimulatedProvider = true, rawVerified = true)
        )
        assertEquals(
            "VERIFIED" to HonestStatusLevel.VERIFIED,
            resolveDeviceConditionStatusLevel(overrideActive = false, isSimulatedProvider = false, rawVerified = true)
        )
        assertNotEquals(
            HonestStatusLevel.VERIFIED,
            resolveDeviceConditionStatusLevel(overrideActive = false, isSimulatedProvider = false, rawVerified = false).second
        )

        val overriddenSnap = DeviceConditionSnapshot(
            biometricStatusCode = BiometricManager.BIOMETRIC_STATUS_UNKNOWN,
            biometricStatusLabel = "enrolled_ready",
            lastBiometricOutcome = "authenticated",
            cameraCount = 2,
            hasFrontCamera = true,
            hasBackCamera = true,
            cameraFrameReady = true,
            injectedMediaLabel = "qr_fixture.png",
            locationProvider = "simulated_gnss",
            latitude = 37.7749,
            longitude = -122.4194,
            batteryPercent = 95,
            isCharging = true,
            thermalLevel = MobileThermalLevel.NOMINAL,
            networkTransport = "cellular",
            networkGeneration = "5g",
            downstreamBandwidthKbps = 100_000,
            overrideActive = true
        )
        val simDisplay = resolveDeviceConditionsDisplay(overriddenSnap)
        assertTrue(simDisplay.isAnySimulated)
        for (row in listOfNotNull(
            simDisplay.biometrics,
            simDisplay.cameras,
            simDisplay.stagedCameraFrame,
            simDisplay.gnss,
            simDisplay.batteryThermal,
            simDisplay.network
        )) {
            assertTrue("Expected SIMULATED marker in '${row.value}'", row.value.contains("SIMULATED"))
            assertNotEquals(HonestStatusLevel.VERIFIED, row.level)
            assertNotEquals(SelfwareColors.StatusVerified, row.valueColor)
        }
        assertNotEquals(
            SelfwareColors.StatusVerified,
            resolveThermalValueColor(MobileThermalLevel.NOMINAL, overrideActive = true)
        )

        // Even if overrideActive is false, `simulated_gnss` or unverified BiometricManager code must never be VERIFIED.
        val simGnssOnly = DeviceConditionSnapshot(
            biometricStatusCode = BiometricManager.BIOMETRIC_STATUS_UNKNOWN,
            biometricStatusLabel = "enrolled_ready",
            locationProvider = "simulated_gnss",
            latitude = 37.7749,
            longitude = -122.4194,
            overrideActive = false
        )
        val gnssDisplay = resolveDeviceConditionsDisplay(simGnssOnly)
        assertTrue(gnssDisplay.isAnySimulated)
        assertTrue(gnssDisplay.gnss.value.contains("SIMULATED"))
        assertNotEquals(HonestStatusLevel.VERIFIED, gnssDisplay.gnss.level)
        assertNotEquals(SelfwareColors.StatusVerified, gnssDisplay.gnss.valueColor)
        assertNotEquals(HonestStatusLevel.VERIFIED, gnssDisplay.biometrics.level)
        assertNotEquals(SelfwareColors.StatusVerified, gnssDisplay.biometrics.valueColor)

        // Real hardware BiometricManager.BIOMETRIC_SUCCESS (enrolled_ready) WITHOUT completed BiometricPrompt
        // authentication must report AVAILABLE (INFO, never VERIFIED); promotes to VERIFIED only after auth.
        val realEnrolledUnverifiedSnap = DeviceConditionSnapshot(
            biometricStatusCode = BiometricManager.BIOMETRIC_SUCCESS,
            biometricStatusLabel = "enrolled_ready",
            biometricAuthenticated = false,
            isEmulatorRuntime = false,
            locationProvider = "gps",
            latitude = 37.7749,
            longitude = -122.4194,
            thermalLevel = MobileThermalLevel.NOMINAL,
            overrideActive = false
        )
        val realEnrolledDisplay = resolveDeviceConditionsDisplay(realEnrolledUnverifiedSnap)
        assertFalse(realEnrolledDisplay.isAnySimulated)
        assertEquals("AVAILABLE", realEnrolledDisplay.biometrics.statusLabel)
        assertEquals(HonestStatusLevel.INFO, realEnrolledDisplay.biometrics.level)
        assertNotEquals(HonestStatusLevel.VERIFIED, realEnrolledDisplay.biometrics.level)
        assertEquals(HonestStatusLevel.VERIFIED, realEnrolledDisplay.gnss.level)

        val realAuthenticatedSnap = realEnrolledUnverifiedSnap.copy(
            biometricAuthenticated = true,
            lastBiometricOutcome = "authenticated"
        )
        val realAuthenticatedDisplay = resolveDeviceConditionsDisplay(realAuthenticatedSnap)
        assertFalse(realAuthenticatedDisplay.isAnySimulated)
        assertEquals("VERIFIED", realAuthenticatedDisplay.biometrics.statusLabel)
        assertEquals(HonestStatusLevel.VERIFIED, realAuthenticatedDisplay.biometrics.level)

        // Android emulator builds are detected and forced to SIMULATED (never VERIFIED).
        assertTrue(
            DeviceConditionBridge.isAndroidEmulatorBuild(
                fingerprint = "google/sdk_gphone64_arm64/emu64a:14/UE1A.230829.036.A1/11228894:user/release-keys",
                model = "sdk_gphone64_arm64",
                manufacturer = "Google",
                brand = "google",
                device = "emu64a",
                product = "sdk_gphone64_arm64",
                hardware = "ranchu"
            )
        )
        assertFalse(
            DeviceConditionBridge.isAndroidEmulatorBuild(
                fingerprint = "google/husky/husky:14/UD1A.231105.004/11010374:user/release-keys",
                model = "Pixel 8 Pro",
                manufacturer = "Google",
                brand = "google",
                device = "husky",
                product = "husky",
                hardware = "husky"
            )
        )
        assertEquals(
            "simulated_biometric",
            DeviceConditionBridge.mapBiometricStatus(BiometricManager.BIOMETRIC_SUCCESS, isEmulator = true)
        )
        val emulatorSnap = realAuthenticatedSnap.copy(
            isEmulatorRuntime = true,
            biometricStatusLabel = DeviceConditionBridge.mapBiometricStatus(
                BiometricManager.BIOMETRIC_SUCCESS,
                isEmulator = true
            )
        )
        val emulatorDisplay = resolveDeviceConditionsDisplay(emulatorSnap)
        assertTrue(emulatorDisplay.isAnySimulated)
        assertEquals("SIMULATED", emulatorDisplay.biometrics.statusLabel)
        assertNotEquals(HonestStatusLevel.VERIFIED, emulatorDisplay.biometrics.level)
    }

    @Test
    fun verifyAndInstallDownloadedPartFileReplacesAtomicallyAndPreservesExistingModelOnFailure() {
        fun sha256Hex(bytes: ByteArray): String =
            MessageDigest.getInstance("SHA-256")
                .digest(bytes)
                .joinToString("") { "%02x".format(it) }

        val tmpDir = Files.createTempDirectory("sw-android-atomic-gguf-test").toFile()
        try {
            val oldBytes = "existing-installed-gguf-v1".toByteArray(Charsets.UTF_8)
            val newBytes = "replacement-verified-gguf-v2".toByteArray(Charsets.UTF_8)
            val newSha = sha256Hex(newBytes)

            val finalFile = File(tmpDir, "model.gguf").apply { writeBytes(oldBytes) }
            val entry = AndroidModelCatalogEntry(
                id = "atomic-test",
                displayName = "Atomic Test GGUF",
                filename = "model.gguf",
                role = "Test",
                quantization = "Q4_0",
                approxSizeBytes = newBytes.size.toLong(),
                minRamGiB = 4,
                expectedSha256 = newSha,
                downloadUrl = "https://example.invalid/model.gguf"
            )

            // 1. SHA-256 mismatch rejects .part and leaves existing installed GGUF untouched.
            val badPart = File(tmpDir, "model.gguf.part").apply {
                writeText("corrupted-gguf-bytes")
            }
            val badOutcome = verifyAndInstallDownloadedPartFile(entry, badPart, finalFile)
            assertTrue(badOutcome is ModelDownloadState.Failed)
            assertFalse(badPart.exists())
            assertEquals("existing-installed-gguf-v1", finalFile.readText())

            // 2. Direct atomic move IOException leaves existing installed GGUF untouched and cleans up staged file.
            val partMoveFail = File(tmpDir, "model.gguf.part").apply { writeBytes(newBytes) }
            var moveThrew = false
            try {
                verifyAndInstallDownloadedPartFile(
                    entry = entry,
                    partFile = partMoveFail,
                    finalFile = finalFile,
                    atomicMover = { _, _ -> throw IOException("simulated move failure") }
                )
            } catch (_: IOException) {
                moveThrew = true
            }
            assertTrue(moveThrew)
            assertEquals("existing-installed-gguf-v1", finalFile.readText())
            assertTrue(
                "No .verified.*, .install-*.tmp, or .bak residue may remain after failed move",
                tmpDir.listFiles().orEmpty().none {
                    it.name.contains(".verified.") || it.name.contains(".install-") || it.name.endsWith(".bak")
                }
            )

            // 3a. Cross-volume AtomicMoveNotSupportedException stages a same-directory `.install-*.tmp` sibling
            // without opening or truncating `finalFile` (zero O_TRUNC window), keeping `finalFile` intact if sibling copy fails.
            val partSiblingCopyFail = File(tmpDir, "model.gguf.part").apply { writeBytes(newBytes) }
            val bakFile = File(tmpDir, "model.gguf.bak")
            var liveUntouchedDuringSiblingCopy = false
            var siblingCopyThrew = false
            try {
                verifyAndInstallDownloadedPartFile(
                    entry = entry,
                    partFile = partSiblingCopyFail,
                    finalFile = finalFile,
                    atomicMover = { src, dst ->
                        throw AtomicMoveNotSupportedException(src.toString(), dst.toString(), "cross-volume")
                    },
                    siblingCopier = { _, siblingTmp ->
                        liveUntouchedDuringSiblingCopy =
                            siblingTmp.parent == finalFile.toPath().parent &&
                                siblingTmp.fileName.toString().startsWith("model.gguf.install-") &&
                                siblingTmp.fileName.toString().endsWith(".tmp") &&
                                Files.isRegularFile(finalFile.toPath(), LinkOption.NOFOLLOW_LINKS) &&
                                Files.isRegularFile(bakFile.toPath(), LinkOption.NOFOLLOW_LINKS) &&
                                !Files.isSameFile(finalFile.toPath(), bakFile.toPath()) &&
                                finalFile.readText() == "existing-installed-gguf-v1"
                        // Simulate interrupted partial copy into siblingTmp (finalFile is NEVER opened with O_TRUNC).
                        Files.write(siblingTmp, "partial".toByteArray(Charsets.UTF_8))
                        throw IOException("simulated cross-volume sibling copy interruption")
                    }
                )
            } catch (_: IOException) {
                siblingCopyThrew = true
            }
            assertTrue("siblingTmp must stage next to finalFile while finalFile and .bak stay populated", liveUntouchedDuringSiblingCopy)
            assertTrue(siblingCopyThrew)
            assertTrue(Files.isRegularFile(finalFile.toPath(), LinkOption.NOFOLLOW_LINKS))
            assertEquals("existing-installed-gguf-v1", finalFile.readText())
            assertTrue(
                "No .verified.*, .install-*.tmp, or .bak residue may remain after sibling copy failure",
                tmpDir.listFiles().orEmpty().none {
                    it.name.contains(".verified.") || it.name.contains(".install-") || it.name.endsWith(".bak")
                }
            )

            // 3b. Cross-volume AtomicMoveNotSupportedException restores `.bak` via ATOMIC_MOVE if same-volume promoter fails.
            val partFallbackFail = File(tmpDir, "model.gguf.part").apply { writeBytes(newBytes) }
            var livePresentBeforeAtomicPromote = false
            var fallbackThrew = false
            try {
                verifyAndInstallDownloadedPartFile(
                    entry = entry,
                    partFile = partFallbackFail,
                    finalFile = finalFile,
                    atomicMover = { src, dst ->
                        throw AtomicMoveNotSupportedException(src.toString(), dst.toString(), "cross-volume")
                    },
                    siblingAtomicPromoter = { siblingTmp, dst ->
                        livePresentBeforeAtomicPromote =
                            Files.isRegularFile(siblingTmp, LinkOption.NOFOLLOW_LINKS) &&
                                Files.size(siblingTmp) == newBytes.size.toLong() &&
                                Files.isRegularFile(dst, LinkOption.NOFOLLOW_LINKS) &&
                                String(Files.readAllBytes(dst), Charsets.UTF_8) == "existing-installed-gguf-v1"
                        Files.deleteIfExists(dst)
                        throw IOException("simulated atomic promotion failure")
                    }
                )
            } catch (_: IOException) {
                fallbackThrew = true
            }
            assertTrue("finalFile and full-size fsynced siblingTmp must exist right up to ATOMIC_MOVE", livePresentBeforeAtomicPromote)
            assertTrue(fallbackThrew)
            assertTrue(Files.isRegularFile(finalFile.toPath(), LinkOption.NOFOLLOW_LINKS))
            assertEquals("existing-installed-gguf-v1", finalFile.readText())
            assertTrue(
                "No .verified.*, .install-*.tmp, or .bak residue may remain after rollback",
                tmpDir.listFiles().orEmpty().none {
                    it.name.contains(".verified.") || it.name.contains(".install-") || it.name.endsWith(".bak")
                }
            )

            // 3c. Cross-volume AtomicMoveNotSupportedException promotes fsynced `.install-*.tmp` sibling via ATOMIC_MOVE and cleans `.bak`.
            val partFallbackOk = File(tmpDir, "model.gguf.part").apply { writeBytes(newBytes) }
            var usedSameDirInstallTmp = false
            val fallbackOkOutcome = verifyAndInstallDownloadedPartFile(
                entry = entry,
                partFile = partFallbackOk,
                finalFile = finalFile,
                atomicMover = { src, dst ->
                    throw AtomicMoveNotSupportedException(src.toString(), dst.toString(), "cross-volume")
                },
                siblingAtomicPromoter = { siblingTmp, dst ->
                    usedSameDirInstallTmp =
                        siblingTmp.parent == dst.parent &&
                            siblingTmp.fileName.toString().startsWith("model.gguf.install-") &&
                            siblingTmp.fileName.toString().endsWith(".tmp")
                    assertTrue(Files.isRegularFile(dst, LinkOption.NOFOLLOW_LINKS))
                    Files.move(
                        siblingTmp,
                        dst,
                        StandardCopyOption.REPLACE_EXISTING,
                        StandardCopyOption.ATOMIC_MOVE
                    )
                }
            )
            assertTrue(usedSameDirInstallTmp)
            assertEquals(ModelDownloadState.Installed(newSha, true), fallbackOkOutcome)
            assertEquals("replacement-verified-gguf-v2", finalFile.readText())
            assertTrue(
                tmpDir.listFiles().orEmpty().none {
                    it.name.contains(".verified.") || it.name.contains(".install-") || it.name.endsWith(".bak")
                }
            )

            // 3d. Startup recovery helper restores regular non-symlink `.bak` via same-volume ATOMIC_MOVE
            // when destination is missing, empty, or truncated, refuses symlink `.bak`, and cleans stale `.bak` when healthy.
            finalFile.delete()
            bakFile.writeBytes(oldBytes)
            File(tmpDir, "model.gguf.install-abandoned.tmp").writeText("partial")
            assertTrue(recoverInterruptedModelInstallIfNeeded(finalFile))
            assertEquals("existing-installed-gguf-v1", finalFile.readText())
            assertFalse(bakFile.exists())
            assertFalse(File(tmpDir, "model.gguf.install-abandoned.tmp").exists())

            finalFile.writeBytes(ByteArray(0))
            bakFile.writeBytes(oldBytes)
            assertTrue(recoverInterruptedModelInstallIfNeeded(finalFile))
            assertEquals("existing-installed-gguf-v1", finalFile.readText())
            assertFalse(bakFile.exists())

            finalFile.writeText("short")
            bakFile.writeBytes(oldBytes)
            assertTrue(recoverInterruptedModelInstallIfNeeded(finalFile))
            assertEquals("existing-installed-gguf-v1", finalFile.readText())
            assertFalse(bakFile.exists())

            // Healthy complete destination cleans stale .bak without downgrading v2.
            finalFile.writeBytes(newBytes)
            bakFile.writeBytes(oldBytes)
            assertFalse(recoverInterruptedModelInstallIfNeeded(finalFile, expectedSha256 = newSha))
            assertEquals("replacement-verified-gguf-v2", finalFile.readText())
            assertFalse(bakFile.exists())

            // Symlink .bak is strictly refused.
            finalFile.delete()
            val symTarget = File(tmpDir, "sym_bak_target.bin").apply { writeBytes(oldBytes) }
            Files.createSymbolicLink(bakFile.toPath(), symTarget.toPath())
            assertFalse(recoverInterruptedModelInstallIfNeeded(finalFile))
            assertFalse(finalFile.exists())
            Files.deleteIfExists(bakFile.toPath())
            symTarget.delete()
            finalFile.writeBytes(newBytes)

            // 4. Symlink refusal at `finalFile` and `partFile` without touching symlink targets.
            val victimTarget = File(tmpDir, "victim_secret.txt").apply { writeText("DO-NOT-TOUCH") }
            val symlinkFinal = File(tmpDir, "symlink_final.gguf")
            Files.createSymbolicLink(symlinkFinal.toPath(), victimTarget.toPath())
            val validPartForSymFinal = File(tmpDir, "symlink_final.gguf.part").apply { writeBytes(newBytes) }
            val symFinalEntry = entry.copy(filename = "symlink_final.gguf")
            val symFinalRes = verifyAndInstallDownloadedPartFile(symFinalEntry, validPartForSymFinal, symlinkFinal)
            assertTrue("Symlink destination must fail closed", symFinalRes is ModelDownloadState.Failed)
            assertTrue(Files.isSymbolicLink(symlinkFinal.toPath()))
            assertEquals("DO-NOT-TOUCH", victimTarget.readText())
            validPartForSymFinal.delete()
            Files.deleteIfExists(symlinkFinal.toPath())

            val symlinkPart = File(tmpDir, "model.gguf.part")
            Files.createSymbolicLink(symlinkPart.toPath(), victimTarget.toPath())
            val symPartRes = verifyAndInstallDownloadedPartFile(entry, symlinkPart, finalFile)
            assertTrue("Symlink partFile must fail closed without deleting victim", symPartRes is ModelDownloadState.Failed)
            assertTrue("Symlink partFile itself must not be unlinked or followed", Files.isSymbolicLink(symlinkPart.toPath()))
            assertEquals("DO-NOT-TOUCH", victimTarget.readText())
            Files.deleteIfExists(symlinkPart.toPath())
            victimTarget.delete()

            // 5. Direct ATOMIC_MOVE replacement succeeds cleanly and removes any backup/staging siblings.
            finalFile.writeBytes(oldBytes)
            val partOk = File(tmpDir, "model.gguf.part").apply { writeBytes(newBytes) }
            val okOutcome = verifyAndInstallDownloadedPartFile(entry, partOk, finalFile)
            assertEquals(ModelDownloadState.Installed(newSha, true), okOutcome)
            assertFalse(partOk.exists())
            assertEquals("replacement-verified-gguf-v2", finalFile.readText())
            assertTrue(
                tmpDir.listFiles().orEmpty().none { it.name.contains(".verified.") || it.name.endsWith(".bak") }
            )
        } finally {
            tmpDir.deleteRecursively()
        }
    }

    @Test
    fun bareStringAndBlankSha256VerifiedModelsFailClosed() {
        val bareSingleResidentJson = """
            {
              "ok": true,
              "models_dir": "/data/models",
              "router_ready": false,
              "builder_ready": true,
              "backend": "vulkan",
              "verified_models": [
                "functiongemma-270m-it-UD-Q6_K_XL.gguf",
                "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO"
              ],
              "memory_mode": "single_resident_swap"
            }
        """.trimIndent()
        val bareReport = SelfwareJsonParser.parseLoadedModelsReport(bareSingleResidentJson)
        assertEquals(2, bareReport.verifiedModels.size)
        for (model in bareReport.verifiedModels) {
            assertEquals("unverified-local-model", model.role)
            assertEquals("", model.sha256)
            assertFalse(model.sha256Verified)
            assertFalse(model.loaded)
        }
        assertFalse(
            "single_resident_swap with bare-string verified_models must fail closed",
            bareReport.isNeuralLiveReady
        )

        // Object entry explicitly claiming sha256: "" with sha256_verified: true must clamp to false,
        // while Rust VerifiedModelBadge omitting sha256 keeps sha256Verified == true.
        val forgedSingleResidentJson = """
            {
              "ok": true,
              "models_dir": "/data/models",
              "router_ready": false,
              "builder_ready": true,
              "backend": "vulkan",
              "verified_models": [
                {
                  "model_id": "forged-model",
                  "quant_format": "Q4_0",
                  "sha256": "   ",
                  "sha256_verified": true,
                  "size_bytes": 1024
                }
              ],
              "memory_mode": "single_resident_swap"
            }
        """.trimIndent()
        val forgedReport = SelfwareJsonParser.parseLoadedModelsReport(forgedSingleResidentJson)
        val forgedEntry = forgedReport.verifiedModels.single()
        assertEquals("", forgedEntry.sha256)
        assertFalse(forgedEntry.sha256Verified)
        assertFalse(forgedEntry.loaded)
        assertFalse(forgedReport.isNeuralLiveReady)

        val rustBadgeJson = """
            {
              "ok": true,
              "models_dir": "/data/models",
              "router_ready": false,
              "builder_ready": true,
              "backend": "vulkan",
              "verified_badges": [
                {
                  "model_id": "lfm3-1.7b-gsq-1gb",
                  "quant_format": "IQ4_XS_RCO",
                  "sha256_verified": true,
                  "size_bytes": 999984736
                }
              ],
              "memory_mode": "single_resident_swap"
            }
        """.trimIndent()
        val rustBadgeReport = SelfwareJsonParser.parseLoadedModelsReport(rustBadgeJson)
        val rustBadge = rustBadgeReport.verifiedModels.single()
        assertEquals("", rustBadge.sha256)
        assertTrue(rustBadge.sha256Verified)
        assertTrue(rustBadge.loaded)
        assertTrue(rustBadgeReport.isNeuralLiveReady)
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

    @Test
    fun verifiesDefaultFunctionGemmaRouterAndGsqRcoKvFallback() {
        assertEquals("functiongemma-270m-it", KvPrecision.DEFAULT_ROUTER_MODEL_ID)
        assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.DEFAULT_GSQ_RCO_FALLBACK)

        for (alias in listOf("gsq_rco", "gsq-rco", "GSQ_RCO", "gsqrco", "rco_gsq", "gsq_q4_0", "gsq")) {
            assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.fromJsonAnyOrNull(alias))
            assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.fromJsonOrGsqRcoFallback(alias))
        }

        assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.fromJsonOrGsqRcoFallback(null))
        assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.fromJsonOrGsqRcoFallback("unknown"))
        assertEquals(KvPrecision.ROTATED_Q4_0, KvPrecision.fromJsonOrGsqRcoFallback("rotated_q4_0"))
        assertEquals(KvPrecision.TURBOQUANT_K3V2, KvPrecision.fromJsonOrGsqRcoFallback("turboquant_k3v2"))

        // Preserve existing legacy fallbacks untouched
        assertEquals(KvPrecision.ROTATED_Q4_0, KvPrecision.fromJsonAny("unknown"))
        assertEquals(KvPrecision.ROTATED_Q4_0, KvPrecision.fromWire(99))
    }
}
