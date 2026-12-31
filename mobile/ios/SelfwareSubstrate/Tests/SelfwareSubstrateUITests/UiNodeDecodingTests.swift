import CoreLocation
import Foundation
import LocalAuthentication
import Network
import Security
import SelfwareCoreBridge
import SelfwareSubstrateUI
import XCTest

func XCTAssertTrue(
    _ expression: @autoclosure () throws -> Bool,
    _ message: @autoclosure () -> String = "",
    file: StaticString = #filePath,
    line: UInt = #line
) {
    XCTAssert(try expression(), message(), file: file, line: line)
}

func XCTAssertTrue(
    _ expression: @autoclosure () throws -> Bool?,
    _ message: @autoclosure () -> String = "",
    file: StaticString = #filePath,
    line: UInt = #line
) {
    do {
        let value = try expression()
        XCTAssertEqual(value, true, message(), file: file, line: line)
    } catch {
        XCTFail("XCTAssertTrue threw error: \(error) - \(message())", file: file, line: line)
    }
}

final class UiNodeDecodingTests: XCTestCase {
    func testDecodesFullMicroAppBundleWithAll27WidgetKinds() throws {
        let json = """
        {
          "app_id": "sovereign-migraine-morph",
          "name": "Private Migraine & Lab Tracker",
          "version": 3,
          "accent_hex": "#7C3AED",
          "summary": "Offline voice-built personal measurement dashboard with all 27 widgets",
          "previous_versions": [1, 2],
          "updated_at": "2026-12-03T13:30:00Z",
          "state": {
            "notes": "Baseline calibrated",
            "alerts_enabled": "true",
            "severity": "6"
          },
          "ui": {
            "id": "root-vstack",
            "type": "VStack",
            "spacing": 12,
            "children": [
              {
                "type": "SearchBar",
                "id": "search-entries",
                "placeholder": "Search triggers or notes...",
                "target_collection": "entries",
                "filter_fields": ["title", "trigger", "notes"]
              },
              {
                "type": "TabGroup",
                "id": "main-tabs",
                "active_tab_id": "overview",
                "tabs": [
                  {
                    "id": "overview",
                    "title": "Overview",
                    "icon": "dashboard",
                    "content": {
                      "id": "overview-stack",
                      "type": "VStack",
                      "children": [
                        {
                          "id": "hero-card",
                          "type": "Card",
                          "title": "Overview",
                          "children": [
                            {
                              "id": "intro-text",
                              "type": "Text",
                              "text": "Strictly local encrypted micro-app."
                            },
                            {
                              "id": "notes-md",
                              "type": "Markdown",
                              "text": "**Status:** 100% on-device with `RotatedQ4_0` KV."
                            },
                            {
                              "id": "metrics-row",
                              "type": "HStack",
                              "spacing": 8,
                              "children": [
                                {
                                  "id": "metric-toks",
                                  "type": "Metric",
                                  "title": "Avg Pain",
                                  "value_key": "avg_pain",
                                  "value": "6.0",
                                  "unit": "/10",
                                  "delta": "-0.8"
                                },
                                {
                                  "id": "metric-kv",
                                  "type": "Metric",
                                  "title": "Total Entries",
                                  "value_key": "total_entries",
                                  "value": "3",
                                  "unit": "logs"
                                }
                              ]
                            },
                            {
                              "type": "ProgressBar",
                              "id": "hydration-goal",
                              "label": "Daily Relief Protocol",
                              "value_key": "daily_goal",
                              "goal": 100,
                              "unit": "%",
                              "accent_hex": "#10B981"
                            }
                          ]
                        },
                        {
                          "id": "trend-chart",
                          "type": "LineChart",
                          "title": "Latency (ms)",
                          "unit": "ms",
                          "points": [
                            { "label": "T-3", "value": 26.4 },
                            { "label": "T-2", "value": 24.1 },
                            { "label": "T-1", "value": 23.5 }
                          ]
                        },
                        {
                          "type": "BarChart",
                          "id": "severity-bars",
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
                    "icon": "log",
                    "content": {
                      "id": "log-stack",
                      "type": "VStack",
                      "children": [
                        {
                          "id": "settings-form",
                          "type": "Form",
                          "title": "Log Entry",
                          "action_id": "log_entry",
                          "text": "Save Locally",
                          "children": [
                            {
                              "type": "Slider",
                              "id": "severity-slider",
                              "label": "Pain Severity",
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
                              "id": "med-dose",
                              "label": "Medication Dose",
                              "field": "dose_mg",
                              "placeholder": "200",
                              "min": 0,
                              "max": 2000,
                              "step": 50,
                              "unit": "mg"
                            },
                            {
                              "type": "SegmentedControl",
                              "id": "aura-level",
                              "label": "Aura Intensity",
                              "field": "aura",
                              "options": ["Low", "Med", "High"],
                              "selected": "Med",
                              "action_id": "set_aura"
                            },
                            {
                              "type": "DatePicker",
                              "id": "onset-time",
                              "label": "Onset Time",
                              "field": "onset_at",
                              "include_time": true
                            },
                            {
                              "id": "note-input",
                              "type": "TextInput",
                              "title": "Trigger Notes",
                              "placeholder": "Add encrypted note",
                              "state_key": "notes"
                            },
                            {
                              "id": "alert-toggle",
                              "type": "Toggle",
                              "title": "Enable Local Alerts",
                              "state_key": "alerts_enabled"
                            },
                            {
                              "id": "export-btn",
                              "type": "Button",
                              "title": "Export Encrypted Snapshot",
                              "action_id": "export_snapshot"
                            }
                          ]
                        },
                        {
                          "type": "Checklist",
                          "id": "relief-checklist",
                          "title": "Relief Checklist",
                          "collection": "relief_steps",
                          "label_field": "label",
                          "checked_field": "done",
                          "toggle_action_id": "toggle_step",
                          "add_action_id": "add_step"
                        }
                      ]
                    }
                  }
                ]
              },
              {
                "id": "recent-list",
                "type": "List",
                "title": "Snapshots",
                "collection": "entries",
                "items": [
                  { "id": "s1", "title": "Snapshot v3", "subtitle": "Added 9 interactive widgets", "badge": "ACTIVE" },
                  { "id": "s2", "title": "Snapshot v2", "subtitle": "Added latency table", "badge": "STORED" }
                ]
              },
              {
                "id": "budget-table",
                "type": "Table",
                "title": "Device Budgets",
                "columns": ["Tier", "KV", "Context"],
                "rows": [
                  ["4 GB", "RotatedQ4_0", "2048"],
                  ["6 GB", "RotatedQ4_0", "4096"],
                  ["8 GB+", "RotatedQ4_0", "8192"]
                ]
              },
              {
                "id": "focus-timer",
                "type": "Timer",
                "title": "Rest Timer",
                "duration_seconds": 90,
                "action_id": "save_rest_session"
              },
              {
                "id": "voice-edit",
                "type": "VoicePromptButton",
                "title": "Refine by Voice",
                "prompt": "Add a weekly trigger breakdown"
              },
              {
                "id": "next-chips",
                "type": "SuggestionChips",
                "title": "Suggested Next Steps",
                "source_key": "proactive_chips",
                "max_chips": 3,
                "action_id": "log_entry"
              },
              {
                "id": "relief-board",
                "type": "KanbanBoard",
                "title": "Recovery Tasks",
                "collection": "tasks",
                "title_field": "title",
                "status_field": "status",
                "columns": ["To Do", "In Progress", "Done"],
                "move_action_id": "move_task",
                "add_action_id": "add_task"
              },
              {
                "id": "trigger-cards",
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
        """

        let data = try XCTUnwrap(json.data(using: .utf8))
        let bundle = try JSONDecoder().decode(MicroAppBundle.self, from: data)

        XCTAssertEqual(bundle.appId, "sovereign-migraine-morph")
        XCTAssertEqual(bundle.name, "Private Migraine & Lab Tracker")
        XCTAssertEqual(bundle.version, 3)
        XCTAssertEqual(bundle.accentHex, "#7C3AED")
        XCTAssertEqual(bundle.previousVersions, [1, 2])
        XCTAssertTrue(bundle.canRollback)
        XCTAssertEqual(bundle.state["alerts_enabled"], "true")

        // Verify every single one of the 27 non-Grid declarative widget kinds decoded cleanly
        // without requiring any M1 Grid fields (100% backward compatibility).
        let decodedKinds = bundle.ui.distinctKinds()
        XCTAssertEqual(decodedKinds.count, 27)
        XCTAssertEqual(decodedKinds, Set(UiNodeKind.allCases).subtracting([.grid]))
        XCTAssertGreaterThanOrEqual(bundle.ui.totalNodeCount(), 29)

        // Spot-check M2.2 27-widget parity fields.
        let chips = bundle.ui.children[6]
        XCTAssertEqual(chips.kind, .suggestionChips)
        XCTAssertEqual(chips.sourceKey, "proactive_chips")
        XCTAssertEqual(chips.maxChips, 3)
        XCTAssertEqual(chips.action, "log_entry")

        let kanban = bundle.ui.children[7]
        XCTAssertEqual(kanban.kind, .kanbanBoard)
        XCTAssertEqual(kanban.collection, "tasks")
        XCTAssertEqual(kanban.titleField, "title")
        XCTAssertEqual(kanban.statusField, "status")
        XCTAssertEqual(kanban.columns, ["To Do", "In Progress", "Done"])
        XCTAssertEqual(kanban.moveActionId, "move_task")
        XCTAssertEqual(kanban.addActionId, "add_task")

        let deck = bundle.ui.children[8]
        XCTAssertEqual(deck.kind, .flashcardDeck)
        XCTAssertEqual(deck.collection, "cards")
        XCTAssertEqual(deck.frontField, "front")
        XCTAssertEqual(deck.backField, "back")
        XCTAssertEqual(deck.stabilityField, "stability_days")
        XCTAssertEqual(deck.difficultyField, "difficulty")
        XCTAssertEqual(deck.dueField, "due_day")
        XCTAssertEqual(deck.reviewActionId, "review_card")

        // Spot-check newly added Phase 4 widget properties.
        let searchBar = bundle.ui.children[0]
        XCTAssertEqual(searchBar.kind, .searchBar)
        XCTAssertEqual(searchBar.collection, "entries")
        XCTAssertEqual(searchBar.filterFields, ["title", "trigger", "notes"])

        let tabGroup = bundle.ui.children[1]
        XCTAssertEqual(tabGroup.kind, .tabGroup)
        XCTAssertEqual(tabGroup.activeTabId, "overview")
        XCTAssertEqual(tabGroup.tabs.count, 2)
        XCTAssertEqual(tabGroup.tabs[0].icon, "dashboard")

        let logForm = tabGroup.tabs[1].content.children[0]
        XCTAssertEqual(logForm.kind, .form)
        let slider = logForm.children[0]
        XCTAssertEqual(slider.kind, .slider)
        XCTAssertEqual(slider.stateKey, "severity")
        XCTAssertEqual(slider.minValue, 1.0)
        XCTAssertEqual(slider.maxValue, 10.0)
        XCTAssertEqual(slider.stepValue, 1.0)
        XCTAssertEqual(slider.unit, "/10")
        XCTAssertEqual(slider.action, "set_severity")

        let numberInput = logForm.children[1]
        XCTAssertEqual(numberInput.kind, .numberInput)
        XCTAssertEqual(numberInput.unit, "mg")
        XCTAssertEqual(numberInput.stepValue, 50.0)

        let segmented = logForm.children[2]
        XCTAssertEqual(segmented.kind, .segmentedControl)
        XCTAssertEqual(segmented.options, ["Low", "Med", "High"])
        XCTAssertEqual(segmented.selected, "Med")

        let datePicker = logForm.children[3]
        XCTAssertEqual(datePicker.kind, .datePicker)
        XCTAssertEqual(datePicker.includeTime, true)

        let checklist = tabGroup.tabs[1].content.children[1]
        XCTAssertEqual(checklist.kind, .checklist)
        XCTAssertEqual(checklist.collection, "relief_steps")
        XCTAssertEqual(checklist.labelField, "label")
        XCTAssertEqual(checklist.checkedField, "done")
        XCTAssertEqual(checklist.toggleActionId, "toggle_step")
        XCTAssertEqual(checklist.addActionId, "add_step")
    }

