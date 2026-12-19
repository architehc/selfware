# Selfware Substrate — 10-App Showcase Catalog

> **Release Version:** `0.9.22` (`146` C99 exports / `146` JNI exports, `iOS 17.0+` & `Android API 29+`)

A grounded reference catalog of **10 personal sovereign micro-apps** built strictly from Selfware's real mobile substrate primitives:
- **28 Pre-Compiled Native `UiNodeKind` Widgets (`crates/selfware-mobile/src/micro_app.rs::UiNode`):** `VStack`, `HStack`, `Grid`, `Card`, `Text`, `Markdown`, `Metric`, `LineChart`, `List`, `Table`, `Form`, `TextInput`, `Toggle`, `Button`, `Timer`, `VoicePromptButton`, `TabGroup`, `Slider`, `ProgressBar`, `BarChart`, `Checklist`, `NumberInput`, `SegmentedControl`, `DatePicker`, `SearchBar`, `SuggestionChips`, `KanbanBoard`, `FlashcardDeck` (strict bounds: max tree depth `12`, max nodes `256`).
- **10 Closed Local SWL Actions (`SwlAction`):** `AppendRecord`, `UpdateRecord`, `DeleteRecord`, `ToggleRecordField`, `IncrementField`, `SetStateValue`, `ComputeSummary` (`Count`, `Sum`, `Average`, `Min`, `Max`, `Latest`, `Streak`, `PercentOfGoal`), `SpeakText`, `ExportLocalFile` (`Json`, `Csv`, `Markdown`), `InvokePeripheral` (deny-by-default hardware peripheral command dispatch).
- **3 Local SWL Triggers (`SwlTrigger`):** `VoicePhrase`, `ButtonTap`, `DailyReminder`.
- **6 Deterministic Guardrails (`GuardrailCheck`):** `RequireNonEmptyField`, `MaxFieldLength`, `NumericRange`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`, `MaxRecordsPerCollection`.
- **12 Zero-Trust Phone Peripheral Interfaces (`crates/selfware-mobile/src/peripherals.rs::PeripheralInterface`):** `audio_mic`, `audio_speaker`, `haptics`, `camera_optical`, `imu_motion`, `environment_sensors`, `ble_gatt`, `nfc_ndef`, `usb_host`, `biometric_hsm`, `local_gnss`, `system_telemetry`.

> **Honest Disclaimer:** Health, biometric, and wellness micro-apps in this catalog are strictly for personal self-logging and private organization. Selfware is not a medical device and does not provide clinical diagnosis or treatment advice.  
> **Platform Bridge Status Note:** All 12 peripheral interfaces, BLE GATT decoders, NDEF 1.0 codecs, and policy engine rules are implemented in shared Rust (`crates/selfware-mobile/src/peripherals.rs`) and exposed via C99 ABI (`selfware_mobile.h`). On Android, `AndroidPeripheralBridge.kt` implements live HAL probing and command execution; on iOS, native peripheral frameworks (`CoreBluetooth`, `CoreNFC`, `CoreMotion`, `CoreLocation`, `LocalAuthentication`, `CoreHaptics`, `AVCaptureDevice`) require the matching `NS*UsageDescription` keys listed in `README.md` once the Swift peripheral bridge is wired.

---

## Primitive Coverage Matrix (All 28 Widgets · All 10 Actions · All 12 Peripherals)

| # | Showcase Micro-App | App ID (`^[a-z0-9_-]{1,48}$`) | Accent Hex | Key Native Widgets | Key SWL Actions | Peripherals (Deny-by-Default) |
|---|---|---|---|---|---|---|
| 1 | Private Migraine & Barometric Pressure Tracker | `migraine_baro_tracker` | `#8B5CF6` | `TabGroup`, `Slider`, `LineChart`, `DatePicker`, `Form`, `Metric`, `Markdown`, `VoicePromptButton`, `SuggestionChips` | `AppendRecord`, `ComputeSummary(Average, Latest)`, `InvokePeripheral`, `ExportLocalFile(Markdown)`, `SpeakText` | `environment_sensors`, `audio_mic` |
| 2 | BLE Heart Rate & Recovery Zone Coach | `ble_hr_recovery_coach` | `#EF4444` | `Grid`, `Metric`, `LineChart`, `ProgressBar`, `SegmentedControl`, `Button`, `Card`, `HStack` | `AppendRecord`, `SetStateValue`, `InvokePeripheral`, `ComputeSummary(Average, Max, PercentOfGoal)`, `SpeakText` | `ble_gatt` (`0x180D`, `0x180F`), `haptics`, `audio_speaker` |
| 3 | Tap-to-Log NFC Medication & Supplement Cabinet | `nfc_med_cabinet` | `#10B981` | `Checklist`, `Card`, `Metric`, `Table`, `Toggle`, `Button`, `Text` | `ToggleRecordField`, `AppendRecord`, `InvokePeripheral`, `ComputeSummary(Streak, Count)`, `SpeakText` | `nfc_ndef`, `biometric_hsm`, `haptics` |
| 4 | Home Vitals Hub (Scale + Thermometer) | `home_vitals_hub` | `#3B82F6` | `TabGroup`, `Grid`, `LineChart`, `Metric`, `NumberInput`, `Table`, `DatePicker`, `Form` | `AppendRecord`, `UpdateRecord`, `InvokePeripheral`, `ComputeSummary(Latest, Min, Max)`, `ExportLocalFile(Csv)` | `ble_gatt` (`0x181D`, `0x1809`) |
| 5 | Private Voice Mood & Sleep Journal | `private_voice_journal` | `#6366F1` | `VoicePromptButton`, `SuggestionChips`, `Slider`, `SegmentedControl`, `TextInput` (multiline), `List`, `SearchBar`, `BarChart` | `AppendRecord`, `ComputeSummary(Average, Streak)`, `SpeakText`, `ExportLocalFile(Json)` | `audio_mic`, `biometric_hsm`, `audio_speaker` |
| 6 | Zero-Cloud Expense & Receipt Vault | `zero_cloud_expense_vault` | `#F59E0B` | `Form`, `NumberInput`, `SegmentedControl`, `DatePicker`, `ProgressBar`, `BarChart`, `Table`, `Metric` | `AppendRecord`, `DeleteRecord`, `InvokePeripheral`, `ComputeSummary(Sum, PercentOfGoal)`, `ExportLocalFile(Csv)` | `camera_optical` (`document_ocr`) |
| 7 | Offline Pantry & Expiration QR Inventory | `offline_pantry_qr` | `#22C55E` | `SearchBar`, `KanbanBoard`, `Checklist`, `List`, `NumberInput`, `DatePicker`, `Button`, `Metric` | `AppendRecord`, `IncrementField`, `ToggleRecordField`, `DeleteRecord`, `InvokePeripheral`, `ComputeSummary(Count)` | `camera_optical` (`qr_barcode`) |
| 8 | Airplane-Mode Trail, Elevation & Emergency Strobe Log | `offline_trail_log` | `#E07A24` | `TabGroup`, `Metric`, `LineChart`, `Table`, `Toggle`, `Button`, `Card`, `Text` | `AppendRecord`, `SetStateValue`, `InvokePeripheral`, `ComputeSummary(Max, Count)`, `ExportLocalFile(Json)` | `local_gnss`, `environment_sensors`, `imu_motion`, `camera_optical` (`torch`), `system_telemetry` |
| 9 | Tactile Focus & Breathwork Pacer | `tactile_focus_pacer` | `#14B8A6` | `Timer`, `FlashcardDeck`, `SegmentedControl`, `Slider`, `ProgressBar`, `Metric`, `BarChart`, `Button` | `SetStateValue`, `AppendRecord`, `InvokePeripheral`, `ComputeSummary(Streak, Sum, PercentOfGoal)`, `SpeakText` | `haptics`, `audio_speaker` |
| 10 | Pocket USB-C / BLE Field Lab & ESP32 Hardware Console | `pocket_esp32_field_lab` | `#58A6FF` | `TabGroup`, `Grid`, `TextInput`, `SegmentedControl`, `Button`, `Table`, `LineChart`, `Metric`, `Markdown` | `AppendRecord`, `SetStateValue`, `DeleteRecord`, `InvokePeripheral`, `ComputeSummary(Count, Latest)`, `ExportLocalFile(Csv)` | `usb_host`, `ble_gatt` (Nordic UART), `system_telemetry` |

