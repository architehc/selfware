import CryptoKit
import Foundation
import SelfwareCoreBridge
import SwiftUI

#if os(iOS) && canImport(UIKit)
import UIKit
#endif

// MARK: - 1. Canonical v4.7 100-App Archetype Families & Catalog

/// Canonical v4.7 10 application archetype families covering consumer App Store icons and
/// sovereign offline-first SaaS / RevOps / IoT workflows.
public enum AppArchetypeFamily: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case productivityTime = "productivity_time"
    case saasRevopsWork = "saas_revops_work"
    case financeLedgerPq = "finance_ledger_pq"
    case healthFitnessBio = "health_fitness_bio"
    case journalCalmComms = "journal_calm_comms"
    case mediaAudioCreative = "media_audio_creative"
    case travelMapsWeather = "travel_maps_weather"
    case shoppingHomeLife = "shopping_home_life"
    case learningMusicStudy = "learning_music_study"
    case iotHardwareDev = "iot_hardware_dev"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .productivityTime: return "Productivity & Time"
        case .saasRevopsWork: return "SaaS & RevOps"
        case .financeLedgerPq: return "Finance & PQ Ledger"
        case .healthFitnessBio: return "Health & Bio"
        case .journalCalmComms: return "Journal & Calm"
        case .mediaAudioCreative: return "Media & Creative"
        case .travelMapsWeather: return "Travel & Weather"
        case .shoppingHomeLife: return "Shopping & Home"
        case .learningMusicStudy: return "Learning & Music"
        case .iotHardwareDev: return "IoT & Hardware Dev"
        }
    }

    public var sfSymbolName: String {
        switch self {
        case .productivityTime: return "calendar.badge.clock"
        case .saasRevopsWork: return "chart.bar.doc.horizontal"
        case .financeLedgerPq: return "lock.shield"
        case .healthFitnessBio: return "heart.text.square"
        case .journalCalmComms: return "book.closed"
        case .mediaAudioCreative: return "waveform.and.mic"
        case .travelMapsWeather: return "map"
        case .shoppingHomeLife: return "cart"
        case .learningMusicStudy: return "guitars"
        case .iotHardwareDev: return "cpu"
        }
    }

    public var defaultPalette: PaletteGenomeOption {
        switch self {
        case .productivityTime: return .calmTimeline
        case .saasRevopsWork: return .tactilePlay
        case .financeLedgerPq: return .swissFinance
        case .healthFitnessBio: return .midnightEmerald
        case .journalCalmComms: return .warmPaper
        case .mediaAudioCreative: return .oledFocus
        case .travelMapsWeather: return .solarAmber
        case .shoppingHomeLife: return .materialYouSeed
        case .learningMusicStudy: return .tactilePlay
        case .iotHardwareDev: return .brutalistInk
        }
    }

    public var defaultFont: FontPairGenomeOption {
        switch self {
        case .productivityTime: return .softRounded
        case .saasRevopsWork: return .compactPro
        case .financeLedgerPq: return .swissFinance
        case .healthFitnessBio: return .studioGrotesk
        case .journalCalmComms: return .editorialSerif
        case .mediaAudioCreative: return .studioGrotesk
        case .travelMapsWeather: return .systemClean
        case .shoppingHomeLife: return .systemClean
        case .learningMusicStudy: return .softRounded
        case .iotHardwareDev: return .terminalMono
        }
    }

    public var recommendedIosBadge: IosDeviceFeatureBadge {
        switch self {
        case .productivityTime: return .liveActivity
        case .saasRevopsWork: return .appleVisionOcr
        case .financeLedgerPq: return .secureEnclave
        case .healthFitnessBio: return .barometer
        case .journalCalmComms: return .coreHaptics
        case .mediaAudioCreative: return .applePencil
        case .travelMapsWeather: return .barometer
        case .shoppingHomeLife: return .appleVisionOcr
        case .learningMusicStudy: return .applePencil
        case .iotHardwareDev: return .secureEnclave
        }
    }
}

/// Compact metadata preview for each of the 100 canonical v4.7 sovereign micro-app archetypes.
public struct ArchetypeQuickPreview: Identifiable, Hashable, Sendable {
    public let index: Int
    public let id: String
    public let family: AppArchetypeFamily
    public let displayName: String
    public let referenceIconName: String
    public let sfSymbol: String
    public let defaultPalette: PaletteGenomeOption
    public let defaultFont: FontPairGenomeOption
    public let defaultDensity: DensityOption
    public let heroMetricLabel: String
    public let heroMetricValue: String
    public let chartSummary: String
    public let quickAddLabel: String
    public let sampleItems: [String]
    public let bottomCtaLabel: String
    public let highlightedBadge: IosDeviceFeatureBadge

    public init(
        index: Int,
        id: String,
        family: AppArchetypeFamily,
        displayName: String,
        referenceIconName: String,
        sfSymbol: String? = nil,
        defaultPalette: PaletteGenomeOption? = nil,
        defaultFont: FontPairGenomeOption? = nil,
        defaultDensity: DensityOption = .cozy,
        heroMetricLabel: String,
        heroMetricValue: String,
        chartSummary: String,
        quickAddLabel: String,
        sampleItems: [String],
        bottomCtaLabel: String,
        highlightedBadge: IosDeviceFeatureBadge? = nil
    ) {
        self.index = index
        self.id = id
        self.family = family
        self.displayName = displayName
        self.referenceIconName = referenceIconName
        self.sfSymbol = sfSymbol ?? family.sfSymbolName
        self.defaultPalette = defaultPalette ?? family.defaultPalette
        self.defaultFont = defaultFont ?? family.defaultFont
        self.defaultDensity = defaultDensity
        self.heroMetricLabel = heroMetricLabel
        self.heroMetricValue = heroMetricValue
        self.chartSummary = chartSummary
        self.quickAddLabel = quickAddLabel
        self.sampleItems = sampleItems
        self.bottomCtaLabel = bottomCtaLabel
        self.highlightedBadge = highlightedBadge ?? family.recommendedIosBadge
    }

    /// Representative featured archetypes surfaced in the quick switcher bar (spanning all 10 families).
    public static let featuredShowcaseIds: [String] = [
        "tiimo_visual_timeline",
        "hubspot_crm_deal_pipeline",
        "bevel_recovery_readiness",
        "copilot_cashflow_ledger",
        "focus_friend_timer_companion",
        "notion_blocks_knowledge_wiki",
        "linear_sprint_issue_tracker",
        "polarsteps_trip_journal_map",
        "guitar_wiz_chord_tuner_trainer",
        "camscanner_vision_pdf_vault",
        "apple_home_matter_scene_hub",
    ]

    /// Full canonical 100-archetype v4.7 registry (10 families x 10 archetypes = 100 unique IDs).
    public static let catalog100: [ArchetypeQuickPreview] = {
        let specs: [(AppArchetypeFamily, String, String, String, String, String, String)] = [
            // 1. productivity_time (1..10)
            (.productivityTime, "tiimo_visual_timeline", "Tiimo Visual Timeline", "Tiimo", "Focus Block", "42m left", "Start Focus Block"),
            (.productivityTime, "focus_friend_timer_companion", "Focus Friend Companion", "Focus Friend", "Deep Streak", "4 sessions", "Grow Companion"),
            (.productivityTime, "notion_blocks_knowledge_wiki", "Notion Blocks Wiki", "Notion", "Synced Pages", "128 local", "New Block Page"),
            (.productivityTime, "camscanner_vision_pdf_vault", "CamScanner OCR Vault", "CamScanner", "OCR Scans", "19 PDFs", "Scan Document"),
            (.productivityTime, "things_gtd_inbox_tasks", "Things GTD Inbox", "Things 3", "Today Queue", "6 tasks", "Capture Task"),
            (.productivityTime, "fantastical_agenda_timeblock", "Fantastical Agenda", "Fantastical", "Next Event", "14:30 Sync", "Add Timeblock"),
            (.productivityTime, "obsidian_local_graph_notes", "Obsidian Local Graph", "Obsidian", "Backlinks", "342 notes", "Create Note"),
            (.productivityTime, "structured_day_planner", "Structured Day Plan", "Structured", "Energy Budget", "78% open", "Schedule Slot"),
            (.productivityTime, "toggl_billable_time_tracker", "Toggl Billable Timer", "Toggl Track", "Billable Today", "5h 20m", "Log Session"),
            (.productivityTime, "forest_deep_work_pomodoro", "Forest Pomodoro Grove", "Forest", "Trees Grown", "12 today", "Plant 25m Tree"),

            // 2. saas_revops_work (11..20)
            (.saasRevopsWork, "hubspot_crm_deal_pipeline", "HubSpot Deal Pipeline", "HubSpot Sales", "Weighted Pipe", "$284K", "Advance Deal Stage"),
            (.saasRevopsWork, "linear_sprint_issue_tracker", "Linear Sprint Tracker", "Linear", "Cycle Velocity", "92% done", "Create Issue"),
            (.saasRevopsWork, "stripe_mrr_revenue_cockpit", "Stripe MRR Cockpit", "Stripe", "Net MRR", "$48.2K", "Inspect Churn"),
            (.saasRevopsWork, "zendesk_support_sla_queue", "Zendesk SLA Queue", "Zendesk", "First Reply", "11m median", "Triage Ticket"),
            (.saasRevopsWork, "airtable_ops_relational_grid", "Airtable Ops Grid", "Airtable", "Active Records", "1,420 rows", "Add Record"),
            (.saasRevopsWork, "jira_release_burndown_board", "Jira Release Board", "Jira", "Release Gate", "3 blockers", "Update Sprint"),
            (.saasRevopsWork, "gong_call_discovery_scorecard", "Gong Discovery Card", "Gong", "Talk Ratio", "41% rep", "Score Call"),
            (.saasRevopsWork, "intercom_customer_health_hub", "Intercom Health Hub", "Intercom", "Health Score", "94 / 100", "Flag Renewal"),
            (.saasRevopsWork, "datadog_incident_oncall_pager", "Incident On-Call Pager", "PagerDuty", "Open SEV-1", "0 active", "Ack Incident"),
            (.saasRevopsWork, "figma_design_review_handoff", "Figma Review Handoff", "Figma", "Spec Parity", "100% tokens", "Approve Spec"),

            // 3. finance_ledger_pq (21..30)
            (.financeLedgerPq, "copilot_cashflow_ledger", "Copilot Cashflow Ledger", "Copilot", "Safe to Spend", "$1,420", "Log Transaction"),
            (.financeLedgerPq, "ynab_zero_based_envelopes", "YNAB Zero Envelopes", "YNAB", "Unassigned", "$340.00", "Assign Dollars"),
            (.financeLedgerPq, "monarch_net_worth_balance", "Monarch Net Worth", "Monarch", "Net Worth", "+6.4% MoM", "Reconcile Account"),
            (.financeLedgerPq, "splitwise_shared_tab_ledger", "Splitwise Shared Tab", "Splitwise", "Settled Net", "+$84.50", "Split Expense"),
            (.financeLedgerPq, "mercury_treasury_runway_desk", "Mercury Runway Desk", "Mercury", "Cash Runway", "19.5 mos", "Export Cashflow"),
            (.financeLedgerPq, "expensify_receipt_ocr_claims", "Expensify OCR Claims", "Expensify", "Pending Claims", "$612.80", "Capture Receipt"),
            (.financeLedgerPq, "sovereign_pq_multisig_vault", "Sovereign PQ Vault", "Selfware PQ", "ML-DSA-65", "2-of-3 OK", "Sign PQ Receipt"),
            (.financeLedgerPq, "invoice_freelance_ar_tracker", "Freelance Invoice AR", "FreshBooks", "A/R Outstanding", "$4,850", "Generate Invoice"),
            (.financeLedgerPq, "tax_quarterly_deduction_log", "Quarterly Tax Ledger", "Keeper", "Deductible YTD", "$8,910", "Tag Deduction"),
            (.financeLedgerPq, "subscription_renewal_radar", "Subscription Radar", "Rocket Money", "Monthly Burn", "$146 / mo", "Cancel Renewal"),

            // 4. health_fitness_bio (31..40)
            (.healthFitnessBio, "bevel_recovery_readiness", "Bevel Recovery Coach", "Bevel", "Recovery Score", "87% Peak", "Log Readiness"),
            (.healthFitnessBio, "gentler_streak_activity_load", "Gentler Activity Path", "Gentler Streak", "Path Status", "Optimal", "Log Workout"),
            (.healthFitnessBio, "strava_pace_splits_telemetry", "Strava Pace Telemetry", "Strava", "Threshold Pace", "4:28 /km", "Start Split Timer"),
            (.healthFitnessBio, "macrofactor_nutrition_macros", "MacroFactor Macros", "MacroFactor", "Protein Goal", "142 / 165g", "Quick Add Meal"),
            (.healthFitnessBio, "hevy_strength_rep_logger", "Hevy Strength Logger", "Hevy", "Session Volume", "14,250 lb", "Log Next Set"),
            (.healthFitnessBio, "oura_sleep_stage_hygiene", "Oura Sleep Hygiene", "Oura", "Sleep Efficiency", "91% Deep", "Set Bedtime"),
            (.healthFitnessBio, "migraine_barometer_trigger_log", "Migraine Pressure Log", "Migraine Buddy", "Barometer", "1008 hPa", "Log Aura Trigger"),
            (.healthFitnessBio, "polypharmacy_dose_guardrail", "Medisafe Dose Guard", "Medisafe", "Adherence", "100% AM", "Confirm Dose"),
            (.healthFitnessBio, "hydration_electrolyte_coach", "Waterllama Hydration", "Waterllama", "Hydration", "2.1 / 2.8 L", "Add 250 mL"),
            (.healthFitnessBio, "pediatric_fever_triage_board", "Pediatric Fever Board", "Huckleberry", "Last Reading", "37.2 °C", "Record Temp"),

            // 5. journal_calm_comms (41..50)
            (.journalCalmComms, "day_one_encrypted_journal", "Day One Vault Journal", "Day One", "Entry Streak", "64 days", "New Entry"),
            (.journalCalmComms, "stoic_morning_reflection_deck", "Stoic Reflection Deck", "Stoic", "Daily Prompt", "Control", "Write Reflection"),
            (.journalCalmComms, "how_we_feel_emotion_compass", "How We Feel Compass", "How We Feel", "Check-In", "Grounded", "Log Mood"),
            (.journalCalmComms, "headspace_breath_pacing_pad", "Headspace Breath Pad", "Headspace", "Box Cycle", "4-4-4-4s", "Begin Breathing"),
            (.journalCalmComms, "waking_up_meditation_timer", "Waking Up Bell Timer", "Waking Up", "Mindful Mins", "20m sit", "Start Bell"),
            (.journalCalmComms, "signal_local_contact_vault", "Signal Contact Vault", "Signal", "Verified Keys", "14 peers", "Verify Safety Key"),
            (.journalCalmComms, "clay_relationship_cadence_crm", "Clay People Cadence", "Clay", "Due Catch-Ups", "3 friends", "Log Note"),
            (.journalCalmComms, "gratitude_voice_memo_diary", "Voice Gratitude Diary", "Presently", "Voice Memos", "38 local", "Record Gratitude"),
            (.journalCalmComms, "family_caregiver_shift_log", "Caregiver Shift Log", "Nara Baby", "Last Handoff", "2h 10m ago", "Log Handoff"),
            (.journalCalmComms, "offline_crisis_safety_card", "Offline Safety Card", "SafePlace", "ICE Contacts", "3 pinned", "Open Calm Plan"),

            // 6. media_audio_creative (51..60)
            (.mediaAudioCreative, "halide_manual_exposure_log", "Halide Exposure Log", "Halide", "ISO / Shutter", "ISO 100 · 1/250", "Save Film Roll"),
            (.mediaAudioCreative, "kino_pro_video_lut_slate", "Kino Pro LUT Slate", "Kino", "Active LUT", "Apple Log", "Mark Take"),
            (.mediaAudioCreative, "pocket_casts_offline_queue", "Pocket Casts Queue", "Pocket Casts", "Downloaded", "6h 15m", "Play Next"),
            (.mediaAudioCreative, "voice_memos_studio_transcript", "Ferrite Voice Studio", "Ferrite", "Transcripts", "100% local", "Record Marker"),
            (.mediaAudioCreative, "procreate_palette_swatch_book", "Procreate Swatch Book", "Procreate", "Saved Palettes", "24 sets", "Sample Color"),
            (.mediaAudioCreative, "mockup_wireframe_play_canvas", "Play Wireframe Canvas", "Play / Mockup", "Frame Rate", "120 Hz", "Add Component"),
            (.mediaAudioCreative, "letterboxd_film_watchlist_log", "Letterboxd Watchlist", "Letterboxd", "Films 2026", "47 logged", "Rate Film"),
            (.mediaAudioCreative, "readwise_highlight_digest", "Readwise Local Digest", "Readwise", "Daily Review", "5 quotes", "Capture Quote"),
            (.mediaAudioCreative, "vinyl_crate_discogs_catalog", "Vinyl Crate Catalog", "Discogs", "Pressings", "184 LPs", "Scan Barcode"),
            (.mediaAudioCreative, "podcast_episode_show_notes", "Overcast Show Notes", "Overcast", "Bookmarks", "19 clips", "Clip Timestamp"),

            // 7. travel_maps_weather (61..70)
            (.travelMapsWeather, "polarsteps_trip_journal_map", "Polarsteps Trip Map", "Polarsteps", "Trip Distance", "1,840 km", "Pin Stop"),
            (.travelMapsWeather, "flighty_boarding_gate_radar", "Flighty Gate Radar", "Flighty", "Departure", "Gate B14 · On Time", "Check Boarding"),
            (.travelMapsWeather, "carrot_hyperlocal_barometer", "CARROT Barometer", "CARROT Weather", "Pressure Trend", "-3.2 hPa/3h", "Log Sky Note"),
            (.travelMapsWeather, "alltrails_offline_topo_pack", "AllTrails Topo Pack", "AllTrails", "Elevation Gain", "+640 m", "Drop Waypoint"),
            (.travelMapsWeather, "wanderlog_day_itinerary_kit", "Wanderlog Itinerary", "Wanderlog", "Day 3 Stops", "5 pinned", "Add Place"),
            (.travelMapsWeather, "packpoint_smart_luggage_list", "PackPoint Luggage", "PackPoint", "Packed Items", "22 / 26", "Check Bag"),
            (.travelMapsWeather, "xe_offline_fx_rate_converter", "XE Offline FX Desk", "XE Currency", "USD -> EUR", "0.918 cached", "Swap Pair"),
            (.travelMapsWeather, "citymapper_transit_transfers", "Citymapper Transfers", "Citymapper", "Saved Routes", "8 lines", "Pin Station"),
            (.travelMapsWeather, "sunseeker_golden_hour_compass", "Lumy Golden Hour", "Lumy", "Golden Hour", "18:42 Local", "Set Photo Alert"),
            (.travelMapsWeather, "roadtrip_ev_fuel_stop_log", "EV Roadtrip Stop Log", "ABRP", "Battery Reserve", "74% SoC", "Log Charge Stop"),

            // 8. shopping_home_life (71..80)
            (.shoppingHomeLife, "anylist_grocery_aisle_cart", "AnyList Grocery Cart", "AnyList", "Cart Remaining", "9 items", "Add Grocery"),
            (.shoppingHomeLife, "paprika_pantry_recipe_scaler", "Paprika Recipe Scaler", "Paprika", "Scaled Yield", "4 servings", "Start Cook Timer"),
            (.shoppingHomeLife, "planta_greenhouse_care_log", "Planta Care Schedule", "Planta", "Water Today", "3 plants", "Mark Watered"),
            (.shoppingHomeLife, "sweepy_home_chore_rotation", "Sweepy Home Rotation", "Sweepy", "Home Freshness", "88% clean", "Complete Chore"),
            (.shoppingHomeLife, "under_my_roof_asset_warranty", "Home Warranty Vault", "Under My Roof", "Insured Assets", "$42.5K", "Scan Serial"),
            (.shoppingHomeLife, "espresso_dialin_extraction_lab", "Espresso Dial-In Lab", "Beanconqueror", "Shot Yield", "18g -> 36g / 29s", "Pull Shot Timer"),
            (.shoppingHomeLife, "pet_vet_vaccine_weight_vault", "Pet Vet & Weight Vault", "11pets", "Next Vaccine", "In 42 days", "Log Feeding"),
            (.shoppingHomeLife, "vehicle_service_mileage_book", "Vehicle Mileage Book", "Fuelly", "Avg Economy", "38.4 mpg", "Log Fill-Up"),
            (.shoppingHomeLife, "wardrobe_capsule_outfit_grid", "Capsule Wardrobe Grid", "Indyx", "Cost / Wear", "$6.20 avg", "Log Outfit"),
            (.shoppingHomeLife, "gift_vault_budget_wishlist", "Gift Budget Wishlist", "Giftster", "Gift Budget", "$210 left", "Add Gift Idea"),

            // 9. learning_music_study (81..90)
            (.learningMusicStudy, "guitar_wiz_chord_tuner_trainer", "Guitar Wiz Chord Lab", "Guitar Wiz", "Tuning", "E A D G B E", "Practice Progression"),
            (.learningMusicStudy, "anki_spaced_repetition_decks", "Anki Spaced Review", "Anki", "Due Cards", "34 cards", "Start Review"),
            (.learningMusicStudy, "duolingo_daily_vocab_streak", "Daily Vocab Streak", "Duolingo", "Active Streak", "112 days", "Practice 5m"),
            (.learningMusicStudy, "goodnotes_pencil_study_cards", "Goodnotes Study Deck", "Goodnotes", "Ink Notebooks", "9 decks", "Sketch Card"),
            (.learningMusicStudy, "storygraph_book_reading_log", "StoryGraph Reading", "StoryGraph", "2026 Goal", "18 / 30 books", "Log Pages"),
            (.learningMusicStudy, "forscore_sheet_music_setlist", "forScore Setlist", "forScore", "Rehearsal Set", "8 charts", "Annotate Score"),
            (.learningMusicStudy, "metronome_tempo_polyrhythm_pad", "Polyrhythm Metronome", "Soundbrenner", "Tempo", "116 BPM · 5/4", "Tap Tempo"),
            (.learningMusicStudy, "chess_opening_tactics_drill", "Chess Tactics Drill", "Lichess", "Puzzle Rating", "1845 Elo", "Next Puzzle"),
            (.learningMusicStudy, "math_formula_flash_sandbox", "Math Formula Sandbox", "Brilliant", "Mastery", "14 proofs", "Run Drill"),
            (.learningMusicStudy, "speech_pronunciation_coach", "Pronunciation Coach", "ELSA", "Phoneme Match", "93% clear", "Record Phrase"),

            // 10. iot_hardware_dev (91..100)
            (.iotHardwareDev, "apple_home_matter_scene_hub", "Apple Home Matter Hub", "Apple Home", "Local Nodes", "16 Matter OK", "Trigger Scene"),
            (.iotHardwareDev, "home_assistant_local_bridge", "Home Assistant Bridge", "Home Assistant", "LAN Automations", "28 active", "Run Script"),
            (.iotHardwareDev, "ble_gatt_sensor_inspector", "BLE GATT Inspector", "LightBlue", "Peripherals", "3 RSSI locks", "Scan GATT"),
            (.iotHardwareDev, "nfc_ndef_tag_automation_deck", "NFC NDEF Tag Deck", "NFC Tools", "Bound Tags", "11 NDEF", "Scan NFC Tag"),
            (.iotHardwareDev, "working_copy_local_git_diff", "Working Copy Git Diff", "Working Copy", "Local Branch", "clean · PQ", "Commit Patch"),
            (.iotHardwareDev, "termius_lan_ssh_runbook_pad", "Termius LAN Runbook", "Termius", "Local Hosts", "4 keys HSM", "Run Check"),
            (.iotHardwareDev, "solar_inverter_battery_hud", "Solar Battery HUD", "Enphase", "Battery SoC", "84% · +3.4 kW", "Inspect Array"),
            (.iotHardwareDev, "printer_3d_octoprint_monitor", "3D Printer Monitor", "Obico", "Nozzle / Bed", "210°C / 60°C", "Pause Layer"),
            (.iotHardwareDev, "ham_radio_meshtastic_node_log", "Meshtastic Mesh Log", "Meshtastic", "LoRa Hops", "7 nodes · 0 B net", "Send Beacon"),
            (.iotHardwareDev, "usb_serial_bench_oscilloscope", "Serial Bench Console", "Serial", "Baud Lock", "115200 8N1", "Capture Frame"),
        ]

        return specs.enumerated().map { offset, spec in
            let (family, id, title, icon, metricLabel, metricVal, cta) = spec
            return ArchetypeQuickPreview(
                index: offset + 1,
                id: id,
                family: family,
                displayName: title,
                referenceIconName: icon,
                heroMetricLabel: metricLabel,
                heroMetricValue: metricVal,
                chartSummary: "7-day local trend · 0 B cloud",
                quickAddLabel: "Quick Add \(icon)",
                sampleItems: [
                    "\(icon): Primary local record",
                    "\(family.displayName) · Verified offline",
                    "Tap any card to emit sel=<slot>",
                ],
                bottomCtaLabel: cta
            )
        }
    }()