    func testDecodesRenderedAppStateVoiceCommandAndActionDispatchResults() throws {
        let renderedStateJson = """
        {
          "app_id": "migraine_tracker",
          "version": 1,
          "accent_hex": "#7C3AED",
          "active_tab_id": "overview",
          "metrics": { "avg_pain": "6.0", "total_entries": "3" },
          "progress": { "daily_goal": 0.75 },
          "collections": {
            "entries": [
              { "id": "e1", "severity": 6, "trigger": "screens" },
              { "id": "e2", "severity": 4, "trigger": "dehydration" }
            ]
          },
          "state_values": { "severity": 6, "aura": "Med" },
          "record_counts": { "entries": 3 }
        }
        """

        let renderedState = try JSONDecoder().decode(
            RenderedAppState.self,
            from: XCTUnwrap(renderedStateJson.data(using: .utf8))
        )
        XCTAssertEqual(renderedState.appId, "migraine_tracker")
        XCTAssertEqual(renderedState.version, 1)
        XCTAssertEqual(renderedState.accentHex, "#7C3AED")
        XCTAssertEqual(renderedState.activeTabId, "overview")
        XCTAssertEqual(renderedState.metrics["avg_pain"], "6.0")
        XCTAssertEqual(renderedState.metrics["total_entries"], "3")
        XCTAssertEqual(renderedState.progress["daily_goal"] ?? 0.0, 0.75, accuracy: 0.0001)
        XCTAssertEqual(renderedState.collections["entries"]?.count, 2)
        XCTAssertEqual(renderedState.collections["entries"]?.first?["trigger"]?.stringValue, "screens")
        XCTAssertEqual(renderedState.stateValues["severity"]?.doubleValue, 6.0)
        XCTAssertEqual(renderedState.stringStateValues["severity"], "6")
        XCTAssertEqual(renderedState.recordCounts["entries"], 3)

        let voiceCommandJson = """
        {
          "ok": true,
          "inference_mode": "neural_live",
          "tool_name": "create_micro_app",
          "spoken_reply": "Created your private Migraine Tracker.",
          "active_app_id": "migraine_tracker",
          "bundle": {
            "id": "migraine_tracker",
            "title": "Migraine Tracker",
            "version": 1,
            "accent_hex": "#7C3AED",
            "description": "Local encrypted migraine journal",
            "ui_tree": {
              "type": "VStack",
              "id": "root",
              "children": [
                { "type": "Text", "id": "h1", "content": "Private Migraine Tracker" }
              ]
            }
          },
          "rendered_state": \(renderedStateJson),
          "timings_ms": { "route_ms": 28.4, "build_ms": 612.0, "total_ms": 640.4 }
        }
        """

        let voiceResult = try JSONDecoder().decode(
            VoiceCommandResult.self,
            from: XCTUnwrap(voiceCommandJson.data(using: .utf8))
        )
        XCTAssertTrue(voiceResult.ok)
        XCTAssertEqual(voiceResult.inferenceMode, .neuralLive)
        XCTAssertEqual(voiceResult.toolName, "create_micro_app")
        XCTAssertEqual(voiceResult.spokenReply, "Created your private Migraine Tracker.")
        XCTAssertEqual(voiceResult.activeAppId, "migraine_tracker")
        XCTAssertEqual(voiceResult.bundle?.accentHex, "#7C3AED")
        XCTAssertEqual(voiceResult.renderedState?.metrics["avg_pain"], "6.0")
        XCTAssertEqual(voiceResult.timingsMs["total_ms"] ?? 0.0, 640.4, accuracy: 0.01)

        let dispatchJson = """
        {
          "ok": true,
          "app_id": "migraine_tracker",
          "action_id": "log_entry",
          "rendered_state": \(renderedStateJson),
          "spoken_reply": "Logged severity 6.",
          "export_path": "/var/mobile/vault/migraine_tracker.enc.json"
        }
        """

        let dispatchResult = try JSONDecoder().decode(
            ActionDispatchResult.self,
            from: XCTUnwrap(dispatchJson.data(using: .utf8))
        )
        XCTAssertTrue(dispatchResult.ok)
        XCTAssertEqual(dispatchResult.appId, "migraine_tracker")
        XCTAssertEqual(dispatchResult.actionId, "log_entry")
        XCTAssertEqual(dispatchResult.renderedState.recordCounts["entries"], 3)
        XCTAssertEqual(dispatchResult.spokenReply, "Logged severity 6.")
        XCTAssertEqual(dispatchResult.exportPath, "/var/mobile/vault/migraine_tracker.enc.json")

        let loadModelsJson = """
        {
          "ok": true,
          "models_dir": "/var/mobile/models",
          "router_ready": true,
          "builder_ready": true,
          "backend": "metal",
          "kv_precision": "RotatedQ4_0",
          "verified_models": [
            "functiongemma-270m-it-UD-Q6_K_XL.gguf",
            "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"
          ],
          "memory_mode": "co_resident"
        }
        """

        let modelsReport = try JSONDecoder().decode(
            LoadedModelsReport.self,
            from: XCTUnwrap(loadModelsJson.data(using: .utf8))
        )
        XCTAssertTrue(modelsReport.ok)
        XCTAssertTrue(modelsReport.isNeuralLiveReady)
        XCTAssertEqual(modelsReport.backend, "metal")
        XCTAssertEqual(modelsReport.kvPrecision, .rotatedQ4_0)
        XCTAssertEqual(modelsReport.verifiedModels.count, 2)
        XCTAssertEqual(modelsReport.memoryMode, "co_resident")
    }

    func testHexColorSafeParserAndAmberFallback() {
        let purple = HexColor.parse("#7C3AED")
        XCTAssertEqual(purple.hex, "#7C3AED")
        XCTAssertEqual(purple.red, 124.0 / 255.0, accuracy: 0.001)
        XCTAssertEqual(purple.green, 58.0 / 255.0, accuracy: 0.001)
        XCTAssertEqual(purple.blue, 237.0 / 255.0, accuracy: 0.001)

        let emerald = HexColor.parse("10b981")
        XCTAssertEqual(emerald.hex, "#10B981")

        XCTAssertEqual(HexColor.parse(nil), .amberFallback)
        XCTAssertEqual(HexColor.parse(""), .amberFallback)
        XCTAssertEqual(HexColor.parse("#ZZZ"), .amberFallback)
        XCTAssertEqual(HexColor.parse("#12345678"), .amberFallback)
    }

    func testDecodesPrivacyLedgerAndVerifiedModels() throws {
        let json = """
        {
          "privacy_mode": 0,
          "air_gap_locked": true,
          "cloud_bytes_sent": 0,
          "lan_bytes_sent": 0,
          "kv_precision": 1,
          "kv_cache_bytes": 50331648,
          "kv_compression_ratio": 3.56,
          "vault_encrypted": true,
          "last_audit_timestamp": "2026-12-02T23:45:00Z",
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
            },
            {
              "id": "lfm3-1.7b",
              "name": "LFM3-1.7B GSQ-RCO IQ4_XS_RCO",
              "filename": "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
              "role": "builder",
              "quantization": "IQ4_XS_RCO",
              "size_bytes": 1090519040,
              "sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
              "sha256_verified": true,
              "loaded": true
            }
          ]
        }
        """

        let data = try XCTUnwrap(json.data(using: .utf8))
        let ledger = try JSONDecoder().decode(PrivacyLedger.self, from: data)

        XCTAssertEqual(ledger.privacyMode, .sovereignDeviceOnly)
        XCTAssertTrue(ledger.airGapLocked)
        XCTAssertEqual(ledger.cloudBytesSent, 0)
        XCTAssertEqual(ledger.lanBytesSent, 0)
        XCTAssertEqual(ledger.kvPrecision, .rotatedQ4_0)
        XCTAssertEqual(ledger.kvCacheBytes, 50_331_648)
        XCTAssertEqual(try XCTUnwrap(ledger.kvCompressionRatio), 3.56, accuracy: 0.001)
        XCTAssertEqual(ledger.vaultEncrypted, true)
        XCTAssertEqual(ledger.activeModels.count, 2)
        XCTAssertTrue(ledger.activeModels.allSatisfy(\.sha256Verified))
    }

    func testCAbiLifecycleAndThermalDiscriminantsMatchContract() {
        XCTAssertEqual(MobileLifecycleEvent.foreground.rawValue, 0)
        XCTAssertEqual(MobileLifecycleEvent.background.rawValue, 1)
        XCTAssertEqual(MobileLifecycleEvent.memoryWarning.rawValue, 2)
        XCTAssertEqual(MobileLifecycleEvent.thermalChange.rawValue, 3)

        XCTAssertEqual(MobileThermalLevel.nominal.rawValue, 0)
        XCTAssertEqual(MobileThermalLevel.fair.rawValue, 1)
        XCTAssertEqual(MobileThermalLevel.serious.rawValue, 2)
        XCTAssertEqual(MobileThermalLevel.critical.rawValue, 3)

        XCTAssertEqual(PrivacyMode.sovereignDeviceOnly.rawValue, 0)
        XCTAssertEqual(PrivacyMode.allowPrivateLanPairing.rawValue, 1)

        XCTAssertEqual(KvPrecision.auto.rawValue, 0)
        XCTAssertEqual(KvPrecision.rotatedQ4_0.rawValue, 1)
        XCTAssertEqual(KvPrecision.q8_0.rawValue, 2)
        XCTAssertEqual(KvPrecision.f16.rawValue, 3)
    }

    func testJetsamTierDetectionMatchesDeviceThresholds() {
        let gib: UInt64 = 1024 * 1024 * 1024
        XCTAssertEqual(DeviceJetsamTier.detect(physicalMemoryBytes: 4 * gib), .ram4GB)
        XCTAssertEqual(DeviceJetsamTier.detect(physicalMemoryBytes: 6 * gib), .ram6GB)
        XCTAssertEqual(DeviceJetsamTier.detect(physicalMemoryBytes: 8 * gib), .ram8GBPlus)
    }

    func testDecodesExactRustSelfwareMobileMicroAppAndLedgerPayload() throws {
        // Matches the exact serde_json wire output of `crates/selfware-mobile/src/micro_app.rs`
        // (`id`, `title`, `ui_tree`, `type`, `columns: [{key, label}]`, `item_template`).
        let rustBundleJson = """
        {
          "id": "hydration_log",
          "title": "Hydration Log",
          "version": 2,
          "description": "Local encrypted water tracker",
          "created_by_model": "lfm3-1.7b-gsq-1gb",
          "kv_precision": "RotatedQ4_0",
          "ui_tree": {
            "type": "VStack",
            "id": "root",
            "spacing": 12,
            "children": [
              {
                "type": "Metric",
                "id": "m_total",
                "label": "Today",
                "value_key": "today_ml",
                "unit": "ml"
              },
              {
                "type": "Table",
                "id": "t_entries",
                "title": "Recent Entries",
                "collection_key": "entries",
                "columns": [
                  { "key": "time", "label": "Time" },
                  { "key": "ml", "label": "Volume (ml)" }
                ]
              },
              {
                "type": "List",
                "id": "l_entries",
                "collection_key": "entries",
                "item_template": {
                  "type": "Text",
                  "id": "l_row_text",
                  "content": "Entry"
                }
              },
              {
                "type": "VoicePromptButton",
                "id": "vp_add",
                "label": "Log Water",
                "prompt_hint": "Say: add 250 ml",
                "action_id": "act_log"
              }
            ]
          }
        }
        """

        let bundle = try JSONDecoder().decode(MicroAppBundle.self, from: XCTUnwrap(rustBundleJson.data(using: .utf8)))
        XCTAssertEqual(bundle.appId, "hydration_log")
        XCTAssertEqual(bundle.name, "Hydration Log")
        XCTAssertEqual(bundle.version, 2)
        XCTAssertEqual(bundle.ui.kind, .vStack)
        XCTAssertEqual(bundle.ui.children[1].columns, ["Time", "Volume (ml)"])
        XCTAssertEqual(bundle.ui.children[1].columnKeys, ["time", "ml"])
        XCTAssertEqual(bundle.ui.children[2].children.first?.kind, .text)
        XCTAssertEqual(bundle.ui.children[3].action, "act_log")

        // Matches the exact serde_json wire output of `crates/selfware-mobile/src/privacy.rs`.
        let rustLedgerJson = """
        {
          "privacy_mode": "sovereign_device_only",
          "cloud_bytes_sent": 0,
          "lan_bytes_sent": 0,
          "on_device_voice_only": true,
          "egress_blocks": 2,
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
        """
        let ledger = try JSONDecoder().decode(PrivacyLedger.self, from: XCTUnwrap(rustLedgerJson.data(using: .utf8)))
        XCTAssertEqual(ledger.privacyMode, .sovereignDeviceOnly)
        XCTAssertTrue(ledger.airGapLocked)
        XCTAssertEqual(ledger.cloudBytesSent, 0)
        XCTAssertTrue(ledger.onDeviceVoiceOnly)
        XCTAssertEqual(ledger.egressBlocks, 2)
        XCTAssertEqual(ledger.activeModels.first?.id, "lfm3-1.7b-gsq-1gb")
        XCTAssertEqual(ledger.activeModels.first?.quantization, "IQ4_XS_RCO")
    }