---

## 1. Private Migraine & Barometric Pressure Tracker

- **App ID:** `migraine_baro_tracker` · **Accent Hex:** `#8B5CF6`

### Ready-to-Speak Voice Morph Prompts
- **Create:** *"Become a private migraine tracker with a 1 to 10 pain slider, local barometric pressure reading in hectopascals, trigger tags, a trend chart, and a Markdown doctor report export."*
- **Live Follow-Up Morph:** *"Add a quick medication relief toggle and switch the accent color to calm indigo."*

### Generated Declarative UI Architecture (`UiNode`)
- Root `VStack` -> `TabGroup` (`log`, `trends`, `report`):
  - **Log Tab:** `Card` ("Current Pressure & Quick Capture") containing `HStack` of `Metric` (`latest_pressure_hpa`, unit `hPa`) + `Metric` (`avg_severity`, unit `/10`), `VoicePromptButton` ("Dictate Episode Note"), and `Form` (`submit_action_id: "log_episode"`) with `DatePicker` (`include_time: true`), `Slider` (`field: "severity"`, `min: 1`, `max: 10`, `step: 1`, `unit: "/10"`), `SegmentedControl` (`field: "aura"`, options `["None", "Visual", "Sensory", "Mixed"]`), `Toggle` (`field: "med_relief"`, label `"Relief Medication Taken"`), `NumberInput` (`field: "pressure_hpa"`, `min: 850`, `max: 1100`, `unit: "hPa"`), and `TextInput` (`field_key: "triggers"`, multiline `true`).
  - **Trends Tab:** `LineChart` (`series_key: "episodes"`, `x_field: "timestamp"`, `y_field: "severity"`), `LineChart` (`series_key: "episodes"`, `x_field: "timestamp"`, `y_field: "pressure_hpa"`).
  - **Report Tab:** `Markdown` summary note + `Button` (`action_id: "export_doctor_md"`, label `"Export Local Markdown Summary"`).

### SWL Workflow & Guardrails
- **Triggers:** `VoicePhrase("log migraine") -> log_episode`, `ButtonTap("export_btn") -> export_doctor_md`.
- **Actions:** `AppendRecord("episodes", ["timestamp", "severity", "aura", "pressure_hpa", "med_relief", "triggers"])`, `ComputeSummary(Average -> avg_severity)`, `ComputeSummary(Latest -> latest_pressure_hpa)`, `SpeakText("Logged severity {{severity}} out of 10 at {{pressure_hpa}} hectopascals.")`, `ExportLocalFile("episodes", Markdown)`.
- **Guardrails:** `NumericRange("severity", 1.0, 10.0)`, `NumericRange("pressure_hpa", 850.0, 1100.0)`, `MaxFieldLength("triggers", 500)`, `MaxRecordsPerCollection("episodes", 2000)`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`.

### Peripheral Capability Manifest (Deny-by-Default)
| Interface | Scope | User Confirmation | Command / Hardware Details |
|---|---|---|---|
| `environment_sensors` | `ForegroundSession` | Required (`user_confirmed: true`) | `PeripheralCommand::ReadImu { include_barometer: true, include_magnetometer: false }` (`Sensor.TYPE_PRESSURE` on Android / `CMAltimeter` on iOS). Gracefully falls back to manual `NumberInput` if barometer hardware is absent. |
| `audio_mic` | `ForegroundSession` | Required (`user_confirmed: true`) | Strictly local on-device STT for hands-free dark-room logging. |

### Privacy & Air-Gap Proof
- Sensitive neurological symptom history stays inside `<vault_dir>/apps/migraine_baro_tracker/data.enc`, encrypted with AES-256-GCM bound to AAD `(migraine_baro_tracker, data)`.
- Exports write strictly to a user-invoked local sandbox file via the OS Files/Share sheet; `cloud_bytes_sent` remains `0 B`.

---

## 2. BLE Heart Rate & Recovery Zone Coach (`0x2A37` + `0x2A19`)

- **App ID:** `ble_hr_recovery_coach` · **Accent Hex:** `#EF4444`