    public static let catalogById: [String: ArchetypeQuickPreview] = Dictionary(
        uniqueKeysWithValues: catalog100.map { ($0.id, $0) }
    )

    public static func archetype(id: String) -> ArchetypeQuickPreview? {
        catalogById[id]
    }

    public static func archetypes(in family: AppArchetypeFamily) -> [ArchetypeQuickPreview] {
        catalog100.filter { $0.family == family }
    }

    public static let featuredShowcase: [ArchetypeQuickPreview] = featuredShowcaseIds.compactMap { catalogById[$0] }
}

// MARK: - 2. Tap-to-Sculpt Semantic Object Slots & Compact FunctionGemma Wire Context

/// Canonical v4.7 tappable semantic object slots on the live Micro-App canvas.
public enum SemanticObjectSlot: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case heroKpi = "hero_kpi"
    case primaryChart = "primary_chart"
    case quickAdd = "quick_add"
    case filterBar = "filter_bar"
    case mainList = "main_list"
    case bottomCta = "bottom_cta"
    case deviceHud = "device_hud"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .heroKpi: return "Hero KPI"
        case .primaryChart: return "Primary Chart"
        case .quickAdd: return "Quick Add"
        case .filterBar: return "Filter Bar"
        case .mainList: return "Main List"
        case .bottomCta: return "Bottom CTA"
        case .deviceHud: return "Device HUD"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .heroKpi: return "gauge.with.dots.needle.67percent"
        case .primaryChart: return "chart.xyaxis.line"
        case .quickAdd: return "plus.circle.fill"
        case .filterBar: return "line.3.horizontal.decrease.circle"
        case .mainList: return "list.bullet.rectangle"
        case .bottomCta: return "bolt.circle.fill"
        case .deviceHud: return "sensor.tag.radiowaves.forward"
        }
    }

    /// Exact compact FunctionGemma wire token (`sel=<slot>`).
    public var wireTag: String {
        "sel=\(rawValue)"
    }
}

/// Compact selected-object wire context emitted to FunctionGemma on every tap-to-sculpt selection.
public struct SelectedObjectWireContext: Equatable, Hashable, Sendable {
    public let archetypeId: String
    public let selectedSlot: SemanticObjectSlot
    public let palette: PaletteGenomeOption
    public let fontPair: FontPairGenomeOption
    public let density: DensityOption
    public let highContrastAaa: Bool
    public let version: Int

    public init(
        archetypeId: String,
        selectedSlot: SemanticObjectSlot,
        palette: PaletteGenomeOption,
        fontPair: FontPairGenomeOption,
        density: DensityOption,
        highContrastAaa: Bool = false,
        version: Int = 1
    ) {
        self.archetypeId = archetypeId
        self.selectedSlot = selectedSlot
        self.palette = palette
        self.fontPair = fontPair
        self.density = density
        self.highContrastAaa = highContrastAaa
        self.version = max(1, version)
    }

    /// Primary compact slot focus tag for FunctionGemma (`sel=<slot>`).
    public var compactSelectionTag: String {
        selectedSlot.wireTag
    }

    /// Complete compact single-line wire header passed alongside voice transcript (`<= 128` chars).
    public var wireContextHeader: String {
        let contrastFlag = highContrastAaa ? "aaa" : "aa"
        return "\(selectedSlot.wireTag) app=\(archetypeId) pal=\(palette.rawValue) font=\(fontPair.rawValue) den=\(density.rawValue) wcag=\(contrastFlag) v=\(version)"
    }
}

// MARK: - 3. Palette, Font & Density Genomes (WCAG 2.1 AA/AAA Verified)

/// Color tokens for a resolved palette genome, guaranteed `>= 4.5:1` WCAG AA (and `>= 7.0:1` AAA when forced).
public struct PaletteGenomeTokens: Equatable, Hashable, Sendable {
    public let canvasHex: HexColor
    public let panelHex: HexColor
    public let panelAltHex: HexColor
    public let hairlineHex: HexColor
    public let textPrimaryHex: HexColor
    public let textSecondaryHex: HexColor
    public let accentHex: HexColor
    public let accentInkHex: HexColor
    public let onAccentHex: HexColor
    public let focusRingHex: HexColor
    public let isDark: Bool

    public init(
        canvas: String,
        panel: String,
        panelAlt: String,
        hairline: String,
        textPrimary: String,
        textSecondary: String,
        accent: String,
        accentInk: String,
        onAccent: String,
        focusRing: String,
        isDark: Bool
    ) {
        self.canvasHex = HexColor.parse(canvas, fallback: .steelCobaltFallback)
        self.panelHex = HexColor.parse(panel, fallback: .steelCobaltFallback)
        self.panelAltHex = HexColor.parse(panelAlt, fallback: .steelCobaltFallback)
        self.hairlineHex = HexColor.parse(hairline, fallback: .steelCobaltFallback)
        self.textPrimaryHex = HexColor.parse(textPrimary, fallback: .steelCobaltFallback)
        self.textSecondaryHex = HexColor.parse(textSecondary, fallback: .steelCobaltFallback)
        self.accentHex = HexColor.parse(accent, fallback: .steelCobaltFallback)
        self.accentInkHex = HexColor.parse(accentInk, fallback: .steelCobaltFallback)
        self.onAccentHex = HexColor.parse(onAccent, fallback: .steelCobaltFallback)
        self.focusRingHex = HexColor.parse(focusRing, fallback: .steelCobaltFallback)
        self.isDark = isDark
    }

    public static func wcagContrastRatio(_ fg: HexColor, over bg: HexColor) -> Double {
        let l1 = max(fg.relativeLuminance, bg.relativeLuminance)
        let l2 = min(fg.relativeLuminance, bg.relativeLuminance)
        return (l1 + 0.05) / (l2 + 0.05)
    }

    /// Minimum WCAG 2.1 contrast ratio across primary/secondary text, accent ink, and accent buttons.
    public var minimumTextContrastRatio: Double {
        let checks = [
            Self.wcagContrastRatio(textPrimaryHex, over: canvasHex),
            Self.wcagContrastRatio(textPrimaryHex, over: panelHex),
            Self.wcagContrastRatio(textPrimaryHex, over: panelAltHex),
            Self.wcagContrastRatio(textSecondaryHex, over: canvasHex),
            Self.wcagContrastRatio(textSecondaryHex, over: panelHex),
            Self.wcagContrastRatio(textSecondaryHex, over: panelAltHex),
            Self.wcagContrastRatio(accentInkHex, over: canvasHex),
            Self.wcagContrastRatio(accentInkHex, over: panelHex),
            Self.wcagContrastRatio(onAccentHex, over: accentHex),
        ]
        return checks.min() ?? 1.0
    }
}

/// Canonical 16 palette genome presets (10 core v4.7 studio palettes + 6 fresh v0.9.17 styles).
public enum PaletteGenomeOption: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case midnightEmerald = "midnight_emerald"
    case warmPaper = "warm_paper"
    case tactilePlay = "tactile_play"
    case swissFinance = "swiss_finance"
    case calmTimeline = "calm_timeline"
    case brutalistInk = "brutalist_ink"
    case oledFocus = "oled_focus"
    case solarAmber = "solar_amber"
    case highLegibility = "high_legibility"
    case materialYouSeed = "material_you_seed"
    case nordicFrost = "nordic_frost"
    case matchaStudio = "matcha_studio"
    case terracottaClay = "terracotta_clay"
    case dieterIndustrial = "dieter_industrial"
    case cyberAcid = "cyber_acid"
    case einkMonochrome = "eink_monochrome"

    public var id: String { rawValue }

    public var freshPreset: PalettePreset {
        PalettePreset(rawValue: rawValue) ?? .midnightEmerald
    }

    public var recommendedMaterial: SurfaceMaterial {
        freshPreset.recommendedMaterial
    }

    public var displayName: String {
        switch self {
        case .midnightEmerald: return "Midnight"
        case .warmPaper: return "Warm Paper"
        case .tactilePlay: return "Play Cobalt"
        case .swissFinance: return "Swiss Teal"
        case .calmTimeline: return "Calm Violet"
        case .brutalistInk: return "Brutalist"
        case .oledFocus: return "OLED Focus"
        case .solarAmber: return "Solar Amber"
        case .highLegibility: return "AAA Crisp"
        case .materialYouSeed: return "Tonal Seed"
        case .nordicFrost: return "Nordic Frost"
        case .matchaStudio: return "Matcha Studio"
        case .terracottaClay: return "Terracotta"
        case .dieterIndustrial: return "Dieter Indus."
        case .cyberAcid: return "Cyber Acid"
        case .einkMonochrome: return "E-Ink Mono"
        }
    }

    public var tokens: PaletteGenomeTokens {
        switch self {
        case .midnightEmerald:
            return PaletteGenomeTokens(
                canvas: "#080D10", panel: "#101920", panelAlt: "#16232C", hairline: "#243642",
                textPrimary: "#F0FDF4", textSecondary: "#A7C4B8",
                accent: "#10B981", accentInk: "#34D399", onAccent: "#042117", focusRing: "#34D399",
                isDark: true
            )
        case .warmPaper:
            return PaletteGenomeTokens(
                canvas: "#FAF7F2", panel: "#FFFFFF", panelAlt: "#F3ECE1", hairline: "#DFD5C5",
                textPrimary: "#1C1917", textSecondary: "#57534E",
                accent: "#B45309", accentInk: "#92400E", onAccent: "#FFFFFF", focusRing: "#B45309",
                isDark: false
            )
        case .tactilePlay:
            return PaletteGenomeTokens(
                canvas: "#F6F7FB", panel: "#FFFFFF", panelAlt: "#EEF1FA", hairline: "#D8DFF0",
                textPrimary: "#0F172A", textSecondary: "#475569",
                accent: "#4F46E5", accentInk: "#3730A3", onAccent: "#FFFFFF", focusRing: "#4F46E5",
                isDark: false
            )
        case .swissFinance:
            return PaletteGenomeTokens(
                canvas: "#F4F5F7", panel: "#FFFFFF", panelAlt: "#E9ECEF", hairline: "#CFD6DF",
                textPrimary: "#111827", textSecondary: "#4B5563",
                accent: "#0F766E", accentInk: "#115E59", onAccent: "#FFFFFF", focusRing: "#0F766E",
                isDark: false
            )
        case .calmTimeline:
            return PaletteGenomeTokens(
                canvas: "#F5F3FF", panel: "#FFFFFF", panelAlt: "#EDE9FE", hairline: "#DDD6FE",
                textPrimary: "#1E1B4B", textSecondary: "#4C467A",
                accent: "#6D28D9", accentInk: "#5B21B6", onAccent: "#FFFFFF", focusRing: "#6D28D9",
                isDark: false
            )
        case .brutalistInk:
            return PaletteGenomeTokens(
                canvas: "#F5F5F4", panel: "#FFFFFF", panelAlt: "#E7E5E4", hairline: "#27272A",
                textPrimary: "#09090B", textSecondary: "#3F3F46",
                accent: "#18181B", accentInk: "#18181B", onAccent: "#FFFFFF", focusRing: "#B91C1C",
                isDark: false
            )
        case .oledFocus:
            return PaletteGenomeTokens(
                canvas: "#000000", panel: "#0D1117", panelAlt: "#161B22", hairline: "#2A3441",
                textPrimary: "#F8FAFC", textSecondary: "#94A3B8",
                accent: "#38BDF8", accentInk: "#7DD3FC", onAccent: "#082F49", focusRing: "#38BDF8",
                isDark: true
            )
        case .solarAmber:
            return PaletteGenomeTokens(
                canvas: "#120E0A", panel: "#1D1710", panelAlt: "#2A2117", hairline: "#453726",
                textPrimary: "#FEF3C7", textSecondary: "#D6C2A5",
                accent: "#F59E0B", accentInk: "#FBBF24", onAccent: "#1F1304", focusRing: "#FBBF24",
                isDark: true
            )
        case .highLegibility:
            return PaletteGenomeTokens(
                canvas: "#FFFFFF", panel: "#F8FAFC", panelAlt: "#E2E8F0", hairline: "#0F172A",
                textPrimary: "#000000", textSecondary: "#1E293B",
                accent: "#1E3A8A", accentInk: "#1E3A8A", onAccent: "#FFFFFF", focusRing: "#1E3A8A",
                isDark: false
            )
        case .materialYouSeed:
            return PaletteGenomeTokens(
                canvas: "#F3F7F6", panel: "#FFFFFF", panelAlt: "#E6F0EE", hairline: "#C7DDD8",
                textPrimary: "#0F1F1D", textSecondary: "#3F5451",
                accent: "#0E7490", accentInk: "#155E75", onAccent: "#FFFFFF", focusRing: "#0E7490",
                isDark: false
            )
        case .nordicFrost, .matchaStudio, .terracottaClay, .dieterIndustrial, .cyberAcid, .einkMonochrome:
            let ft = freshPreset.defaultTokens
            return PaletteGenomeTokens(
                canvas: ft.canvasHex, panel: ft.panelHex, panelAlt: ft.panelAltHex, hairline: ft.hairlineHex,
                textPrimary: ft.textPrimaryHex, textSecondary: ft.textSecondaryHex,
                accent: ft.accentHex, accentInk: ft.accentInkHex, onAccent: ft.onAccentHex, focusRing: ft.focusRingHex,
                isDark: ft.isDarkSurface
            )
        }
    }

    /// Deterministic warmer palette step for the 1-tap "Warmer" tuner button.
    public var warmerNeighbor: PaletteGenomeOption {
        switch self {
        case .oledFocus, .midnightEmerald, .cyberAcid: return .solarAmber
        case .nordicFrost, .matchaStudio, .dieterIndustrial, .einkMonochrome,
             .tactilePlay, .calmTimeline, .swissFinance, .materialYouSeed, .brutalistInk, .highLegibility:
            return .warmPaper
        case .warmPaper: return .terracottaClay
        case .terracottaClay: return .solarAmber
        case .solarAmber: return .warmPaper
        }
    }

    /// Deterministic cooler palette step for the 1-tap "Cooler" tuner button.
    public var coolerNeighbor: PaletteGenomeOption {
        switch self {
        case .solarAmber, .terracottaClay: return .oledFocus
        case .warmPaper, .matchaStudio: return .swissFinance
        case .brutalistInk, .highLegibility, .dieterIndustrial, .einkMonochrome: return .tactilePlay
        case .tactilePlay: return .materialYouSeed
        case .materialYouSeed: return .nordicFrost
        case .nordicFrost: return .swissFinance
        case .swissFinance: return .calmTimeline
        case .calmTimeline: return .midnightEmerald
        case .midnightEmerald, .cyberAcid: return .oledFocus
        case .oledFocus: return .midnightEmerald
        }
    }
}