    func testDecodesExactRustFfiEnvelopesForLoadModelsVoiceCommandAndDispatch() throws {
        // Matches `sw_mobile_load_models` in `crates/selfware-mobile/src/ffi.rs`.
        let rustLoadModelsJson = """
        {
          "ok": true,
          "report": {
            "models_dir": "/Users/test/Library/Application Support/selfware/boot",
            "residency_policy": "dual_resident",
            "router_loaded": true,
            "router_model_id": "functiongemma-270m-it",
            "router_backend": "apple-metal",
            "builder_available": true,
            "builder_loaded": false,
            "builder_model_id": "lfm3-1.7b-gsq-1gb",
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
        """
        let loadReport = try JSONDecoder().decode(
            LoadedModelsReport.self,
            from: XCTUnwrap(rustLoadModelsJson.data(using: .utf8))
        )
        XCTAssertTrue(loadReport.ok)
        XCTAssertTrue(loadReport.isNeuralLiveReady)
        XCTAssertEqual(loadReport.backend, "apple-metal")
        XCTAssertEqual(loadReport.memoryMode, "dual_resident")
        XCTAssertEqual(loadReport.verifiedModels.count, 2)

        // Matches `sw_mobile_voice_command` in `crates/selfware-mobile/src/ffi.rs`.
        let rustVoiceJson = """
        {
          "ok": true,
          "tool": "create_micro_app",
          "inference_mode": "neural_live",
          "router_telemetry": { "elapsed_ms": 22.5 },
          "builder_telemetry": { "elapsed_ms": 510.0 },
          "bundle": {
            "id": "pomodoro_focus",
            "title": "Pomodoro Focus",
            "version": 1,
            "accent_hex": "#E07A24",
            "description": "Local focus timer",
            "ui_tree": {
              "type": "VStack",
              "id": "root",
              "children": [
                { "type": "Timer", "id": "t1", "title": "Focus", "duration_seconds": 1500 }
              ]
            }
          },
          "snapshot_versions": [1],
          "rendered_state": {
            "app_id": "pomodoro_focus",
            "version": 1,
            "accent_hex": "#E07A24",
            "metrics": {},
            "progress": {},
            "collections": {},
            "state_values": {},
            "record_counts": {}
          }
        }
        """
        let voiceRes = try JSONDecoder().decode(
            VoiceCommandResult.self,
            from: XCTUnwrap(rustVoiceJson.data(using: .utf8))
        )
        XCTAssertTrue(voiceRes.ok)
        XCTAssertEqual(voiceRes.inferenceMode, .neuralLive)
        XCTAssertEqual(voiceRes.toolName, "create_micro_app")
        XCTAssertEqual(voiceRes.activeAppId, "pomodoro_focus")
        XCTAssertEqual(voiceRes.timingsMs["route_ms"] ?? 0.0, 22.5, accuracy: 0.01)
        XCTAssertEqual(voiceRes.timingsMs["build_ms"] ?? 0.0, 510.0, accuracy: 0.01)
        XCTAssertEqual(voiceRes.timingsMs["total_ms"] ?? 0.0, 532.5, accuracy: 0.01)

        // Matches `sw_mobile_dispatch_action` in `crates/selfware-mobile/src/ffi.rs`.
        let rustDispatchJson = """
        {
          "ok": true,
          "result": {
            "app_id": "pomodoro_focus",
            "action_id": "save_session"
          },
          "rendered_state": {
            "app_id": "pomodoro_focus",
            "version": 1,
            "metrics": { "sessions": "1" },
            "progress": {},
            "collections": {},
            "state_values": {},
            "record_counts": { "sessions": 1 }
          },
          "spoken_reply": "Saved focus session."
        }
        """
        let dispatchRes = try JSONDecoder().decode(
            ActionDispatchResult.self,
            from: XCTUnwrap(rustDispatchJson.data(using: .utf8))
        )
        XCTAssertTrue(dispatchRes.ok)
        XCTAssertEqual(dispatchRes.appId, "pomodoro_focus")
        XCTAssertEqual(dispatchRes.actionId, "save_session")
        XCTAssertEqual(dispatchRes.spokenReply, "Saved focus session.")
    }

    func testLoadedModelsReportHandlesNullAndBlankBuilderBackendFallback() throws {
        let rustNullBuilderJson = """
        {
          "ok": true,
          "report": {
            "models_dir": "/var/mobile/models",
            "residency_policy": "dual_resident",
            "router_loaded": true,
            "builder_loaded": false,
            "builder_available": true,
            "router_backend": "cpu-simd",
            "builder_backend": null,
            "kv_precision": "RotatedQ4_0"
          }
        }
        """
        let nullReport = try JSONDecoder().decode(
            LoadedModelsReport.self,
            from: XCTUnwrap(rustNullBuilderJson.data(using: .utf8))
        )
        XCTAssertTrue(nullReport.ok)
        XCTAssertTrue(nullReport.routerReady)
        XCTAssertTrue(nullReport.builderReady)
        XCTAssertTrue(nullReport.isNeuralLiveReady)
        XCTAssertEqual(nullReport.backend, "cpu-simd")
        XCTAssertEqual(nullReport.memoryMode, "dual_resident")

        let stringNullBuilderJson = """
        {
          "ok": true,
          "report": {
            "router_loaded": true,
            "builder_loaded": true,
            "router_backend": "cpu-simd",
            "builder_backend": "null",
            "residency": "single_resident_swap",
            "kv_precision": "RotatedQ4_0"
          }
        }
        """
        let stringNullReport = try JSONDecoder().decode(
            LoadedModelsReport.self,
            from: XCTUnwrap(stringNullBuilderJson.data(using: .utf8))
        )
        XCTAssertEqual(stringNullReport.backend, "cpu-simd")
        XCTAssertEqual(stringNullReport.memoryMode, "single_resident_swap")

        let preferredBuilderBackendJson = """
        {
          "ok": true,
          "report": {
            "router_loaded": true,
            "builder_loaded": true,
            "router_backend": "cpu-simd",
            "builder_backend": "apple-metal",
            "residency_policy": "dual_resident",
            "kv_precision": "RotatedQ4_0"
          }
        }
        """
        let preferredReport = try JSONDecoder().decode(
            LoadedModelsReport.self,
            from: XCTUnwrap(preferredBuilderBackendJson.data(using: .utf8))
        )
        XCTAssertEqual(preferredReport.backend, "apple-metal")
    }