### Ready-to-Speak Voice Morph Prompts
- **Create:** *"Become a Bluetooth heart rate and recovery zone coach that connects to my chest strap, tracks live BPM and sensor battery, alerts me with haptics when I exceed Zone 3, and plots my session."*
- **Live Follow-Up Morph:** *"Add a target recovery ceiling selector for Zone 2, Zone 3, or Zone 4."*

### Generated Declarative UI Architecture (`UiNode`)
- Root `VStack`:
  - `Card` ("Live Chest Strap Telemetry"): `HStack` with `Metric` (`latest_bpm`, unit `BPM`), `Metric` (`max_bpm`, unit `BPM`), and `Metric` (`strap_battery_pct`, unit `%`).
  - `ProgressBar` (`label: "Zone Ceiling"`, `value_key: "latest_bpm"`, `goal: 165.0`, `unit: "BPM"`, `accent_hex: "#EF4444"`).
  - `SegmentedControl` (`field: "target_zone"`, options `["Zone 1 (<120)", "Zone 2 (120-140)", "Zone 3 (140-165)", "Zone 4 (165+)"]`, `action_id: "set_zone"`).
  - `LineChart` (`series_key: "hr_samples"`, `x_field: "elapsed_s"`, `y_field: "bpm"`, `max_points: 180`).
  - `HStack`: `Button` (`action_id: "log_hr_sample"`, label `"Capture Sample"`), `Button` (`action_id: "speak_zone_status"`, label `"Speak Status"`).

### SWL Workflow & Guardrails
- **Triggers:** `VoicePhrase("check heart rate") -> speak_zone_status`, `ButtonTap("speak_btn") -> speak_zone_status`.
- **Actions:** `AppendRecord("hr_samples", ["elapsed_s", "bpm", "rr_ms", "sensor_contact", "strap_battery_pct"])`, `SetStateValue("target_zone" <- "target_zone")`, `ComputeSummary(Average -> avg_bpm)`, `ComputeSummary(Max -> max_bpm)`, `ComputeSummary(PercentOfGoal { goal: 165.0 } -> zone_pct)`, `SpeakText("Current heart rate {{latest_bpm}} beats per minute. Strap battery {{strap_battery_pct}} percent.")`.
- **Guardrails:** `NumericRange("bpm", 25.0, 250.0)`, `NumericRange("strap_battery_pct", 0.0, 100.0)`, `MaxRecordsPerCollection("hr_samples", 10000)`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`.

### Peripheral Capability Manifest (Deny-by-Default)
| Interface | Scope | User Confirmation | Command / Hardware Details |
|---|---|---|---|
| `ble_gatt` | `ForegroundSession` | Required (`user_confirmed: true`) | Strict BLE Service UUID Allowlist: `0000180D-0000-1000-8000-00805F9B34FB` (Heart Rate Service) + `0000180F-0000-1000-8000-00805F9B34FB` (Battery Service). Decoded in pure Rust via `decode_ble_heart_rate_2a37` (8/16-bit BPM, contact bit, energy expended, RR intervals) and `decode_ble_battery_2a19`. |
| `haptics` | `ForegroundSession` | Optional (low-risk) | `TriggerHaptic { pattern: WarningDouble }` on zone overshoot; `SuccessPulse` on recovery target. |
| `audio_speaker` | `ForegroundSession` | Required (`user_confirmed: true`) | Local on-device TTS cues via `AVSpeechSynthesizer` / Android `TextToSpeech`. |

### Privacy & Air-Gap Proof
- `PeripheralPolicyEngine` fail-closes any BLE scan or GATT read outside the two allowlisted SIG service UUIDs (`BleServiceNotAllowlisted`).
- Raw Bluetooth MAC addresses are one-way SHA-256 hashed (`ble_<16 hex>`) in `AndroidPeripheralBridge.hashOpaqueDeviceId`, never persisted in plaintext, and never transmitted off-device (`0 B` cloud egress).

---

## 3. Tap-to-Log NFC Medication & Supplement Cabinet

- **App ID:** `nfc_med_cabinet` · **Accent Hex:** `#10B981`

### Ready-to-Speak Voice Morph Prompts
- **Create:** *"Become a tap-to-log NFC medication and supplement cabinet protected by Face ID or fingerprint, with a daily checklist, adherence streak, evening reminder at 8 PM, and bottle tap confirmation."*
- **Live Follow-Up Morph:** *"Add a table showing each dose timestamp and a toggle for taken with food."*