/// Canonical v4.7 8 typography genome presets.
public enum FontPairGenomeOption: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case systemClean = "system_clean"
    case softRounded = "soft_rounded"
    case editorialSerif = "editorial_serif"
    case studioGrotesk = "studio_grotesk"
    case terminalMono = "terminal_mono"
    case swissFinance = "swiss_finance"
    case highLegibility = "high_legibility"
    case compactPro = "compact_pro"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .systemClean: return "System"
        case .softRounded: return "Rounded"
        case .editorialSerif: return "Editorial"
        case .studioGrotesk: return "Grotesk"
        case .terminalMono: return "Mono"
        case .swissFinance: return "Swiss Tab"
        case .highLegibility: return "High Legib."
        case .compactPro: return "Compact Pro"
        }
    }

    public var fontDesign: Font.Design {
        switch self {
        case .systemClean, .studioGrotesk, .swissFinance, .highLegibility, .compactPro:
            return .default
        case .softRounded:
            return .rounded
        case .editorialSerif:
            return .serif
        case .terminalMono:
            return .monospaced
        }
    }

    public var usesTabularDigits: Bool {
        switch self {
        case .swissFinance, .terminalMono, .compactPro:
            return true
        default:
            return false
        }
    }

    public func headingFont() -> Font {
        switch self {
        case .highLegibility:
            return .system(.title3, design: fontDesign, weight: .bold)
        case .compactPro:
            return .system(.headline, design: fontDesign, weight: .semibold)
        default:
            return .system(.headline, design: fontDesign, weight: .bold)
        }
    }

    public func bodyFont() -> Font {
        switch self {
        case .highLegibility:
            return .system(.body, design: fontDesign, weight: .medium)
        case .compactPro:
            return .system(.subheadline, design: fontDesign, weight: .regular)
        default:
            return .system(.callout, design: fontDesign, weight: .regular)
        }
    }

    public func metricFont() -> Font {
        let base: Font = (self == .highLegibility)
            ? .system(.title, design: fontDesign, weight: .heavy)
            : .system(.title2, design: fontDesign, weight: .bold)
        return usesTabularDigits ? base.monospacedDigit() : base
    }
}

/// Canonical v4.7 3 layout density presets (S / M / L).
public enum DensityOption: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case compact = "compact"
    case cozy = "cozy"
    case relaxedA11y = "relaxed_a11y"

    public var id: String { rawValue }

    public var shortCode: String {
        switch self {
        case .compact: return "S"
        case .cozy: return "M"
        case .relaxedA11y: return "L"
        }
    }

    public var displayName: String {
        switch self {
        case .compact: return "S · Compact"
        case .cozy: return "M · Cozy"
        case .relaxedA11y: return "L · Relaxed"
        }
    }

    public var cardPadding: CGFloat {
        switch self {
        case .compact: return 10
        case .cozy: return 13
        case .relaxedA11y: return 16
        }
    }

    public var sectionSpacing: CGFloat {
        switch self {
        case .compact: return 8
        case .cozy: return 12
        case .relaxedA11y: return 16
        }
    }
}

// MARK: - 4. Honest iOS Device-Specific Capability Badges (Zero Fake Green)

/// Canonical v4.7 iOS hardware capability badges.
public enum IosDeviceFeatureBadge: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case liveActivity = "live_activity"
    case coreHaptics = "core_haptics"
    case appleVisionOcr = "apple_vision_ocr"
    case barometer = "barometer"
    case applePencil = "apple_pencil"
    case secureEnclave = "secure_enclave"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .liveActivity: return "Live Activity"
        case .coreHaptics: return "Core Haptics"
        case .appleVisionOcr: return "Vision OCR"
        case .barometer: return "Barometer"
        case .applePencil: return "Apple Pencil"
        case .secureEnclave: return "Secure Enclave"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .liveActivity: return "platter.filled.top.iphone"
        case .coreHaptics: return "iphone.radiowaves.left.and.right"
        case .appleVisionOcr: return "doc.text.viewfinder"
        case .barometer: return "barometer"
        case .applePencil: return "applepencil.tip"
        case .secureEnclave: return "lock.shield.fill"
        }
    }
}

/// Honest device hardware tier used for strict capability gating (never lights up green for missing hardware).
public enum IosDeviceHardwareTier: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case iphonePro = "iphone_pro"
    case iphoneSeBudget = "iphone_se_budget"
    case ipad9thGen = "ipad_9th_gen"
    case ipadProPencil = "ipad_pro_pencil"
    case simulator = "simulator"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .iphonePro: return "iPhone Pro"
        case .iphoneSeBudget: return "iPhone SE"
        case .ipad9thGen: return "iPad (9th Gen)"
        case .ipadProPencil: return "iPad Pro"
        case .simulator: return "iOS Simulator"
        }
    }

    /// Detects the honest runtime tier via real `sysctlbyname("hw.machine")` (`DeviceHardwareIdentity.current`).
    /// Never assumes `"iPhone Pro"` or `"iPad Pro"` from `UIDevice.userInterfaceIdiom`.
    public static var currentRuntimeTier: IosDeviceHardwareTier {
        DeviceHardwareIdentity.current.hardwareTier
    }
}

/// Honest availability verdict for a hardware feature on a specific device tier.
public enum DeviceCapabilityAvailability: String, Equatable, Hashable, Sendable {
    case hardwareReady = "hardware_ready"
    case gracefulFallback = "graceful_fallback"
    case unavailable = "unavailable"
}

public struct IosDeviceCapabilityEvaluation: Identifiable, Equatable, Hashable, Sendable {
    public let feature: IosDeviceFeatureBadge
    public let tier: IosDeviceHardwareTier
    public let availability: DeviceCapabilityAvailability
    public let statusLabel: String
    public let fallbackDetail: String

    public var id: String { "\(tier.rawValue)_\(feature.rawValue)" }

    public var badgeLevel: HonestStatusBadge.Level {
        switch availability {
        case .hardwareReady: return .verified
        case .gracefulFallback: return .partial
        case .unavailable: return .blocked
        }
    }

    public var isHardwareVerified: Bool {
        availability == .hardwareReady
    }
}

public enum IosDeviceCapabilityGate {
    /// Evaluates every canonical iOS capability honestly against `tier` (AGENTS.md Rule 3: zero fake green).
    public static func evaluate(
        feature: IosDeviceFeatureBadge,
        for tier: IosDeviceHardwareTier
    ) -> IosDeviceCapabilityEvaluation {
        switch (feature, tier) {
        case (.liveActivity, .iphonePro):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .hardwareReady,
                statusLabel: "Island Ready",
                fallbackDetail: "Dynamic Island & Lock Screen ActivityKit supported."
            )
        case (.liveActivity, .iphoneSeBudget):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .gracefulFallback,
                statusLabel: "Lock Screen Only",
                fallbackDetail: "No Dynamic Island on iPhone SE; gracefully uses Lock Screen banner."
            )
        case (.liveActivity, .ipad9thGen), (.liveActivity, .ipadProPencil):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .gracefulFallback,
                statusLabel: "Widget Fallback",
                fallbackDetail: "Live Activities render via Lock Screen / StandBy widget surface on iPad."
            )
        case (.liveActivity, .simulator):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .gracefulFallback,
                statusLabel: "Preview Fallback",
                fallbackDetail: "Simulator preview only; push-free local ActivityKit requires physical iPhone."
            )

        case (.coreHaptics, .iphonePro), (.coreHaptics, .iphoneSeBudget):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .hardwareReady,
                statusLabel: "Taptic Ready",
                fallbackDetail: "CHHapticEngine hardware Taptic Engine active."
            )
        case (.coreHaptics, .ipad9thGen), (.coreHaptics, .ipadProPencil):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .gracefulFallback,
                statusLabel: "Visual Pulse",
                fallbackDetail: "iPad lacks CoreHaptics Taptic actuator; uses 120 Hz visual ring pulse."
            )
        case (.coreHaptics, .simulator):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .unavailable,
                statusLabel: "No Actuator",
                fallbackDetail: "Simulator host has no CoreHaptics hardware; visual feedback only."
            )

        case (.appleVisionOcr, .iphonePro), (.appleVisionOcr, .iphoneSeBudget),
             (.appleVisionOcr, .ipad9thGen), (.appleVisionOcr, .ipadProPencil):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .hardwareReady,
                statusLabel: "Vision Local",
                fallbackDetail: "On-device VNRecognizeTextRequest fast OCR (0 B cloud)."
            )
        case (.appleVisionOcr, .simulator):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .gracefulFallback,
                statusLabel: "Photo Library OCR",
                fallbackDetail: "No live camera sensor in Simulator; runs Vision OCR on local image files."
            )

        case (.barometer, .iphonePro), (.barometer, .iphoneSeBudget), (.barometer, .ipadProPencil):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .hardwareReady,
                statusLabel: "CMAltimeter",
                fallbackDetail: "Relative pressure & altitude telemetry active on-device."
            )
        case (.barometer, .ipad9thGen):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .gracefulFallback,
                statusLabel: "Manual Entry",
                fallbackDetail: "Budget iPad barometric alerts fall back to manual pressure log."
            )
        case (.barometer, .simulator):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .unavailable,
                statusLabel: "No Barometer",
                fallbackDetail: "CMAltimeter sensor unavailable on Simulator host."
            )

        case (.applePencil, .ipadProPencil), (.applePencil, .ipad9thGen):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .hardwareReady,
                statusLabel: "PencilKit Ready",
                fallbackDetail: "Apple Pencil ink & Scribble supported on iPad canvas."
            )
        case (.applePencil, .iphonePro), (.applePencil, .iphoneSeBudget):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .gracefulFallback,
                statusLabel: "Touch Fallback",
                fallbackDetail: "Apple Pencil is iPad-only; iPhone uses direct touch & voice sculpting."
            )
        case (.applePencil, .simulator):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .unavailable,
                statusLabel: "Pointer Only",
                fallbackDetail: "No Apple Pencil digitizer attached in Simulator."
            )

        case (.secureEnclave, .iphonePro), (.secureEnclave, .iphoneSeBudget),
             (.secureEnclave, .ipad9thGen), (.secureEnclave, .ipadProPencil):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .hardwareReady,
                statusLabel: "HSM Verified",
                fallbackDetail: "Secure Enclave hardware key protection & PQ wrap ready."
            )
        case (.secureEnclave, .simulator):
            return IosDeviceCapabilityEvaluation(
                feature: feature, tier: tier, availability: .gracefulFallback,
                statusLabel: "Software Vault",
                fallbackDetail: "Simulator lacks hardware Secure Enclave; uses ephemeral software keychain."
            )
        }
    }

    public static func evaluateAll(for tier: IosDeviceHardwareTier) -> [IosDeviceCapabilityEvaluation] {
        IosDeviceFeatureBadge.allCases.map { evaluate(feature: $0, for: tier) }
    }
}

// MARK: - 5. JEPA 4-Chip Contextual Next-Step Rail

/// Four orthogonal JEPA next-step categories numbered 1..4 for 1-tap or voice selection ("do number 2").
public enum JepaChipCategory: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case aesthetic = "aesthetic"
    case addObject = "add_object"
    case deviceSensorData = "device_sensor_data"
    case shareLock = "share_lock"

    public var id: String { rawValue }

    public var voiceNumber: Int {
        switch self {
        case .aesthetic: return 1
        case .addObject: return 2
        case .deviceSensorData: return 3
        case .shareLock: return 4
        }
    }

    public var categoryLabel: String {
        switch self {
        case .aesthetic: return "Aesthetic"
        case .addObject: return "Add Object"
        case .deviceSensorData: return "Device Data"
        case .shareLock: return "Share / Lock"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .aesthetic: return "paintpalette"
        case .addObject: return "plus.square.on.square"
        case .deviceSensorData: return "sensor"
        case .shareLock: return "lock.doc"
        }
    }
}

/// Pre-bound executable mutation payload carried by each 1-Click Next-Step Suggestion chip.
public enum JepaChipMutationPayload: Equatable, Hashable, Sendable {
    case applyAesthetic(
        palette: PaletteGenomeOption,
        fontPair: FontPairGenomeOption,
        enableAaa: Bool,
        focusSlot: SemanticObjectSlot
    )
    case addCanvasObject(
        objectTitle: String,
        focusSlot: SemanticObjectSlot
    )
    case bindDeviceCapability(
        feature: IosDeviceFeatureBadge,
        focusSlot: SemanticObjectSlot
    )
    case shareAndLockBundle(
        receiptLabel: String,
        focusSlot: SemanticObjectSlot
    )
}

public struct JepaNextStepChip: Identifiable, Equatable, Hashable, Sendable {
    public let number: Int
    public let category: JepaChipCategory
    public let suggestionKey: String
    public let sfSymbol: String
    public let title: String
    public let impactSubtitle: String
    public let mutationPayload: JepaChipMutationPayload
    public let voiceHint: String
    public let wireAction: String

    public var id: String { "jepa_\(number)_\(suggestionKey)" }

    public init(
        number: Int,
        category: JepaChipCategory,
        suggestionKey: String,
        sfSymbol: String,
        title: String,
        impactSubtitle: String,
        mutationPayload: JepaChipMutationPayload,
        voiceHint: String,
        wireAction: String
    ) {
        self.number = number
        self.category = category
        self.suggestionKey = suggestionKey
        self.sfSymbol = sfSymbol
        self.title = title
        self.impactSubtitle = impactSubtitle
        self.mutationPayload = mutationPayload
        self.voiceHint = voiceHint
        self.wireAction = wireAction
    }