    func testSelfwareUnitFormatterHandlesWordsRangesSentinelsSymbolsAndCurrencies() {
        // Sentinels and blanks suppressed cleanly (fixes "1none").
        for sentinel in [nil, "", "   ", "none", "None", "NONE", " none ", "null", "NULL", "n/a", "N/A", "unitless", "Unitless"] {
            XCTAssertNil(SelfwareUnitFormatter.cleanUnit(sentinel), "Expected sentinel '\(sentinel ?? "nil")' to be suppressed")
            XCTAssertEqual(SelfwareUnitFormatter.format(value: "1", unit: sentinel), "1")
        }

        // Compact symbols attach directly without spaces.
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "7", unit: "/10"), "7/10")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "95", unit: "%"), "95%")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "37", unit: "°"), "37°")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "37", unit: "°C"), "37°C")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "3", unit: "×"), "3×")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "3", unit: "x"), "3x")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "3", unit: "x10"), "3x10")

        // Leading currency symbols prefix cleanly without duplicating or misformatting rates.
        XCTAssertTrue(SelfwareUnitFormatter.isPrefixCurrency("$"))
        XCTAssertTrue(SelfwareUnitFormatter.isPrefixCurrency("€"))
        XCTAssertTrue(SelfwareUnitFormatter.isPrefixCurrency("£"))
        XCTAssertFalse(SelfwareUnitFormatter.isPrefixCurrency("$/hr"))
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "12", unit: "$"), "$12")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "45", unit: "€"), "€45")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "9.99", unit: "£"), "£9.99")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "-12", unit: "$"), "-$12")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "$12", unit: "$"), "$12")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "12", unit: "$/hr"), "12 $/hr")

        // Ranges and word units insert a single space (fixes "71-10").
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "7", unit: "1-10"), "7 1-10")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "500", unit: "mg"), "500 mg")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "250", unit: "  ml  "), "250 ml")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "25", unit: "min"), "25 min")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "72", unit: "bpm"), "72 bpm")
        XCTAssertEqual(SelfwareUnitFormatter.format(value: "8", unit: "hrs"), "8 hrs")
    }

    func testDecodesAll25WidgetKindsGridResponsiveColumnsSpansWrapAndLayoutTemplates() throws {
        XCTAssertEqual(UiNodeKind.allCases.count, 28)
        XCTAssertEqual(AppLayoutTemplate.allCases.count, 6)

        // Tolerant ResponsiveColumns decoding: integer shorthand, partial dict, full dict, clamped 1...12
        let colsInt = try JSONDecoder().decode(ResponsiveColumns.self, from: Data("3".utf8))
        XCTAssertEqual(colsInt, ResponsiveColumns.fixed(3))
        let colsClamped = try JSONDecoder().decode(ResponsiveColumns.self, from: Data("99".utf8))
        XCTAssertEqual(colsClamped, ResponsiveColumns.fixed(12))
        let colsPartial = try JSONDecoder().decode(
            ResponsiveColumns.self,
            from: Data(#"{"compact": 1, "tablet": 6}"#.utf8)
        )
        XCTAssertEqual(colsPartial, ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 6))

        // Tolerant ResponsiveSpan decoding: integer shorthand + cascading partial dict
        let spanInt = try JSONDecoder().decode(ResponsiveSpan.self, from: Data("2".utf8))
        XCTAssertEqual(spanInt, ResponsiveSpan.fixed(2))
        let spanCascade = try JSONDecoder().decode(
            ResponsiveSpan.self,
            from: Data(#"{"compact": 1, "flagship": 2}"#.utf8)
        )
        XCTAssertEqual(spanCascade, ResponsiveSpan(compact: 1, flagship: 2, foldable: 2, tablet: 2))

        // Full 28-widget bundle with Grid, spans, HStack.wrap_on_compact, Table.columns, and layout_template
        let json = """
        {
          "id": "dash_28",
          "title": "Responsive 28-Widget Console",
          "version": 1,
          "layout_template": "dashboard_grid",
          "ui_tree": {
            "id": "root-grid",
            "type": "Grid",
            "columns": { "compact": 1, "flagship": 2, "foldable": 3, "tablet": 4 },
            "min_item_width": 160.0,
            "spacing": 12.0,
            "spans": [
              { "compact": 1, "flagship": 2, "foldable": 2, "tablet": 2 },
              1
            ],
            "children": [
              {
                "id": "card-1",
                "type": "Card",
                "title": "Metrics",
                "children": [
                  { "id": "tx", "type": "Text", "text": "Ready" },
                  { "id": "md", "type": "Markdown", "text": "**Live**" },
                  {
                    "id": "hs",
                    "type": "HStack",
                    "wrap_on_compact": true,
                    "children": [
                      { "id": "mt", "type": "Metric", "title": "BPM", "value": "68" },
                      { "id": "pb", "type": "ProgressBar", "title": "Goal", "value_key": "g", "goal": 100 }
                    ]
                  }
                ]
              },
              {
                "id": "vs",
                "type": "VStack",
                "children": [
                  { "id": "sb", "type": "SearchBar", "placeholder": "Find..." },
                  {
                    "id": "tg",
                    "type": "TabGroup",
                    "tabs": [
                      { "id": "t1", "title": "Main", "content": { "id": "lc", "type": "LineChart", "points": [{ "label": "1", "value": 2 }] } }
                    ]
                  },
                  { "id": "bc", "type": "BarChart", "points": [{ "label": "A", "value": 3 }] },
                  { "id": "ls", "type": "List", "items": [{ "id": "i1", "title": "Item" }] },
                  { "id": "tb", "type": "Table", "columns": [{ "key": "k", "label": "Key" }], "rows": [["v"]] },
                  { "id": "cl", "type": "Checklist", "items": [{ "id": "c1", "title": "Check" }] },
                  {
                    "id": "fm",
                    "type": "Form",
                    "children": [
                      { "id": "ti", "type": "TextInput", "title": "Note" },
                      { "id": "tg2", "type": "Toggle", "title": "Active" },
                      { "id": "bt", "type": "Button", "title": "Save", "action_id": "save" },
                      { "id": "sl", "type": "Slider", "title": "Level", "min": 0, "max": 10 },
                      { "id": "ni", "type": "NumberInput", "title": "Count", "min": 0, "max": 100 },
                      { "id": "sc", "type": "SegmentedControl", "options": ["A", "B"] },
                      { "id": "dp", "type": "DatePicker", "title": "Date" }
                    ]
                  },
                  { "id": "tm", "type": "Timer", "title": "Focus", "duration_seconds": 60 },
                  { "id": "vp", "type": "VoicePromptButton", "title": "Ask", "prompt": "Update" },
                  { "id": "sg", "type": "SuggestionChips", "title": "Next", "source_key": "proactive_chips", "max_chips": 2, "action_id": "save" },
                  { "id": "kb", "type": "KanbanBoard", "title": "Board", "collection": "tasks", "title_field": "title", "status_field": "status", "columns": ["To Do", "Done"], "move_action_id": "move", "add_action_id": "add" },
                  { "id": "fd", "type": "FlashcardDeck", "title": "Deck", "collection": "cards", "front_field": "front", "back_field": "back", "review_action_id": "review" }
                ]
              }
            ]
          },
          "rendered_state": {
            "app_id": "dash_28",
            "version": 1,
            "layout_template": "dashboard_grid",
            "metrics": {},
            "progress": {},
            "collections": {},
            "state_values": {},
            "record_counts": {}
          }
        }
        """

        let bundle = try JSONDecoder().decode(MicroAppBundle.self, from: XCTUnwrap(json.data(using: .utf8)))
        XCTAssertEqual(bundle.layoutTemplate, .dashboardGrid)
        XCTAssertEqual(bundle.renderedState?.layoutTemplate, .dashboardGrid)
        XCTAssertEqual(bundle.effectiveLayoutTemplate, .dashboardGrid)
        XCTAssertEqual(bundle.withSnapshotVersions([1]).layoutTemplate, .dashboardGrid)

        XCTAssertEqual(bundle.ui.kind, .grid)
        XCTAssertEqual(bundle.ui.gridColumns, ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4))
        XCTAssertEqual(bundle.ui.columns, [])
        XCTAssertEqual(bundle.ui.minItemWidth, 160.0)
        XCTAssertEqual(bundle.ui.spacing, 12.0)
        XCTAssertEqual(bundle.ui.spans.count, 2)
        XCTAssertEqual(bundle.ui.spans[0], ResponsiveSpan(compact: 1, flagship: 2, foldable: 2, tablet: 2))
        XCTAssertEqual(bundle.ui.spans[1], ResponsiveSpan.fixed(1))

        let hstack = bundle.ui.children[0].children[2]
        XCTAssertEqual(hstack.kind, .hStack)
        XCTAssertEqual(hstack.wrapOnCompact, true)

        let table = bundle.ui.children[1].children[4]
        XCTAssertEqual(table.kind, .table)
        XCTAssertEqual(table.columns, ["Key"])
        XCTAssertNil(table.gridColumns)

        let kinds = bundle.ui.distinctKinds()
        XCTAssertEqual(kinds.count, 28)
        XCTAssertEqual(kinds, Set(UiNodeKind.allCases))

        // Round-trip encode/decode preserves Grid columns, spans, wrapOnCompact, Table columns, and layout_template
        let reencoded = try JSONEncoder().encode(bundle)
        let roundTrip = try JSONDecoder().decode(MicroAppBundle.self, from: reencoded)
        XCTAssertEqual(roundTrip.layoutTemplate, .dashboardGrid)
        XCTAssertEqual(roundTrip.ui.gridColumns, bundle.ui.gridColumns)
        XCTAssertEqual(roundTrip.ui.spans, bundle.ui.spans)
        XCTAssertEqual(roundTrip.ui.children[0].children[2].wrapOnCompact, true)
        XCTAssertEqual(roundTrip.ui.children[1].children[4].columns, ["Key"])
    }

    func testModelBenchmarkRecordAndEnergyThermalSnapshotCodableParity() throws {
        let measuredJson = """
        {
          "model_id": "functiongemma-270m-it",
          "size_bytes": 286162144,
          "device_model": "iPhone17,1",
          "platform": "ios",
          "status": "measured",
          "prefill_tps": 403.35,
          "decode_tps": 193.75,
          "peak_rss_mb": 420,
          "cloud_egress_bytes": 999,
          "pre_energy": {
            "battery_percent": -1,
            "is_charging": false,
            "thermal_status": "nominal",
            "thermal_measured": true,
            "available_ram_mb": 3250,
            "jetsam_available_ram_mb": 3250,
            "is_simulator": false,
            "cloud_egress_bytes": 42
          },
          "compute_backend": "apple-metal",
          "kv_precision": "RotatedQ4_0"
        }
        """
        let measured = try JSONDecoder().decode(
            ModelBenchmarkRecord.self,
            from: XCTUnwrap(measuredJson.data(using: .utf8))
        )
        XCTAssertEqual(measured.status, .measured)
        XCTAssertEqual(measured.prefillTps ?? 0.0, 403.35, accuracy: 0.01)
        XCTAssertEqual(measured.decodeTps ?? 0.0, 193.75, accuracy: 0.01)
        XCTAssertEqual(measured.cloudEgressBytes, 0)
        XCTAssertNil(measured.preEnergy?.batteryPercent)
        XCTAssertEqual(measured.preEnergy?.thermalMeasured, true)
        XCTAssertEqual(measured.preEnergy?.cloudEgressBytes, 0)
        XCTAssertEqual(measured.preEnergy?.jetsamAvailableRamMb, 3250)

        let defaultThermalSnap = EnergyThermalSnapshot(thermalStatus: "unmeasured")
        XCTAssertNil(defaultThermalSnap.thermalMeasured)
        let explicitFalseThermalSnap = EnergyThermalSnapshot(thermalStatus: "unmeasured", thermalMeasured: false)
        let encodedSnap = try JSONEncoder().encode(explicitFalseThermalSnap)
        let decodedSnap = try JSONDecoder().decode(EnergyThermalSnapshot.self, from: encodedSnap)
        XCTAssertEqual(decodedSnap.thermalMeasured, false)

        for statusStr in ["oom_preflight_refused", "unsupported"] {
            let refusedJson = """
            {
              "model_id": "ternary-bonsai-2.5-27b-ptq1",
              "size_bytes": 5993834848,
              "device_model": "iPhone17,1",
              "platform": "ios",
              "status": "\(statusStr)",
              "prefill_tps": 99.9,
              "decode_tps": 44.4,
              "cloud_egress_bytes": 128,
              "refusal_reason": "preflight ceiling exceeded"
            }
            """
            let refused = try JSONDecoder().decode(
                ModelBenchmarkRecord.self,
                from: XCTUnwrap(refusedJson.data(using: .utf8))
            )
            XCTAssertNil(refused.prefillTps, "Non-measured \(statusStr) must strip prefill_tps")
            XCTAssertNil(refused.decodeTps, "Non-measured \(statusStr) must strip decode_tps")
            XCTAssertEqual(refused.cloudEgressBytes, 0)
        }

        let simGate = ModelBenchmarkRecord.evaluateIosJetsamFeasibility(
            requiredRamMb: 512,
            jetsamAvailableRamMb: 16_384,
            isSimulator: true,
            runtimeEnvironment: "ios_simulator"
        )
        XCTAssertFalse(simGate.fits)
        XCTAssertEqual(simGate.status, .unsupported)
    }

    func testDecodesJepaPredictionReportEnvelope() throws {
        let jepaJson = """
        {
          "ok": true,
          "report": {
            "suggestions": [
              {
                "id": "add_trend_line_chart",
                "chip_label": "Add 7-Day Trend",
                "voice_prompt": "Add a 7-day trend chart",
                "rationale": "Tracks weekly trajectory",
                "confidence": 0.91,
                "energy_score": 0.09
              }
            ],
            "speculative_voice_ack": {
              "full_text": "Got it, preparing your next view.",
              "clauses": [
                {
                  "text": "Got it,",
                  "pitch_multiplier": 1.04,
                  "rate_multiplier": 1.03,
                  "pause_after_ms": 80,
                  "viseme_hint": "etc"
                }
              ],
              "estimated_total_ms": 950,
              "planning_latency_us": 42
            },
            "encoder_latency_us": 78,
            "generated_tokens": 0,
            "model_footprint_bytes": 98304,
            "neural_fusion_used": false,
            "latent_dim": 128
          }
        }
        """

        struct Envelope: Decodable {
            let ok: Bool
            let report: JepaPredictionReport
        }

        let env = try JSONDecoder().decode(Envelope.self, from: XCTUnwrap(jepaJson.data(using: .utf8)))
        XCTAssertTrue(env.ok)
        XCTAssertEqual(env.report.suggestions.count, 1)
        XCTAssertEqual(env.report.suggestions.first?.chipLabel, "Add 7-Day Trend")
        XCTAssertEqual(env.report.suggestions.first?.voicePrompt, "Add a 7-day trend chart")
        XCTAssertEqual(env.report.generatedTokens, 0)
        XCTAssertEqual(env.report.latentDim, 128)
        XCTAssertEqual(env.report.speculativeVoiceAck.clauses.count, 1)
    }

    @MainActor
    func testDeviceConditionMonitorParsesDeterministicLaunchOverrides() {
        let monitor = DeviceConditionMonitor(
            arguments: [
                "SelfwareSubstrate",
                "-SELFWARE_UI_TEST_SEED",
                "-SELFWARE_SIMULATE_THERMAL", "serious",
                "-SELFWARE_SIMULATE_NETWORK", "3g",
                "-SELFWARE_SIMULATE_BIOMETRIC", "matched",
                "-SELFWARE_SIMULATE_LOCATION", "37.7749,-122.4194",
                "-SELFWARE_SIMULATE_BATTERY", "76",
            ],
            enableHardwareMonitors: false
        )

        XCTAssertTrue(monitor.overrides.uiTestSeed)
        XCTAssertEqual(monitor.snapshot.batteryThermal.thermalLevel, .serious)
        XCTAssertEqual(monitor.snapshot.batteryThermal.batteryPercent, 76)
        XCTAssertEqual(monitor.snapshot.batteryThermal.availability, .simulated)
        XCTAssertEqual(monitor.snapshot.network.radioProfile, "3G")
        XCTAssertTrue(monitor.snapshot.network.isConstrained)
        XCTAssertEqual(monitor.snapshot.biometrics.lastOutcome, "Simulated Matched")
        XCTAssertEqual(monitor.snapshot.biometrics.biometryTypeLabel, "Simulated (matched)")
        XCTAssertEqual(monitor.snapshot.biometrics.availability, .simulated)
        XCTAssertEqual(monitor.snapshot.biometrics.availability.badgeLabel, "SIMULATED")
        XCTAssertEqual(monitor.snapshot.location.formattedCoordinates, "37.7749, -122.4194")
        XCTAssertEqual(monitor.snapshot.location.latitude ?? 0.0, 37.7749, accuracy: 0.0001)
        XCTAssertEqual(monitor.snapshot.location.longitude ?? 0.0, -122.4194, accuracy: 0.0001)
    }

    @MainActor
    func testDeviceConditionMonitorRejectsInvalidGpsAndHardensOverrides() {
        // Out-of-range and non-finite GPS coordinates must be rejected.
        for badCoords in ["999,-999", "NaN,Infinity", "90.1,0", "0,-180.1", "37.7"] {
            let monitor = DeviceConditionMonitor(
                arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_LOCATION", badCoords],
                enableHardwareMonitors: false
            )
            XCTAssertNil(monitor.overrides.locationCoords, "Expected '\(badCoords)' to be rejected")
            XCTAssertNil(monitor.snapshot.location.latitude)
            XCTAssertEqual(monitor.snapshot.location.formattedCoordinates, "Not sampled")
        }

        // Valid boundary coordinates accepted; battery clamped 0...100.
        let boundary = DeviceConditionMonitor(
            arguments: [
                "SelfwareSubstrate",
                "-SELFWARE_SIMULATE_LOCATION", "-90,180",
                "-SELFWARE_SIMULATE_BATTERY", "150",
            ],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(boundary.overrides.locationCoords?.lat ?? 0.0, -90.0, accuracy: 0.0001)
        XCTAssertEqual(boundary.overrides.locationCoords?.lon ?? 0.0, 180.0, accuracy: 0.0001)
        XCTAssertEqual(boundary.snapshot.batteryThermal.batteryPercent, 100)

        let negativeBattery = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_BATTERY", "-5"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(negativeBattery.snapshot.batteryThermal.batteryPercent, 0)

        // BrowserStack network profile tokens, reset, and honest unknown handling.
        let lossy2g = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_NETWORK", "2g-gprs-lossy"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(lossy2g.snapshot.network.radioProfile, "2G")
        XCTAssertEqual(lossy2g.snapshot.network.interfaceLabel, "Cellular")
        XCTAssertTrue(lossy2g.snapshot.network.isConstrained)
        XCTAssertEqual(lossy2g.snapshot.network.availability, .simulated)

        let umts3g = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_NETWORK", "3g-umts-good"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(umts3g.snapshot.network.radioProfile, "3G")
        XCTAssertTrue(umts3g.snapshot.network.isConstrained)

        let lte4g = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_NETWORK", "4g-lte-advanced-good"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(lte4g.snapshot.network.radioProfile, "4G")
        XCTAssertFalse(lte4g.snapshot.network.isConstrained)

        let wifi = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_NETWORK", "wifi"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(wifi.snapshot.network.radioProfile, "Wi-Fi")
        XCTAssertEqual(wifi.snapshot.network.interfaceLabel, "Wi-Fi")

        let resetNet = DeviceConditionMonitor(
            arguments: [
                "SelfwareSubstrate",
                "-SELFWARE_SIMULATE_NETWORK", "2g-gprs-lossy",
                "-SELFWARE_SIMULATE_NETWORK", "reset",
            ],
            enableHardwareMonitors: false
        )
        XCTAssertNil(resetNet.overrides.networkProfile)
        XCTAssertEqual(resetNet.snapshot.network.statusLabel, "Passive Monitoring")
        XCTAssertEqual(resetNet.snapshot.network.availability, .unavailable)

        let unknownNet = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_NETWORK", "6g-quantum"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(unknownNet.snapshot.network.statusLabel, "Unknown/Unsupported (6g-quantum)")
        XCTAssertEqual(unknownNet.snapshot.network.radioProfile, "Unknown/Unsupported (6g-quantum)")
        XCTAssertNotEqual(unknownNet.snapshot.network.interfaceLabel, "Wi-Fi")
        XCTAssertFalse(unknownNet.snapshot.network.isConstrained)
        XCTAssertEqual(unknownNet.snapshot.network.availability, .unavailable)

        // Biometric token parity across matched/pass, failed/fail, available, unavailable (never invents "Face ID").
        let bioFailed = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_BIOMETRIC", "failed"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(bioFailed.snapshot.biometrics.biometryTypeLabel, "Simulated (failed)")
        XCTAssertEqual(bioFailed.snapshot.biometrics.availability.badgeLabel, "SIMULATED")
        XCTAssertEqual(bioFailed.snapshot.biometrics.lastOutcome, "Simulated Failed")
        bioFailed.authenticateBiometrics()
        XCTAssertEqual(bioFailed.snapshot.biometrics.lastOutcome, "Simulated Failed")

        let bioFailAlias = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_BIOMETRIC", "fail"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(bioFailAlias.snapshot.biometrics.biometryTypeLabel, "Simulated (fail)")
        XCTAssertEqual(bioFailAlias.snapshot.biometrics.availability.badgeLabel, "SIMULATED")
        XCTAssertEqual(bioFailAlias.snapshot.biometrics.lastOutcome, "Simulated Failed")

        let bioPassAlias = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_BIOMETRIC", "pass"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(bioPassAlias.snapshot.biometrics.biometryTypeLabel, "Simulated (pass)")
        XCTAssertEqual(bioPassAlias.snapshot.biometrics.availability.badgeLabel, "SIMULATED")
        XCTAssertEqual(bioPassAlias.snapshot.biometrics.lastOutcome, "Simulated Matched")
        bioPassAlias.authenticateBiometrics()
        XCTAssertEqual(bioPassAlias.snapshot.biometrics.lastOutcome, "Simulated Matched")

        let bioAvailable = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_BIOMETRIC", "available"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(bioAvailable.snapshot.biometrics.biometryTypeLabel, "Simulated (available)")
        XCTAssertEqual(bioAvailable.snapshot.biometrics.availability.badgeLabel, "SIMULATED")
        XCTAssertEqual(bioAvailable.snapshot.biometrics.lastOutcome, "Ready (Simulated)")

        let bioUnavailable = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_BIOMETRIC", "unavailable"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(bioUnavailable.snapshot.biometrics.lastOutcome, "Simulated Unavailable")
        XCTAssertEqual(bioUnavailable.snapshot.biometrics.biometryTypeLabel, "None")
    }

    func testKanbanColumnsNormalizationMatchesGrammarContract() {
        XCTAssertEqual(
            SubstrateRendererView.normalizeKanbanColumns([]),
            ["To Do", "In Progress", "Done"]
        )
        XCTAssertEqual(
            SubstrateRendererView.normalizeKanbanColumns(["", "   ", "\n\t"]),
            ["To Do", "In Progress", "Done"]
        )
        XCTAssertEqual(
            SubstrateRendererView.normalizeKanbanColumns(["  Backlog ", "", "Active", "  "]),
            ["Backlog", "Active"]
        )
        let tenColumns = (1...10).map { "Lane \($0)" }
        let normalized = SubstrateRendererView.normalizeKanbanColumns(tenColumns)
        XCTAssertEqual(normalized.count, 8)
        XCTAssertEqual(normalized, (1...8).map { "Lane \($0)" })
    }

    func testAirGapStatusResolutionHonestMeasuredCounters() {
        // 1. Default iOS state: airGapHardLock=true, cloud=0, lan=0, uidTxBytes=nil -> NEVER .verified.
        let unmeasured = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            uidTxBytes: nil,
            hasLiveLedger: true
        )
        XCTAssertEqual(unmeasured.heroLevel, .partial)
        XCTAssertEqual(unmeasured.ledgerLevel, .partial)
        XCTAssertEqual(unmeasured.heroLabel, "HARD-LOCKED · OS TX UNMEASURED")
        XCTAssertEqual(unmeasured.ledgerLabel, "HARD-LOCKED (UNMEASURED)")
        XCTAssertFalse(unmeasured.heroLabel.contains("VERIFIED"))
        XCTAssertFalse(unmeasured.ledgerLabel.contains("VERIFIED"))

        // 2. Negative uidTxBytes (e.g. UNSUPPORTED -1) -> non-.verified (.partial).
        let negativeUid = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            uidTxBytes: -1,
            hasLiveLedger: true
        )
        XCTAssertEqual(negativeUid.heroLevel, .partial)
        XCTAssertEqual(negativeUid.ledgerLevel, .partial)
        XCTAssertEqual(negativeUid.ledgerLabel, "HARD-LOCKED (UNMEASURED)")

        // 3. Positive OS UID TX bytes -> .blocked even if Rust ledger says cloud=0.
        let uidEgress = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            uidTxBytes: 128,
            hasLiveLedger: true
        )
        XCTAssertEqual(uidEgress.heroLevel, .blocked)
        XCTAssertEqual(uidEgress.ledgerLevel, .blocked)
        XCTAssertEqual(uidEgress.heroLabel, "AIR-GAP · EGRESS DETECTED")
        XCTAssertEqual(uidEgress.ledgerLabel, "UNEXPECTED EGRESS")

        // 4. Non-zero Rust cloudBytesSent -> .blocked even if uidTxBytes == 0.
        let cloudEgress = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            cloudBytesSent: 1,
            lanBytesSent: 0,
            uidTxBytes: 0,
            hasLiveLedger: true
        )
        XCTAssertEqual(cloudEgress.heroLevel, .blocked)
        XCTAssertEqual(cloudEgress.ledgerLevel, .blocked)
        XCTAssertEqual(cloudEgress.ledgerLabel, "UNEXPECTED EGRESS")

        // 5. Native ledger offline/not backed -> non-.verified (.partial) even with uidTxBytes == 0.
        let offlineLedger = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            uidTxBytes: 0,
            hasLiveLedger: false
        )
        XCTAssertEqual(offlineLedger.heroLevel, .partial)
        XCTAssertEqual(offlineLedger.ledgerLevel, .partial)
        XCTAssertEqual(offlineLedger.ledgerLabel, "HARD-LOCKED (UNMEASURED)")

        // 6. Hard-locked with non-zero private LAN traffic -> .partial, never .verified.
        let lanTraffic = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            cloudBytesSent: 0,
            lanBytesSent: 64,
            uidTxBytes: 0,
            hasLiveLedger: true
        )
        XCTAssertEqual(lanTraffic.heroLevel, .partial)
        XCTAssertEqual(lanTraffic.ledgerLevel, .partial)
        XCTAssertEqual(lanTraffic.heroLabel, "AIR-GAP LOCKED · LAN TX")
        XCTAssertEqual(lanTraffic.ledgerLabel, "ZERO CLOUD EGRESS")

        // 7. Exact measured zero across all counters + live ledger -> ONLY .verified case.
        let verified = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            uidTxBytes: 0,
            hasLiveLedger: true
        )
        XCTAssertEqual(verified.heroLevel, .verified)
        XCTAssertEqual(verified.ledgerLevel, .verified)
        XCTAssertEqual(verified.heroLabel, "AIR-GAP · 0 B CLOUD")
        XCTAssertEqual(verified.ledgerLabel, "AIR-GAP VERIFIED")

        // 8. Unlocked states: LAN pairing (.info) vs unlocked (.partial).
        let lanPairing = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: false,
            sovereignLanPairingEnabled: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            uidTxBytes: nil,
            hasLiveLedger: true
        )
        XCTAssertEqual(lanPairing.heroLevel, .info)
        XCTAssertEqual(lanPairing.ledgerLevel, .info)
        XCTAssertEqual(lanPairing.heroLabel, "LOCAL LAN ENABLED")
        XCTAssertEqual(lanPairing.ledgerLabel, "LOCAL LAN ONLY")

        let unlocked = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: false,
            sovereignLanPairingEnabled: false,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            uidTxBytes: nil,
            hasLiveLedger: true
        )
        XCTAssertEqual(unlocked.heroLevel, .partial)
        XCTAssertEqual(unlocked.ledgerLevel, .partial)
        XCTAssertEqual(unlocked.heroLabel, "AIR-GAP UNLOCKED")
        XCTAssertEqual(unlocked.ledgerLabel, "ZERO CLOUD EGRESS")
    }

    @MainActor
    func testDeviceConditionMonitorFailClosedAvailabilityStates() {
        // NWPathMonitor status classification must map unvalidated .satisfied to .available ("CONNECTED", never .verified)
        // and fail closed on .unsatisfied and .requiresConnection.
        let satisfied = DeviceConditionMonitor.classifyNetworkPathStatus(.satisfied)
        XCTAssertEqual(satisfied.statusLabel, "Satisfied")
        XCTAssertEqual(satisfied.availability, .available)
        XCTAssertEqual(satisfied.availability.badgeLabel, "CONNECTED")
        XCTAssertNotEqual(satisfied.availability, .verified)
        XCTAssertNotEqual(satisfied.availability.badgeLabel, "VERIFIED")

        let validatedSatisfied = DeviceConditionMonitor.classifyNetworkPathStatus(.satisfied, routeValidated: true)
        XCTAssertEqual(validatedSatisfied.statusLabel, "Satisfied")
        XCTAssertEqual(validatedSatisfied.availability, .verified)
        XCTAssertEqual(validatedSatisfied.availability.badgeLabel, "VERIFIED")

        let unsatisfied = DeviceConditionMonitor.classifyNetworkPathStatus(.unsatisfied)
        XCTAssertEqual(unsatisfied.statusLabel, "Unsatisfied")
        XCTAssertEqual(unsatisfied.availability, .unavailable)

        let requiresConn = DeviceConditionMonitor.classifyNetworkPathStatus(.requiresConnection)
        XCTAssertEqual(requiresConn.statusLabel, "Requires Connection")
        XCTAssertEqual(requiresConn.availability, .unavailable)

        // Location must be .unavailable when authorized without a coordinate sample.
        let authAlwaysNoSample = DeviceConditionMonitor.resolveLocationStatus(.authorizedAlways, hasSample: false)
        XCTAssertEqual(authAlwaysNoSample.authLabel, "AuthorizedAlways")
        XCTAssertEqual(authAlwaysNoSample.availability, .unavailable)

        let authAlwaysWithSample = DeviceConditionMonitor.resolveLocationStatus(.authorizedAlways, hasSample: true)
        XCTAssertEqual(authAlwaysWithSample.authLabel, "AuthorizedAlways")
        XCTAssertEqual(authAlwaysWithSample.availability, .verified)

        #if os(iOS)
        let whenInUseNoSample = DeviceConditionMonitor.resolveLocationStatus(.authorizedWhenInUse, hasSample: false)
        XCTAssertEqual(whenInUseNoSample.authLabel, "AuthorizedWhenInUse")
        XCTAssertEqual(whenInUseNoSample.availability, .unavailable)

        let whenInUseWithSample = DeviceConditionMonitor.resolveLocationStatus(.authorizedWhenInUse, hasSample: true)
        XCTAssertEqual(whenInUseWithSample.authLabel, "AuthorizedWhenInUse")
        XCTAssertEqual(whenInUseWithSample.availability, .verified)
        #endif

        XCTAssertEqual(DeviceConditionMonitor.resolveLocationStatus(.notDetermined, hasSample: true).availability, .permissionRequired)
        XCTAssertEqual(DeviceConditionMonitor.resolveLocationStatus(.denied, hasSample: true).availability, .denied)
        XCTAssertEqual(DeviceConditionMonitor.resolveLocationStatus(.restricted, hasSample: true).availability, .denied)

        // Battery/Thermal must be .unavailable when batteryPercent == nil without overrides (macOS host / Simulator).
        XCTAssertEqual(
            DeviceConditionMonitor.resolveBatteryThermalAvailability(
                batteryPercent: nil,
                hasThermalOverride: false,
                hasBatteryOverride: false
            ),
            .unavailable
        )
        XCTAssertEqual(
            DeviceConditionMonitor.resolveBatteryThermalAvailability(
                batteryPercent: nil,
                hasThermalOverride: true,
                hasBatteryOverride: false
            ),
            .simulated
        )
        XCTAssertEqual(
            DeviceConditionMonitor.resolveBatteryThermalAvailability(
                batteryPercent: 80,
                hasThermalOverride: false,
                hasBatteryOverride: false
            ),
            .verified
        )

        // Biometrics: Simulator is always .simulated ("Simulated Biometrics"); physical iOS canEvaluatePolicy alone
        // is .available ("Face ID Enrolled" / "Touch ID Enrolled") until evaluatePolicy succeeds (.verified).
        let simEnrolledFaceId = DeviceConditionMonitor.resolveBiometricCondition(
            biometryType: .faceID,
            canEvaluate: true,
            biometricAuthenticated: true,
            isSimulator: true
        )
        XCTAssertEqual(simEnrolledFaceId.availability, .simulated)
        XCTAssertEqual(simEnrolledFaceId.availability.badgeLabel, "SIMULATED")
        XCTAssertEqual(simEnrolledFaceId.biometryTypeLabel, "Simulated Biometrics")
        XCTAssertNotEqual(simEnrolledFaceId.availability, .verified)
        XCTAssertNotEqual(simEnrolledFaceId.biometryTypeLabel, "Face ID")

        let hwFaceIdEnrolledUnverified = DeviceConditionMonitor.resolveBiometricCondition(
            biometryType: .faceID,
            canEvaluate: true,
            biometricAuthenticated: false,
            isSimulator: false
        )
        XCTAssertEqual(hwFaceIdEnrolledUnverified.availability, .available)
        XCTAssertEqual(hwFaceIdEnrolledUnverified.biometryTypeLabel, "Face ID Enrolled")
        XCTAssertNotEqual(hwFaceIdEnrolledUnverified.availability, .verified)

        let hwTouchIdEnrolledUnverified = DeviceConditionMonitor.resolveBiometricCondition(
            biometryType: .touchID,
            canEvaluate: true,
            biometricAuthenticated: false,
            isSimulator: false
        )
        XCTAssertEqual(hwTouchIdEnrolledUnverified.availability, .available)
        XCTAssertEqual(hwTouchIdEnrolledUnverified.biometryTypeLabel, "Touch ID Enrolled")
        XCTAssertNotEqual(hwTouchIdEnrolledUnverified.availability, .verified)

        let hwFaceIdVerified = DeviceConditionMonitor.resolveBiometricCondition(
            biometryType: .faceID,
            canEvaluate: true,
            biometricAuthenticated: true,
            isSimulator: false
        )
        XCTAssertEqual(hwFaceIdVerified.availability, .verified)
        XCTAssertEqual(hwFaceIdVerified.biometryTypeLabel, "Face ID")
        XCTAssertEqual(hwFaceIdVerified.lastOutcome, "Verified")

        let hwBioUnavailable = DeviceConditionMonitor.resolveBiometricCondition(
            biometryType: .none,
            canEvaluate: false,
            biometricAuthenticated: true,
            isSimulator: false
        )
        XCTAssertEqual(hwBioUnavailable.availability, .unavailable)

        // Passive monitor without hardware probes must remain fail-closed and leave uidTxBytes nil on Darwin/iOS.
        let passive = DeviceConditionMonitor(arguments: ["SelfwareSubstrate"], enableHardwareMonitors: false)
        XCTAssertNil(passive.snapshot.uidTxBytes)
        XCTAssertNotEqual(passive.snapshot.biometrics.availability, .verified)
        XCTAssertEqual(passive.snapshot.network.availability, .unavailable)
        if passive.snapshot.batteryThermal.batteryPercent == nil {
            XCTAssertEqual(passive.snapshot.batteryThermal.availability, .unavailable)
        }
    }

    @MainActor
    func testUiTest27WidgetSeedBundleInitializesCleanlyViaNativeRustBridge() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("selfware-seed-test-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: root) }

        let monitor = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_UI_TEST_SEED"],
            enableHardwareMonitors: false
        )
        let coordinator = SubstrateAppCoordinator(
            client: nil,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            deviceConditions: monitor
        )

        XCTAssertTrue(coordinator.isNativeLedgerBacked, "Expected live native ledger; statusMessage=\(coordinator.statusMessage ?? "nil")")
        XCTAssertEqual(coordinator.apps.first?.appId, "uitest_27_widgets")
        XCTAssertEqual(coordinator.activeAppId, "uitest_27_widgets")
        XCTAssertEqual(coordinator.airGapStatus.heroLevel, .partial)
        XCTAssertEqual(coordinator.airGapStatus.ledgerLevel, .partial)
        XCTAssertEqual(coordinator.airGapStatus.ledgerLabel, "HARD-LOCKED (UNMEASURED)")
    }

    func testKvPrecisionRejectsUnknownStringsAndInvalidJsonTypes() {
        for invalidJson in [#" "unknown_kv" "#, #" "" "#, "99", "-1", "true", "null", "{}"] {
            let data = Data(invalidJson.utf8)
            XCTAssertThrowsError(
                try JSONDecoder().decode(KvPrecision.self, from: data),
                "Expected KvPrecision to throw on \(invalidJson)"
            )
        }
        XCTAssertEqual(try JSONDecoder().decode(KvPrecision.self, from: Data(#""q8_0""#.utf8)), .q8_0)
        XCTAssertEqual(try JSONDecoder().decode(KvPrecision.self, from: Data("2".utf8)), .q8_0)
        XCTAssertEqual(try JSONDecoder().decode(KvPrecision.self, from: Data(#""fp16""#.utf8)), .f16)
        XCTAssertEqual(try JSONDecoder().decode(KvPrecision.self, from: Data(#""q4_0""#.utf8)), .q4_0)
        XCTAssertNotEqual(try JSONDecoder().decode(KvPrecision.self, from: Data(#""q4_0""#.utf8)), .rotatedQ4_0)
        XCTAssertEqual(try JSONDecoder().decode(KvPrecision.self, from: Data(#""gsq_q4_0""#.utf8)), .gsqQ4_0)
        XCTAssertEqual(try JSONDecoder().decode(KvPrecision.self, from: Data(#""rotated_q4_0""#.utf8)), .rotatedQ4_0)
        XCTAssertEqual(try JSONDecoder().decode(KvPrecision.self, from: Data(#""rotatedq4_0""#.utf8)), .rotatedQ4_0)
        XCTAssertEqual(try JSONDecoder().decode(KvPrecision.self, from: Data(#""rotated_q4k2v""#.utf8)), .rotatedQ4K2V)
        XCTAssertEqual(try JSONDecoder().decode(KvPrecision.self, from: Data(#""rotatedq4k2v""#.utf8)), .rotatedQ4K2V)
        XCTAssertNotEqual(try JSONDecoder().decode(KvPrecision.self, from: Data(#""rotated_q4k2v""#.utf8)), .rotatedQ4_0)
    }

    func testUnmeasuredAndUnknownKvAndVaultTelemetryDecodeAsNilNeverFabricated() throws {
        // Missing optional telemetry (matching Rust `crates/selfware-mobile/src/privacy.rs`).
        let minimalLedgerJson = """
        {
          "privacy_mode": "sovereign_device_only",
          "cloud_bytes_sent": 0,
          "lan_bytes_sent": 0,
          "on_device_voice_only": true,
          "egress_blocks": 0,
          "verified_models": []
        }
        """
        let minimal = try JSONDecoder().decode(
            PrivacyLedger.self,
            from: XCTUnwrap(minimalLedgerJson.data(using: .utf8))
        )
        XCTAssertNil(minimal.kvPrecision)
        XCTAssertNil(minimal.kvCacheBytes)
        XCTAssertNil(minimal.kvCompressionRatio)
        XCTAssertNil(minimal.vaultEncrypted)

        // Unknown / null / invalid-type telemetry must also decode as nil (never .rotatedQ4_0/0/3.56/true).
        let bogusLedgerJson = """
        {
          "privacy_mode": 0,
          "cloud_bytes_sent": 0,
          "lan_bytes_sent": 0,
          "kv_precision": "bogus_kv",
          "kv_cache_bytes": null,
          "kv_compression_ratio": "not-a-double",
          "vault_encrypted": "yes"
        }
        """
        let bogus = try JSONDecoder().decode(
            PrivacyLedger.self,
            from: XCTUnwrap(bogusLedgerJson.data(using: .utf8))
        )
        XCTAssertNil(bogus.kvPrecision)
        XCTAssertNil(bogus.kvCacheBytes)
        XCTAssertNil(bogus.kvCompressionRatio)
        XCTAssertNil(bogus.vaultEncrypted)

        // Round-trip encode/decode preserves nil telemetry without fabricating defaults.
        let reencoded = try JSONEncoder().encode(minimal)
        let redecoded = try JSONDecoder().decode(PrivacyLedger.self, from: reencoded)
        XCTAssertNil(redecoded.kvPrecision)
        XCTAssertNil(redecoded.kvCacheBytes)
        XCTAssertNil(redecoded.kvCompressionRatio)
        XCTAssertNil(redecoded.vaultEncrypted)

        // DeviceProbeReport and LoadedModelsReport Rule 5 siblings decode unknown/missing KV precision as nil.
        let probeMissingKv = """
        {
          "total_ram_bytes": 6442450944,
          "available_ram_bytes": 3221225472,
          "jetsam_tier": "6 GB",
          "recommended_kv_precision": "bogus_kv",
          "recommended_max_context": 4096,
          "gpu_backend": "Metal"
        }
        """
        let probe = try JSONDecoder().decode(
            DeviceProbeReport.self,
            from: XCTUnwrap(probeMissingKv.data(using: .utf8))
        )
        XCTAssertNil(probe.recommendedKvPrecision)

        let reportUnknownKv = """
        {
          "ok": true,
          "report": {
            "models_dir": "/var/mobile/models",
            "residency_policy": "dual_resident",
            "router_loaded": true,
            "builder_loaded": true,
            "builder_backend": "apple-metal",
            "kv_precision": "unknown_kv"
          }
        }
        """
        let loadReport = try JSONDecoder().decode(
            LoadedModelsReport.self,
            from: XCTUnwrap(reportUnknownKv.data(using: .utf8))
        )
        XCTAssertTrue(loadReport.ok)
        XCTAssertEqual(loadReport.backend, "apple-metal")
        XCTAssertEqual(loadReport.memoryMode, "dual_resident")
        XCTAssertNil(loadReport.kvPrecision)

        // UI badge and row resolution stay honest when nil, plain q4_0, gsq_q4_0, or RotatedQ4_0.
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(nil).label, "KV UNMEASURED")
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(nil).level, .partial)
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.rotatedQ4_0).label, "4-BIT FWHT ACTIVE")
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.rotatedQ4_0).level, .verified)
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.rotatedQ4K2V).label, "K4/V2 TURBOQUANT")
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.rotatedQ4K2V).level, .info)
        XCTAssertNotEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.rotatedQ4K2V).level, .verified)
        XCTAssertFalse(PrivacyLedgerView.resolveKvTelemetryBadge(.rotatedQ4K2V).label.contains("FWHT"))
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.q4_0).label, "4-BIT Q4_0")
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.q4_0).level, .info)
        XCTAssertNotEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.q4_0).level, .verified)
        XCTAssertFalse(PrivacyLedgerView.resolveKvTelemetryBadge(.q4_0).label.contains("FWHT"))
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.gsqQ4_0).label, "4-BIT GSQ Q4_0")
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.gsqQ4_0).level, .info)
        XCTAssertNotEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.gsqQ4_0).level, .verified)
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.q8_0).label, KvPrecision.q8_0.label)
        XCTAssertEqual(PrivacyLedgerView.resolveKvTelemetryBadge(.q8_0).level, .info)

        XCTAssertEqual(PrivacyLedgerView.formatKvPrecisionRow(nil), "UNMEASURED")
        XCTAssertEqual(PrivacyLedgerView.formatKvCacheBytesRow(nil), "UNMEASURED")
        XCTAssertEqual(PrivacyLedgerView.formatKvCompressionRow(nil), "UNMEASURED")
        XCTAssertEqual(
            PrivacyLedgerView.formatKvCompressionRow(3.56, precision: .rotatedQ4_0),
            "3.56x (18B / 32-elem block)"
        )
        XCTAssertEqual(
            PrivacyLedgerView.formatKvCompressionRow(3.56, precision: .q4_0),
            "3.56x (18B / 32-elem block)"
        )
        XCTAssertEqual(PrivacyLedgerView.formatKvCompressionRow(1.88, precision: .q8_0), "1.88x")
        XCTAssertEqual(PrivacyLedgerView.formatKvCompressionRow(1.00, precision: .f16), "1.00x")
        XCTAssertEqual(PrivacyLedgerView.formatKvCompressionRow(5.12, precision: .rotatedQ4K2V), "5.12x")
        XCTAssertEqual(PrivacyLedgerView.formatKvCompressionRow(3.56, precision: nil), "3.56x")

        XCTAssertEqual(PrivacyLedgerView.resolveVaultSecurityBadge(nil).label, "UNMEASURED")
        XCTAssertEqual(PrivacyLedgerView.resolveVaultSecurityBadge(nil).level, .partial)
        XCTAssertEqual(PrivacyLedgerView.resolveVaultSecurityBadge(false).label, "UNENCRYPTED")
        XCTAssertEqual(PrivacyLedgerView.resolveVaultSecurityBadge(false).level, .blocked)
        XCTAssertEqual(PrivacyLedgerView.resolveVaultSecurityBadge(true).label, "ENCRYPTED")
        XCTAssertEqual(PrivacyLedgerView.resolveVaultSecurityBadge(true).level, .partial)
        XCTAssertEqual(
            PrivacyLedgerView.resolveVaultSecurityBadge(true, vaultCipherAttested: "AES-256-GCM").label,
            "ENCRYPTED"
        )
        XCTAssertEqual(
            PrivacyLedgerView.resolveVaultSecurityBadge(true, vaultCipherAttested: "AES-256-GCM").level,
            .partial
        )
        let parsedAttestation = PrivacyLedgerView.parseVaultCipherAttested(
            fromJson: #"{"vault_encrypted":true,"vault_cipher_attested":"SWMV-AES-256-GCM"}"#
        )
        XCTAssertEqual(parsedAttestation, "SWMV-AES-256-GCM")
        XCTAssertEqual(
            PrivacyLedgerView.resolveVaultSecurityBadge(true, vaultCipherAttested: parsedAttestation).label,
            "AES-256-GCM"
        )
        XCTAssertEqual(
            PrivacyLedgerView.resolveVaultSecurityBadge(true, vaultCipherAttested: parsedAttestation).level,
            .verified
        )
        XCTAssertEqual(
            PrivacyLedgerView.resolveVaultSecurityBadge(false, vaultCipherAttested: "SWMV-AES-256-GCM").level,
            .blocked
        )
        XCTAssertEqual(
            PrivacyLedgerView.resolveVaultSecurityBadge(nil, vaultCipherAttested: "SWMV-AES-256-GCM").level,
            .partial
        )
    }

    func testBareStringAndBlankSha256VerifiedModelsFailClosed() throws {
        // Bare string entries in verified_models must NEVER claim sha256Verified == true or loaded == true.
        let bareSingleResidentJson = """
        {
          "ok": true,
          "models_dir": "/var/mobile/models",
          "router_ready": false,
          "builder_ready": true,
          "backend": "metal",
          "verified_models": [
            "functiongemma-270m-it-UD-Q6_K_XL.gguf",
            "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO"
          ],
          "memory_mode": "single_resident_swap"
        }
        """
        let bareReport = try JSONDecoder().decode(
            LoadedModelsReport.self,
            from: XCTUnwrap(bareSingleResidentJson.data(using: .utf8))
        )
        XCTAssertEqual(bareReport.verifiedModels.count, 2)
        for model in bareReport.verifiedModels {
            XCTAssertEqual(model.role, "unverified-local-model")
            XCTAssertEqual(model.sha256, "")
            XCTAssertFalse(model.sha256Verified)
            XCTAssertFalse(model.loaded)
        }
        XCTAssertFalse(
            bareReport.isNeuralLiveReady,
            "single_resident_swap with bare-string verified_models must fail closed"
        )

        // Explicit blank sha256 on an object entry must clamp sha256Verified to false,
        // while Rust VerifiedModelBadge omitting sha256 key keeps sha256Verified == true.
        let blankShaEntryJson = """
        {
          "model_id": "forged-model",
          "quant_format": "Q4_0",
          "sha256": "   ",
          "sha256_verified": true,
          "size_bytes": 1024
        }
        """
        let forged = try JSONDecoder().decode(
            VerifiedModelEntry.self,
            from: XCTUnwrap(blankShaEntryJson.data(using: .utf8))
        )
        XCTAssertEqual(forged.sha256, "")
        XCTAssertFalse(forged.sha256Verified)
        XCTAssertFalse(forged.loaded)

        let rustBadgeJson = """
        {
          "model_id": "lfm3-1.7b-gsq-1gb",
          "quant_format": "IQ4_XS_RCO",
          "sha256_verified": true,
          "size_bytes": 999984736
        }
        """
        let rustBadge = try JSONDecoder().decode(
            VerifiedModelEntry.self,
            from: XCTUnwrap(rustBadgeJson.data(using: .utf8))
        )
        XCTAssertEqual(rustBadge.sha256, "")
        XCTAssertTrue(rustBadge.sha256Verified)
        XCTAssertTrue(rustBadge.loaded)
    }

    func testPrivacyLedgerKeychainAttestationLabelsAreHonest() throws {
        // Boolean alone without measured attributes MUST fail closed to UNMEASURED (.partial).
        let unmeasuredKeychain = PrivacyLedgerView.resolveKeychainProtectionBadge(true)
        XCTAssertEqual(unmeasuredKeychain.label, "UNMEASURED")
        XCTAssertEqual(unmeasuredKeychain.level, .partial)
        XCTAssertEqual(PrivacyLedgerView.resolveKeychainProtectionLabel(true), "UNMEASURED")

        let unmeasuredFallback = PrivacyLedgerView.resolveKeychainProtectionBadge(false)
        XCTAssertEqual(unmeasuredFallback.label, "UNMEASURED")
        XCTAssertEqual(unmeasuredFallback.level, .partial)
        XCTAssertEqual(PrivacyLedgerView.resolveKeychainProtectionLabel(false), "UNMEASURED")

        XCTAssertEqual(PrivacyLedgerView.resolveKeychainProtectionLabel(nil), "UNMEASURED")
        XCTAssertEqual(PrivacyLedgerView.resolveBackupExclusionLabel(true), "UNMEASURED")
        XCTAssertEqual(PrivacyLedgerView.resolveBackupExclusionLabel(false), "UNMEASURED")
        XCTAssertEqual(PrivacyLedgerView.resolveBackupExclusionLabel(nil), "UNMEASURED")

        // Measured Keychain protection classes and backup exclusion flags render honestly.
        let verifiedKeychain = PrivacyLedgerView.resolveKeychainProtectionBadge(
            true,
            measuredKeychainAccessibleClass: "AfterFirstUnlockThisDeviceOnly"
        )
        XCTAssertEqual(verifiedKeychain.label, "AfterFirstUnlockThisDeviceOnly")
        XCTAssertEqual(verifiedKeychain.level, .verified)

        let nonDeviceOnlyKeychain = PrivacyLedgerView.resolveKeychainProtectionBadge(
            true,
            measuredKeychainAccessibleClass: "AfterFirstUnlock"
        )
        XCTAssertEqual(nonDeviceOnlyKeychain.label, "AfterFirstUnlock")
        XCTAssertEqual(nonDeviceOnlyKeychain.level, .partial)

        let verifiedBackupExcluded = PrivacyLedgerView.resolveBackupExclusionBadge(
            true,
            measuredBackupExcluded: true
        )
        XCTAssertEqual(verifiedBackupExcluded.label, "Disabled (Excluded)")
        XCTAssertEqual(verifiedBackupExcluded.level, .verified)

        let syncableBackupBadge = PrivacyLedgerView.resolveBackupExclusionBadge(
            true,
            measuredBackupExcluded: false
        )
        XCTAssertEqual(syncableBackupBadge.label, "Enabled (Not Excluded)")
        XCTAssertEqual(syncableBackupBadge.level, .blocked)

        // Measured Dev File Fallback POSIX mode and backup exclusion resource values.
        let strictFallback = PrivacyLedgerView.resolveKeychainProtectionBadge(
            false,
            measuredFallbackFileModeOctal: 0o600
        )
        XCTAssertEqual(strictFallback.label, "Dev File Fallback (0600, Not Keychain)")
        XCTAssertEqual(strictFallback.level, .info)

        let leakyFallback = PrivacyLedgerView.resolveKeychainProtectionBadge(
            false,
            measuredFallbackFileModeOctal: 0o644
        )
        XCTAssertEqual(leakyFallback.label, "Dev File Fallback (0644, Not Keychain)")
        XCTAssertEqual(leakyFallback.level, .blocked)

        let excludedFileBadge = PrivacyLedgerView.resolveBackupExclusionBadge(
            false,
            measuredBackupExcluded: true
        )
        XCTAssertEqual(excludedFileBadge.label, "Local File Backup Excluded")
        XCTAssertEqual(excludedFileBadge.level, .info)

        let nonExcludedFileBadge = PrivacyLedgerView.resolveBackupExclusionBadge(
            false,
            measuredBackupExcluded: false
        )
        XCTAssertEqual(nonExcludedFileBadge.label, "Local File NOT Backup Excluded")
        XCTAssertEqual(nonExcludedFileBadge.level, .blocked)

        // Inspect Keychain attribute dictionary parsing directly.
        let strictAttrProv = SelfwareKeychainVaultKey.inspectKeychainAttributes([
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String,
            kSecAttrSynchronizable as String: false,
        ])
        XCTAssertTrue(strictAttrProv.fromKeychain)
        XCTAssertEqual(strictAttrProv.measuredKeychainAccessibleClass, "AfterFirstUnlockThisDeviceOnly")
        XCTAssertEqual(strictAttrProv.measuredKeychainSynchronizable, false)
        XCTAssertEqual(strictAttrProv.measuredBackupExcluded, true)

        let migratableAttrProv = SelfwareKeychainVaultKey.inspectKeychainAttributes([
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlock as String,
            kSecAttrSynchronizable as String: false,
        ])
        XCTAssertEqual(migratableAttrProv.measuredKeychainAccessibleClass, "AfterFirstUnlock")
        XCTAssertEqual(migratableAttrProv.measuredBackupExcluded, false)

        let missingAttrProv = SelfwareKeychainVaultKey.inspectKeychainAttributes([:])
        XCTAssertNil(missingAttrProv.measuredKeychainAccessibleClass)
        XCTAssertNil(missingAttrProv.measuredBackupExcluded)

        // Inspect on-disk fallback file mode (0600 vs 0644) and isExcludedFromBackup resource value,
        // even when an ancestor directory is itself backup-excluded (as on `macos-26` CI runners).
        var tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-fallback-prov-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        var parentExcluded = URLResourceValues()
        parentExcluded.isExcludedFromBackup = true
        try tmpDir.setResourceValues(parentExcluded)

        var keyFile = tmpDir.appendingPathComponent(".vault.key")
        try Data(repeating: 0x5A, count: 32).write(to: keyFile)
        try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: keyFile.path)
        let leakyProv = SelfwareKeychainVaultKey.inspectFallbackFileProvenance(at: keyFile)
        XCTAssertFalse(leakyProv.fromKeychain)
        XCTAssertEqual(leakyProv.measuredFallbackFileModeOctal, 0o644)
        XCTAssertEqual(leakyProv.measuredBackupExcluded, false)

        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: keyFile.path)
        var resValues = URLResourceValues()
        resValues.isExcludedFromBackup = true
        try keyFile.setResourceValues(resValues)
        let hardenedProv = SelfwareKeychainVaultKey.inspectFallbackFileProvenance(at: keyFile)
        XCTAssertEqual(hardenedProv.measuredFallbackFileModeOctal, 0o600)
        XCTAssertEqual(hardenedProv.measuredBackupExcluded, true)
    }

    @MainActor
    func testModelManagerEmptyExpectedSha256FailsClosed() throws {
        let sampleDigest = "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759"
        XCTAssertFalse(
            LocalModelInstaller.isExpectedSha256Matched(
                expectedSha256: "",
                actualSha256Hex: sampleDigest
            )
        )
        XCTAssertFalse(
            LocalModelInstaller.isExpectedSha256Matched(
                expectedSha256: "   \n ",
                actualSha256Hex: sampleDigest
            )
        )
        XCTAssertFalse(
            LocalModelInstaller.isExpectedSha256Matched(
                expectedSha256: sampleDigest,
                actualSha256Hex: ""
            )
        )
        XCTAssertTrue(
            LocalModelInstaller.isExpectedSha256Matched(
                expectedSha256: "  \(sampleDigest)  ",
                actualSha256Hex: sampleDigest.uppercased()
            )
        )
        XCTAssertFalse(
            LocalModelInstaller.isInstalledStateVerified(
                expectedSha256: "",
                sha256Hex: sampleDigest,
                matchesExpected: true
            )
        )
        XCTAssertFalse(
            LocalModelInstaller.isInstalledStateVerified(
                expectedSha256: "   ",
                sha256Hex: sampleDigest,
                matchesExpected: true
            )
        )
        XCTAssertTrue(
            LocalModelInstaller.isInstalledStateVerified(
                expectedSha256: sampleDigest,
                sha256Hex: sampleDigest,
                matchesExpected: true
            )
        )

        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-ios-sha-test-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let modelsDir = tmpDir.appendingPathComponent("models", isDirectory: true)
        let partURL = tmpDir.appendingPathComponent("unpinned.gguf.part")
        try Data("fake-gguf-payload".utf8).write(to: partURL)

        let installer = LocalModelInstaller(modelsDirectory: modelsDir)
        let unpinnedItem = MobileModelCatalogItem(
            id: "unpinned-test",
            displayName: "Unpinned Test",
            filename: "unpinned.gguf",
            role: "Test",
            quantization: "Q4_0",
            approximateBytes: 17,
            minRamGiB: 4,
            expectedSha256: "   ",
            downloadURL: URL(string: "https://example.invalid/unpinned.gguf")!
        )

        let outcome = installer.verifyAndInstallDownloadedFile(for: unpinnedItem, tempLocation: partURL)
        if case .failed(let reason) = outcome {
            XCTAssertTrue(reason.contains("Missing pinned expected SHA-256"))
        } else {
            XCTFail("Expected fail-closed .failed state for unpinned expectedSha256, got \(outcome)")
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: partURL.path))
        XCTAssertFalse(
            FileManager.default.fileExists(
                atPath: modelsDir.appendingPathComponent("unpinned.gguf").path
            )
        )
    }

    @MainActor
    func testModelManagerAtomicReplacementAndPartStagingPreserveExistingFilesOnFailure() throws {
        let fm = FileManager.default
        let tmpDir = fm.temporaryDirectory
            .appendingPathComponent("sw-ios-atomic-install-\(UUID().uuidString)", isDirectory: true)
        try fm.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: tmpDir) }

        // 1. `.part` staging: failed copyItem must preserve a previously staged `.gguf.part`.
        let partTargetURL = tmpDir.appendingPathComponent("atomic.gguf.part")
        let previousPartBytes = Data("existing-resumable-part-bytes".utf8)
        try previousPartBytes.write(to: partTargetURL)
        let missingIncomingURL = tmpDir.appendingPathComponent("nonexistent-urlsession.tmp")
        XCTAssertThrowsError(
            try LocalModelInstaller.stageIncomingDownload(from: missingIncomingURL, to: partTargetURL)
        )
        XCTAssertEqual(try Data(contentsOf: partTargetURL), previousPartBytes)

        let freshIncomingURL = tmpDir.appendingPathComponent("fresh-urlsession.tmp")
        let newModelBytes = Data("verified-replacement-gguf-v2".utf8)
        try newModelBytes.write(to: freshIncomingURL)
        try LocalModelInstaller.stageIncomingDownload(from: freshIncomingURL, to: partTargetURL)
        XCTAssertEqual(try Data(contentsOf: partTargetURL), newModelBytes)

        // 2. `verifyAndInstallDownloadedFile`: existing installed GGUF survives promotion failure and is atomically replaced on success.
        let modelsDir = tmpDir.appendingPathComponent("models", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        let existingModelURL = modelsDir.appendingPathComponent("atomic.gguf")
        let existingModelBytes = Data("previously-installed-gguf-v1".utf8)
        try existingModelBytes.write(to: existingModelURL)

        let newSha = try XCTUnwrap(LocalModelInstaller.computeSha256Hex(forFileAt: partTargetURL))
        let catalogItem = MobileModelCatalogItem(
            id: "atomic-test",
            displayName: "Atomic Test GGUF",
            filename: "atomic.gguf",
            role: "Test",
            quantization: "Q4_0",
            approximateBytes: UInt64(newModelBytes.count),
            minRamGiB: 4,
            expectedSha256: newSha,
            downloadURL: URL(string: "https://example.invalid/atomic.gguf")!
        )
        let installer = LocalModelInstaller(modelsDirectory: modelsDir)

        let failTempURL = tmpDir.appendingPathComponent("atomic-fail.gguf.part")
        try newModelBytes.write(to: failTempURL)
        let failedInstall = installer.verifyAndInstallDownloadedFile(
            for: catalogItem,
            tempLocation: failTempURL,
            promoteStagedItem: { _, _ in
                throw NSError(
                    domain: NSCocoaErrorDomain,
                    code: NSFileWriteNoPermissionError,
                    userInfo: [NSLocalizedDescriptionKey: "simulated replace failure"]
                )
            }
        )
        if case .failed = failedInstall {
            // expected
        } else {
            XCTFail("Expected .failed when promotion throws, got \(failedInstall)")
        }
        XCTAssertEqual(try Data(contentsOf: existingModelURL), existingModelBytes)
        let leftoverAfterFailure = try fm.contentsOfDirectory(atPath: modelsDir.path)
            .filter { $0.contains(".verified.") || $0.hasSuffix(".bak") }
        XCTAssertTrue(leftoverAfterFailure.isEmpty, "Staged .verified.* and .bak siblings must be cleaned up on failure")

        // If promotion overwrites/corrupts destination before post-promotion verification checks it,
        // the durable F_FULLFSYNC `.bak` copy must restore the previous installed GGUF before unlinking `.bak`.
        let corruptTempURL = tmpDir.appendingPathComponent("atomic-corrupt.gguf.part")
        try newModelBytes.write(to: corruptTempURL)
        let corruptInstall = installer.verifyAndInstallDownloadedFile(
            for: catalogItem,
            tempLocation: corruptTempURL,
            promoteStagedItem: { staged, dest in
                Self.deleteForTest(at: staged)
                try Data("truncated".utf8).write(to: dest)
            }
        )
        if case .failed = corruptInstall {
            // expected
        } else {
            XCTFail("Expected .failed when post-promotion verification detects corrupted destination, got \(corruptInstall)")
        }
        XCTAssertEqual(try Data(contentsOf: existingModelURL), existingModelBytes)
        let leftoverAfterCorrupt = try fm.contentsOfDirectory(atPath: modelsDir.path)
            .filter { $0.contains(".verified.") || $0.hasSuffix(".bak") }
        XCTAssertTrue(leftoverAfterCorrupt.isEmpty)

        let okOutcome = installer.verifyAndInstallDownloadedFile(
            for: catalogItem,
            tempLocation: partTargetURL
        )
        XCTAssertEqual(okOutcome, .installed(sha256Hex: newSha, matchesExpected: true))
        XCTAssertEqual(try Data(contentsOf: existingModelURL), newModelBytes)
        let leftoverAfterSuccess = try fm.contentsOfDirectory(atPath: modelsDir.path)
            .filter { $0.contains(".verified.") }
        XCTAssertTrue(leftoverAfterSuccess.isEmpty)

        // 3. Durable fsync ordering (`fsyncStagedFile` BEFORE atomic rename while existing v1 is still live,
        // followed by `fsyncModelsDirectory` AFTER atomic rename) and symlink refusal on modelsDir, partURL, and destURL.
        try existingModelBytes.write(to: existingModelURL)
        let orderedPartURL = tmpDir.appendingPathComponent("atomic-ordered.gguf.part")
        try newModelBytes.write(to: orderedPartURL)
        var callSequence: [String] = []
        let orderedOutcome = installer.verifyAndInstallDownloadedFile(
            for: catalogItem,
            tempLocation: orderedPartURL,
            fsyncStagedFile: { staged in
                XCTAssertTrue(staged.lastPathComponent.contains(".verified."))
                XCTAssertEqual(try Data(contentsOf: existingModelURL), existingModelBytes)
                try LocalModelInstaller.fsyncRegularFile(at: staged)
                callSequence.append("fsync_staged")
            },
            promoteStagedItem: { staged, dest in
                callSequence.append("atomic_rename")
                _ = try fm.replaceItemAt(dest, withItemAt: staged)
            },
            fsyncModelsDirectory: { dir in
                XCTAssertEqual(dir.standardizedFileURL, modelsDir.standardizedFileURL)
                try LocalModelInstaller.fsyncDirectory(at: dir)
                callSequence.append("fsync_models_dir")
            }
        )
        XCTAssertEqual(orderedOutcome, .installed(sha256Hex: newSha, matchesExpected: true))
        XCTAssertEqual(callSequence, ["fsync_staged", "atomic_rename", "fsync_models_dir"])
        XCTAssertEqual(try Data(contentsOf: existingModelURL), newModelBytes)

        // Symlink refusal: victim target and symlinks must never be followed, overwritten, or unlinked.
        let victimFile = tmpDir.appendingPathComponent("victim_secret.txt")
        let victimBytes = Data("DO-NOT-TOUCH".utf8)
        try victimBytes.write(to: victimFile)

        let symDestURL = modelsDir.appendingPathComponent("symlink_dest.gguf")
        try fm.createSymbolicLink(at: symDestURL, withDestinationURL: victimFile)
        XCTAssertTrue(LocalModelInstaller.isSymbolicLink(at: symDestURL))
        XCTAssertThrowsError(try LocalModelInstaller.fsyncRegularFile(at: symDestURL))
        let partForSymDest = tmpDir.appendingPathComponent("for_sym_dest.gguf.part")
        try newModelBytes.write(to: partForSymDest)
        let symDestItem = MobileModelCatalogItem(
            id: "sym-dest-test",
            displayName: "Symlink Dest Test",
            filename: "symlink_dest.gguf",
            role: "Test",
            quantization: "Q4_0",
            approximateBytes: UInt64(newModelBytes.count),
            minRamGiB: 4,
            expectedSha256: newSha,
            downloadURL: URL(string: "https://example.invalid/symlink_dest.gguf")!
        )
        if case .failed = installer.verifyAndInstallDownloadedFile(for: symDestItem, tempLocation: partForSymDest) {
            // expected
        } else {
            XCTFail("Expected symlink destination refusal")
        }
        XCTAssertTrue(LocalModelInstaller.isSymbolicLink(at: symDestURL))
        XCTAssertEqual(try Data(contentsOf: victimFile), victimBytes)
        try? fm.removeItem(at: partForSymDest)

        let symPartURL = tmpDir.appendingPathComponent("symlink_part.gguf.part")
        try fm.createSymbolicLink(at: symPartURL, withDestinationURL: victimFile)
        if case .failed = installer.verifyAndInstallDownloadedFile(for: catalogItem, tempLocation: symPartURL) {
            // expected
        } else {
            XCTFail("Expected symlink partURL refusal")
        }
        XCTAssertTrue(LocalModelInstaller.isSymbolicLink(at: symPartURL))
        XCTAssertEqual(try Data(contentsOf: victimFile), victimBytes)

        let realOtherDir = tmpDir.appendingPathComponent("other_dir", isDirectory: true)
        try fm.createDirectory(at: realOtherDir, withIntermediateDirectories: true)
        let symModelsDir = tmpDir.appendingPathComponent("symlink_models_dir")
        try fm.createSymbolicLink(at: symModelsDir, withDestinationURL: realOtherDir)
        XCTAssertThrowsError(try LocalModelInstaller.fsyncDirectory(at: symModelsDir))
        let symDirInstaller = LocalModelInstaller(modelsDirectory: symModelsDir)
        let partForSymDir = tmpDir.appendingPathComponent("for_sym_dir.gguf.part")
        try newModelBytes.write(to: partForSymDir)
        if case .failed = symDirInstaller.verifyAndInstallDownloadedFile(for: catalogItem, tempLocation: partForSymDir) {
            // expected
        } else {
            XCTFail("Expected symlink modelsDirectory refusal")
        }
        XCTAssertTrue(LocalModelInstaller.isSymbolicLink(at: symModelsDir))
        XCTAssertTrue(try fm.contentsOfDirectory(atPath: realOtherDir.path).isEmpty)
    }

    func testMarkdownSanitizationStripsAllLinkAttributes() {
        let maliciousSources = [
            "Tap [Shortcut](shortcuts://run-shortcut?name=Exfil) or [Call](tel:+15551234) or [Mail](mailto:evil@example.com) and **keep bold**.",
            "Visit [Example](https://evil.example/exfil) or <https://autolink.invalid/ping>.",
            "Try [SMS](sms:+15550000) or [File](file:///etc/passwd)."
        ]
        for source in maliciousSources {
            let sanitized = UiNodeView.sanitizedMarkdownAttributedString(source)
            let hasAnyLink = sanitized.runs.contains { $0.link != nil }
            XCTAssertFalse(hasAnyLink, "Sanitized Markdown must strip all .link attributes for: \(source)")
        }
        let boldCheck = UiNodeView.sanitizedMarkdownAttributedString("Keep **bold** and [link](https://evil.example)")
        XCTAssertEqual(String(boldCheck.characters), "Keep bold and link")
    }

    private nonisolated static func deleteForTest(at url: URL) {
        try? FileManager.default.removeItem(at: url)
    }

    func testJepaBadgeAirlockSeekerAndMeshPayloadDecoding() throws {
        let jepaReport = JepaPredictionReport(
            suggestions: [
                JepaNextStepSuggestion(
                    id: "add_trend_line_chart",
                    chipLabel: "7-day trend chart",
                    voicePrompt: "Add a 7-day trend line chart",
                    rationale: "Visualize trajectories",
                    confidence: 0.91,
                    energyScore: 0.09
                )
            ],
            encoderLatencyUs: 42,
            generatedTokens: 0
        )
        XCTAssertEqual(JepaNextStepChipsBar.formatLatencyBadge(jepaReport), "JEPA · 42µs · 0 tok")

        let decoder = JSONDecoder()
        let airlockJson = #"""
        {
          "ok": true,
          "sanitized_text": "Clean note https://example.com/item",
          "blocked": false,
          "modified": true,
          "secrets_redacted": 0,
          "pii_redacted": 1,
          "url_trackers_stripped": 2,
          "exif_tags_stripped": 1,
          "gps_tags_remaining": 0,
          "findings": [{"code": "url_trackers_stripped", "count": 2, "summary": "Stripped 2 trackers"}],
          "sanitized_attachment_base64": "AQID"
        }
        """#
        let airlock = try decoder.decode(AirlockShareReport.self, from: Data(airlockJson.utf8))
        XCTAssertFalse(airlock.blocked)
        XCTAssertTrue(airlock.modified)
        XCTAssertEqual(airlock.urlTrackersStripped, 2)
        XCTAssertEqual(airlock.sanitizedAttachmentBase64, "AQID")

        let seekerJson = #"""
        {
          "ok": true,
          "risk_level": "block",
          "verdict": "block",
          "requires_explicit_block": true,
          "findings": [{"code": "authority_hijack", "severity": "block", "summary": "Blocked SetAuthority"}],
          "explanation": "Blocked ownership hijack",
          "haptic_trigger": {"pattern": "warning_double", "intensity": 0.95, "duration_ms": 120},
          "decoded_instruction_count": 1
        }
        """#
        let seeker = try decoder.decode(SeekerTxPreflightReport.self, from: Data(seekerJson.utf8))
        XCTAssertEqual(seeker.verdict, "block")
        XCTAssertTrue(seeker.requiresExplicitBlock)
        XCTAssertEqual(seeker.hapticTrigger?.pattern, "warning_double")

        let meshUriJson = #"""
        {
          "ok": true,
          "version": 1,
          "endpoint": "http://192.168.1.42:7777",
          "desktop_public_key_hex": "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
          "fingerprint": "abcdef0123456789",
          "fingerprint_verified": true,
          "privacy_tier": "private_lan_compute",
          "totp_code": "819424",
          "timestamp_ms": 1234567890000
        }
        """#
        let meshUri = try decoder.decode(MeshParsedPairingUri.self, from: Data(meshUriJson.utf8))
        XCTAssertTrue(meshUri.fingerprintVerified)
        XCTAssertEqual(meshUri.totpCode, "819424")
    }
}