### Generated Declarative UI Architecture (`UiNode`)
- Root `VStack`:
  - `HStack`: `Metric` (`adherence_streak`, unit `days`), `Metric` (`doses_today`, unit `doses`).
  - `Card` ("NFC Bottle Check-In"): `Text` ("Hold phone near NDEF bottle tag to log dose locally."), `Toggle` (`field: "with_food"`, label `"Taken with Food"`), `Button` (`action_id: "record_nfc_dose"`, label `"Tap NFC Bottle Tag"`, `style: "primary"`).
  - `Checklist` (`title: "Today's Regimen"`, `collection: "regimen"`, `label_field: "name"`, `checked_field: "taken"`, `toggle_action_id: "toggle_dose"`, `add_action_id: "add_regimen_item"`).
  - `Table` (`title: "Recent Dose Ledger"`, `collection_key: "dose_log"`, columns: `timestamp`, `item_name`, `dose_mg`, `with_food`).

### SWL Workflow & Guardrails
- **Triggers:** `DailyReminder(hour: 20, minute: 0, label: "Evening regimen check-in") -> speak_remaining`, `VoicePhrase("log evening dose") -> record_nfc_dose`.
- **Actions:** `ToggleRecordField("regimen", key: "id", field: "taken")`, `AppendRecord("dose_log", ["timestamp", "item_name", "dose_mg", "with_food", "tag_verified"])`, `ComputeSummary(Streak -> adherence_streak)`, `ComputeSummary(Count -> doses_today)`, `SpeakText("Dose recorded. Current adherence streak is {{adherence_streak}} days.")`.
- **Guardrails:** `RequireNonEmptyField("item_name")`, `NumericRange("dose_mg", 0.1, 50000.0)`, `MaxFieldLength("item_name", 80)`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`.

### Peripheral Capability Manifest (Deny-by-Default)
| Interface | Scope | User Confirmation | Command / Hardware Details |
|---|---|---|---|
| `nfc_ndef` | `SingleShot` | Required (`user_confirmed: true`) | `PeripheralCommand::NfcReadTag` / `NfcWriteNdef` using Rust NFC Forum NDEF 1.0 codec (`encode_ndef_text_record` / `decode_ndef_message`, capped at `MAX_NDEF_PAYLOAD_BYTES = 65_536`). Foreground-only (`requires_foreground == true`). |
| `biometric_hsm` | `SingleShot` | Required (`user_confirmed: true`) | `PeripheralCommand::BiometricChallenge` before unlocking regimen history; keys sealed in Secure Enclave / StrongBox. |
| `haptics` | `ForegroundSession` | Optional (low-risk) | `TriggerHaptic { pattern: SuccessPulse }` upon valid NDEF dose confirmation. |

### Privacy & Air-Gap Proof
- Medication lists never sync to iCloud, Google Backup (`allowBackup="false"`, `data_extraction_rules.xml`), or third-party health clouds.
- `SingleShot` NFC and biometric grants automatically mark `consumed = true` immediately after one operation, preventing unauthorized re-use.

---

## 4. Home Vitals Hub (BLE Weight Scale `0x2A9D` + Health Thermometer `0x2A1C`)

- **App ID:** `home_vitals_hub` · **Accent Hex:** `#3B82F6`

### Ready-to-Speak Voice Morph Prompts
- **Create:** *"Become a private home vitals hub that reads my Bluetooth weight scale and fever thermometer, keeps separate tabs for weight and temperature charts, allows manual edits, and exports CSV."*
- **Live Follow-Up Morph:** *"Add min and max temperature metrics for the past week."*

### Generated Declarative UI Architecture (`UiNode`)
- Root `VStack` -> `TabGroup` (`weight`, `temp`, `history`):
  - **Weight Tab:** `HStack` (`Metric` `latest_weight_kg` unit `kg`, `Metric` `min_weight_kg` unit `kg`), `LineChart` (`series_key: "weight_log"`, `x_field: "date"`, `y_field: "weight_kg"`), `Form` (`submit_action_id: "log_weight"`) with `DatePicker`, `NumberInput` (`field: "weight_kg"`, `min: 20`, `max: 300`, `step: 0.1`, `unit: "kg"`).
  - **Temperature Tab:** `HStack` (`Metric` `latest_temp_c` unit `°C`, `Metric` `max_temp_c` unit `°C`), `LineChart` (`series_key: "temp_log"`, `x_field: "date"`, `y_field: "temp_c"`), `Form` (`submit_action_id: "log_temp"`) with `NumberInput` (`field: "temp_c"`, `min: 34.0`, `max: 43.0`, `step: 0.1`, `unit: "°C"`).
  - **History Tab:** `Table` (`collection_key: "weight_log"`, columns: `date`, `weight_kg`, `source`), `Button` (`action_id: "export_vitals_csv"`, label `"Export Local CSV"`).

### SWL Workflow & Guardrails
- **Triggers:** `ButtonTap("export_csv_btn") -> export_vitals_csv`, `VoicePhrase("log weight") -> log_weight`.
- **Actions:** `AppendRecord("weight_log", ["id", "date", "weight_kg", "source"])`, `UpdateRecord("weight_log", key: "id", ["weight_kg"])`, `AppendRecord("temp_log", ["id", "date", "temp_c", "site"])`, `ComputeSummary(Latest -> latest_weight_kg)`, `ComputeSummary(Min -> min_weight_kg)`, `ComputeSummary(Max -> max_temp_c)`, `ExportLocalFile("weight_log", Csv)`.
- **Guardrails:** `NumericRange("weight_kg", 20.0, 300.0)`, `NumericRange("temp_c", 34.0, 43.0)`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`.

### Peripheral Capability Manifest (Deny-by-Default)
| Interface | Scope | User Confirmation | Command / Hardware Details |
|---|---|---|---|
| `ble_gatt` | `SingleShot` | Required (`user_confirmed: true`) | Allowlisted to Bluetooth SIG `0000181D-0000-1000-8000-00805F9B34FB` (Weight Scale) + `00001809-0000-1000-8000-00805F9B34FB` (Health Thermometer). Pure-Rust decoders: `decode_ble_weight_2a9d` (SI/Imperial unit conversion) and `decode_ble_health_thermometer_2a1c` (full IEEE-11073 32-bit FLOAT mantissa/exponent parser). |

### Privacy & Air-Gap Proof
- Replaces vendor companion apps that require cloud accounts and ad trackers to read commodity BLE scales/thermometers.
- `SingleShot` BLE grant terminates immediately after capturing the measurement; audit ledger logs only `"access_granted"` with zero weight or temperature payloads.

---

## 5. Private Voice Mood & Sleep Journal

- **App ID:** `private_voice_journal` · **Accent Hex:** `#6366F1`

