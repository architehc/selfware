import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import XCTest

final class UiNodeDecodingTests: XCTestCase {
    func testDecodesFullMicroAppBundleWithAll24WidgetKinds() throws {
        let json = """
        {
          "app_id": "sovereign-migraine-morph",
          "name": "Private Migraine & Lab Tracker",
          "version": 3,
          "accent_hex": "#7C3AED",
          "summary": "Offline voice-built personal measurement dashboard with all 24 widgets",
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

        // Verify every single one of the 24 legacy declarative widget kinds decoded cleanly
        // without requiring any M1 Grid fields (100% backward compatibility).
        let decodedKinds = bundle.ui.distinctKinds()
        XCTAssertEqual(decodedKinds.count, 24)
        XCTAssertEqual(decodedKinds, Set(UiNodeKind.allCases).subtracting([.grid]))
        XCTAssertGreaterThanOrEqual(bundle.ui.totalNodeCount(), 26)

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
        XCTAssertEqual(ledger.kvCompressionRatio, 3.56, accuracy: 0.001)
        XCTAssertTrue(ledger.vaultEncrypted)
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
        XCTAssertEqual(UiNodeKind.allCases.count, 25)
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

        // Full 25-widget bundle with Grid, spans, HStack.wrap_on_compact, Table.columns, and layout_template
        let json = """
        {
          "id": "dash_25",
          "title": "Responsive 25-Widget Console",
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
                  { "id": "vp", "type": "VoicePromptButton", "title": "Ask", "prompt": "Update" }
                ]
              }
            ]
          },
          "rendered_state": {
            "app_id": "dash_25",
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
        XCTAssertEqual(kinds.count, 25)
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
        XCTAssertEqual(measured.preEnergy?.cloudEgressBytes, 0)
        XCTAssertEqual(measured.preEnergy?.jetsamAvailableRamMb, 3250)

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
}