    /// Generates 4 orthogonal contextual 1-click next-step chips tailored to live studio state,
    /// skipping any already-applied suggestions so every tap refreshes cleanly with zero duplicates.
    public static func orthogonalRail(
        for archetype: ArchetypeQuickPreview,
        selectedSlot: SemanticObjectSlot,
        deviceTier: IosDeviceHardwareTier,
        deviceDisplayName: String? = nil,
        currentPalette: PaletteGenomeOption = .calmTimeline,
        highContrastAaa: Bool = false,
        appliedSuggestionKeys: Set<String> = [],
        boundFeatures: Set<IosDeviceFeatureBadge> = []
    ) -> [JepaNextStepChip] {
        // 1. Aesthetic candidate progression (never repeats active or already-applied look)
        let aestheticCandidates: [(key: String, title: String, subtitle: String, palette: PaletteGenomeOption, font: FontPairGenomeOption, aaa: Bool)] = [
            ("aesthetic_warm_paper_aaa", "Warm Paper · AAA", "Warm tone + >= 7:1 contrast", .warmPaper, .highLegibility, true),
            ("aesthetic_oled_mono", "OLED Focus · Mono", "Pure dark canvas + tabular digits", .oledFocus, .terminalMono, false),
            ("aesthetic_tactile_grotesk", "Play Cobalt · Grotesk", "Crisp Play/Mockup studio contrast", .tactilePlay, .studioGrotesk, false),
            ("aesthetic_swiss_teal", "Swiss Teal · Tabular", "Precision finance grid typography", .swissFinance, .swissFinance, false),
            ("aesthetic_midnight_emerald", "Midnight Emerald", "Calm night studio + emerald ring", .midnightEmerald, .softRounded, false),
        ]
        let chosenAesthetic = aestheticCandidates.first { cand in
            !appliedSuggestionKeys.contains(cand.key)
                && !(cand.palette == currentPalette && cand.aaa == highContrastAaa)
        } ?? aestheticCandidates[0]

        // 2. Add-Object candidate progression tailored to archetype family
        let familyAddQueue: [(key: String, title: String, subtitle: String, objectName: String, slot: SemanticObjectSlot)] = {
            switch archetype.family {
            case .healthFitnessBio:
                return [
                    ("add_pace_split_chart", "+ Pace Split Chart", "Adds split trend card to canvas", "Pace Split Chart", .primaryChart),
                    ("add_hrv_baseline_card", "+ Recovery Trend Card", "Tracks 7-day HRV baseline", "Recovery Trend Card", .mainList),
                    ("add_symptom_quick_tag", "+ Quick Trigger Pill", "1-tap trigger logging row", "Quick Trigger Pill", .quickAdd),
                ]
            case .saasRevopsWork:
                return [
                    ("add_stage_velocity_chart", "+ Stage Velocity Chart", "Adds conversion funnel card", "Stage Velocity Chart", .primaryChart),
                    ("add_next_action_row", "+ Next Action Card", "Pins follow-up checklist row", "Next Action Card", .mainList),
                    ("add_sla_alert_banner", "+ SLA Guardrail Pill", "Highlights overdue deals", "SLA Guardrail Pill", .filterBar),
                ]
            case .financeLedgerPq:
                return [
                    ("add_cashflow_burn_chart", "+ Cashflow Burn Chart", "Adds 30-day runway bars", "Cashflow Burn Chart", .primaryChart),
                    ("add_receipt_ocr_row", "+ Receipt Capture Card", "Adds offline scan slot", "Receipt Capture Card", .quickAdd),
                    ("add_envelope_cap_pill", "+ Budget Cap Guard", "Flags category overspend", "Budget Cap Guard", .mainList),
                ]
            default:
                return [
                    ("add_primary_trend_chart", "+ \(archetype.referenceIconName) Trend", "Adds live sparkline chart card", "\(archetype.referenceIconName) Trend Chart", .primaryChart),
                    ("add_milestone_list_card", "+ Milestone Checklist", "Adds local progress card", "Milestone Checklist", .mainList),
                    ("add_quick_filter_bar", "+ Smart Filter Pill", "Adds 1-tap category filter", "Smart Filter Pill", .filterBar),
                ]
            }
        }()
        let chosenAdd = familyAddQueue.first { !appliedSuggestionKeys.contains($0.key) } ?? familyAddQueue.last!

        // 3. Device Sensor / Hardware Capability progression (honest fallback text on limited hardware!)
        let deviceOrder: [IosDeviceFeatureBadge] = {
            var list: [IosDeviceFeatureBadge] = [archetype.highlightedBadge]
            for badge in IosDeviceFeatureBadge.allCases where !list.contains(badge) {
                list.append(badge)
            }
            return list
        }()
        let chosenFeature = deviceOrder.first { feature in
            let key = "device_bind_\(feature.rawValue)"
            return !appliedSuggestionKeys.contains(key) && !boundFeatures.contains(feature)
        } ?? deviceOrder[0]
        let featureEval = IosDeviceCapabilityGate.evaluate(feature: chosenFeature, for: deviceTier)
        let resolvedDeviceLabel = deviceDisplayName ?? deviceTier.displayName
        let deviceTitle = featureEval.isHardwareVerified
            ? "Bind \(chosenFeature.title)"
            : "Local \(chosenFeature.title) Mode"
        let deviceSubtitle = featureEval.isHardwareVerified
            ? "\(featureEval.statusLabel) · \(resolvedDeviceLabel)"
            : "Fallback: \(featureEval.statusLabel)"

        // 4. Share / PQ Lock progression
        let shareCandidates: [(key: String, title: String, subtitle: String, receipt: String)] = [
            ("share_export_swzip", "Export Signed .swzip", "ML-DSA-65 bundle · 0 B cloud", "SIGNED .SWZIP READY · 0 B"),
            ("share_pq_vault_lock", "Lock PQ Vault", "Secure Enclave + 0 B egress", "PQ VAULT LOCKED · 0 B"),
            ("share_verify_dlp_clean", "Run DLP Receipt Check", "Zero secrets / PII verified", "DLP VERIFIED CLEAN · 0 B"),
        ]
        let chosenShare = shareCandidates.first { !appliedSuggestionKeys.contains($0.key) } ?? shareCandidates.last!

        return [
            JepaNextStepChip(
                number: 1,
                category: .aesthetic,
                suggestionKey: chosenAesthetic.key,
                sfSymbol: "paintpalette.fill",
                title: chosenAesthetic.title,
                impactSubtitle: chosenAesthetic.subtitle,
                mutationPayload: .applyAesthetic(
                    palette: chosenAesthetic.palette,
                    fontPair: chosenAesthetic.font,
                    enableAaa: chosenAesthetic.aaa,
                    focusSlot: selectedSlot
                ),
                voiceHint: "do number 1",
                wireAction: "jepa_aesthetic key=\(chosenAesthetic.key) \(selectedSlot.wireTag)"
            ),
            JepaNextStepChip(
                number: 2,
                category: .addObject,
                suggestionKey: chosenAdd.key,
                sfSymbol: "plus.square.on.square.fill",
                title: chosenAdd.title,
                impactSubtitle: chosenAdd.subtitle,
                mutationPayload: .addCanvasObject(
                    objectTitle: chosenAdd.objectName,
                    focusSlot: chosenAdd.slot
                ),
                voiceHint: "do number 2",
                wireAction: "jepa_add_object key=\(chosenAdd.key) app=\(archetype.id) \(chosenAdd.slot.wireTag)"
            ),
            JepaNextStepChip(
                number: 3,
                category: .deviceSensorData,
                suggestionKey: "device_bind_\(chosenFeature.rawValue)",
                sfSymbol: chosenFeature.sfSymbol,
                title: deviceTitle,
                impactSubtitle: deviceSubtitle,
                mutationPayload: .bindDeviceCapability(
                    feature: chosenFeature,
                    focusSlot: .deviceHud
                ),
                voiceHint: "do number 3",
                wireAction: "jepa_bind_device feature=\(chosenFeature.rawValue) tier=\(deviceTier.rawValue)"
            ),
            JepaNextStepChip(
                number: 4,
                category: .shareLock,
                suggestionKey: chosenShare.key,
                sfSymbol: "lock.shield.fill",
                title: chosenShare.title,
                impactSubtitle: chosenShare.subtitle,
                mutationPayload: .shareAndLockBundle(
                    receiptLabel: chosenShare.receipt,
                    focusSlot: .bottomCta
                ),
                voiceHint: "do number 4",
                wireAction: "jepa_share_lock key=\(chosenShare.key) app=\(archetype.id) egress=0B"
            ),
        ]
    }

    /// Parses spoken voice commands such as "do number 2", "pick 3", or "chip 4" into 1-indexed chip number.
    public static func parseVoiceSelectionNumber(_ utterance: String) -> Int? {
        let lower = utterance.lowercased()
        let patterns: [(Int, [String])] = [
            (1, ["number 1", "number one", "option 1", "chip 1", "pick 1", "first one"]),
            (2, ["number 2", "number two", "option 2", "chip 2", "pick 2", "second one"]),
            (3, ["number 3", "number three", "option 3", "chip 3", "pick 3", "third one"]),
            (4, ["number 4", "number four", "option 4", "chip 4", "pick 4", "fourth one"]),
        ]
        for (num, triggers) in patterns {
            if triggers.contains(where: { lower.contains($0) }) {
                return num
            }
        }
        return nil
    }
}

// MARK: - 6. Immutable Live Sculptor Session State & Undo Snapshot Stack

public struct StudioSculptSnapshot: Codable, Equatable, Hashable, Sendable {
    public let version: Int
    public let archetypeId: String
    public let selectedSlot: SemanticObjectSlot
    public let palette: PaletteGenomeOption
    public let surfaceMaterial: SurfaceMaterial
    public let fontPair: FontPairGenomeOption
    public let density: DensityOption
    public let highContrastAaa: Bool
    public let addedObjects: [String]
    public let boundFeatures: Set<IosDeviceFeatureBadge>
    public let exportReceiptLabel: String?
    public let isExportReceiptVerified: Bool
    public let appliedSuggestionKeys: Set<String>
    public let lastActionSummary: String

    public var addedCardCount: Int { addedObjects.count }

    enum CodingKeys: String, CodingKey {
        case version
        case archetypeId
        case selectedSlot
        case palette
        case surfaceMaterial
        case fontPair
        case density
        case highContrastAaa
        case addedObjects
        case boundFeatures
        case exportReceiptLabel
        case isExportReceiptVerified
        case appliedSuggestionKeys
        case lastActionSummary
    }

    public init(
        version: Int,
        archetypeId: String,
        selectedSlot: SemanticObjectSlot,
        palette: PaletteGenomeOption,
        surfaceMaterial: SurfaceMaterial? = nil,
        fontPair: FontPairGenomeOption,
        density: DensityOption,
        highContrastAaa: Bool,
        addedObjects: [String] = [],
        boundFeatures: Set<IosDeviceFeatureBadge> = [],
        exportReceiptLabel: String? = nil,
        isExportReceiptVerified: Bool = false,
        appliedSuggestionKeys: Set<String> = [],
        lastActionSummary: String = "Initial Canvas"
    ) {
        self.version = version
        self.archetypeId = archetypeId
        self.selectedSlot = selectedSlot
        self.palette = palette
        self.surfaceMaterial = surfaceMaterial ?? palette.recommendedMaterial
        self.fontPair = fontPair
        self.density = density
        self.highContrastAaa = highContrastAaa
        self.addedObjects = addedObjects
        self.boundFeatures = boundFeatures
        self.exportReceiptLabel = exportReceiptLabel
        self.isExportReceiptVerified = isExportReceiptVerified
        self.appliedSuggestionKeys = appliedSuggestionKeys
        self.lastActionSummary = lastActionSummary
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.version = try container.decode(Int.self, forKey: .version)
        self.archetypeId = try container.decode(String.self, forKey: .archetypeId)
        self.selectedSlot = try container.decode(SemanticObjectSlot.self, forKey: .selectedSlot)
        let decodedPalette = try container.decode(PaletteGenomeOption.self, forKey: .palette)
        self.palette = decodedPalette
        self.surfaceMaterial = try container.decodeIfPresent(SurfaceMaterial.self, forKey: .surfaceMaterial) ?? decodedPalette.recommendedMaterial
        self.fontPair = try container.decode(FontPairGenomeOption.self, forKey: .fontPair)
        self.density = try container.decode(DensityOption.self, forKey: .density)
        self.highContrastAaa = try container.decode(Bool.self, forKey: .highContrastAaa)
        self.addedObjects = try container.decodeIfPresent([String].self, forKey: .addedObjects) ?? []
        self.boundFeatures = try container.decodeIfPresent(Set<IosDeviceFeatureBadge>.self, forKey: .boundFeatures) ?? []
        self.exportReceiptLabel = try container.decodeIfPresent(String.self, forKey: .exportReceiptLabel)
        self.isExportReceiptVerified = try container.decodeIfPresent(Bool.self, forKey: .isExportReceiptVerified) ?? false
        self.appliedSuggestionKeys = try container.decodeIfPresent(Set<String>.self, forKey: .appliedSuggestionKeys) ?? []
        self.lastActionSummary = try container.decodeIfPresent(String.self, forKey: .lastActionSummary) ?? "Initial Canvas"
    }
}

/// Pure-value state machine powering the 120 Hz Live UI Sculptor Studio with lossless `vN -> vN-1` Undo.
public struct LiveUiSculptorState: Equatable, Sendable {
    public private(set) var current: StudioSculptSnapshot
    public private(set) var undoStack: [StudioSculptSnapshot]
    public let deviceTier: IosDeviceHardwareTier
    public let hardwareIdentity: DeviceHardwareIdentity

    public init(
        archetypeId: String = "tiimo_visual_timeline",
        selectedSlot: SemanticObjectSlot = .heroKpi,
        deviceTier: IosDeviceHardwareTier? = nil,
        hardwareIdentity: DeviceHardwareIdentity? = nil
    ) {
        let archetype = ArchetypeQuickPreview.archetype(id: archetypeId) ?? ArchetypeQuickPreview.catalog100[0]
        self.current = StudioSculptSnapshot(
            version: 1,
            archetypeId: archetype.id,
            selectedSlot: selectedSlot,
            palette: archetype.defaultPalette,
            fontPair: archetype.defaultFont,
            density: archetype.defaultDensity,
            highContrastAaa: archetype.defaultPalette == .highLegibility,
            lastActionSummary: "Loaded \(archetype.referenceIconName)"
        )
        self.undoStack = []
        if let explicitIdentity = hardwareIdentity {
            self.hardwareIdentity = explicitIdentity
            self.deviceTier = deviceTier ?? explicitIdentity.hardwareTier
        } else if let explicitTier = deviceTier {
            self.hardwareIdentity = DeviceHardwareIdentity.synthetic(for: explicitTier)
            self.deviceTier = explicitTier
        } else {
            let liveIdentity = DeviceHardwareIdentity.current
            self.hardwareIdentity = liveIdentity
            self.deviceTier = liveIdentity.hardwareTier
        }
    }

    /// Honest hardware marketing name derived from `sysctlbyname("hw.machine")` (never guesses `"Pro"`).
    public var deviceDisplayName: String {
        hardwareIdentity.marketingName
    }

    public var activeArchetype: ArchetypeQuickPreview {
        ArchetypeQuickPreview.archetype(id: current.archetypeId) ?? ArchetypeQuickPreview.catalog100[0]
    }

    public var effectivePalette: PaletteGenomeOption {
        current.highContrastAaa ? .highLegibility : current.palette
    }

    public var resolvedTokens: PaletteGenomeTokens {
        effectivePalette.tokens
    }

    public var wireContext: SelectedObjectWireContext {
        SelectedObjectWireContext(
            archetypeId: current.archetypeId,
            selectedSlot: current.selectedSlot,
            palette: effectivePalette,
            fontPair: current.fontPair,
            density: current.density,
            highContrastAaa: current.highContrastAaa,
            version: current.version
        )
    }

    public var canUndo: Bool {
        !undoStack.isEmpty
    }

    public var undoButtonLabel: String {
        if let prev = undoStack.last {
            return "Undo v\(current.version) -> v\(prev.version)"
        }
        return "v\(current.version) · Base"
    }

    public var jepaChips: [JepaNextStepChip] {
        JepaNextStepChip.orthogonalRail(
            for: activeArchetype,
            selectedSlot: current.selectedSlot,
            deviceTier: deviceTier,
            deviceDisplayName: deviceDisplayName,
            currentPalette: effectivePalette,
            highContrastAaa: current.highContrastAaa,
            appliedSuggestionKeys: current.appliedSuggestionKeys,
            boundFeatures: current.boundFeatures
        )
    }

    public var deviceCapabilities: [IosDeviceCapabilityEvaluation] {
        IosDeviceCapabilityGate.evaluateAll(for: deviceTier)
    }

    private mutating func commit(_ next: StudioSculptSnapshot) {
        undoStack.append(current)
        if undoStack.count > 48 {
            undoStack.removeFirst(undoStack.count - 48)
        }
        current = next
    }

    public mutating func selectSlot(_ slot: SemanticObjectSlot) {
        guard slot != current.selectedSlot else { return }
        commit(StudioSculptSnapshot(
            version: current.version + 1,
            archetypeId: current.archetypeId,
            selectedSlot: slot,
            palette: current.palette,
            surfaceMaterial: current.surfaceMaterial,
            fontPair: current.fontPair,
            density: current.density,
            highContrastAaa: current.highContrastAaa,
            addedObjects: current.addedObjects,
            boundFeatures: current.boundFeatures,
            exportReceiptLabel: current.exportReceiptLabel,
            isExportReceiptVerified: current.isExportReceiptVerified,
            appliedSuggestionKeys: current.appliedSuggestionKeys,
            lastActionSummary: "Focused \(slot.wireTag)"
        ))
    }

    public mutating func selectArchetype(id: String) {
        guard let nextArch = ArchetypeQuickPreview.archetype(id: id), nextArch.id != current.archetypeId else { return }
        commit(StudioSculptSnapshot(
            version: current.version + 1,
            archetypeId: nextArch.id,
            selectedSlot: .heroKpi,
            palette: nextArch.defaultPalette,
            fontPair: nextArch.defaultFont,
            density: nextArch.defaultDensity,
            highContrastAaa: current.highContrastAaa,
            addedObjects: [],
            boundFeatures: [],
            exportReceiptLabel: nil,
            appliedSuggestionKeys: [],
            lastActionSummary: "Switched to \(nextArch.referenceIconName)"
        ))
    }

    public mutating func setPalette(_ palette: PaletteGenomeOption) {
        guard palette != current.palette || (current.highContrastAaa && palette != .highLegibility) else { return }
        commit(StudioSculptSnapshot(
            version: current.version + 1,
            archetypeId: current.archetypeId,
            selectedSlot: current.selectedSlot,
            palette: palette,
            fontPair: current.fontPair,
            density: current.density,
            highContrastAaa: palette == .highLegibility,
            addedObjects: current.addedObjects,
            boundFeatures: current.boundFeatures,
            exportReceiptLabel: current.exportReceiptLabel,
            isExportReceiptVerified: current.isExportReceiptVerified,
            appliedSuggestionKeys: current.appliedSuggestionKeys,
            lastActionSummary: "Palette -> \(palette.displayName)"
        ))
    }

    public mutating func applyWarmer() {
        let nextPalette = effectivePalette.warmerNeighbor
        commit(StudioSculptSnapshot(
            version: current.version + 1,
            archetypeId: current.archetypeId,
            selectedSlot: current.selectedSlot,
            palette: nextPalette,
            fontPair: current.fontPair,
            density: current.density,
            highContrastAaa: false,
            addedObjects: current.addedObjects,
            boundFeatures: current.boundFeatures,
            exportReceiptLabel: current.exportReceiptLabel,
            isExportReceiptVerified: current.isExportReceiptVerified,
            appliedSuggestionKeys: current.appliedSuggestionKeys,
            lastActionSummary: "Warmer -> \(nextPalette.displayName)"
        ))
    }

    public mutating func applyCooler() {
        let nextPalette = effectivePalette.coolerNeighbor
        commit(StudioSculptSnapshot(
            version: current.version + 1,
            archetypeId: current.archetypeId,
            selectedSlot: current.selectedSlot,
            palette: nextPalette,
            fontPair: current.fontPair,
            density: current.density,
            highContrastAaa: false,
            addedObjects: current.addedObjects,
            boundFeatures: current.boundFeatures,
            exportReceiptLabel: current.exportReceiptLabel,
            isExportReceiptVerified: current.isExportReceiptVerified,
            appliedSuggestionKeys: current.appliedSuggestionKeys,
            lastActionSummary: "Cooler -> \(nextPalette.displayName)"
        ))
    }

    public mutating func toggleHighContrastAaa() {
        let nextAaa = !current.highContrastAaa
        commit(StudioSculptSnapshot(
            version: current.version + 1,
            archetypeId: current.archetypeId,
            selectedSlot: current.selectedSlot,
            palette: current.palette,
            surfaceMaterial: current.surfaceMaterial,
            fontPair: nextAaa ? .highLegibility : current.fontPair,
            density: nextAaa ? .relaxedA11y : current.density,
            highContrastAaa: nextAaa,
            addedObjects: current.addedObjects,
            boundFeatures: current.boundFeatures,
            exportReceiptLabel: current.exportReceiptLabel,
            isExportReceiptVerified: current.isExportReceiptVerified,
            appliedSuggestionKeys: current.appliedSuggestionKeys,
            lastActionSummary: nextAaa ? "AAA Contrast Enabled" : "AAA Contrast Restored"
        ))
    }

    public mutating func setFontPair(_ fontPair: FontPairGenomeOption) {
        guard fontPair != current.fontPair else { return }
        commit(StudioSculptSnapshot(
            version: current.version + 1,
            archetypeId: current.archetypeId,
            selectedSlot: current.selectedSlot,
            palette: current.palette,
            surfaceMaterial: current.surfaceMaterial,
            fontPair: fontPair,
            density: current.density,
            highContrastAaa: current.highContrastAaa,
            addedObjects: current.addedObjects,
            boundFeatures: current.boundFeatures,
            exportReceiptLabel: current.exportReceiptLabel,
            isExportReceiptVerified: current.isExportReceiptVerified,
            appliedSuggestionKeys: current.appliedSuggestionKeys,
            lastActionSummary: "Font -> \(fontPair.displayName)"
        ))
    }