### Ready-to-Speak Voice Morph Prompts
- **Create:** *"Become a private voice mood and sleep journal locked behind biometric unlock, with a sleep hours bar chart, mood selector, searchable entries, and local JSON backup."*
- **Live Follow-Up Morph:** *"Add an energy slider from 1 to 5 and a bedtime reminder at 10:30 PM."*

### Generated Declarative UI Architecture (`UiNode`)
- Root `VStack`:
  - `HStack`: `Metric` (`avg_sleep_hrs`, unit `hrs`), `Metric` (`journal_streak`, unit `nights`).
  - `Card` ("Speak or Write Tonight's Reflection"): `VoicePromptButton` (`label: "Record Local Reflection"`, `prompt_hint: "Speak freely — 100% on-device"`, `action_id: "append_entry"`), `Form` (`submit_action_id: "append_entry"`) containing `SegmentedControl` (`field: "mood"`, options `["Calm", "Energized", "Tired", "Stressed", "Grateful"]`), `Slider` (`field: "sleep_hours"`, `min: 0`, `max: 14`, `step: 0.5`, `unit: "hrs"`), `Slider` (`field: "energy"`, `min: 1`, `max: 5`, `step: 1`, `unit: "/5"`), and `TextInput` (`field_key: "reflection"`, `multiline: true`).
  - `BarChart` (`title: "Recent Sleep (Hours)"`, `collection: "entries"`, `x_field: "date"`, `y_field: "sleep_hours"`, `max_bars: 14`).
  - `SearchBar` (`placeholder: "Search reflections or mood..."`, `target_collection: "entries"`, `filter_fields: ["mood", "reflection", "date"]`).
  - `List` (`title: "Encrypted Entries"`, `collection_key: "entries"`, item template `Card` + `Text`).
  - `Button` (`action_id: "export_journal_json"`, label `"Export Local JSON Archive"`).

### SWL Workflow & Guardrails
- **Triggers:** `DailyReminder(hour: 22, minute: 30, label: "Evening sleep & mood check-in") -> prompt_checkin`, `VoicePhrase("open sleep journal") -> prompt_checkin`.
- **Actions:** `AppendRecord("entries", ["date", "mood", "sleep_hours", "energy", "reflection"])`, `ComputeSummary(Average -> avg_sleep_hrs)`, `ComputeSummary(Streak -> journal_streak)`, `SpeakText("Entry saved locally. Your 14-day sleep average is {{avg_sleep_hrs}} hours.")`, `ExportLocalFile("entries", Json)`.
- **Guardrails:** `RequireNonEmptyField("mood")`, `NumericRange("sleep_hours", 0.0, 24.0)`, `MaxFieldLength("reflection", 4000)`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`.

### Peripheral Capability Manifest (Deny-by-Default)
| Interface | Scope | User Confirmation | Command / Hardware Details |
|---|---|---|---|
| `audio_mic` | `ForegroundSession` | Required (`user_confirmed: true`) | Local 16 kHz PCM capture (`AudioRecord` / `AVAudioEngine`) routed strictly through on-device speech recognition (`requiresOnDeviceRecognition = true` / `createOnDeviceSpeechRecognizer`). Fails closed if offline model is missing. |
| `biometric_hsm` | `SingleShot` | Required (`user_confirmed: true`) | Hardware biometric gate (Face ID / Touch ID / Android `BiometricPrompt`) before decrypting journal view. |
| `audio_speaker` | `ForegroundSession` | Required (`user_confirmed: true`) | Optional quiet spoken confirmation via local TTS. |

### Privacy & Air-Gap Proof
- Zero cloud transcription, zero LLM cloud APIs, zero plaintext journal files on disk (`SWMV` AES-256-GCM with fresh 96-bit random nonce on every atomic write).

---

## 6. Zero-Cloud Expense & Receipt Vault

- **App ID:** `zero_cloud_expense_vault` · **Accent Hex:** `#F59E0B`

### Ready-to-Speak Voice Morph Prompts
- **Create:** *"Become an encrypted expense and receipt vault with a $1,500 monthly budget progress bar, category bar chart, local receipt OCR button, numeric validation guardrails, and CSV export."*
- **Live Follow-Up Morph:** *"Add a quick delete button for mistakes and raise the monthly budget goal to $2,000."*

### Generated Declarative UI Architecture (`UiNode`)
- Root `VStack`:
  - `HStack`: `Metric` (`monthly_spend`, unit `USD`), `Metric` (`budget_used_pct`, unit `%`).
  - `ProgressBar` (`label: "Monthly Budget"`, `value_key: "monthly_spend"`, `goal: 1500.0`, `unit: "USD"`, `accent_hex: "#F59E0B"`).
  - `Card` ("Add Expense"): `Button` (`action_id: "scan_receipt_ocr"`, label `"Scan Receipt Locally (OCR)"`), `Form` (`submit_action_id: "add_expense"`) with `TextInput` (`field_key: "merchant"`, label `"Merchant"`), `NumberInput` (`field: "amount"`, `min: 0.01`, `max: 100000`, `step: 1.0`, `unit: "USD"`), `SegmentedControl` (`field: "category"`, options `["Groceries", "Dining", "Transit", "Bills", "Gear"]`), `DatePicker` (`field: "date"`, `include_time: false`).
  - `BarChart` (`title: "Recent Expenses"`, `collection: "expenses"`, `x_field: "category"`, `y_field: "amount"`, `max_bars: 12`).
  - `Table` (`title: "Ledger"`, `collection_key: "expenses"`, columns: `date`, `merchant`, `category`, `amount`).
  - `HStack`: `Button` (`action_id: "export_expenses_csv"`, label `"Export CSV"`), `Button` (`action_id: "delete_last_expense"`, label `"Delete Entry"`, `style: "destructive"`).

