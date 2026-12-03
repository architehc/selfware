import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import XCTest

final class UiNodeDecodingTests: XCTestCase {
    func testDecodesFullMicroAppBundleWithAll15WidgetKinds() throws {
        let json = """
        {
          "app_id": "sovereign-lab-tracker",
          "name": "Lab Telemetry Tracker",
          "version": 3,
          "summary": "Offline voice-built personal measurement dashboard",
          "previous_versions": [1, 2],
          "updated_at": "2026-12-02T23:45:00Z",
          "state": {
            "notes": "Baseline calibrated",
            "alerts_enabled": "true"
          },
          "ui": {
            "id": "root-vstack",
            "kind": "VStack",
            "spacing": 12,
            "children": [
              {
                "id": "hero-card",
                "kind": "Card",
                "title": "Overview",
                "children": [
                  {
                    "id": "intro-text",
                    "kind": "Text",
                    "text": "Strictly local encrypted micro-app."
                  },
                  {
                    "id": "notes-md",
                    "kind": "Markdown",
                    "text": "**Status:** 100% on-device with `RotatedQ4_0` KV."
                  },
                  {
                    "id": "metrics-row",
                    "kind": "HStack",
                    "spacing": 8,
                    "children": [
                      {
                        "id": "metric-toks",
                        "kind": "Metric",
                        "title": "Decode Speed",
                        "value": "42.5",
                        "unit": "tok/s",
                        "delta": "+4.1%"
                      },
                      {
                        "id": "metric-kv",
                        "kind": "Metric",
                        "title": "KV Footprint",
                        "value": "48",
                        "unit": "MiB"
                      }
                    ]
                  }
                ]
              },
              {
                "id": "trend-chart",
                "kind": "LineChart",
                "title": "Latency (ms)",
                "unit": "ms",
                "points": [
                  { "label": "T-3", "value": 26.4 },
                  { "label": "T-2", "value": 24.1 },
                  { "label": "T-1", "value": 23.5 }
                ]
              },
              {
                "id": "recent-list",
                "kind": "List",
                "title": "Snapshots",
                "items": [
                  { "id": "s1", "title": "Snapshot v3", "subtitle": "Added countdown timer", "badge": "ACTIVE" },
                  { "id": "s2", "title": "Snapshot v2", "subtitle": "Added latency table", "badge": "STORED" }
                ]
              },
              {
                "id": "budget-table",
                "kind": "Table",
                "title": "Device Budgets",
                "columns": ["Tier", "KV", "Context"],
                "rows": [
                  ["4 GB", "RotatedQ4_0", "2048"],
                  ["6 GB", "RotatedQ4_0", "4096"],
                  ["8 GB+", "RotatedQ4_0", "8192"]
                ]
              },
              {
                "id": "settings-form",
                "kind": "Form",
                "title": "Controls",
                "action": "save_settings",
                "text": "Save Locally",
                "children": [
                  {
                    "id": "note-input",
                    "kind": "TextInput",
                    "title": "Note",
                    "placeholder": "Add encrypted note",
                    "state_key": "notes"
                  },
                  {
                    "id": "alert-toggle",
                    "kind": "Toggle",
                    "title": "Enable Local Alerts",
                    "state_key": "alerts_enabled"
                  },
                  {
                    "id": "export-btn",
                    "kind": "Button",
                    "title": "Export Encrypted Snapshot",
                    "action": "export_snapshot"
                  }
                ]
              },
              {
                "id": "focus-timer",
                "kind": "Timer",
                "title": "Protocol Timer",
                "duration_seconds": 90
              },
              {
                "id": "voice-edit",
                "kind": "VoicePromptButton",
                "title": "Refine by Voice",
                "prompt": "Add a weekly comparison chart"
              }
            ]
          }
        }
        """

        let data = try XCTUnwrap(json.data(using: .utf8))
        let bundle = try JSONDecoder().decode(MicroAppBundle.self, from: data)

        XCTAssertEqual(bundle.appId, "sovereign-lab-tracker")
        XCTAssertEqual(bundle.name, "Lab Telemetry Tracker")
        XCTAssertEqual(bundle.version, 3)
        XCTAssertEqual(bundle.previousVersions, [1, 2])
        XCTAssertTrue(bundle.canRollback)
        XCTAssertEqual(bundle.state["alerts_enabled"], "true")

        // Verify every single one of the 15 declarative widget kinds decoded cleanly.
        let decodedKinds = bundle.ui.distinctKinds()
        XCTAssertEqual(decodedKinds, Set(UiNodeKind.allCases))
        XCTAssertEqual(decodedKinds.count, 15)
        XCTAssertEqual(bundle.ui.totalNodeCount(), 16)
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
}