    public mutating func setSurfaceMaterial(_ material: SurfaceMaterial) {
        guard material != current.surfaceMaterial else { return }
        commit(StudioSculptSnapshot(
            version: current.version + 1,
            archetypeId: current.archetypeId,
            selectedSlot: current.selectedSlot,
            palette: current.palette,
            surfaceMaterial: material,
            fontPair: current.fontPair,
            density: current.density,
            highContrastAaa: current.highContrastAaa,
            addedObjects: current.addedObjects,
            boundFeatures: current.boundFeatures,
            exportReceiptLabel: current.exportReceiptLabel,
            isExportReceiptVerified: current.isExportReceiptVerified,
            appliedSuggestionKeys: current.appliedSuggestionKeys,
            lastActionSummary: "Surface -> \(material.displayName)"
        ))
    }

    public mutating func setDensity(_ density: DensityOption) {
        guard density != current.density else { return }
        commit(StudioSculptSnapshot(
            version: current.version + 1,
            archetypeId: current.archetypeId,
            selectedSlot: current.selectedSlot,
            palette: current.palette,
            surfaceMaterial: current.surfaceMaterial,
            fontPair: current.fontPair,
            density: density,
            highContrastAaa: current.highContrastAaa,
            addedObjects: current.addedObjects,
            boundFeatures: current.boundFeatures,
            exportReceiptLabel: current.exportReceiptLabel,
            isExportReceiptVerified: current.isExportReceiptVerified,
            appliedSuggestionKeys: current.appliedSuggestionKeys,
            lastActionSummary: "Density -> \(density.shortCode)"
        ))
    }

    /// Executes the pre-bound 1-click mutation payload on chip `number` (1..4), records an Undo
    /// snapshot (`vN -> vN+1`), updates the canvas/device badges, and marks `suggestionKey` applied
    /// so `jepaChips` dynamically refreshes with zero duplicate suggestions.
    ///
    /// **Pass-2 `IO-2` Real FFI Verification:**
    /// For chip #4 (`.shareAndLockBundle`), executes real FFI (`airlockSanitizeOutboundShare`,
    /// `exportSanitizedBlueprintJson` / `packageWorkspaceZipJson`, and `onEngageVaultLock`) and only sets
    /// `isExportReceiptVerified = true` when the live FFI call succeeds. When no client is attached,
    /// renders `"Preview Only (Unverified)"` (`isExportReceiptVerified == false`).
    @discardableResult
    public mutating func applyJepaChip(
        number: Int,
        client: (any SelfwareSubstrateManaging)? = nil,
        coreClient: SelfwareCoreClient? = nil,
        onEngageVaultLock: (() -> Bool)? = nil
    ) -> JepaNextStepChip? {
        guard let chip = jepaChips.first(where: { $0.number == number }) else { return nil }
        var nextKeys = current.appliedSuggestionKeys
        nextKeys.insert(chip.suggestionKey)

        switch chip.mutationPayload {
        case let .applyAesthetic(palette, fontPair, enableAaa, focusSlot):
            commit(StudioSculptSnapshot(
                version: current.version + 1,
                archetypeId: current.archetypeId,
                selectedSlot: focusSlot,
                palette: palette,
                fontPair: fontPair,
                density: enableAaa ? .relaxedA11y : current.density,
                highContrastAaa: enableAaa,
                addedObjects: current.addedObjects,
                boundFeatures: current.boundFeatures,
                exportReceiptLabel: current.exportReceiptLabel,
                isExportReceiptVerified: current.isExportReceiptVerified,
                appliedSuggestionKeys: nextKeys,
                lastActionSummary: "1-Click #1: \(chip.title)"
            ))
        case let .addCanvasObject(objectTitle, focusSlot):
            commit(StudioSculptSnapshot(
                version: current.version + 1,
                archetypeId: current.archetypeId,
                selectedSlot: focusSlot,
                palette: current.palette,
                fontPair: current.fontPair,
                density: current.density,
                highContrastAaa: current.highContrastAaa,
                addedObjects: current.addedObjects + [objectTitle],
                boundFeatures: current.boundFeatures,
                exportReceiptLabel: current.exportReceiptLabel,
                isExportReceiptVerified: current.isExportReceiptVerified,
                appliedSuggestionKeys: nextKeys,
                lastActionSummary: "1-Click #2: \(chip.title)"
            ))
        case let .bindDeviceCapability(feature, focusSlot):
            var nextBound = current.boundFeatures
            nextBound.insert(feature)
            commit(StudioSculptSnapshot(
                version: current.version + 1,
                archetypeId: current.archetypeId,
                selectedSlot: focusSlot,
                palette: current.palette,
                fontPair: current.fontPair,
                density: current.density,
                highContrastAaa: current.highContrastAaa,
                addedObjects: current.addedObjects,
                boundFeatures: nextBound,
                exportReceiptLabel: current.exportReceiptLabel,
                isExportReceiptVerified: current.isExportReceiptVerified,
                appliedSuggestionKeys: nextKeys,
                lastActionSummary: "1-Click #3: \(chip.title)"
            ))
        case let .shareAndLockBundle(receiptLabel, focusSlot):
            let effectiveClient: (any SelfwareSubstrateManaging)? = client ?? coreClient
            let resolvedReceipt: String
            let verified: Bool

            if effectiveClient == nil && coreClient == nil && onEngageVaultLock == nil {
                resolvedReceipt = "Preview Only (Unverified)"
                verified = false
            } else {
                switch chip.suggestionKey {
                case "share_verify_dlp_clean":
                    if let effectiveClient,
                       let report = try? effectiveClient.airlockSanitizeOutboundShare(
                           AirlockShareRequest(text: wireContext.wireContextHeader)
                       ),
                       !report.blocked
                    {
                        resolvedReceipt = receiptLabel
                        verified = true
                    } else {
                        resolvedReceipt = "DLP Check Failed (Unverified)"
                        verified = false
                    }

                case "share_export_swzip":
                    var ffiExportSucceeded = false
                    var textDlpFallbackOnly = false
                    let cartridgeJson = (try? compileCartridge().encodeDeterministicJson()).flatMap {
                        String(data: $0, encoding: .utf8)
                    } ?? "{}"
                    if let coreClient {
                        if let blueprintOut = try? coreClient.exportSanitizedBlueprintJson(
                            #"{"app_id":"\#(current.archetypeId)","format":"swzip"}"#,
                            checkOk: false
                        ), !blueprintOut.isEmpty, !blueprintOut.contains("\"ok\":false") {
                            ffiExportSucceeded = true
                        } else if let zipOut = try? coreClient.packageWorkspaceZipJson(
                            #"{"workspace_id":"\#(current.archetypeId)"}"#,
                            checkOk: false
                        ), !zipOut.isEmpty, !zipOut.contains("\"ok\":false") {
                            ffiExportSucceeded = true
                        }
                    }
                    // §4.2.5: Text-DLP fallback (`airlockSanitizeOutboundShare`) does NOT export a `.swzip` bundle,
                    // so NEVER claim `"SIGNED .SWZIP READY"` or `isExportReceiptVerified = true` on fallback!
                    if !ffiExportSucceeded, let effectiveClient {
                        if let dlpReport = try? effectiveClient.airlockSanitizeOutboundShare(
                            AirlockShareRequest(text: cartridgeJson)
                        ), !dlpReport.blocked {
                            textDlpFallbackOnly = true
                        }
                    }
                    if ffiExportSucceeded {
                        resolvedReceipt = receiptLabel
                        verified = true
                    } else if textDlpFallbackOnly {
                        resolvedReceipt = "DLP Text Sanitized (No .swzip Exported)"
                        verified = false
                    } else {
                        resolvedReceipt = "Export Failed (Unverified)"
                        verified = false
                    }

                case "share_pq_vault_lock":
                    let lockCallbackOk = onEngageVaultLock?() ?? false
                    let ffiLockOk: Bool = {
                        guard let effectiveClient else { return lockCallbackOk }
                        if let ledger = try? effectiveClient.privacyLedger() {
                            return ledger.airGapLocked && ledger.cloudBytesSent == 0 && !ledger.isFailClosedBlocked
                        }
                        return lockCallbackOk
                    }()
                    if onEngageVaultLock != nil ? (lockCallbackOk && ffiLockOk) : ffiLockOk {
                        resolvedReceipt = receiptLabel
                        verified = true
                    } else {
                        resolvedReceipt = "Vault Lock Failed (Unverified)"
                        verified = false
                    }

                default:
                    resolvedReceipt = "Preview Only (Unverified)"
                    verified = false
                }
            }

            commit(StudioSculptSnapshot(
                version: current.version + 1,
                archetypeId: current.archetypeId,
                selectedSlot: focusSlot,
                palette: current.palette,
                fontPair: current.fontPair,
                density: current.density,
                highContrastAaa: current.highContrastAaa,
                addedObjects: current.addedObjects,
                boundFeatures: current.boundFeatures,
                exportReceiptLabel: resolvedReceipt,
                isExportReceiptVerified: verified,
                appliedSuggestionKeys: nextKeys,
                lastActionSummary: verified ? "1-Click #4: \(chip.title)" : "1-Click #4: \(resolvedReceipt)"
            ))
        }
        return chip
    }

    @discardableResult
    public mutating func undo() -> Bool {
        guard let previous = undoStack.popLast() else { return false }
        current = previous
        return true
    }

    public var isUnmodifiedDefaultSession: Bool {
        current.version == 1
            && undoStack.isEmpty
            && current.archetypeId == "tiimo_visual_timeline"
            && current.selectedSlot == .heroKpi
            && current.addedObjects.isEmpty
            && current.boundFeatures.isEmpty
            && current.exportReceiptLabel == nil
            && current.appliedSuggestionKeys.isEmpty
    }

    public init(
        restoring session: LiveUiSculptorPersistedSession,
        deviceTier: IosDeviceHardwareTier? = nil,
        hardwareIdentity: DeviceHardwareIdentity? = nil
    ) {
        self.current = session.current
        self.undoStack = Array(session.undoStack.suffix(48))
        if let explicitIdentity = hardwareIdentity {
            self.hardwareIdentity = explicitIdentity
            self.deviceTier = deviceTier ?? explicitIdentity.hardwareTier
        } else if let explicitTier = deviceTier {
            self.hardwareIdentity = DeviceHardwareIdentity.synthetic(for: explicitTier)
            self.deviceTier = explicitTier
        } else {
            let liveIdentity = DeviceHardwareIdentity.current
            self.hardwareIdentity = liveIdentity
            self.deviceTier = liveIdentity.hardwareTier
        }
    }

    public mutating func restore(from session: LiveUiSculptorPersistedSession) {
        self.current = session.current
        self.undoStack = Array(session.undoStack.suffix(48))
    }

    public func toPersistedSession() -> LiveUiSculptorPersistedSession {
        LiveUiSculptorPersistedSession(current: current, undoStack: undoStack)
    }

    public func compileCartridge() -> SculptedUiCartridge {
        SculptedUiCartridge.compile(from: self)
    }

    @discardableResult
    public mutating func exportJsonCartridge(
        to vault: LiveUiSculptorSnapshotVault = LiveUiSculptorSnapshotVault()
    ) throws -> (cartridge: SculptedUiCartridge, fileURL: URL) {
        let exported = try vault.exportCartridgeJson(for: self)
        let receipt = "JSON CARTRIDGE \(exported.cartridge.shortSha256.uppercased()) · 0 B"
        if current.exportReceiptLabel != receipt || !current.isExportReceiptVerified {
            commit(StudioSculptSnapshot(
                version: current.version + 1,
                archetypeId: current.archetypeId,
                selectedSlot: current.selectedSlot,
                palette: current.palette,
                surfaceMaterial: current.surfaceMaterial,
                fontPair: current.fontPair,
                density: current.density,
                highContrastAaa: current.highContrastAaa,
                addedObjects: current.addedObjects,
                boundFeatures: current.boundFeatures,
                exportReceiptLabel: receipt,
                isExportReceiptVerified: true,
                appliedSuggestionKeys: current.appliedSuggestionKeys,
                lastActionSummary: "Exported .swapp.json"
            ))
        }
        _ = try? vault.saveSession(self)
        return exported
    }
}

// MARK: - 6B. Sculptor Snapshot Persistence Vault & Deterministic JSON Cartridge Export (`P1-2`)

public enum LiveUiSculptorVaultConstants {
    public static let sessionSchemaVersion: String = "selfware.sculptor_session.v1"
    public static let cartridgeSchemaVersion: String = "selfware.sculpted_ui_cartridge.v1"
    public static let snapshotsFolderName: String = "SelfwareSculptorSnapshots"
    public static let latestSessionFilename: String = "latest_session.swsculpt.json"
    public static let cartridgeFileSuffix: String = ".swapp.json"
    public static let maxRetainedSnapshotFiles: Int = 32
}

public enum LiveUiSculptorVaultError: Error, LocalizedError, Equatable, Sendable {
    case unsupportedSchema(String)
    case digestMismatch(expected: String, actual: String)
    case corruptPayload(String)
    case backupExclusionFailed(String)
    case ioFailure(String)

    public var errorDescription: String? {
        switch self {
        case let .unsupportedSchema(schema):
            return "Unsupported sculptor schema '\(schema)'."
        case let .digestMismatch(expected, actual):
            return "Sculptor SHA-256 mismatch (expected \(expected.prefix(12)), got \(actual.prefix(12)))."
        case let .corruptPayload(detail):
            return "Corrupt sculptor payload: \(detail)"
        case let .backupExclusionFailed(path):
            return "Failed to enforce isExcludedFromBackup=true on '\(path)'."
        case let .ioFailure(detail):
            return "Sculptor vault I/O failure: \(detail)"
        }
    }
}

/// Complete persisted sculptor session carrying `current` and the full 1-tap `undoStack` across sheet dismissal.
public struct LiveUiSculptorPersistedSession: Codable, Equatable, Sendable {
    public let schemaVersion: String
    public let current: StudioSculptSnapshot
    public let undoStack: [StudioSculptSnapshot]
    public let contentSha256: String

    enum CodingKeys: String, CodingKey {
        case schemaVersion = "schema_version"
        case current
        case undoStack = "undo_stack"
        case contentSha256 = "content_sha256"
    }

    public init(
        current: StudioSculptSnapshot,
        undoStack: [StudioSculptSnapshot]
    ) {
        let boundedStack = Array(undoStack.suffix(48))
        self.schemaVersion = LiveUiSculptorVaultConstants.sessionSchemaVersion
        self.current = current
        self.undoStack = boundedStack
        self.contentSha256 = Self.computeCanonicalDigest(
            schemaVersion: LiveUiSculptorVaultConstants.sessionSchemaVersion,
            current: current,
            undoStack: boundedStack
        )
    }

    private static func canonicalSnapshotLine(prefix: String, _ snap: StudioSculptSnapshot) -> String {
        let features = snap.boundFeatures.map(\.rawValue).sorted().joined(separator: ",")
        let keys = snap.appliedSuggestionKeys.sorted().joined(separator: ",")
        let added = snap.addedObjects.joined(separator: "|")
        let receipt = snap.exportReceiptLabel ?? ""
        return "\(prefix)|v=\(snap.version)|app=\(snap.archetypeId)|slot=\(snap.selectedSlot.rawValue)|pal=\(snap.palette.rawValue)|mat=\(snap.surfaceMaterial.rawValue)|font=\(snap.fontPair.rawValue)|den=\(snap.density.rawValue)|aaa=\(snap.highContrastAaa ? 1 : 0)|added=\(added)|feat=\(features)|keys=\(keys)|rcpt=\(receipt)|vfy=\(snap.isExportReceiptVerified ? 1 : 0)|act=\(snap.lastActionSummary)"
    }