### SWL Workflow & Guardrails
- **Triggers:** `VoicePhrase("log expense") -> add_expense`, `ButtonTap("export_csv_btn") -> export_expenses_csv`.
- **Actions:** `AppendRecord("expenses", ["id", "date", "merchant", "category", "amount"])`, `DeleteRecord("expenses", key: "id")`, `ComputeSummary(Sum -> monthly_spend)`, `ComputeSummary(PercentOfGoal { goal: 1500.0 } -> budget_used_pct)`, `ExportLocalFile("expenses", Csv)`.
- **Guardrails:** `RequireNonEmptyField("merchant")`, `MaxFieldLength("merchant", 120)`, `NumericRange("amount", 0.01, 100000.0)`, `MaxRecordsPerCollection("expenses", 10000)`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`.

### Peripheral Capability Manifest (Deny-by-Default)
| Interface | Scope | User Confirmation | Command / Hardware Details |
|---|---|---|---|
| `camera_optical` | `SingleShot` | Required (`user_confirmed: true`) | `PeripheralCommand::CameraLocalCapture { mode: CameraCaptureMode::DocumentOcr }` — strictly on-device optical receipt text extraction (no cloud OCR upload). Manual entry works with zero camera grant. |

### Privacy & Air-Gap Proof
- Deterministic `NumericRange` prevents corrupted negative or `NaN`/infinite entries before touching `data.enc`.
- Financial spending history never touches bank aggregators, cloud receipt scanners, or ad attribution graphs (`0 B` cloud egress).

---

## 7. Offline Pantry & Expiration QR Inventory

- **App ID:** `offline_pantry_qr` · **Accent Hex:** `#22C55E`

### Ready-to-Speak Voice Morph Prompts
- **Create:** *"Become an offline pantry and expiration inventory with QR barcode scanning, a live search bar, quantity plus-one and minus-one controls, and a shopping restock checklist."*
- **Live Follow-Up Morph:** *"Add a quick filter for low-stock items and an expiration date picker."*

### Generated Declarative UI Architecture (`UiNode`)
- Root `VStack`:
  - `HStack`: `Metric` (`total_pantry_items`, unit `items`), `Metric` (`restock_needed`, unit `to buy`).
  - `SearchBar` (`placeholder: "Search pantry items, aisle, or barcode..."`, `target_collection: "pantry"`, `filter_fields: ["name", "location", "barcode"]`).
  - `Card` ("Quick Add or Scan"): `Button` (`action_id: "scan_barcode"`, label `"Scan Barcode / QR Locally"`), `Form` (`submit_action_id: "add_item"`) with `TextInput` (`field_key: "name"`), `NumberInput` (`field: "qty"`, `min: 0`, `max: 999`, `step: 1`), `DatePicker` (`field: "expires_on"`, `include_time: false`), `TextInput` (`field_key: "location"`, placeholder `"Shelf / Freezer"`).
  - `List` (`title: "Stock Inventory"`, `collection_key: "pantry"`, item template `HStack` with `Text`, `Button("+1" -> increment_qty)`, `Button("-1" -> decrement_qty)`, `Button("Remove" -> delete_item)`).
  - `Checklist` (`title: "Restock Shopping List"`, `collection: "restock"`, `label_field: "name"`, `checked_field: "purchased"`, `toggle_action_id: "toggle_restock"`, `add_action_id: "add_restock"`).

### SWL Workflow & Guardrails
- **Triggers:** `VoicePhrase("add pantry item") -> add_item`, `ButtonTap("scan_qr_btn") -> scan_barcode`.
- **Actions:** `AppendRecord("pantry", ["id", "name", "qty", "expires_on", "location", "barcode"])`, `IncrementField("pantry", key: "id", field: "qty", delta: 1.0)`, `IncrementField("pantry", key: "id", field: "qty", delta: -1.0)`, `DeleteRecord("pantry", key: "id")`, `ToggleRecordField("restock", key: "id", field: "purchased")`, `ComputeSummary(Count -> total_pantry_items)`.
- **Guardrails:** `RequireNonEmptyField("name")`, `NumericRange("qty", 0.0, 999.0)`, `MaxFieldLength("name", 100)`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`.

### Peripheral Capability Manifest (Deny-by-Default)
| Interface | Scope | User Confirmation | Command / Hardware Details |
|---|---|---|---|
| `camera_optical` | `SingleShot` | Required (`user_confirmed: true`) | `PeripheralCommand::CameraLocalCapture { mode: CameraCaptureMode::QrBarcode }` — purely local barcode/QR decode with `SingleShot` auto-expiry after each scan. |

### Privacy & Air-Gap Proof
- Works in basement pantries, grocery stores with poor reception, and offline cabins with zero barcode-lookup telemetry.

---

## 8. Airplane-Mode Trail, Elevation & Emergency Strobe Log

- **App ID:** `offline_trail_log` · **Accent Hex:** `#E07A24`

### Ready-to-Speak Voice Morph Prompts
- **Create:** *"Become an airplane-mode trail and elevation log that records satellite GPS waypoints, barometric pressure, compass heading, battery and thermal telemetry, and has an emergency flashlight torch toggle."*
- **Live Follow-Up Morph:** *"Add an elevation profile chart and local JSON GPX-style waypoint export."*

### Generated Declarative UI Architecture (`UiNode`)
- Root `VStack` -> `TabGroup` (`track`, `waypoints`, `safety`):
  - **Track Tab:** `HStack` (`Metric` `max_elevation_m` unit `m`, `Metric` `waypoint_count` unit `pts`), `Card` ("Live Offline Fix") showing `Text` (lat/lon/heading/hPa), `Button` (`action_id: "drop_waypoint"`, label `"Drop Satellite Waypoint"`, `style: "primary"`), `LineChart` (`series_key: "waypoints"`, `x_field: "idx"`, `y_field: "elevation_m"`).
  - **Waypoints Tab:** `Table` (`collection_key: "waypoints"`, columns: `idx`, `label`, `lat`, `lon`, `elevation_m`, `pressure_hpa`), `Button` (`action_id: "export_trail_json"`, label `"Export Offline JSON"`).
  - **Safety Tab:** `Card` ("Emergency Torch & Device Power") with `Toggle` (`field: "torch_on"`, label `"Rear LED Torch"`), `Metric` (`battery_pct`, unit `%`), `Metric` (`thermal_state`, unit `""`), `Button` (`action_id: "toggle_torch_state"`, label `"Update Torch / Telemetry"`).

### SWL Workflow & Guardrails
- **Triggers:** `VoicePhrase("drop waypoint") -> drop_waypoint`, `ButtonTap("drop_wp_btn") -> drop_waypoint`.
- **Actions:** `AppendRecord("waypoints", ["idx", "label", "lat", "lon", "elevation_m", "pressure_hpa", "heading_deg"])`, `SetStateValue("torch_on" <- "torch_on")`, `ComputeSummary(Max -> max_elevation_m)`, `ComputeSummary(Count -> waypoint_count)`, `ExportLocalFile("waypoints", Json)`.
- **Guardrails:** `NumericRange("lat", -90.0, 90.0)`, `NumericRange("lon", -180.0, 180.0)`, `NumericRange("elevation_m", -500.0, 9000.0)`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`.

### Peripheral Capability Manifest (Deny-by-Default)
| Interface | Scope | User Confirmation | Command / Hardware Details |
|---|---|---|---|
| `local_gnss` | `ForegroundSession` | Required (`user_confirmed: true`) | `PeripheralCommand::ReadLocalGnss { accuracy: GnssAccuracy::Fine }` — passive satellite GNSS fix only (foreground-only; zero network A-GPS exfiltration). |
| `environment_sensors` | `ForegroundSession` | Required (`user_confirmed: true`) | `ReadImu { include_barometer: true, include_magnetometer: true }` for barometric altitude stability. |
| `imu_motion` | `ForegroundSession` | Required (`user_confirmed: true`) | 3-axis accelerometer + magnetometer compass heading (`magnetometer_ut`). |
| `camera_optical` | `SingleShot` | Required (`user_confirmed: true`) | `PeripheralCommand::CameraTorch { enabled }` (`CameraManager.setTorchMode` / `AVCaptureDevice.torchMode`). |
| `system_telemetry` | `ForegroundSession` | Optional (low-risk) | `PeripheralCommand::ReadSystemTelemetry` for battery %, thermal posture, and free storage on long hikes. |

### Privacy & Air-Gap Proof
- Designed explicitly for **Airplane Mode**: GPS coordinates are never logged in `PeripheralAuditEntry` (zero-PII audit ledger) and never leave the encrypted vault.

---

## 9. Tactile Focus & Breathwork Pacer

- **App ID:** `tactile_focus_pacer` · **Accent Hex:** `#14B8A6`

### Ready-to-Speak Voice Morph Prompts
- **Create:** *"Become a tactile focus and breathwork pacer with a 25-minute Pomodoro timer, a 4-7-8 breathing mode using gentle haptic waves, spoken completion cues, daily goal progress bar, and streak counter."*
- **Live Follow-Up Morph:** *"Add a bar chart of completed focus minutes over the last 7 days."*

### Generated Declarative UI Architecture (`UiNode`)
- Root `VStack`:
  - `HStack`: `Metric` (`focus_streak`, unit `sessions`), `Metric` (`minutes_today`, unit `min`).
  - `ProgressBar` (`label: "Daily Deep Focus Goal"`, `value_key: "minutes_today"`, `goal: 120.0`, `unit: "min"`, `accent_hex: "#14B8A6"`).
  - `Card` ("Session Mode"): `SegmentedControl` (`field: "mode"`, options `["Pomodoro 25m", "Deep Work 50m", "Box Breath 4-4-4-4", "Calm 4-7-8"]`, `action_id: "set_mode"`), `Slider` (`field: "haptic_intensity"`, `min: 0.2`, `max: 1.0`, `step: 0.1`, `value: 0.7`, `action_id: "set_intensity"`).
  - `Timer` (`label: "Active Focus / Breath Interval"`, `duration_seconds: 1500`, `on_complete_action_id: "complete_session"`).
  - `BarChart` (`title: "Last 7 Days (Minutes)"`, `collection: "sessions"`, `x_field: "day"`, `y_field: "minutes"`, `max_bars: 7`).
  - `Button` (`action_id: "speak_summary"`, label `"Speak Daily Progress"`).