    public static func computeCanonicalDigest(
        schemaVersion: String,
        current: StudioSculptSnapshot,
        undoStack: [StudioSculptSnapshot]
    ) -> String {
        var lines: [String] = [
            "SCHEMA|\(schemaVersion)",
            canonicalSnapshotLine(prefix: "CUR", current),
            "UNDO_COUNT|\(undoStack.count)",
        ]
        for (idx, snap) in undoStack.enumerated() {
            lines.append(canonicalSnapshotLine(prefix: "UNDO_\(idx)", snap))
        }
        let digest = SHA256.hash(data: Data(lines.joined(separator: "\n").utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    public func verifyIntegrity() throws {
        guard schemaVersion == LiveUiSculptorVaultConstants.sessionSchemaVersion else {
            throw LiveUiSculptorVaultError.unsupportedSchema(schemaVersion)
        }
        let expected = Self.computeCanonicalDigest(
            schemaVersion: schemaVersion,
            current: current,
            undoStack: undoStack
        )
        guard expected.caseInsensitiveCompare(contentSha256) == .orderedSame else {
            throw LiveUiSculptorVaultError.digestMismatch(expected: expected, actual: contentSha256)
        }
    }

    public func encodeDeterministicJson() throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        return try encoder.encode(self)
    }

    public static func decodeAndVerify(from data: Data) throws -> LiveUiSculptorPersistedSession {
        let decoded: LiveUiSculptorPersistedSession
        do {
            decoded = try JSONDecoder().decode(LiveUiSculptorPersistedSession.self, from: data)
        } catch {
            throw LiveUiSculptorVaultError.corruptPayload(error.localizedDescription)
        }
        try decoded.verifyIntegrity()
        return decoded
    }
}

/// Deterministic JSON cartridge exported from `LiveUiSculptorState` (`0 B` cloud egress, SHA-256 verified).
public struct SculptedUiCartridge: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let schemaVersion: String
    public let cartridgeId: String
    public let archetypeId: String
    public let archetypeDisplayName: String
    public let family: AppArchetypeFamily
    public let version: Int
    public let selectedSlot: SemanticObjectSlot
    public let wireContextHeader: String
    public let palette: PaletteGenomeOption
    public let effectivePalette: PaletteGenomeOption
    public let surfaceMaterial: SurfaceMaterial
    public let fontPair: FontPairGenomeOption
    public let density: DensityOption
    public let highContrastAaa: Bool
    public let addedObjects: [String]
    public let boundFeatures: [IosDeviceFeatureBadge]
    public let appliedSuggestionKeys: [String]
    public let undoDepth: Int
    public let cloudEgressBytes: Int64
    public let contentSha256: String

    public var id: String { cartridgeId }
    public var shortSha256: String { String(contentSha256.prefix(12)) }

    enum CodingKeys: String, CodingKey {
        case schemaVersion = "schema_version"
        case cartridgeId = "cartridge_id"
        case archetypeId = "archetype_id"
        case archetypeDisplayName = "archetype_display_name"
        case family
        case version
        case selectedSlot = "selected_slot"
        case wireContextHeader = "wire_context_header"
        case palette
        case effectivePalette = "effective_palette"
        case surfaceMaterial = "surface_material"
        case fontPair = "font_pair"
        case density
        case highContrastAaa = "high_contrast_aaa"
        case addedObjects = "added_objects"
        case boundFeatures = "bound_features"
        case appliedSuggestionKeys = "applied_suggestion_keys"
        case undoDepth = "undo_depth"
        case cloudEgressBytes = "cloud_egress_bytes"
        case contentSha256 = "content_sha256"
    }

    public static func computeCanonicalDigest(
        schemaVersion: String,
        archetypeId: String,
        archetypeDisplayName: String,
        family: AppArchetypeFamily,
        version: Int,
        selectedSlot: SemanticObjectSlot,
        wireContextHeader: String,
        palette: PaletteGenomeOption,
        effectivePalette: PaletteGenomeOption,
        surfaceMaterial: SurfaceMaterial,
        fontPair: FontPairGenomeOption,
        density: DensityOption,
        highContrastAaa: Bool,
        addedObjects: [String],
        boundFeatures: [IosDeviceFeatureBadge],
        appliedSuggestionKeys: [String],
        undoDepth: Int,
        cloudEgressBytes: Int64
    ) -> String {
        let lines: [String] = [
            "SCHEMA|\(schemaVersion)",
            "ARCH|\(archetypeId)|\(archetypeDisplayName)|\(family.rawValue)",
            "VER|\(version)|UNDO|\(undoDepth)",
            "SLOT|\(selectedSlot.rawValue)|WIRE|\(wireContextHeader)",
            "STYLE|\(palette.rawValue)|\(effectivePalette.rawValue)|\(surfaceMaterial.rawValue)|\(fontPair.rawValue)|\(density.rawValue)|aaa=\(highContrastAaa ? 1 : 0)",
            "ADDED|\(addedObjects.joined(separator: "|"))",
            "FEATURES|\(boundFeatures.map(\.rawValue).joined(separator: ","))",
            "KEYS|\(appliedSuggestionKeys.joined(separator: ","))",
            "EGRESS|\(cloudEgressBytes)",
        ]
        let digest = SHA256.hash(data: Data(lines.joined(separator: "\n").utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    public static func compile(from state: LiveUiSculptorState) -> SculptedUiCartridge {
        let arch = state.activeArchetype
        let snap = state.current
        let sortedFeatures = snap.boundFeatures.sorted { $0.rawValue < $1.rawValue }
        let sortedKeys = snap.appliedSuggestionKeys.sorted()
        let wireHeader = state.wireContext.wireContextHeader
        let effPal = state.effectivePalette
        let digest = computeCanonicalDigest(
            schemaVersion: LiveUiSculptorVaultConstants.cartridgeSchemaVersion,
            archetypeId: arch.id,
            archetypeDisplayName: arch.displayName,
            family: arch.family,
            version: snap.version,
            selectedSlot: snap.selectedSlot,
            wireContextHeader: wireHeader,
            palette: snap.palette,
            effectivePalette: effPal,
            surfaceMaterial: snap.surfaceMaterial,
            fontPair: snap.fontPair,
            density: snap.density,
            highContrastAaa: snap.highContrastAaa,
            addedObjects: snap.addedObjects,
            boundFeatures: sortedFeatures,
            appliedSuggestionKeys: sortedKeys,
            undoDepth: state.undoStack.count,
            cloudEgressBytes: 0
        )
        let cartridgeId = "sculpt_\(arch.id)_v\(snap.version)_\(digest.prefix(12))"
        return SculptedUiCartridge(
            schemaVersion: LiveUiSculptorVaultConstants.cartridgeSchemaVersion,
            cartridgeId: cartridgeId,
            archetypeId: arch.id,
            archetypeDisplayName: arch.displayName,
            family: arch.family,
            version: snap.version,
            selectedSlot: snap.selectedSlot,
            wireContextHeader: wireHeader,
            palette: snap.palette,
            effectivePalette: effPal,
            surfaceMaterial: snap.surfaceMaterial,
            fontPair: snap.fontPair,
            density: snap.density,
            highContrastAaa: snap.highContrastAaa,
            addedObjects: snap.addedObjects,
            boundFeatures: sortedFeatures,
            appliedSuggestionKeys: sortedKeys,
            undoDepth: state.undoStack.count,
            cloudEgressBytes: 0,
            contentSha256: digest
        )
    }

    public func verifyIntegrity() throws {
        guard schemaVersion == LiveUiSculptorVaultConstants.cartridgeSchemaVersion else {
            throw LiveUiSculptorVaultError.unsupportedSchema(schemaVersion)
        }
        guard cloudEgressBytes == 0 else {
            throw LiveUiSculptorVaultError.corruptPayload("Non-zero cloud egress bytes rejected.")
        }
        let expected = Self.computeCanonicalDigest(
            schemaVersion: schemaVersion,
            archetypeId: archetypeId,
            archetypeDisplayName: archetypeDisplayName,
            family: family,
            version: version,
            selectedSlot: selectedSlot,
            wireContextHeader: wireContextHeader,
            palette: palette,
            effectivePalette: effectivePalette,
            surfaceMaterial: surfaceMaterial,
            fontPair: fontPair,
            density: density,
            highContrastAaa: highContrastAaa,
            addedObjects: addedObjects,
            boundFeatures: boundFeatures,
            appliedSuggestionKeys: appliedSuggestionKeys,
            undoDepth: undoDepth,
            cloudEgressBytes: cloudEgressBytes
        )
        guard expected.caseInsensitiveCompare(contentSha256) == .orderedSame else {
            throw LiveUiSculptorVaultError.digestMismatch(expected: expected, actual: contentSha256)
        }
    }

    public func encodeDeterministicJson() throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        return try encoder.encode(self)
    }

    public static func decodeAndVerify(from data: Data) throws -> SculptedUiCartridge {
        let decoded: SculptedUiCartridge
        do {
            decoded = try JSONDecoder().decode(SculptedUiCartridge.self, from: data)
        } catch {
            throw LiveUiSculptorVaultError.corruptPayload(error.localizedDescription)
        }
        try decoded.verifyIntegrity()
        return decoded
    }
}

/// Atomic local persistence vault for sculpted UI sessions & exported JSON cartridges in
/// `Application Support/SelfwareSculptorSnapshots/` with `isExcludedFromBackup = true`.
public struct LiveUiSculptorSnapshotVault: Sendable {
    public let directoryURL: URL

    public var exportsDirectoryURL: URL {
        directoryURL.appendingPathComponent("exports", isDirectory: true)
    }

    public var latestSessionFileURL: URL {
        directoryURL.appendingPathComponent(LiveUiSculptorVaultConstants.latestSessionFilename, isDirectory: false)
    }

    public init(directoryURL: URL? = nil) {
        if let directoryURL {
            self.directoryURL = directoryURL.standardizedFileURL
        } else {
            self.directoryURL = Self.defaultDirectoryURL().standardizedFileURL
        }
    }

    public static func defaultDirectoryURL(fileManager: FileManager = .default) -> URL {
        let base = (try? fileManager.url(
            for: .applicationSupportDirectory,
            in: .userDomainMask,
            appropriateFor: nil,
            create: true
        )) ?? fileManager.temporaryDirectory
        return base.appendingPathComponent(LiveUiSculptorVaultConstants.snapshotsFolderName, isDirectory: true)
    }

    @discardableResult
    public func ensureDirectoriesExcludedFromBackup() throws -> Bool {
        let rootOk = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: directoryURL)
        let exportsOk = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: exportsDirectoryURL)
        guard rootOk && exportsOk else {
            throw LiveUiSculptorVaultError.backupExclusionFailed(directoryURL.path)
        }
        return true
    }

    private static func safeToken(_ raw: String) -> String {
        let allowed = Set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-")
        let cleaned = String(raw.filter { allowed.contains($0) }.prefix(80))
        return cleaned.isEmpty ? "sculptor_snapshot" : cleaned
    }

    private func writeAtomicallyAndExcludeBackup(_ data: Data, to destinationURL: URL) throws {
        let parentDir = destinationURL.deletingLastPathComponent()
        _ = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: parentDir)

        let stagedURL = parentDir.appendingPathComponent(".\(destinationURL.lastPathComponent).\(UUID().uuidString).tmp")
        do {
            try data.write(to: stagedURL, options: [.atomic])
            if FileManager.default.fileExists(atPath: destinationURL.path) {
                _ = try FileManager.default.replaceItemAt(destinationURL, withItemAt: stagedURL)
            } else {
                try FileManager.default.moveItem(at: stagedURL, to: destinationURL)
            }
        } catch {
            try? FileManager.default.removeItem(at: stagedURL)
            throw LiveUiSculptorVaultError.ioFailure(error.localizedDescription)
        }

        do {
            let excluded = try SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at: destinationURL)
            guard excluded else {
                try? FileManager.default.removeItem(at: destinationURL)
                throw LiveUiSculptorVaultError.backupExclusionFailed(destinationURL.path)
            }
        } catch let vaultErr as LiveUiSculptorVaultError {
            throw vaultErr
        } catch {
            try? FileManager.default.removeItem(at: destinationURL)
            throw LiveUiSculptorVaultError.backupExclusionFailed("\(destinationURL.path): \(error.localizedDescription)")
        }
    }

    @discardableResult
    public func saveSession(_ state: LiveUiSculptorState) throws -> URL {
        _ = try ensureDirectoriesExcludedFromBackup()
        let session = state.toPersistedSession()
        let payload = try session.encodeDeterministicJson()

        try writeAtomicallyAndExcludeBackup(payload, to: latestSessionFileURL)

        let versionedFilename = "snapshot_\(Self.safeToken(session.current.archetypeId))_v\(session.current.version).swsculpt.json"
        let versionedURL = directoryURL.appendingPathComponent(versionedFilename, isDirectory: false)
        try writeAtomicallyAndExcludeBackup(payload, to: versionedURL)
        pruneExcessSnapshotFiles()
        return latestSessionFileURL
    }

    private func pruneExcessSnapshotFiles() {
        guard let urls = try? listSnapshotFiles(),
              urls.count > LiveUiSculptorVaultConstants.maxRetainedSnapshotFiles
        else {
            return
        }
        let overflow = urls.prefix(urls.count - LiveUiSculptorVaultConstants.maxRetainedSnapshotFiles)
        for url in overflow {
            try? FileManager.default.removeItem(at: url)
        }
    }

    public func listSnapshotFiles() throws -> [URL] {
        guard FileManager.default.fileExists(atPath: directoryURL.path) else {
            return []
        }
        let items = try FileManager.default.contentsOfDirectory(
            at: directoryURL,
            includingPropertiesForKeys: [.contentModificationDateKey],
            options: [.skipsHiddenFiles]
        )
        return items
            .filter {
                $0.lastPathComponent.hasPrefix("snapshot_")
                    && $0.lastPathComponent.hasSuffix(".swsculpt.json")
            }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
    }

    public func loadLatestSession() throws -> LiveUiSculptorPersistedSession? {
        guard FileManager.default.fileExists(atPath: latestSessionFileURL.path) else {
            return nil
        }
        let data = try Data(contentsOf: latestSessionFileURL)
        return try LiveUiSculptorPersistedSession.decodeAndVerify(from: data)
    }

    public func restoreState(
        deviceTier: IosDeviceHardwareTier? = nil,
        hardwareIdentity: DeviceHardwareIdentity? = nil
    ) throws -> LiveUiSculptorState? {
        guard let session = try loadLatestSession() else { return nil }
        return LiveUiSculptorState(
            restoring: session,
            deviceTier: deviceTier,
            hardwareIdentity: hardwareIdentity
        )
    }

    public func exportCartridgeJson(
        for state: LiveUiSculptorState
    ) throws -> (cartridge: SculptedUiCartridge, fileURL: URL) {
        _ = try ensureDirectoriesExcludedFromBackup()
        let cartridge = state.compileCartridge()
        try cartridge.verifyIntegrity()
        let jsonData = try cartridge.encodeDeterministicJson()
        let fileURL = exportsDirectoryURL.appendingPathComponent(
            "\(Self.safeToken(cartridge.cartridgeId))\(LiveUiSculptorVaultConstants.cartridgeFileSuffix)",
            isDirectory: false
        )
        try writeAtomicallyAndExcludeBackup(jsonData, to: fileURL)
        return (cartridge, fileURL)
    }

    public func importCartridgeJson(from fileURL: URL) throws -> SculptedUiCartridge {
        let scoped = fileURL.startAccessingSecurityScopedResource()
        defer {
            if scoped {
                fileURL.stopAccessingSecurityScopedResource()
            }
        }
        let data = try Data(contentsOf: fileURL)
        return try SculptedUiCartridge.decodeAndVerify(from: data)
    }

    public func clearAll() throws {
        if FileManager.default.fileExists(atPath: directoryURL.path) {
            try FileManager.default.removeItem(at: directoryURL)
        }
    }
}

// MARK: - 7. Responsive 2-Column Bento Layout (>= 700pt iPad) & Chrome Budget Metrics

/// Responsive SwiftUI `Layout` for the Live UI Sculptor canvas (zero `GeometryReader` height collapse):
/// - Wide viewports (`>= 700pt`, non-accessibility Dynamic Type): 2-column balanced Bento masonry.
/// - Compact viewports (`375pt` iPhone X / SE) or AX4/AX5 Dynamic Type: edge-to-edge 1-column stack.
public struct SculptorBentoGridLayout: Layout {
    public let wideThreshold: CGFloat
    public let horizontalPadding: CGFloat
    public let columnSpacing: CGFloat
    public let rowSpacing: CGFloat
    public let forceSingleColumn: Bool

    public init(
        wideThreshold: CGFloat = 700,
        horizontalPadding: CGFloat = 16,
        columnSpacing: CGFloat = 12,
        rowSpacing: CGFloat = 12,
        forceSingleColumn: Bool = false
    ) {
        self.wideThreshold = wideThreshold
        self.horizontalPadding = horizontalPadding
        self.columnSpacing = columnSpacing
        self.rowSpacing = rowSpacing
        self.forceSingleColumn = forceSingleColumn
    }

    public func sizeThatFits(
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) -> CGSize {
        let totalWidth = max(240, proposal.width ?? 375)
        let innerWidth = max(200, totalWidth - horizontalPadding * 2)
        guard !subviews.isEmpty else {
            return CGSize(width: totalWidth, height: 0)
        }

        let useTwoColumns = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2
        if useTwoColumns {
            let colWidth = floor((innerWidth - columnSpacing) / 2.0)
            var colHeights: [CGFloat] = [0, 0]
            var colCounts: [Int] = [0, 0]
            for subview in subviews {
                let col = colHeights[0] <= colHeights[1] ? 0 : 1
                let size = subview.sizeThatFits(ProposedViewSize(width: colWidth, height: nil))
                if colCounts[col] > 0 {
                    colHeights[col] += rowSpacing
                }
                colHeights[col] += size.height.isFinite ? size.height : 0
                colCounts[col] += 1
            }
            return CGSize(width: totalWidth, height: max(colHeights[0], colHeights[1]))
        } else {
            var y: CGFloat = 0
            for (idx, subview) in subviews.enumerated() {
                let size = subview.sizeThatFits(ProposedViewSize(width: innerWidth, height: nil))
                if idx > 0 { y += rowSpacing }
                y += size.height.isFinite ? size.height : 0
            }
            return CGSize(width: totalWidth, height: y)
        }
    }

    public func placeSubviews(
        in bounds: CGRect,
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) {
        let totalWidth = bounds.width > 0 ? bounds.width : max(240, proposal.width ?? 375)
        let innerWidth = max(200, totalWidth - horizontalPadding * 2)
        guard !subviews.isEmpty else { return }

        let useTwoColumns = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2
        if useTwoColumns {
            let colWidth = floor((innerWidth - columnSpacing) / 2.0)
            var colHeights: [CGFloat] = [0, 0]
            var colCounts: [Int] = [0, 0]
            for subview in subviews {
                let col = colHeights[0] <= colHeights[1] ? 0 : 1
                let size = subview.sizeThatFits(ProposedViewSize(width: colWidth, height: nil))
                if colCounts[col] > 0 {
                    colHeights[col] += rowSpacing
                }
                let x = bounds.minX + horizontalPadding + CGFloat(col) * (colWidth + columnSpacing)
                let y = bounds.minY + colHeights[col]
                subview.place(
                    at: CGPoint(x: x, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: colWidth, height: size.height)
                )
                colHeights[col] += size.height.isFinite ? size.height : 0
                colCounts[col] += 1
            }
        } else {
            var y = bounds.minY
            for (idx, subview) in subviews.enumerated() {
                let size = subview.sizeThatFits(ProposedViewSize(width: innerWidth, height: nil))
                if idx > 0 { y += rowSpacing }
                subview.place(
                    at: CGPoint(x: bounds.minX + horizontalPadding, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: innerWidth, height: size.height)
                )
                y += size.height.isFinite ? size.height : 0
            }
        }
    }
}

/// Deterministic vertical pixel-budget helper verifying that collapsed Thumb Capsule mode
/// dedicates `> 92%` of compact iPhone X (`375x812pt`) vertical pixels to the sculpted app canvas.
public enum LiveUiSculptorChromeMetrics {
    /// Compact floating bottom Thumb Capsule height (Apple HIG `>= 44pt` hit target + subtle 4pt cushion).
    public static let collapsedThumbCapsuleHeight: CGFloat = 48.0
    /// Total bottom chrome footprint in collapsed mode including breathing inset.
    public static let collapsedBottomChromeFootprint: CGFloat = 56.0

    public static func canvasVerticalShare(
        viewportHeight: CGFloat,
        chromeHeight: CGFloat = collapsedBottomChromeFootprint
    ) -> Double {
        guard viewportHeight > 0 else { return 0.0 }
        let canvasHeight = max(0, viewportHeight - max(0, chromeHeight))
        return Double(canvasHeight / viewportHeight)
    }
}

// MARK: - 8. Native SwiftUI 120 Hz Live UI Sculptor Canvas View

/// Native iOS / macOS SwiftUI 100-App Voice Studio Canvas:
/// - Tap-to-Sculpt semantic cards with animated focus ring emitting compact `sel=<slot>` wire context.
/// - Collapsible floating bottom Thumb Capsule (`isChromeCollapsed`) freeing `> 92%` of compact iPhone screens.
/// - Responsive 2-column Bento grid on `>= 700pt` iPads (zero narrow-column waste).
/// - Top status-bar scroll scrim preventing scrolled cards from colliding transparently with the status bar.
/// - Real `sysctlbyname("hw.machine")` hardware identity (`DeviceHardwareIdentity`) & honest capability gating.
/// - 100% Apple HIG compliant on `375pt`, `760pt`/`1024pt` iPad Bento, `AX4` Dynamic Type, and `RTL`.
public struct LiveUiSculptorCanvasView: View {
    @State private var state: LiveUiSculptorState
    @State private var isChromeCollapsed: Bool
    @State private var lastSavedSnapshotURL: URL?
    @State private var exportedCartridgeURL: URL?
    @State private var exportedCartridgeShortSha: String?
    public let scrollable: Bool
    public let snapshotVault: LiveUiSculptorSnapshotVault
    public let autoPersistSnapshots: Bool
    public let client: (any SelfwareSubstrateManaging)?
    public let coreClient: SelfwareCoreClient?
    public let onEngageVaultLock: (() -> Bool)?
    public let onWireContextChanged: ((SelectedObjectWireContext) -> Void)?
    public let onJepaChipTriggered: ((JepaNextStepChip) -> Void)?
    public let onClose: (() -> Void)?

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @ScaledMetric(relativeTo: .caption) private var stepBadgeDiameter: CGFloat = 24

    public init(
        initialState: LiveUiSculptorState = LiveUiSculptorState(),
        scrollable: Bool = true,
        initialChromeCollapsed: Bool = false,
        snapshotVault: LiveUiSculptorSnapshotVault? = nil,
        autoPersistSnapshots: Bool? = nil,
        restorePersistedSessionOnLaunch: Bool? = nil,
        client: (any SelfwareSubstrateManaging)? = nil,
        coreClient: SelfwareCoreClient? = nil,
        onEngageVaultLock: (() -> Bool)? = nil,
        onWireContextChanged: ((SelectedObjectWireContext) -> Void)? = nil,
        onJepaChipTriggered: ((JepaNextStepChip) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        let resolvedVault = snapshotVault ?? LiveUiSculptorSnapshotVault()
        let shouldPersist = autoPersistSnapshots ?? scrollable
        let shouldRestore = restorePersistedSessionOnLaunch ?? (shouldPersist && initialState.isUnmodifiedDefaultSession)

        var resolvedInitialState = initialState
        var initialSavedURL: URL?
        if shouldRestore,
           let restoredSession = try? resolvedVault.loadLatestSession()
        {
            resolvedInitialState = LiveUiSculptorState(
                restoring: restoredSession,
                deviceTier: initialState.deviceTier,
                hardwareIdentity: initialState.hardwareIdentity
            )
            initialSavedURL = resolvedVault.latestSessionFileURL
        }

        self._state = State(initialValue: resolvedInitialState)
        self._isChromeCollapsed = State(initialValue: initialChromeCollapsed)
        self._lastSavedSnapshotURL = State(initialValue: initialSavedURL)
        self._exportedCartridgeURL = State(initialValue: nil)
        self._exportedCartridgeShortSha = State(initialValue: nil)
        self.scrollable = scrollable
        self.snapshotVault = resolvedVault
        self.autoPersistSnapshots = shouldPersist
        self.client = client
        self.coreClient = coreClient
        self.onEngageVaultLock = onEngageVaultLock
        self.onWireContextChanged = onWireContextChanged
        self.onJepaChipTriggered = onJepaChipTriggered
        self.onClose = onClose
    }

    private var tokens: PaletteGenomeTokens {
        state.resolvedTokens
    }

    private var activeArchetype: ArchetypeQuickPreview {
        state.activeArchetype
    }

    public var body: some View {
        Group {
            if scrollable {
                ScrollView {
                    studioStack
                        .padding(.bottom, 72)
                }
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    sculptorThumbCapsule
                        .padding(.horizontal, 12)
                        .padding(.top, 4)
                        .padding(.bottom, 6)
                }
            } else {
                VStack(alignment: .leading, spacing: 0) {
                    studioStack
                    sculptorThumbCapsule
                        .padding(.horizontal, isChromeCollapsed ? 12 : 16)
                        .padding(.bottom, isChromeCollapsed ? 8 : 14)
                }
            }
        }
        .background(tokens.canvasHex.swiftUIColor.ignoresSafeArea())
        .overlay(alignment: .top) {
            if scrollable {
                TopStatusBarScrollScrim(backgroundColor: tokens.canvasHex.swiftUIColor, fadeHeight: 14)
            }
        }
        .environment(\.colorScheme, tokens.isDark ? .dark : .light)
        .accessibilityIdentifier("live_ui_sculptor_canvas")
        .onChangeCompat(of: state.wireContext) { newWire in
            onWireContextChanged?(newWire)
        }
        .onChangeCompat(of: state.current) { _ in
            persistSessionIfEnabled()
        }
        .onDisappear {
            persistSessionIfEnabled()
        }
    }

    private var studioStack: some View {
        let horizontalPad: CGFloat = isChromeCollapsed ? 12 : 16
        let topPad: CGFloat = isChromeCollapsed ? (scrollable ? 14 : 10) : (scrollable ? 20 : 18)
        return VStack(alignment: .leading, spacing: isChromeCollapsed ? state.current.density.sectionSpacing : (state.current.density.sectionSpacing + 4)) {
            if !isChromeCollapsed {
                studioHeader
                    .padding(.horizontal, horizontalPad)

                SculptorBentoGridLayout(
                    wideThreshold: 700,
                    horizontalPadding: horizontalPad,
                    columnSpacing: 12,
                    rowSpacing: 12,
                    forceSingleColumn: dynamicTypeSize.isAccessibilitySize
                ) {
                    jepaNextStepRail
                    archetypeQuickSwitcher
                }
            }

            semanticCanvasSection(horizontalPadding: horizontalPad)

            if !isChromeCollapsed {
                SculptorBentoGridLayout(
                    wideThreshold: 700,
                    horizontalPadding: horizontalPad,
                    columnSpacing: 12,
                    rowSpacing: 12,
                    forceSingleColumn: dynamicTypeSize.isAccessibilitySize
                ) {
                    deviceCapabilityStrip
                    liveTunerStrip
                }
            }
        }
        .padding(.top, topPad)
        .padding(.bottom, isChromeCollapsed ? 8 : 16)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    // MARK: - Collapsible Floating Bottom Thumb Capsule (Frees >92% of Compact Screen)

    private var sculptorThumbCapsule: some View {
        let capsuleRadius: CGFloat = dynamicTypeSize.isAccessibilitySize ? 18 : 24
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                thumbCapsuleStatusCluster
                Spacer(minLength: 4)
                thumbCapsuleControlsRow
            }
            VStack(alignment: .leading, spacing: 6) {
                thumbCapsuleStatusCluster
                thumbCapsuleControlsRow
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 2)
        .frame(maxWidth: .infinity, minHeight: LiveUiSculptorChromeMetrics.collapsedThumbCapsuleHeight, alignment: .leading)
        .background(tokens.panelHex.swiftUIColor.opacity(0.96))
        .overlay(
            RoundedRectangle(cornerRadius: capsuleRadius, style: .continuous)
                .strokeBorder(tokens.hairlineHex.swiftUIColor, lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: capsuleRadius, style: .continuous))
        .shadow(color: Color.black.opacity(tokens.isDark ? 0.35 : 0.10), radius: 8, y: 2)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sculptor_thumb_capsule")
    }

    private var thumbCapsuleStatusCluster: some View {
        HStack(spacing: 7) {
            Circle()
                .fill(SelfwarePalette.statusVerified)
                .frame(width: 8, height: 8)
                .accessibilityHidden(true)

            Text(activeArchetype.referenceIconName)
                .font(.caption.weight(.bold))
                .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                .lineLimit(1)
                .minimumScaleFactor(0.85)

            Text(SelfwareBiDi.isolateLtr(state.wireContext.compactSelectionTag))
                .font(.caption2.monospaced().weight(.semibold))
                .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                .lineLimit(1)
                .minimumScaleFactor(0.8)
        }
    }

    private var thumbCapsuleControlsRow: some View {
        HStack(spacing: 6) {
            if isChromeCollapsed && state.canUndo {
                Button {
                    performTapHaptic()
                    withStudioAnimation {
                        _ = state.undo()
                    }
                } label: {
                    Image(systemName: "arrow.uturn.backward")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(tokens.panelAltHex.swiftUIColor)
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "sculptor_thumb_undo_btn")
                .accessibilityIdentifier("sculptor_thumb_undo_btn")
                .accessibilityLabel("Undo \(state.undoButtonLabel)")
            }

            Button {
                performTapHaptic()
                withStudioAnimation {
                    isChromeCollapsed.toggle()
                }
            } label: {
                HStack(spacing: 5) {
                    Image(systemName: isChromeCollapsed ? "slider.horizontal.3" : "arrow.up.left.and.arrow.down.right")
                        .font(.caption.weight(.bold))
                        .accessibilityHidden(true)
                    Text(isChromeCollapsed ? "Controls" : "Full Pixel")
                        .font(.caption.weight(.bold))
                        .lineLimit(1)
                        .minimumScaleFactor(0.85)
                }
                .foregroundStyle(tokens.onAccentHex.swiftUIColor)
                .padding(.horizontal, 12)
                .frame(minWidth: 44, minHeight: 44)
                .background(tokens.accentHex.swiftUIColor)
                .clipShape(Capsule())
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "sculptor_thumb_chrome_toggle")
            .accessibilityIdentifier("sculptor_thumb_chrome_toggle")
            .accessibilityLabel(isChromeCollapsed ? "Expand Studio Controls" : "Collapse Chrome to Full Pixel Canvas")

            if let onClose {
                Button {
                    performTapHaptic()
                    persistSessionIfEnabled()
                    onClose()
                } label: {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(tokens.panelAltHex.swiftUIColor)
                        .clipShape(Circle())
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "sculptor_close_btn")
                .accessibilityIdentifier("sculptor_close_btn")
                .accessibilityLabel("Close Live UI Sculptor")
            }
        }
    }

    // MARK: - Studio Header (Adaptive ViewThatFits for 375pt + AX4)