### SWL Workflow & Guardrails
- **Triggers:** `VoicePhrase("start focus session") -> set_mode`, `ButtonTap("speak_btn") -> speak_summary`.
- **Actions:** `SetStateValue("mode" <- "mode")`, `SetStateValue("haptic_intensity" <- "haptic_intensity")`, `AppendRecord("sessions", ["day", "mode", "minutes", "completed"])`, `ComputeSummary(Streak -> focus_streak)`, `ComputeSummary(Sum -> minutes_today)`, `ComputeSummary(PercentOfGoal { goal: 120.0 } -> goal_pct)`, `SpeakText("Session complete. You have logged {{minutes_today}} focus minutes today with a {{focus_streak}} session streak.")`.
- **Guardrails:** `NumericRange("minutes", 1.0, 240.0)`, `NumericRange("haptic_intensity", 0.05, 1.0)`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`.

### Peripheral Capability Manifest (Deny-by-Default)
| Interface | Scope | User Confirmation | Command / Hardware Details |
|---|---|---|---|
| `haptics` | `ForegroundSession` | Optional (low-risk) | `TriggerHaptic { pattern: BreathingWave }` (rhythmic inhale/exhale amplitude ramp via iOS `CoreHaptics` / Android `VibratorManager` `VibrationEffect.createWaveform`), plus `Click` and `SuccessPulse` at interval transitions. |
| `audio_speaker` | `ForegroundSession` | Required (`user_confirmed: true`) | Local on-device TTS synced with Phi's 10-viseme mouth animation. |

### Privacy & Air-Gap Proof
- Zero background timers phone-homing telemetry, zero subscription nag screens, zero cloud accounts (`0 B` cloud egress).

---

## 10. Pocket USB-C / BLE Field Lab & ESP32 Hardware Console

- **App ID:** `pocket_esp32_field_lab` · **Accent Hex:** `#58A6FF`

### Ready-to-Speak Voice Morph Prompts
- **Create:** *"Become a pocket ESP32 and USB-C sensor field lab console over Bluetooth Nordic UART and Android USB Host serial, with a live telemetry line chart, command input, packet table, and CSV export."*
- **Live Follow-Up Morph:** *"Add a quick Clear Log button and show my phone's battery and thermal status."*

### Generated Declarative UI Architecture (`UiNode`)
- Root `VStack` -> `TabGroup` (`console`, `plot`, `diagnostics`):
  - **Console Tab:** `SegmentedControl` (`field: "transport"`, options `["BLE Nordic UART", "USB-C Host (Android)"]`, `action_id: "set_transport"`), `HStack` (`TextInput` `field_key: "cmd_text"` + `Button` `action_id: "log_tx_frame"` label `"Send"`), `Table` (`title: "Captured Frames"`, `collection_key: "frames"`, columns: `seq`, `dir`, `transport`, `value`, `raw_hex`).
  - **Plot Tab:** `HStack` (`Metric` `frame_count` unit `frames`, `Metric` `latest_reading` unit `val`), `LineChart` (`series_key: "frames"`, `x_field: "seq"`, `y_field: "value"`, `max_points: 120`), `HStack` (`Button` `action_id: "export_frames_csv"` label `"Export CSV"`, `Button` `action_id: "delete_frame"` label `"Delete Frame"` style `"destructive"`).
  - **Diagnostics Tab:** `Markdown` ("USB-IF Class Policy: Android USB Host permits CDC Serial `0x02`/`0x0A`, HID `0x03`, Audio/MIDI `0x01`, Mass Storage `0x08`, and Vendor-Specific `0xFF` with VID allowlisting. On iOS, standard apps use BLE Nordic UART `6E400001-...` without MFi restrictions."), `Metric` (`battery_pct`, unit `%`), `Metric` (`thermal_state`, unit `""`).

### SWL Workflow & Guardrails
- **Triggers:** `VoicePhrase("export telemetry") -> export_frames_csv`, `ButtonTap("export_csv_btn") -> export_frames_csv`.
- **Actions:** `SetStateValue("transport" <- "transport")`, `AppendRecord("frames", ["seq", "dir", "transport", "value", "raw_hex"])`, `DeleteRecord("frames", key: "seq")`, `ComputeSummary(Count -> frame_count)`, `ComputeSummary(Latest -> latest_reading)`, `ExportLocalFile("frames", Csv)`.
- **Guardrails:** `MaxFieldLength("raw_hex", 512)`, `MaxRecordsPerCollection("frames", 5000)`, `ForbidNetworkEgress`, `RequireLocalStorageOnly`.

### Peripheral Capability Manifest (Deny-by-Default)
| Interface | Scope | User Confirmation | Command / Hardware Details |
|---|---|---|---|
| `usb_host` | `PinnedMicroApp { max_ttl_secs: 1800 }` | Required (`user_confirmed: true`) | **Android USB-C OTG / Host:** `PeripheralCommand::UsbEnumerate` & `UsbTransfer` (bounded to `DEFAULT_MAX_USB_TRANSFER_BYTES = 4_096`, validated via `validate_usb_endpoint`) with explicit `allowed_usb_vids` allowlist (e.g., `0x303A` Espressif ESP32-S3, `0x10C4` Silicon Labs CP210x, `0x1A86` WCH CH340). Fail-closed `UsbVidNotAllowlisted` for any unlisted VID! *(Honest iOS Note: iOS restricts raw USB CDC/serial outside MFi/DriverKit; iOS devices use the BLE Nordic UART transport below seamlessly.)* |
| `ble_gatt` | `PinnedMicroApp { max_ttl_secs: 1800 }` | Required (`user_confirmed: true`) | **Cross-Platform iOS + Android:** Allowlisted strictly to Nordic UART Service `6E400001-B5A3-F393-E0A9-E50E24DCCA9E` (`RX 6E400002` write, `TX 6E400003` notify). |
| `system_telemetry` | `ForegroundSession` | Optional (low-risk) | `ReadSystemTelemetry` for field-bench thermal & battery monitoring. |

### Privacy & Air-Gap Proof
- Built for air-gapped industrial benches, labs, and hardware prototyping: zero cloud serial bridges, bounded 30-minute TTL grant (`PinnedMicroApp { max_ttl_secs: 1800 }`), one-tap panic kill-switch (`sw_mobile_peripherals_revoke(handle, NULL)`), and zero-PII audit log (never records raw hex frames in audit history).