    private var studioHeader: some View {
        VStack(alignment: .leading, spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .center, spacing: 8) {
                    headerTitleGroup
                    Spacer(minLength: 6)
                    wireTagPill
                }
                VStack(alignment: .leading, spacing: 6) {
                    headerTitleGroup
                    wireTagPill
                }
            }

            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                HonestStatusBadge("100 ARCHETYPES · 10 FAMILIES", level: .info)
                    .accessibilityIdentifier("sculptor_catalog_badge")
                HonestStatusBadge("0\u{00A0}B CLOUD", level: .verified)
                    .accessibilityIdentifier("sculptor_egress_badge")
                HonestStatusBadge(state.deviceDisplayName.uppercased(), level: .info)
                    .accessibilityIdentifier("sculptor_device_identity_badge")
                DeviceSiliconMotionBadgeView(
                    hardwareTier: state.deviceTier,
                    deviceLabel: state.deviceDisplayName,
                    accentColor: tokens.accentInkHex.swiftUIColor,
                    panelColor: tokens.panelHex.swiftUIColor,
                    textColor: tokens.textPrimaryHex.swiftUIColor
                )
                if state.current.highContrastAaa {
                    HonestStatusBadge("WCAG AAA >= 7:1", level: .verified)
                        .accessibilityIdentifier("sculptor_aaa_badge")
                }
                if !state.current.addedObjects.isEmpty {
                    HonestStatusBadge("+\(state.current.addedObjects.count) ADDED OBJECT", level: .verified)
                        .accessibilityIdentifier("sculptor_added_objects_badge")
                }
                if let receipt = state.current.exportReceiptLabel {
                    HonestStatusBadge(
                        DeviceHardwareIdentity.withNonBreakingZeroBytes(receipt),
                        level: state.current.isExportReceiptVerified ? .verified : .partial
                    )
                    .accessibilityIdentifier("sculptor_export_receipt_badge")
                }
            }
        }
    }

    private var headerTitleGroup: some View {
        HStack(alignment: .center, spacing: 10) {
            FoxWaxSealStampView(
                state: state.current.isExportReceiptVerified ? .sealedVerified : .idleBreathing,
                palette: state.current.highContrastAaa ? .obsidianAaa : .crimsonClassic,
                size: 46
            )
            VStack(alignment: .leading, spacing: 2) {
                Text(activeArchetype.displayName)
                    .font(state.current.fontPair.headingFont())
                .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("sculptor_archetype_title")

            Text("\(activeArchetype.family.displayName) · #\(activeArchetype.index)/100 · \(state.current.lastActionSummary)")
                .font(.caption.weight(.medium))
                .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("sculptor_archetype_subtitle")
            }
        }
    }

    private var wireTagPill: some View {
        Text(SelfwareBiDi.isolateLtr(state.wireContext.compactSelectionTag))
            .font(.caption.monospaced().weight(.bold))
            .foregroundStyle(tokens.onAccentHex.swiftUIColor)
            .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)
            .minimumScaleFactor(0.85)
            .fixedSize(horizontal: !dynamicTypeSize.isAccessibilitySize, vertical: true)
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(tokens.accentHex.swiftUIColor)
            .clipShape(Capsule())
            .accessibilityIdentifier("sculptor_wire_sel_tag")
            .accessibilityLabel("Selected FunctionGemma slot \(state.wireContext.compactSelectionTag)")
    }

    // MARK: - Featured 100-App Showcase Switcher

    private var archetypeQuickSwitcher: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                Image(systemName: "square.grid.2x2")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                    .accessibilityHidden(true)
                Text("APP STUDIO PRESETS")
                    .font(.caption.weight(.bold))
                    .tracking(0.6)
                    .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("sculptor_presets_header")
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(ArchetypeQuickPreview.featuredShowcase.prefix(6)) { item in
                    let isSelected = item.id == activeArchetype.id
                    Button {
                        performTapHaptic()
                        withStudioAnimation {
                            state.selectArchetype(id: item.id)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: item.sfSymbol)
                                .font(.caption.weight(.semibold))
                                .accessibilityHidden(true)
                            Text(item.referenceIconName)
                                .font(.caption.weight(.semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(
                            isSelected
                                ? tokens.onAccentHex.swiftUIColor
                                : tokens.textPrimaryHex.swiftUIColor
                        )
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(
                            isSelected
                                ? tokens.accentHex.swiftUIColor
                                : tokens.panelHex.swiftUIColor
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(
                                    isSelected ? tokens.focusRingHex.swiftUIColor : tokens.hairlineHex.swiftUIColor,
                                    lineWidth: isSelected ? 2 : 1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "sculptor_archetype_pill_\(item.id)")
                    .accessibilityIdentifier("sculptor_archetype_pill_\(item.id)")
                    .accessibilityAddTraits(isSelected ? .isSelected : [])
                }
            }
        }
        .padding(state.current.density.cardPadding)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tokens.panelAltHex.swiftUIColor)
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(tokens.hairlineHex.swiftUIColor, lineWidth: 1.0)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sculptor_presets_card")
    }

    // MARK: - Tap-to-Sculpt Semantic Canvas Cards (2-Col Bento on >= 700pt iPad)

    private func semanticCanvasSection(horizontalPadding: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: state.current.density.sectionSpacing) {
            if !isChromeCollapsed {
                Text("TAP ANY OBJECT TO SCULPT (\(SelfwareBiDi.isolateLtr(state.wireContext.compactSelectionTag)))")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, horizontalPadding)
            }

            SculptorBentoGridLayout(
                wideThreshold: 700,
                horizontalPadding: horizontalPadding,
                columnSpacing: 12,
                rowSpacing: state.current.density.sectionSpacing,
                forceSingleColumn: dynamicTypeSize.isAccessibilitySize
            ) {
                semanticSlotCard(slot: .heroKpi) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(activeArchetype.heroMetricLabel)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: DeviceHardwareIdentity.withNonBreakingZeroBytes(activeArchetype.heroMetricValue)))
                            .font(state.current.fontPair.metricFont())
                            .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                semanticSlotCard(slot: .primaryChart) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: DeviceHardwareIdentity.withNonBreakingZeroBytes(activeArchetype.chartSummary)))
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)
                            .fixedSize(horizontal: false, vertical: true)
                        HStack(alignment: .bottom, spacing: 6) {
                            ForEach([0.42, 0.65, 0.54, 0.82, 0.71, 0.94, 0.87], id: \.self) { ratio in
                                RoundedRectangle(cornerRadius: 4, style: .continuous)
                                    .fill(tokens.accentHex.swiftUIColor)
                                    .frame(maxWidth: .infinity)
                                    .frame(height: max(12, CGFloat(ratio) * 34))
                            }
                        }
                        .frame(height: 36)
                        .accessibilityHidden(true)
                    }
                }

                semanticSlotCard(slot: .filterBar) {
                    V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                        ForEach(["Today", "7D", "Verified", activeArchetype.family.displayName], id: \.self) { chip in
                            Text(chip)
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 4)
                                .background(tokens.panelAltHex.swiftUIColor)
                                .clipShape(Capsule())
                        }
                    }
                }

                semanticSlotCard(slot: .quickAdd) {
                    HStack(spacing: 8) {
                        Image(systemName: "plus.circle.fill")
                            .font(.title3)
                            .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                            .accessibilityHidden(true)
                        Text(activeArchetype.quickAddLabel)
                            .font(state.current.fontPair.bodyFont().weight(.semibold))
                            .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: 4)
                    }
                }

                semanticSlotCard(slot: .mainList) {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(Array(activeArchetype.sampleItems.enumerated()), id: \.offset) { idx, row in
                            HStack(alignment: .top, spacing: 8) {
                                Text("\(idx + 1).")
                                    .font(.caption.monospaced().weight(.bold))
                                    .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                                Text(row)
                                    .font(state.current.fontPair.bodyFont())
                                    .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        if !state.current.addedObjects.isEmpty {
                            ForEach(Array(state.current.addedObjects.enumerated()), id: \.offset) { idx, added in
                                Text("+ [\(idx + 1)] \(added) · Added locally")
                                    .font(.caption.monospaced().weight(.semibold))
                                    .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .accessibilityIdentifier("sculptor_added_object_\(idx)")
                            }
                        }
                    }
                }

                semanticSlotCard(slot: .deviceHud) {
                    let eval = IosDeviceCapabilityGate.evaluate(
                        feature: activeArchetype.highlightedBadge,
                        for: state.deviceTier
                    )
                    VStack(alignment: .leading, spacing: 4) {
                        Text("\(eval.feature.title) · \(state.deviceDisplayName)")
                            .font(.caption.weight(.bold))
                            .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                            .fixedSize(horizontal: false, vertical: true)
                        Text("\(eval.statusLabel) — \(DeviceHardwareIdentity.withNonBreakingZeroBytes(eval.fallbackDetail))")
                            .font(.caption)
                            .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                semanticSlotCard(slot: .bottomCta) {
                    HStack(spacing: 8) {
                        Image(systemName: "bolt.fill")
                            .foregroundStyle(tokens.onAccentHex.swiftUIColor)
                            .accessibilityHidden(true)
                        Text(activeArchetype.bottomCtaLabel)
                            .font(state.current.fontPair.bodyFont().weight(.bold))
                            .foregroundStyle(tokens.onAccentHex.swiftUIColor)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: 4)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .background(tokens.accentHex.swiftUIColor)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sculptor_semantic_canvas_section")
    }

    private func semanticSlotCard<Content: View>(
        slot: SemanticObjectSlot,
        @ViewBuilder content: () -> Content
    ) -> some View {
        let isFocused = state.current.selectedSlot == slot
        return Button {
            performTapHaptic()
            withStudioAnimation {
                state.selectSlot(slot)
            }
        } label: {
            VStack(alignment: .leading, spacing: 8) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 6) {
                        slotHeaderLabel(slot: slot)
                        Spacer(minLength: 4)
                        if isFocused {
                            focusSlotTag(slot: slot)
                        }
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        slotHeaderLabel(slot: slot)
                        if isFocused {
                            focusSlotTag(slot: slot)
                        }
                    }
                }

                content()
            }
            .padding(state.current.density.cardPadding)
            .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
            .background(tokens.panelHex.swiftUIColor)
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(
                        isFocused ? tokens.focusRingHex.swiftUIColor : tokens.hairlineHex.swiftUIColor,
                        lineWidth: isFocused ? 2.5 : 1.0
                    )
            )
            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            .shadow(
                color: isFocused ? tokens.focusRingHex.swiftUIColor.opacity(0.24) : Color.clear,
                radius: isFocused ? 6 : 0,
                y: isFocused ? 2 : 0
            )
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: "sculptor_slot_\(slot.rawValue)")
        .accessibilityIdentifier("sculptor_slot_\(slot.rawValue)")
        .accessibilityLabel("\(slot.displayName) semantic object")
        .accessibilityValue(isFocused ? "Focused \(slot.wireTag)" : "Not selected")
        .accessibilityHint("Double tap to focus \(slot.wireTag) for voice and live tuning")
        .accessibilityAddTraits(isFocused ? .isSelected : [])
    }

    private func slotHeaderLabel(slot: SemanticObjectSlot) -> some View {
        HStack(spacing: 6) {
            Image(systemName: slot.sfSymbol)
                .font(.caption.weight(.semibold))
                .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                .accessibilityHidden(true)
            Text(slot.displayName.uppercased())
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func focusSlotTag(slot: SemanticObjectSlot) -> some View {
        Text(SelfwareBiDi.isolateLtr(slot.wireTag))
            .font(.caption2.monospaced().weight(.bold))
            .foregroundStyle(tokens.onAccentHex.swiftUIColor)
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(tokens.accentHex.swiftUIColor)
            .clipShape(Capsule())
    }

    // MARK: - Honest Device-Specific Capability Badge Strip

    private var deviceCapabilityStrip: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("DEVICE CAPABILITIES · \(state.deviceDisplayName.uppercased())")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)
                .fixedSize(horizontal: false, vertical: true)

            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                ForEach(state.deviceCapabilities) { eval in
                    let isBound = state.current.boundFeatures.contains(eval.feature)
                    let suffix = isBound
                        ? (eval.isHardwareVerified ? " · BOUND" : " · BOUND (FALLBACK)")
                        : ""
                    HonestStatusBadge(
                        "\(eval.feature.title): \(eval.statusLabel)\(suffix)",
                        level: eval.badgeLevel
                    )
                    .accessibilityIdentifier("sculptor_ios_cap_\(eval.feature.rawValue)")
                }
            }
        }
        .padding(state.current.density.cardPadding)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tokens.panelAltHex.swiftUIColor)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sculptor_device_capability_strip")
    }

    // MARK: - Headline Hero: 1-Click Next-Step Suggestion Rail (JEPA 4-Chip Cascade)

    private var railVersionTag: some View {
        Text(SelfwareBiDi.isolateLtr("v\(state.current.version)"))
            .font(.caption2.monospaced().weight(.bold))
            .foregroundStyle(tokens.accentInkHex.swiftUIColor)
            .lineLimit(1)
            .fixedSize(horizontal: true, vertical: true)
            .accessibilityIdentifier("sculptor_rail_version_tag")
            .accessibilityLabel("v\(state.current.version)")
    }

    private var jepaNextStepRail: some View {
        VStack(alignment: .leading, spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) {
                    Image(systemName: "sparkles")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                        .accessibilityHidden(true)
                    Text("ONE-CLICK NEXT STEPS · SAY \"DO NUMBER 1–4\"")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    railVersionTag
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text("ONE-CLICK NEXT STEPS · SAY \"DO NUMBER 1–4\"")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                        .fixedSize(horizontal: false, vertical: true)
                    railVersionTag
                }
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(state.jepaChips) { chip in
                    Button {
                        performTapHaptic()
                        withStudioAnimation {
                            if let applied = state.applyJepaChip(
                                number: chip.number,
                                client: client,
                                coreClient: coreClient,
                                onEngageVaultLock: onEngageVaultLock
                            ) {
                                onJepaChipTriggered?(applied)
                            }
                        }
                    } label: {
                        HStack(alignment: .top, spacing: 8) {
                            ZStack {
                                Circle()
                                    .fill(tokens.accentHex.swiftUIColor)
                                Text(SelfwareBiDi.isolateLtr("\(chip.number)"))
                                    .font(.caption.monospaced().weight(.heavy))
                                    .foregroundStyle(tokens.onAccentHex.swiftUIColor)
                                    .lineLimit(1)
                                    .minimumScaleFactor(0.75)
                            }
                            .frame(width: max(24, stepBadgeDiameter), height: max(24, stepBadgeDiameter))

                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 4) {
                                    Image(systemName: chip.sfSymbol)
                                        .font(.caption2.weight(.bold))
                                        .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                                        .accessibilityHidden(true)
                                    Text(SelfwareBiDi.isolateTechnicalTokens(in: chip.title))
                                        .font(.caption.weight(.bold))
                                        .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                Text(SelfwareBiDi.isolateTechnicalTokens(in: DeviceHardwareIdentity.withNonBreakingZeroBytes(chip.impactSubtitle)))
                                    .font(.caption2.weight(.medium))
                                    .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 50, alignment: .leading)
                        .background(tokens.panelHex.swiftUIColor)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(tokens.accentHex.swiftUIColor.opacity(0.45), lineWidth: 1.4)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "sculptor_jepa_chip_\(chip.number)")
                    .accessibilityIdentifier("sculptor_jepa_chip_\(chip.number)")
                    .accessibilityLabel("Option \(chip.number), \(chip.title). \(chip.impactSubtitle)")
                    .accessibilityHint("Tap or say \(chip.voiceHint)")
                }
            }
        }
        .padding(state.current.density.cardPadding)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tokens.panelAltHex.swiftUIColor)
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(tokens.accentHex.swiftUIColor.opacity(0.35), lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sculptor_jepa_rail")
    }

    // MARK: - 120 Hz Live Tuner Strip (Play / Mockup Inspired)

    private var liveTunerStrip: some View {
        VStack(alignment: .leading, spacing: 12) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .center, spacing: 8) {
                    tunerStripTitle
                    Spacer(minLength: 6)
                    undoVersionButton
                }
                VStack(alignment: .leading, spacing: 8) {
                    tunerStripTitle
                    undoVersionButton
                }
            }

            // Quick Tone / Contrast actions (Warmer, Cooler, AAA)
            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                tunerActionButton(
                    id: "sculptor_tuner_warmer",
                    label: "Warmer",
                    symbol: "sun.max.fill",
                    isActive: false
                ) {
                    state.applyWarmer()
                }
                tunerActionButton(
                    id: "sculptor_tuner_cooler",
                    label: "Cooler",
                    symbol: "snowflake",
                    isActive: false
                ) {
                    state.applyCooler()
                }
                tunerActionButton(
                    id: "sculptor_tuner_aaa",
                    label: state.current.highContrastAaa ? "AAA On" : "AAA Contrast",
                    symbol: "circle.lefthalf.filled",
                    isActive: state.current.highContrastAaa
                ) {
                    state.toggleHighContrastAaa()
                }
            }

            // Palette Genome Pills (all 16 presets: 10 core + 6 fresh v0.9.17)
            Text("PALETTE GENOME (16)")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(PaletteGenomeOption.allCases) { option in
                    let isSelected = state.effectivePalette == option
                    let optTokens = option.tokens
                    Button {
                        performTapHaptic()
                        withStudioAnimation {
                            state.setPalette(option)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Circle()
                                .fill(optTokens.accentHex.swiftUIColor)
                                .overlay(
                                    Circle().strokeBorder(optTokens.textPrimaryHex.swiftUIColor, lineWidth: 1)
                                )
                                .frame(width: 14, height: 14)
                                .accessibilityHidden(true)
                            Text(option.displayName)
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(
                                    isSelected
                                        ? tokens.onAccentHex.swiftUIColor
                                        : tokens.textPrimaryHex.swiftUIColor
                                )
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(.horizontal, 10)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(
                            isSelected ? tokens.accentHex.swiftUIColor : tokens.panelHex.swiftUIColor
                        )
                        .overlay(
                            Capsule()
                                .strokeBorder(
                                    isSelected ? tokens.focusRingHex.swiftUIColor : tokens.hairlineHex.swiftUIColor,
                                    lineWidth: isSelected ? 2 : 1
                                )
                        )
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "sculptor_palette_\(option.rawValue)")
                    .accessibilityIdentifier("sculptor_palette_\(option.rawValue)")
                    .accessibilityAddTraits(isSelected ? .isSelected : [])
                }
            }

            // Surface Material Chips (all 6 canonical Fresh Styles materials)
            Text("SURFACE MATERIAL (6)")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(SurfaceMaterial.allCases) { materialOption in
                    let isSelected = state.current.surfaceMaterial == materialOption
                    Button {
                        performTapHaptic()
                        withStudioAnimation {
                            state.setSurfaceMaterial(materialOption)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: materialOption.sfSymbol)
                                .font(.caption2.weight(.semibold))
                                .accessibilityHidden(true)
                            Text(materialOption.displayName)
                                .font(.caption.weight(.semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(
                            isSelected ? tokens.onAccentHex.swiftUIColor : tokens.textPrimaryHex.swiftUIColor
                        )
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(
                            isSelected ? tokens.accentHex.swiftUIColor : tokens.panelHex.swiftUIColor
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(
                                    isSelected ? tokens.focusRingHex.swiftUIColor : tokens.hairlineHex.swiftUIColor,
                                    lineWidth: isSelected ? 2 : 1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "sculptor_material_\(materialOption.rawValue)")
                    .accessibilityIdentifier("sculptor_material_\(materialOption.rawValue)")
                    .accessibilityAddTraits(isSelected ? .isSelected : [])
                }
            }

            // Font Genome Chips (all 8 presets)
            Text("FONT GENOME")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(FontPairGenomeOption.allCases) { fontOption in
                    let isSelected = state.current.fontPair == fontOption
                    Button {
                        performTapHaptic()
                        withStudioAnimation {
                            state.setFontPair(fontOption)
                        }
                    } label: {
                        Text(fontOption.displayName)
                            .font(.system(.caption, design: fontOption.fontDesign, weight: .semibold))
                            .foregroundStyle(
                                isSelected ? tokens.onAccentHex.swiftUIColor : tokens.textPrimaryHex.swiftUIColor
                            )
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(
                                isSelected ? tokens.accentHex.swiftUIColor : tokens.panelHex.swiftUIColor
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .strokeBorder(
                                        isSelected ? tokens.focusRingHex.swiftUIColor : tokens.hairlineHex.swiftUIColor,
                                        lineWidth: isSelected ? 2 : 1
                                    )
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "sculptor_font_\(fontOption.rawValue)")
                    .accessibilityIdentifier("sculptor_font_\(fontOption.rawValue)")
                    .accessibilityAddTraits(isSelected ? .isSelected : [])
                }
            }

            // Density S / M / L Pills
            Text("DENSITY")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(DensityOption.allCases) { densityOption in
                    let isSelected = state.current.density == densityOption
                    Button {
                        performTapHaptic()
                        withStudioAnimation {
                            state.setDensity(densityOption)
                        }
                    } label: {
                        Text(densityOption.displayName)
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(
                                isSelected ? tokens.onAccentHex.swiftUIColor : tokens.textPrimaryHex.swiftUIColor
                            )
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(
                                isSelected ? tokens.accentHex.swiftUIColor : tokens.panelHex.swiftUIColor
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .strokeBorder(
                                        isSelected ? tokens.focusRingHex.swiftUIColor : tokens.hairlineHex.swiftUIColor,
                                        lineWidth: isSelected ? 2 : 1
                                    )
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "sculptor_density_\(densityOption.rawValue)")
                    .accessibilityIdentifier("sculptor_density_\(densityOption.rawValue)")
                    .accessibilityAddTraits(isSelected ? .isSelected : [])
                }
            }

            // Local Snapshot Vault & Deterministic JSON Cartridge Export (`P1-2`)
            Text("SNAPSHOT VAULT & CARTRIDGE")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(tokens.textSecondaryHex.swiftUIColor)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                tunerActionButton(
                    id: "sculptor_save_snapshot_btn",
                    label: "Save Snapshot",
                    symbol: "tray.and.arrow.down.fill",
                    isActive: lastSavedSnapshotURL != nil
                ) {
                    saveSnapshotToVault()
                }

                tunerActionButton(
                    id: "sculptor_export_cartridge_btn",
                    label: "Export .swapp.json",
                    symbol: "doc.text.fill",
                    isActive: exportedCartridgeURL != nil
                ) {
                    exportCartridgeToVault()
                }

                if let exportedURL = exportedCartridgeURL {
                    ShareLink(
                        item: exportedURL,
                        subject: Text("Selfware Sculpted UI Cartridge (.swapp.json)"),
                        message: Text("Deterministic SHA-256 verified sculpted UI cartridge (0 B cloud egress).")
                    ) {
                        HStack(spacing: 6) {
                            Image(systemName: "square.and.arrow.up")
                                .font(.caption.weight(.semibold))
                                .accessibilityHidden(true)
                            Text("Share JSON")
                                .font(.caption.weight(.bold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(tokens.onAccentHex.swiftUIColor)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(tokens.accentHex.swiftUIColor)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(tokens.focusRingHex.swiftUIColor, lineWidth: 2)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "sculptor_share_cartridge_link")
                    .accessibilityIdentifier("sculptor_share_cartridge_link")
                }
            }

            if let shortSha = exportedCartridgeShortSha {
                Text(SelfwareBiDi.isolateTechnicalTokens(
                    in: "CARTRIDGE SHA256=\(shortSha) · UNDO=\(state.undoStack.count) · 0 B CLOUD"
                ))
                .font(.caption2.monospaced().weight(.semibold))
                .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("sculptor_cartridge_digest_label")
            }
        }
        .padding(state.current.density.cardPadding)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tokens.panelAltHex.swiftUIColor)
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(tokens.hairlineHex.swiftUIColor, lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sculptor_live_tuner_strip")
    }

    private var tunerStripTitle: some View {
        HStack(spacing: 6) {
            Image(systemName: "slider.horizontal.3")
                .font(.callout.weight(.bold))
                .foregroundStyle(tokens.accentInkHex.swiftUIColor)
                .accessibilityHidden(true)
            Text(SelfwareBiDi.isolateTechnicalTokens(in: "LIVE TUNER · 120 HZ"))
                .font(.caption.monospaced().weight(.bold))
                .foregroundStyle(tokens.textPrimaryHex.swiftUIColor)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)
                .fixedSize(horizontal: !dynamicTypeSize.isAccessibilitySize, vertical: true)
        }
    }

    private var undoVersionButton: some View {
        Button {
            performTapHaptic()
            withStudioAnimation {
                _ = state.undo()
            }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "arrow.uturn.backward")
                    .font(.caption.weight(.bold))
                    .accessibilityHidden(true)
                Text(SelfwareBiDi.isolateLtr(state.undoButtonLabel))
                    .font(.caption.monospaced().weight(.bold))
                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)
                    .minimumScaleFactor(0.85)
                    .fixedSize(horizontal: !dynamicTypeSize.isAccessibilitySize, vertical: true)
            }
            .foregroundStyle(
                state.canUndo ? tokens.onAccentHex.swiftUIColor : tokens.textSecondaryHex.swiftUIColor
            )
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(minWidth: 44, minHeight: 44)
            .background(
                state.canUndo ? tokens.accentHex.swiftUIColor : tokens.panelHex.swiftUIColor
            )
            .overlay(
                Capsule()
                    .strokeBorder(tokens.hairlineHex.swiftUIColor, lineWidth: 1)
            )
            .clipShape(Capsule())
        }
        .buttonStyle(.plain)
        .disabled(!state.canUndo)
        .reportHigTouchTarget(id: "sculptor_undo_btn")
        .accessibilityIdentifier("sculptor_undo_btn")
        .accessibilityLabel(state.canUndo ? "Undo to previous version \(state.undoButtonLabel)" : "At base version 1")
    }

    private func tunerActionButton(
        id: String,
        label: String,
        symbol: String,
        isActive: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button {
            performTapHaptic()
            withStudioAnimation {
                action()
            }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: symbol)
                    .font(.caption.weight(.semibold))
                    .accessibilityHidden(true)
                Text(label)
                    .font(.caption.weight(.bold))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundStyle(
                isActive ? tokens.onAccentHex.swiftUIColor : tokens.textPrimaryHex.swiftUIColor
            )
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(minWidth: 44, minHeight: 44)
            .background(
                isActive ? tokens.accentHex.swiftUIColor : tokens.panelHex.swiftUIColor
            )
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(
                        isActive ? tokens.focusRingHex.swiftUIColor : tokens.hairlineHex.swiftUIColor,
                        lineWidth: isActive ? 2 : 1
                    )
            )
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: id)
        .accessibilityIdentifier(id)
        .accessibilityAddTraits(isActive ? .isSelected : [])
    }

    private func withStudioAnimation(_ updates: () -> Void) {
        if reduceMotion {
            updates()
        } else {
            withAnimation(.spring(response: 0.24, dampingFraction: 0.82)) {
                updates()
            }
        }
    }

    private func performTapHaptic() {
        #if os(iOS) && canImport(UIKit)
        let generator = UIImpactFeedbackGenerator(style: .light)
        generator.impactOccurred()
        #endif
    }

    private func persistSessionIfEnabled() {
        guard autoPersistSnapshots else { return }
        if let saved = try? snapshotVault.saveSession(state) {
            lastSavedSnapshotURL = saved
        }
    }

    private func saveSnapshotToVault() {
        if let saved = try? snapshotVault.saveSession(state) {
            lastSavedSnapshotURL = saved
        }
    }

    private func exportCartridgeToVault() {
        if let (cartridge, fileURL) = try? state.exportJsonCartridge(to: snapshotVault) {
            exportedCartridgeURL = fileURL
            exportedCartridgeShortSha = cartridge.shortSha256
            lastSavedSnapshotURL = snapshotVault.latestSessionFileURL
        }
    }
}
