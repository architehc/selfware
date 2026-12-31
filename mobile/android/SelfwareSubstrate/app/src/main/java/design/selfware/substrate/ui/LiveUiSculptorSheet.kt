package design.selfware.substrate.ui

import android.app.ActivityManager
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.AcUnit
import androidx.compose.material.icons.filled.AddBox
import androidx.compose.material.icons.filled.AddCircle
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.Bolt
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Contrast
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Palette
import androidx.compose.material.icons.filled.Sensors
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.WbSunny
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Locale

// MARK: - 1. Canonical v4.7 100-App Archetype Families & Catalog

enum class AppArchetypeFamily(
    val wireId: String,
    val displayName: String,
    val defaultPalette: PaletteGenomeOption,
    val defaultFont: FontPairGenomeOption,
    val recommendedCapability: AndroidDeviceCapabilityChip
) {
    PRODUCTIVITY_TIME(
        "productivity_time",
        "Productivity & Time",
        PaletteGenomeOption.CALM_TIMELINE,
        FontPairGenomeOption.SOFT_ROUNDED,
        AndroidDeviceCapabilityChip.MATERIAL_YOU
    ),
    SAAS_REVOPS_WORK(
        "saas_revops_work",
        "SaaS & RevOps",
        PaletteGenomeOption.TACTILE_PLAY,
        FontPairGenomeOption.COMPACT_PRO,
        AndroidDeviceCapabilityChip.FOLDABLE_DUAL_PANE
    ),
    FINANCE_LEDGER_PQ(
        "finance_ledger_pq",
        "Finance & PQ Ledger",
        PaletteGenomeOption.SWISS_FINANCE,
        FontPairGenomeOption.SWISS_FINANCE,
        AndroidDeviceCapabilityChip.STRONGBOX_KEYSTORE
    ),
    HEALTH_FITNESS_BIO(
        "health_fitness_bio",
        "Health & Bio",
        PaletteGenomeOption.MIDNIGHT_EMERALD,
        FontPairGenomeOption.STUDIO_GROTESK,
        AndroidDeviceCapabilityChip.BLE_GATT_HEALTH
    ),
    JOURNAL_CALM_COMMS(
        "journal_calm_comms",
        "Journal & Calm",
        PaletteGenomeOption.WARM_PAPER,
        FontPairGenomeOption.EDITORIAL_SERIF,
        AndroidDeviceCapabilityChip.ON_DEVICE_STT
    ),
    MEDIA_AUDIO_CREATIVE(
        "media_audio_creative",
        "Media & Creative",
        PaletteGenomeOption.OLED_FOCUS,
        FontPairGenomeOption.STUDIO_GROTESK,
        AndroidDeviceCapabilityChip.FOLDABLE_DUAL_PANE
    ),
    TRAVEL_MAPS_WEATHER(
        "travel_maps_weather",
        "Travel & Weather",
        PaletteGenomeOption.SOLAR_AMBER,
        FontPairGenomeOption.SYSTEM_CLEAN,
        AndroidDeviceCapabilityChip.NFC_NDEF_TRIGGER
    ),
    SHOPPING_HOME_LIFE(
        "shopping_home_life",
        "Shopping & Home",
        PaletteGenomeOption.MATERIAL_YOU_SEED,
        FontPairGenomeOption.SYSTEM_CLEAN,
        AndroidDeviceCapabilityChip.ML_KIT_BARCODE_OCR
    ),
    LEARNING_MUSIC_STUDY(
        "learning_music_study",
        "Learning & Music",
        PaletteGenomeOption.TACTILE_PLAY,
        FontPairGenomeOption.SOFT_ROUNDED,
        AndroidDeviceCapabilityChip.ON_DEVICE_STT
    ),
    IOT_HARDWARE_DEV(
        "iot_hardware_dev",
        "IoT & Hardware Dev",
        PaletteGenomeOption.BRUTALIST_INK,
        FontPairGenomeOption.TERMINAL_MONO,
        AndroidDeviceCapabilityChip.NFC_NDEF_TRIGGER
    )
}

@Immutable
data class ArchetypeQuickPreview(
    val index: Int,
    val id: String,
    val family: AppArchetypeFamily,
    val displayName: String,
    val referenceIconName: String,
    val defaultPalette: PaletteGenomeOption = family.defaultPalette,
    val defaultFont: FontPairGenomeOption = family.defaultFont,
    val defaultDensity: DensityOption = DensityOption.COZY,
    val heroMetricLabel: String,
    val heroMetricValue: String,
    val chartSummary: String = "7-day sample trend · preview",
    val quickAddLabel: String = "Quick Add $referenceIconName",
    val sampleItems: List<String> = listOf(
        "$referenceIconName: Sample preview record",
        "${family.displayName} · Preview preset (unmeasured)",
        "Tap any card to emit sel=<slot>"
    ),
    val bottomCtaLabel: String,
    val highlightedCapability: AndroidDeviceCapabilityChip = family.recommendedCapability
)

object ArchetypeCatalogV47 {
    val FEATURED_SHOWCASE_IDS: List<String> = listOf(
        "tiimo_visual_timeline",
        "hubspot_crm_deal_pipeline",
        "bevel_recovery_readiness",
        "linear_sprint_issue_tracker",
        "copilot_cashflow_ledger",
        "focus_friend_timer_companion",
        "notion_blocks_knowledge_wiki",
        "polarsteps_trip_journal_map",
        "guitar_wiz_chord_tuner_trainer",
        "camscanner_vision_pdf_vault",
        "apple_home_matter_scene_hub"
    )

    private data class Spec(
        val family: AppArchetypeFamily,
        val id: String,
        val title: String,
        val icon: String,
        val metricLabel: String,
        val metricVal: String,
        val cta: String
    )

    private val rawSpecs: List<Spec> = listOf(
        // 1. productivity_time (1..10)
        Spec(AppArchetypeFamily.PRODUCTIVITY_TIME, "tiimo_visual_timeline", "Tiimo Visual Timeline", "Tiimo", "Focus Block", "42m left", "Start Focus Block"),
        Spec(AppArchetypeFamily.PRODUCTIVITY_TIME, "focus_friend_timer_companion", "Focus Friend Companion", "Focus Friend", "Deep Streak", "4 sessions", "Grow Companion"),
        Spec(AppArchetypeFamily.PRODUCTIVITY_TIME, "notion_blocks_knowledge_wiki", "Notion Blocks Wiki", "Notion", "Synced Pages", "128 local", "New Block Page"),
        Spec(AppArchetypeFamily.PRODUCTIVITY_TIME, "camscanner_vision_pdf_vault", "CamScanner OCR Vault", "CamScanner", "OCR Scans", "19 PDFs", "Scan Document"),
        Spec(AppArchetypeFamily.PRODUCTIVITY_TIME, "things_gtd_inbox_tasks", "Things GTD Inbox", "Things 3", "Today Queue", "6 tasks", "Capture Task"),
        Spec(AppArchetypeFamily.PRODUCTIVITY_TIME, "fantastical_agenda_timeblock", "Fantastical Agenda", "Fantastical", "Next Event", "14:30 Sync", "Add Timeblock"),
        Spec(AppArchetypeFamily.PRODUCTIVITY_TIME, "obsidian_local_graph_notes", "Obsidian Local Graph", "Obsidian", "Backlinks", "342 notes", "Create Note"),
        Spec(AppArchetypeFamily.PRODUCTIVITY_TIME, "structured_day_planner", "Structured Day Plan", "Structured", "Energy Budget", "78% open", "Schedule Slot"),
        Spec(AppArchetypeFamily.PRODUCTIVITY_TIME, "toggl_billable_time_tracker", "Toggl Billable Timer", "Toggl Track", "Billable Today", "5h 20m", "Log Session"),
        Spec(AppArchetypeFamily.PRODUCTIVITY_TIME, "forest_deep_work_pomodoro", "Forest Pomodoro Grove", "Forest", "Trees Grown", "12 today", "Plant 25m Tree"),

        // 2. saas_revops_work (11..20)
        Spec(AppArchetypeFamily.SAAS_REVOPS_WORK, "hubspot_crm_deal_pipeline", "HubSpot Deal Pipeline", "HubSpot Sales", "Weighted Pipe", "$284K", "Advance Deal Stage"),
        Spec(AppArchetypeFamily.SAAS_REVOPS_WORK, "linear_sprint_issue_tracker", "Linear Sprint Tracker", "Linear", "Cycle Velocity", "92% done", "Create Issue"),
        Spec(AppArchetypeFamily.SAAS_REVOPS_WORK, "stripe_mrr_revenue_cockpit", "Stripe MRR Cockpit", "Stripe", "Net MRR", "$48.2K", "Inspect Churn"),
        Spec(AppArchetypeFamily.SAAS_REVOPS_WORK, "zendesk_support_sla_queue", "Zendesk SLA Queue", "Zendesk", "First Reply", "11m median", "Triage Ticket"),
        Spec(AppArchetypeFamily.SAAS_REVOPS_WORK, "airtable_ops_relational_grid", "Airtable Ops Grid", "Airtable", "Active Records", "1,420 rows", "Add Record"),
        Spec(AppArchetypeFamily.SAAS_REVOPS_WORK, "jira_release_burndown_board", "Jira Release Board", "Jira", "Release Gate", "3 blockers", "Update Sprint"),
        Spec(AppArchetypeFamily.SAAS_REVOPS_WORK, "gong_call_discovery_scorecard", "Gong Discovery Card", "Gong", "Talk Ratio", "41% rep", "Score Call"),
        Spec(AppArchetypeFamily.SAAS_REVOPS_WORK, "intercom_customer_health_hub", "Intercom Health Hub", "Intercom", "Health Score", "94 / 100", "Flag Renewal"),
        Spec(AppArchetypeFamily.SAAS_REVOPS_WORK, "datadog_incident_oncall_pager", "Incident On-Call Pager", "PagerDuty", "Open SEV-1", "0 active", "Ack Incident"),
        Spec(AppArchetypeFamily.SAAS_REVOPS_WORK, "figma_design_review_handoff", "Figma Review Handoff", "Figma", "Spec Parity", "100% tokens", "Approve Spec"),

        // 3. finance_ledger_pq (21..30)
        Spec(AppArchetypeFamily.FINANCE_LEDGER_PQ, "copilot_cashflow_ledger", "Copilot Cashflow Ledger", "Copilot", "Safe to Spend", "$1,420", "Log Transaction"),
        Spec(AppArchetypeFamily.FINANCE_LEDGER_PQ, "ynab_zero_based_envelopes", "YNAB Zero Envelopes", "YNAB", "Unassigned", "$340.00", "Assign Dollars"),
        Spec(AppArchetypeFamily.FINANCE_LEDGER_PQ, "monarch_net_worth_balance", "Monarch Net Worth", "Monarch", "Net Worth", "+6.4% MoM", "Reconcile Account"),
        Spec(AppArchetypeFamily.FINANCE_LEDGER_PQ, "splitwise_shared_tab_ledger", "Splitwise Shared Tab", "Splitwise", "Settled Net", "+$84.50", "Split Expense"),
        Spec(AppArchetypeFamily.FINANCE_LEDGER_PQ, "mercury_treasury_runway_desk", "Mercury Runway Desk", "Mercury", "Cash Runway", "19.5 mos", "Export Cashflow"),
        Spec(AppArchetypeFamily.FINANCE_LEDGER_PQ, "expensify_receipt_ocr_claims", "Expensify OCR Claims", "Expensify", "Pending Claims", "$612.80", "Capture Receipt"),
        Spec(AppArchetypeFamily.FINANCE_LEDGER_PQ, "sovereign_pq_multisig_vault", "Sovereign PQ Vault", "Selfware PQ", "ML-DSA-65", "2-of-3 OK", "Sign PQ Receipt"),
        Spec(AppArchetypeFamily.FINANCE_LEDGER_PQ, "invoice_freelance_ar_tracker", "Freelance Invoice AR", "FreshBooks", "A/R Outstanding", "$4,850", "Generate Invoice"),
        Spec(AppArchetypeFamily.FINANCE_LEDGER_PQ, "tax_quarterly_deduction_log", "Quarterly Tax Ledger", "Keeper", "Deductible YTD", "$8,910", "Tag Deduction"),
        Spec(AppArchetypeFamily.FINANCE_LEDGER_PQ, "subscription_renewal_radar", "Subscription Radar", "Rocket Money", "Monthly Burn", "$146 / mo", "Cancel Renewal"),

        // 4. health_fitness_bio (31..40)
        Spec(AppArchetypeFamily.HEALTH_FITNESS_BIO, "bevel_recovery_readiness", "Bevel Recovery Coach", "Bevel", "Recovery Score", "87% Peak", "Log Readiness"),
        Spec(AppArchetypeFamily.HEALTH_FITNESS_BIO, "gentler_streak_activity_load", "Gentler Activity Path", "Gentler Streak", "Path Status", "Optimal", "Log Workout"),
        Spec(AppArchetypeFamily.HEALTH_FITNESS_BIO, "strava_pace_splits_telemetry", "Strava Pace Telemetry", "Strava", "Threshold Pace", "4:28 /km", "Start Split Timer"),
        Spec(AppArchetypeFamily.HEALTH_FITNESS_BIO, "macrofactor_nutrition_macros", "MacroFactor Macros", "MacroFactor", "Protein Goal", "142 / 165g", "Quick Add Meal"),
        Spec(AppArchetypeFamily.HEALTH_FITNESS_BIO, "hevy_strength_rep_logger", "Hevy Strength Logger", "Hevy", "Session Volume", "14,250 lb", "Log Next Set"),
        Spec(AppArchetypeFamily.HEALTH_FITNESS_BIO, "oura_sleep_stage_hygiene", "Oura Sleep Hygiene", "Oura", "Sleep Efficiency", "91% Deep", "Set Bedtime"),
        Spec(AppArchetypeFamily.HEALTH_FITNESS_BIO, "migraine_barometer_trigger_log", "Migraine Pressure Log", "Migraine Buddy", "Barometer", "1008 hPa", "Log Aura Trigger"),
        Spec(AppArchetypeFamily.HEALTH_FITNESS_BIO, "polypharmacy_dose_guardrail", "Medisafe Dose Guard", "Medisafe", "Adherence", "100% AM", "Confirm Dose"),
        Spec(AppArchetypeFamily.HEALTH_FITNESS_BIO, "hydration_electrolyte_coach", "Waterllama Hydration", "Waterllama", "Hydration", "2.1 / 2.8 L", "Add 250 mL"),
        Spec(AppArchetypeFamily.HEALTH_FITNESS_BIO, "pediatric_fever_triage_board", "Pediatric Fever Board", "Huckleberry", "Last Reading", "37.2 °C", "Record Temp"),

        // 5. journal_calm_comms (41..50)
        Spec(AppArchetypeFamily.JOURNAL_CALM_COMMS, "day_one_encrypted_journal", "Day One Vault Journal", "Day One", "Entry Streak", "64 days", "New Entry"),
        Spec(AppArchetypeFamily.JOURNAL_CALM_COMMS, "stoic_morning_reflection_deck", "Stoic Reflection Deck", "Stoic", "Daily Prompt", "Control", "Write Reflection"),
        Spec(AppArchetypeFamily.JOURNAL_CALM_COMMS, "how_we_feel_emotion_compass", "How We Feel Compass", "How We Feel", "Check-In", "Grounded", "Log Mood"),
        Spec(AppArchetypeFamily.JOURNAL_CALM_COMMS, "headspace_breath_pacing_pad", "Headspace Breath Pad", "Headspace", "Box Cycle", "4-4-4-4s", "Begin Breathing"),
        Spec(AppArchetypeFamily.JOURNAL_CALM_COMMS, "waking_up_meditation_timer", "Waking Up Bell Timer", "Waking Up", "Mindful Mins", "20m sit", "Start Bell"),
        Spec(AppArchetypeFamily.JOURNAL_CALM_COMMS, "signal_local_contact_vault", "Signal Contact Vault", "Signal", "Verified Keys", "14 peers", "Verify Safety Key"),
        Spec(AppArchetypeFamily.JOURNAL_CALM_COMMS, "clay_relationship_cadence_crm", "Clay People Cadence", "Clay", "Due Catch-Ups", "3 friends", "Log Note"),
        Spec(AppArchetypeFamily.JOURNAL_CALM_COMMS, "gratitude_voice_memo_diary", "Voice Gratitude Diary", "Presently", "Voice Memos", "38 local", "Record Gratitude"),
        Spec(AppArchetypeFamily.JOURNAL_CALM_COMMS, "family_caregiver_shift_log", "Caregiver Shift Log", "Nara Baby", "Last Handoff", "2h 10m ago", "Log Handoff"),
        Spec(AppArchetypeFamily.JOURNAL_CALM_COMMS, "offline_crisis_safety_card", "Offline Safety Card", "SafePlace", "ICE Contacts", "3 pinned", "Open Calm Plan"),

        // 6. media_audio_creative (51..60)
        Spec(AppArchetypeFamily.MEDIA_AUDIO_CREATIVE, "halide_manual_exposure_log", "Halide Exposure Log", "Halide", "ISO / Shutter", "ISO 100 · 1/250", "Save Film Roll"),
        Spec(AppArchetypeFamily.MEDIA_AUDIO_CREATIVE, "kino_pro_video_lut_slate", "Kino Pro LUT Slate", "Kino", "Active LUT", "Apple Log", "Mark Take"),
        Spec(AppArchetypeFamily.MEDIA_AUDIO_CREATIVE, "pocket_casts_offline_queue", "Pocket Casts Queue", "Pocket Casts", "Downloaded", "6h 15m", "Play Next"),
        Spec(AppArchetypeFamily.MEDIA_AUDIO_CREATIVE, "voice_memos_studio_transcript", "Ferrite Voice Studio", "Ferrite", "Transcripts", "100% local", "Record Marker"),
        Spec(AppArchetypeFamily.MEDIA_AUDIO_CREATIVE, "procreate_palette_swatch_book", "Procreate Swatch Book", "Procreate", "Saved Palettes", "24 sets", "Sample Color"),
        Spec(AppArchetypeFamily.MEDIA_AUDIO_CREATIVE, "mockup_wireframe_play_canvas", "Play Wireframe Canvas", "Play / Mockup", "Frame Rate", "120 Hz", "Add Component"),
        Spec(AppArchetypeFamily.MEDIA_AUDIO_CREATIVE, "letterboxd_film_watchlist_log", "Letterboxd Watchlist", "Letterboxd", "Films 2026", "47 logged", "Rate Film"),
        Spec(AppArchetypeFamily.MEDIA_AUDIO_CREATIVE, "readwise_highlight_digest", "Readwise Local Digest", "Readwise", "Daily Review", "5 quotes", "Capture Quote"),
        Spec(AppArchetypeFamily.MEDIA_AUDIO_CREATIVE, "vinyl_crate_discogs_catalog", "Vinyl Crate Catalog", "Discogs", "Pressings", "184 LPs", "Scan Barcode"),
        Spec(AppArchetypeFamily.MEDIA_AUDIO_CREATIVE, "podcast_episode_show_notes", "Overcast Show Notes", "Overcast", "Bookmarks", "19 clips", "Clip Timestamp"),

        // 7. travel_maps_weather (61..70)
        Spec(AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "polarsteps_trip_journal_map", "Polarsteps Trip Map", "Polarsteps", "Trip Distance", "1,840 km", "Pin Stop"),
        Spec(AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "flighty_boarding_gate_radar", "Flighty Gate Radar", "Flighty", "Departure", "Gate B14 · On Time", "Check Boarding"),
        Spec(AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "carrot_hyperlocal_barometer", "CARROT Barometer", "CARROT Weather", "Pressure Trend", "-3.2 hPa/3h", "Log Sky Note"),
        Spec(AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "alltrails_offline_topo_pack", "AllTrails Topo Pack", "AllTrails", "Elevation Gain", "+640 m", "Drop Waypoint"),
        Spec(AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "wanderlog_day_itinerary_kit", "Wanderlog Itinerary", "Wanderlog", "Day 3 Stops", "5 pinned", "Add Place"),
        Spec(AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "packpoint_smart_luggage_list", "PackPoint Luggage", "PackPoint", "Packed Items", "22 / 26", "Check Bag"),
        Spec(AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "xe_offline_fx_rate_converter", "XE Offline FX Desk", "XE Currency", "USD -> EUR", "0.918 cached", "Swap Pair"),
        Spec(AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "citymapper_transit_transfers", "Citymapper Transfers", "Citymapper", "Saved Routes", "8 lines", "Pin Station"),
        Spec(AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "sunseeker_golden_hour_compass", "Lumy Golden Hour", "Lumy", "Golden Hour", "18:42 Local", "Set Photo Alert"),
        Spec(AppArchetypeFamily.TRAVEL_MAPS_WEATHER, "roadtrip_ev_fuel_stop_log", "EV Roadtrip Stop Log", "ABRP", "Battery Reserve", "74% SoC", "Log Charge Stop"),

        // 8. shopping_home_life (71..80)
        Spec(AppArchetypeFamily.SHOPPING_HOME_LIFE, "anylist_grocery_aisle_cart", "AnyList Grocery Cart", "AnyList", "Cart Remaining", "9 items", "Add Grocery"),
        Spec(AppArchetypeFamily.SHOPPING_HOME_LIFE, "paprika_pantry_recipe_scaler", "Paprika Recipe Scaler", "Paprika", "Scaled Yield", "4 servings", "Start Cook Timer"),
        Spec(AppArchetypeFamily.SHOPPING_HOME_LIFE, "planta_greenhouse_care_log", "Planta Care Schedule", "Planta", "Water Today", "3 plants", "Mark Watered"),
        Spec(AppArchetypeFamily.SHOPPING_HOME_LIFE, "sweepy_home_chore_rotation", "Sweepy Home Rotation", "Sweepy", "Home Freshness", "88% clean", "Complete Chore"),
        Spec(AppArchetypeFamily.SHOPPING_HOME_LIFE, "under_my_roof_asset_warranty", "Home Warranty Vault", "Under My Roof", "Insured Assets", "$42.5K", "Scan Serial"),
        Spec(AppArchetypeFamily.SHOPPING_HOME_LIFE, "espresso_dialin_extraction_lab", "Espresso Dial-In Lab", "Beanconqueror", "Shot Yield", "18g -> 36g / 29s", "Pull Shot Timer"),
        Spec(AppArchetypeFamily.SHOPPING_HOME_LIFE, "pet_vet_vaccine_weight_vault", "Pet Vet & Weight Vault", "11pets", "Next Vaccine", "In 42 days", "Log Feeding"),
        Spec(AppArchetypeFamily.SHOPPING_HOME_LIFE, "vehicle_service_mileage_book", "Vehicle Mileage Book", "Fuelly", "Avg Economy", "38.4 mpg", "Log Fill-Up"),
        Spec(AppArchetypeFamily.SHOPPING_HOME_LIFE, "wardrobe_capsule_outfit_grid", "Capsule Wardrobe Grid", "Indyx", "Cost / Wear", "$6.20 avg", "Log Outfit"),
        Spec(AppArchetypeFamily.SHOPPING_HOME_LIFE, "gift_vault_budget_wishlist", "Gift Budget Wishlist", "Giftster", "Gift Budget", "$210 left", "Add Gift Idea"),

        // 9. learning_music_study (81..90)
        Spec(AppArchetypeFamily.LEARNING_MUSIC_STUDY, "guitar_wiz_chord_tuner_trainer", "Guitar Wiz Chord Lab", "Guitar Wiz", "Tuning", "E A D G B E", "Practice Progression"),
        Spec(AppArchetypeFamily.LEARNING_MUSIC_STUDY, "anki_spaced_repetition_decks", "Anki Spaced Review", "Anki", "Due Cards", "34 cards", "Start Review"),
        Spec(AppArchetypeFamily.LEARNING_MUSIC_STUDY, "duolingo_daily_vocab_streak", "Daily Vocab Streak", "Duolingo", "Active Streak", "112 days", "Practice 5m"),
        Spec(AppArchetypeFamily.LEARNING_MUSIC_STUDY, "goodnotes_pencil_study_cards", "Goodnotes Study Deck", "Goodnotes", "Ink Notebooks", "9 decks", "Sketch Card"),
        Spec(AppArchetypeFamily.LEARNING_MUSIC_STUDY, "storygraph_book_reading_log", "StoryGraph Reading", "StoryGraph", "2026 Goal", "18 / 30 books", "Log Pages"),
        Spec(AppArchetypeFamily.LEARNING_MUSIC_STUDY, "forscore_sheet_music_setlist", "forScore Setlist", "forScore", "Rehearsal Set", "8 charts", "Annotate Score"),
        Spec(AppArchetypeFamily.LEARNING_MUSIC_STUDY, "metronome_tempo_polyrhythm_pad", "Polyrhythm Metronome", "Soundbrenner", "Tempo", "116 BPM · 5/4", "Tap Tempo"),
        Spec(AppArchetypeFamily.LEARNING_MUSIC_STUDY, "chess_opening_tactics_drill", "Chess Tactics Drill", "Lichess", "Puzzle Rating", "1845 Elo", "Next Puzzle"),
        Spec(AppArchetypeFamily.LEARNING_MUSIC_STUDY, "math_formula_flash_sandbox", "Math Formula Sandbox", "Brilliant", "Mastery", "14 proofs", "Run Drill"),
        Spec(AppArchetypeFamily.LEARNING_MUSIC_STUDY, "speech_pronunciation_coach", "Pronunciation Coach", "ELSA", "Phoneme Match", "93% clear", "Record Phrase"),

        // 10. iot_hardware_dev (91..100)
        Spec(AppArchetypeFamily.IOT_HARDWARE_DEV, "apple_home_matter_scene_hub", "Apple Home Matter Hub", "Apple Home", "Local Nodes", "16 Matter OK", "Trigger Scene"),
        Spec(AppArchetypeFamily.IOT_HARDWARE_DEV, "home_assistant_local_bridge", "Home Assistant Bridge", "Home Assistant", "LAN Automations", "28 active", "Run Script"),
        Spec(AppArchetypeFamily.IOT_HARDWARE_DEV, "ble_gatt_sensor_inspector", "BLE GATT Inspector", "LightBlue", "Peripherals", "3 RSSI locks", "Scan GATT"),
        Spec(AppArchetypeFamily.IOT_HARDWARE_DEV, "nfc_ndef_tag_automation_deck", "NFC NDEF Tag Deck", "NFC Tools", "Bound Tags", "11 NDEF", "Scan NFC Tag"),
        Spec(AppArchetypeFamily.IOT_HARDWARE_DEV, "working_copy_local_git_diff", "Working Copy Git Diff", "Working Copy", "Local Branch", "clean · PQ", "Commit Patch"),
        Spec(AppArchetypeFamily.IOT_HARDWARE_DEV, "termius_lan_ssh_runbook_pad", "Termius LAN Runbook", "Termius", "Local Hosts", "4 keys HSM", "Run Check"),
        Spec(AppArchetypeFamily.IOT_HARDWARE_DEV, "solar_inverter_battery_hud", "Solar Battery HUD", "Enphase", "Battery SoC", "84% · +3.4 kW", "Inspect Array"),
        Spec(AppArchetypeFamily.IOT_HARDWARE_DEV, "printer_3d_octoprint_monitor", "3D Printer Monitor", "Obico", "Nozzle / Bed", "210°C / 60°C", "Pause Layer"),
        Spec(AppArchetypeFamily.IOT_HARDWARE_DEV, "ham_radio_meshtastic_node_log", "Meshtastic Mesh Log", "Meshtastic", "LoRa Hops", "7 nodes · 0 B net", "Send Beacon"),
        Spec(AppArchetypeFamily.IOT_HARDWARE_DEV, "usb_serial_bench_oscilloscope", "Serial Bench Console", "Serial", "Baud Lock", "115200 8N1", "Capture Frame")
    )

    val catalog100: List<ArchetypeQuickPreview> = rawSpecs.mapIndexed { idx, s ->
        ArchetypeQuickPreview(
            index = idx + 1,
            id = s.id,
            family = s.family,
            displayName = s.title,
            referenceIconName = s.icon,
            heroMetricLabel = s.metricLabel,
            heroMetricValue = s.metricVal,
            bottomCtaLabel = s.cta
        )
    }

    val catalogById: Map<String, ArchetypeQuickPreview> = catalog100.associateBy { it.id }

    fun archetypeById(id: String): ArchetypeQuickPreview? = catalogById[id]

    fun archetypesInFamily(family: AppArchetypeFamily): List<ArchetypeQuickPreview> =
        catalog100.filter { it.family == family }

    val featuredShowcase: List<ArchetypeQuickPreview> =
        FEATURED_SHOWCASE_IDS.mapNotNull { catalogById[it] }
}

// MARK: - 2. Tap-to-Sculpt Semantic Object Slots & Compact Wire Context

enum class SemanticObjectSlot(
    val wireId: String,
    val displayName: String
) {
    HERO_KPI("hero_kpi", "Hero KPI"),
    PRIMARY_CHART("primary_chart", "Primary Chart"),
    QUICK_ADD("quick_add", "Quick Add"),
    FILTER_BAR("filter_bar", "Filter Bar"),
    MAIN_LIST("main_list", "Main List"),
    BOTTOM_CTA("bottom_cta", "Bottom CTA"),
    DEVICE_HUD("device_hud", "Device HUD");

    val wireTag: String get() = "sel=$wireId"
}

@Immutable
data class SelectedObjectWireContext(
    val archetypeId: String,
    val selectedSlot: SemanticObjectSlot,
    val palette: PaletteGenomeOption,
    val surfaceMaterial: SurfaceMaterial = palette.recommendedMaterial,
    val fontPair: FontPairGenomeOption,
    val density: DensityOption,
    val highContrastAaa: Boolean = false,
    val version: Int = 1
) {
    val compactSelectionTag: String get() = selectedSlot.wireTag

    val wireContextHeader: String
        get() {
            val wcag = if (highContrastAaa) "aaa" else "aa"
            return "${selectedSlot.wireTag} app=$archetypeId pal=${palette.wireId} font=${fontPair.wireId} den=${density.wireId} wcag=$wcag v=$version"
        }
}

// MARK: - 3. Palette, Typography & Density Genomes (WCAG 2.1 AA/AAA Verified)

@Immutable
data class PaletteGenomeTokens(
    val canvas: Color,
    val panel: Color,
    val panelAlt: Color,
    val hairline: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val accent: Color,
    val accentInk: Color,
    val onAccent: Color,
    val focusRing: Color,
    val isDark: Boolean
) {
    fun minimumTextContrastRatio(): Double {
        val ratios = listOf(
            wcagContrastRatio(textPrimary, canvas),
            wcagContrastRatio(textPrimary, panel),
            wcagContrastRatio(textPrimary, panelAlt),
            wcagContrastRatio(textSecondary, canvas),
            wcagContrastRatio(textSecondary, panel),
            wcagContrastRatio(textSecondary, panelAlt),
            wcagContrastRatio(accentInk, canvas),
            wcagContrastRatio(accentInk, panel),
            wcagContrastRatio(onAccent, accent)
        )
        return ratios.minOrNull() ?: 1.0
    }

    fun focusRingContrastRatio(): Double = wcagContrastRatio(focusRing, panel)
}

enum class PaletteGenomeOption(
    val wireId: String,
    val displayName: String,
    val tokens: PaletteGenomeTokens,
    val isMaterialYouDynamicSeed: Boolean = false
) {
    MIDNIGHT_EMERALD(
        "midnight_emerald",
        "Midnight",
        PaletteGenomeTokens(
            canvas = Color(0xFF080D10), panel = Color(0xFF101920), panelAlt = Color(0xFF16232C), hairline = Color(0xFF243642),
            textPrimary = Color(0xFFF0FDF4), textSecondary = Color(0xFFA7C4B8),
            accent = Color(0xFF10B981), accentInk = Color(0xFF34D399), onAccent = Color(0xFF042117), focusRing = Color(0xFF34D399),
            isDark = true
        )
    ),
    WARM_PAPER(
        "warm_paper",
        "Warm Paper",
        PaletteGenomeTokens(
            canvas = Color(0xFFFAF7F2), panel = Color(0xFFFFFFFF), panelAlt = Color(0xFFF3ECE1), hairline = Color(0xFFDFD5C5),
            textPrimary = Color(0xFF1C1917), textSecondary = Color(0xFF57534E),
            accent = Color(0xFFB45309), accentInk = Color(0xFF92400E), onAccent = Color(0xFFFFFFFF), focusRing = Color(0xFFB45309),
            isDark = false
        )
    ),
    TACTILE_PLAY(
        "tactile_play",
        "Play Cobalt",
        PaletteGenomeTokens(
            canvas = Color(0xFFF6F7FB), panel = Color(0xFFFFFFFF), panelAlt = Color(0xFFEEF1FA), hairline = Color(0xFFD8DFF0),
            textPrimary = Color(0xFF0F172A), textSecondary = Color(0xFF475569),
            accent = Color(0xFF4F46E5), accentInk = Color(0xFF3730A3), onAccent = Color(0xFFFFFFFF), focusRing = Color(0xFF4F46E5),
            isDark = false
        )
    ),
    SWISS_FINANCE(
        "swiss_finance",
        "Swiss Teal",
        PaletteGenomeTokens(
            canvas = Color(0xFFF4F5F7), panel = Color(0xFFFFFFFF), panelAlt = Color(0xFFE9ECEF), hairline = Color(0xFFCFD6DF),
            textPrimary = Color(0xFF111827), textSecondary = Color(0xFF4B5563),
            accent = Color(0xFF0F766E), accentInk = Color(0xFF115E59), onAccent = Color(0xFFFFFFFF), focusRing = Color(0xFF0F766E),
            isDark = false
        )
    ),
    CALM_TIMELINE(
        "calm_timeline",
        "Calm Violet",
        PaletteGenomeTokens(
            canvas = Color(0xFFF5F3FF), panel = Color(0xFFFFFFFF), panelAlt = Color(0xFFEDE9FE), hairline = Color(0xFFDDD6FE),
            textPrimary = Color(0xFF1E1B4B), textSecondary = Color(0xFF4C467A),
            accent = Color(0xFF6D28D9), accentInk = Color(0xFF5B21B6), onAccent = Color(0xFFFFFFFF), focusRing = Color(0xFF6D28D9),
            isDark = false
        )
    ),
    BRUTALIST_INK(
        "brutalist_ink",
        "Brutalist",
        PaletteGenomeTokens(
            canvas = Color(0xFFF5F5F4), panel = Color(0xFFFFFFFF), panelAlt = Color(0xFFE7E5E4), hairline = Color(0xFF27272A),
            textPrimary = Color(0xFF09090B), textSecondary = Color(0xFF3F3F46),
            accent = Color(0xFF18181B), accentInk = Color(0xFF18181B), onAccent = Color(0xFFFFFFFF), focusRing = Color(0xFFB91C1C),
            isDark = false
        )
    ),
    OLED_FOCUS(
        "oled_focus",
        "OLED Focus",
        PaletteGenomeTokens(
            canvas = Color(0xFF000000), panel = Color(0xFF0D1117), panelAlt = Color(0xFF161B22), hairline = Color(0xFF2A3441),
            textPrimary = Color(0xFFF8FAFC), textSecondary = Color(0xFF94A3B8),
            accent = Color(0xFF38BDF8), accentInk = Color(0xFF7DD3FC), onAccent = Color(0xFF082F49), focusRing = Color(0xFF38BDF8),
            isDark = true
        )
    ),
    SOLAR_AMBER(
        "solar_amber",
        "Solar Amber",
        PaletteGenomeTokens(
            canvas = Color(0xFF120E0A), panel = Color(0xFF1D1710), panelAlt = Color(0xFF2A2117), hairline = Color(0xFF453726),
            textPrimary = Color(0xFFFEF3C7), textSecondary = Color(0xFFD6C2A5),
            accent = Color(0xFFF59E0B), accentInk = Color(0xFFFBBF24), onAccent = Color(0xFF1F1304), focusRing = Color(0xFFFBBF24),
            isDark = true
        )
    ),
    HIGH_LEGIBILITY(
        "high_legibility",
        "AAA Crisp",
        PaletteGenomeTokens(
            canvas = Color(0xFFFFFFFF), panel = Color(0xFFF8FAFC), panelAlt = Color(0xFFE2E8F0), hairline = Color(0xFF0F172A),
            textPrimary = Color(0xFF000000), textSecondary = Color(0xFF1E293B),
            accent = Color(0xFF1E3A8A), accentInk = Color(0xFF1E3A8A), onAccent = Color(0xFFFFFFFF), focusRing = Color(0xFF1E3A8A),
            isDark = false
        )
    ),
    MATERIAL_YOU_SEED(
        "material_you_seed",
        "Material You",
        PaletteGenomeTokens(
            canvas = Color(0xFFF3F7F6), panel = Color(0xFFFFFFFF), panelAlt = Color(0xFFE6F0EE), hairline = Color(0xFFC7DDD8),
            textPrimary = Color(0xFF0F1F1D), textSecondary = Color(0xFF3F5451),
            accent = Color(0xFF0E7490), accentInk = Color(0xFF155E75), onAccent = Color(0xFFFFFFFF), focusRing = Color(0xFF0E7490),
            isDark = false
        ),
        isMaterialYouDynamicSeed = true
    ),
    NORDIC_FROST("nordic_frost", "Nordic Frost", paletteTokensFromFreshPreset(PalettePreset.NORDIC_FROST)),
    MATCHA_STUDIO("matcha_studio", "Matcha Studio", paletteTokensFromFreshPreset(PalettePreset.MATCHA_STUDIO)),
    TERRACOTTA_CLAY("terracotta_clay", "Terracotta", paletteTokensFromFreshPreset(PalettePreset.TERRACOTTA_CLAY)),
    DIETER_INDUSTRIAL("dieter_industrial", "Dieter Indus.", paletteTokensFromFreshPreset(PalettePreset.DIETER_INDUSTRIAL)),
    CYBER_ACID("cyber_acid", "Cyber Acid", paletteTokensFromFreshPreset(PalettePreset.CYBER_ACID)),
    EINK_MONOCHROME("eink_monochrome", "E-Ink Mono", paletteTokensFromFreshPreset(PalettePreset.EINK_MONOCHROME));

    val freshPreset: PalettePreset
        get() = PalettePreset.parse(wireId) ?: PalettePreset.MIDNIGHT_EMERALD

    val recommendedMaterial: SurfaceMaterial
        get() = freshPreset.recommendedMaterial

    fun warmerNeighbor(): PaletteGenomeOption = when (this) {
        OLED_FOCUS, MIDNIGHT_EMERALD, CYBER_ACID -> SOLAR_AMBER
        WARM_PAPER -> TERRACOTTA_CLAY
        TERRACOTTA_CLAY -> SOLAR_AMBER
        SOLAR_AMBER -> WARM_PAPER
        else -> WARM_PAPER
    }

    fun coolerNeighbor(): PaletteGenomeOption = when (this) {
        SOLAR_AMBER, TERRACOTTA_CLAY -> OLED_FOCUS
        WARM_PAPER, MATCHA_STUDIO -> SWISS_FINANCE
        BRUTALIST_INK, HIGH_LEGIBILITY, DIETER_INDUSTRIAL, EINK_MONOCHROME -> TACTILE_PLAY
        TACTILE_PLAY -> MATERIAL_YOU_SEED
        MATERIAL_YOU_SEED -> NORDIC_FROST
        NORDIC_FROST -> SWISS_FINANCE
        SWISS_FINANCE -> CALM_TIMELINE
        CALM_TIMELINE -> MIDNIGHT_EMERALD
        MIDNIGHT_EMERALD, CYBER_ACID -> OLED_FOCUS
        OLED_FOCUS -> MIDNIGHT_EMERALD
    }
}

private fun paletteTokensFromFreshPreset(preset: PalettePreset): PaletteGenomeTokens {
    val ft = preset.defaultTokens
    return PaletteGenomeTokens(
        canvas = ft.canvasColor,
        panel = ft.panelColor,
        panelAlt = ft.panelAltColor,
        hairline = ft.hairlineColor,
        textPrimary = ft.textPrimaryColor,
        textSecondary = ft.textSecondaryColor,
        accent = ft.accentColor,
        accentInk = ft.accentInkColor,
        onAccent = ft.onAccentColor,
        focusRing = ft.focusRingColor,
        isDark = ft.isDarkSurface
    )
}

enum class FontPairGenomeOption(
    val wireId: String,
    val displayName: String,
    val composeFontFamily: FontFamily
) {
    SYSTEM_CLEAN("system_clean", "System", FontFamily.SansSerif),
    SOFT_ROUNDED("soft_rounded", "Rounded", FontFamily.SansSerif),
    EDITORIAL_SERIF("editorial_serif", "Editorial", FontFamily.Serif),
    STUDIO_GROTESK("studio_grotesk", "Grotesk", FontFamily.SansSerif),
    TERMINAL_MONO("terminal_mono", "Mono", FontFamily.Monospace),
    SWISS_FINANCE("swiss_finance", "Swiss Tab", FontFamily.Monospace),
    HIGH_LEGIBILITY("high_legibility", "High Legib.", FontFamily.SansSerif),
    COMPACT_PRO("compact_pro", "Compact Pro", FontFamily.SansSerif)
}

enum class DensityOption(
    val wireId: String,
    val shortCode: String,
    val displayName: String,
    val cardPaddingDp: Dp,
    val sectionSpacingDp: Dp
) {
    COMPACT("compact", "S", "S · Compact", 10.dp, 8.dp),
    COZY("cozy", "M", "M · Cozy", 13.dp, 12.dp),
    RELAXED_A11Y("relaxed_a11y", "L", "L · Relaxed", 16.dp, 16.dp)
}

// MARK: - 4. Honest Android Device-Specific Capability Chips (Zero Fake Green)

enum class AndroidDeviceCapabilityChip(
    val wireId: String,
    val title: String
) {
    MATERIAL_YOU("material_you", "Material You"),
    FOLDABLE_DUAL_PANE("foldable_dual_pane", "Foldable Dual-Pane"),
    ML_KIT_BARCODE_OCR("ml_kit_barcode_ocr", "ML Kit OCR"),
    BLE_GATT_HEALTH("ble_gatt_health", "BLE GATT Health"),
    NFC_NDEF_TRIGGER("nfc_ndef_trigger", "NFC NDEF"),
    STRONGBOX_KEYSTORE("strongbox_keystore", "StrongBox HSM"),
    ON_DEVICE_STT("on_device_stt", "On-Device STT"),
    BUDGET_RAM_TIER("budget_ram_tier", "Local Inference Tier")
}

enum class AndroidCapabilityAvailability {
    HARDWARE_READY,
    GRACEFUL_FALLBACK,
    UNAVAILABLE
}

@Immutable
data class AndroidDeviceHardwareProfile(
    val label: String,
    val sdkInt: Int,
    val ramGb: Int,
    val isFoldableDualPaneCapable: Boolean,
    val hasBleGatt: Boolean,
    val hasNfcHardware: Boolean,
    val hasStrongBoxKeystore: Boolean,
    val isEmulator: Boolean = false,
    val isHardwareMeasured: Boolean = true
) {
    companion object {
        val FLAGSHIP_FOLDABLE = AndroidDeviceHardwareProfile(
            label = "Flagship Fold (API 35 · 12 GB)",
            sdkInt = 35,
            ramGb = 12,
            isFoldableDualPaneCapable = true,
            hasBleGatt = true,
            hasNfcHardware = true,
            hasStrongBoxKeystore = true,
            isEmulator = false,
            isHardwareMeasured = true
        )

        val FLAGSHIP_PHONE = AndroidDeviceHardwareProfile(
            label = "Flagship Phone (API 35 · 8 GB)",
            sdkInt = 35,
            ramGb = 8,
            isFoldableDualPaneCapable = false,
            hasBleGatt = true,
            hasNfcHardware = true,
            hasStrongBoxKeystore = true,
            isEmulator = false,
            isHardwareMeasured = true
        )

        val BUDGET_4GB_API29 = AndroidDeviceHardwareProfile(
            label = "Budget 4GB (minSdk 29)",
            sdkInt = 29,
            ramGb = 4,
            isFoldableDualPaneCapable = false,
            hasBleGatt = true,
            hasNfcHardware = false,
            hasStrongBoxKeystore = false,
            isEmulator = false,
            isHardwareMeasured = true
        )

        val AVD_EMULATOR = AndroidDeviceHardwareProfile(
            label = "Android TestAVD",
            sdkInt = 35,
            ramGb = 4,
            isFoldableDualPaneCapable = false,
            hasBleGatt = false,
            hasNfcHardware = false,
            hasStrongBoxKeystore = false,
            isEmulator = true,
            isHardwareMeasured = true
        )

        /**
         * Build an honest unmeasured profile from `android.os.Build` strings alone: NEVER
         * fabricates `8 GB`, `StrongBox`, `NFC`, or `BLE` readiness before real OS / substrate
         * measurement (`AGENTS.md` Rules 3 & 4). Use [fromContext] when an Android [Context] is available.
         */
        fun fromBuildProperties(
            model: String?,
            manufacturer: String?,
            fingerprint: String?,
            sdkInt: Int,
            socModel: String? = null
        ): AndroidDeviceHardwareProfile {
            val effectiveSdk = if (sdkInt > 0) sdkInt.coerceAtLeast(29) else 29
            val cleanModel = model?.trim().orEmpty()
            val cleanManufacturer = manufacturer?.trim().orEmpty()
            val cleanFingerprint = fingerprint?.trim().orEmpty()
            val cleanSoc = socModel?.trim().orEmpty()

            val emu = cleanFingerprint.contains("generic", ignoreCase = true) ||
                cleanFingerprint.contains("emulator", ignoreCase = true) ||
                cleanFingerprint.contains("sdk_gphone", ignoreCase = true) ||
                cleanModel.contains("sdk_gphone", ignoreCase = true) ||
                cleanModel.contains("emulator", ignoreCase = true)

            val formattedManufacturer = if (cleanManufacturer.isNotEmpty() &&
                cleanManufacturer == cleanManufacturer.lowercase(Locale.US)
            ) {
                cleanManufacturer.replaceFirstChar { it.titlecase(Locale.US) }
            } else {
                cleanManufacturer
            }

            val baseDeviceName = when {
                cleanModel.isEmpty() -> ""
                formattedManufacturer.isEmpty() -> cleanModel
                cleanModel.startsWith(formattedManufacturer, ignoreCase = true) -> cleanModel
                else -> "$formattedManufacturer $cleanModel"
            }

            val deviceName = if (
                cleanSoc.contains("tensor", ignoreCase = true) &&
                baseDeviceName.isNotEmpty() &&
                !baseDeviceName.contains("pixel", ignoreCase = true) &&
                !baseDeviceName.contains("tensor", ignoreCase = true)
            ) {
                "$baseDeviceName · $cleanSoc"
            } else {
                baseDeviceName
            }

            if (emu) {
                val emuLabel = if (deviceName.isNotEmpty()) {
                    "$deviceName (API $effectiveSdk · AVD)"
                } else {
                    AVD_EMULATOR.label
                }
                return AVD_EMULATOR.copy(label = emuLabel, sdkInt = effectiveSdk)
            }

            val label = if (deviceName.isNotEmpty()) {
                "$deviceName (API $effectiveSdk · unmeasured)"
            } else {
                "Android Device (API $effectiveSdk · RAM unmeasured)"
            }
            return AndroidDeviceHardwareProfile(
                label = label,
                sdkInt = effectiveSdk,
                ramGb = 0,
                isFoldableDualPaneCapable = false,
                hasBleGatt = false,
                hasNfcHardware = false,
                hasStrongBoxKeystore = false,
                isEmulator = false,
                isHardwareMeasured = false
            )
        }

        /** Measure actual host RAM and hardware feature flags from Android OS services (`AGENTS.md` Rule 4). */
        fun fromContext(context: Context): AndroidDeviceHardwareProfile {
            val base = runtimeDefault()
            val sdk = runCatching { Build.VERSION.SDK_INT }.getOrDefault(base.sdkInt).coerceAtLeast(29)
            val memInfo = ActivityManager.MemoryInfo()
            val am = context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
            val measuredRamGb = if (am != null) {
                am.getMemoryInfo(memInfo)
                if (memInfo.totalMem > 0L) {
                    ((memInfo.totalMem + (512L * 1024L * 1024L)) / (1024L * 1024L * 1024L)).toInt().coerceAtLeast(1)
                } else {
                    0
                }
            } else {
                0
            }
            val pm = context.packageManager
            val hasBle = !base.isEmulator && runCatching {
                pm.hasSystemFeature(PackageManager.FEATURE_BLUETOOTH_LE)
            }.getOrDefault(false)
            val hasNfc = !base.isEmulator && runCatching {
                pm.hasSystemFeature(PackageManager.FEATURE_NFC)
            }.getOrDefault(false)
            val hasStrongBox = !base.isEmulator && runCatching {
                sdk >= Build.VERSION_CODES.P && pm.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)
            }.getOrDefault(false)
            val isFoldable = !base.isEmulator && runCatching {
                (sdk >= Build.VERSION_CODES.R && pm.hasSystemFeature(PackageManager.FEATURE_SENSOR_HINGE_ANGLE)) ||
                    (Build.MODEL?.contains("fold", ignoreCase = true) == true)
            }.getOrDefault(false)
            val modelName = runCatching {
                val m = Build.MODEL?.trim().orEmpty()
                val mfg = Build.MANUFACTURER?.trim().orEmpty()
                when {
                    m.isEmpty() -> "Android Device"
                    mfg.isEmpty() || m.startsWith(mfg, ignoreCase = true) -> m
                    else -> "${mfg.replaceFirstChar { it.titlecase(Locale.US) }} $m"
                }
            }.getOrDefault("Android Device")
            val ramMeasured = measuredRamGb > 0
            val ramTag = if (ramMeasured) "${measuredRamGb} GB" else "RAM unmeasured"
            return AndroidDeviceHardwareProfile(
                label = "$modelName (API $sdk · $ramTag)",
                sdkInt = sdk,
                ramGb = measuredRamGb,
                isFoldableDualPaneCapable = isFoldable,
                hasBleGatt = hasBle,
                hasNfcHardware = hasNfc,
                hasStrongBoxKeystore = hasStrongBox,
                isEmulator = base.isEmulator,
                isHardwareMeasured = ramMeasured
            )
        }

        fun runtimeDefault(): AndroidDeviceHardwareProfile {
            val sdk = runCatching { Build.VERSION.SDK_INT }.getOrDefault(0)
            val model = runCatching { Build.MODEL }.getOrNull()
            val manufacturer = runCatching { Build.MANUFACTURER }.getOrNull()
            val fingerprint = runCatching { Build.FINGERPRINT }.getOrNull()
            val socModel = runCatching {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) Build.SOC_MODEL else null
            }.getOrNull()
            return fromBuildProperties(
                model = model,
                manufacturer = manufacturer,
                fingerprint = fingerprint,
                sdkInt = sdk,
                socModel = socModel
            )
        }
    }
}

@Immutable
data class AndroidDeviceCapabilityEvaluation(
    val capability: AndroidDeviceCapabilityChip,
    val availability: AndroidCapabilityAvailability,
    val statusLabel: String,
    val detail: String
) {
    val badgeLevel: HonestStatusLevel
        get() = when (availability) {
            AndroidCapabilityAvailability.HARDWARE_READY -> HonestStatusLevel.VERIFIED
            AndroidCapabilityAvailability.GRACEFUL_FALLBACK -> HonestStatusLevel.PARTIAL
            AndroidCapabilityAvailability.UNAVAILABLE -> HonestStatusLevel.BLOCKED
        }

    val isHardwareVerified: Boolean
        get() = availability == AndroidCapabilityAvailability.HARDWARE_READY
}

object AndroidDeviceCapabilityGate {
    fun evaluate(
        capability: AndroidDeviceCapabilityChip,
        profile: AndroidDeviceHardwareProfile
    ): AndroidDeviceCapabilityEvaluation = when (capability) {
        AndroidDeviceCapabilityChip.MATERIAL_YOU -> {
            if (!profile.isHardwareMeasured) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "Material You Unmeasured",
                    detail = "Probe Android OS context before claiming dynamic Material You readiness."
                )
            } else if (profile.sdkInt >= 31) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.HARDWARE_READY,
                    statusLabel = "Dynamic Seed API ${profile.sdkInt}",
                    detail = "Material You wallpaper tonal seed active on Android 12+."
                )
            } else {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "Static Tonal Fallback (API ${profile.sdkInt})",
                    detail = "API < 31 lacks Material You; uses WCAG-verified static tonal seed."
                )
            }
        }

        AndroidDeviceCapabilityChip.FOLDABLE_DUAL_PANE -> {
            if (profile.isFoldableDualPaneCapable) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.HARDWARE_READY,
                    statusLabel = "Dual-Pane Posture",
                    detail = "Canvas + Live Inspector split across unfolded display hinge."
                )
            } else {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "1-Pane Phone Stack",
                    detail = "Single-screen handset renders compact vertical studio stack."
                )
            }
        }

        AndroidDeviceCapabilityChip.ML_KIT_BARCODE_OCR -> {
            if (!profile.isHardwareMeasured) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "OCR Unmeasured",
                    detail = "Probe device substrate before claiming local camera OCR readiness."
                )
            } else if (!profile.isEmulator) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.HARDWARE_READY,
                    statusLabel = "On-Device Fast OCR",
                    detail = "Local barcode & receipt text extraction (no cloud upload configured)."
                )
            } else {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "Gallery OCR Fallback",
                    detail = "Emulator lacks physical autofocus sensor; processes local images."
                )
            }
        }

        AndroidDeviceCapabilityChip.BLE_GATT_HEALTH -> {
            if (!profile.isHardwareMeasured) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "BLE Unmeasured",
                    detail = "Probe Android PackageManager before claiming BLE GATT readiness."
                )
            } else if (profile.hasBleGatt && !profile.isEmulator) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.HARDWARE_READY,
                    statusLabel = "BLE GATT Ready",
                    detail = "Local Bluetooth LE heart-rate / HRV sensor reads enabled."
                )
            } else {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.UNAVAILABLE,
                    statusLabel = "Manual Log Fallback",
                    detail = "No physical BLE GATT radio detected; falls back to manual entry."
                )
            }
        }

        AndroidDeviceCapabilityChip.NFC_NDEF_TRIGGER -> {
            if (!profile.isHardwareMeasured) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "NFC Unmeasured",
                    detail = "Probe Android PackageManager before claiming NFC coil readiness."
                )
            } else if (profile.hasNfcHardware && !profile.isEmulator) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.HARDWARE_READY,
                    statusLabel = "NFC Tap Ready",
                    detail = "Local NDEF tag triggers enabled without network permissions."
                )
            } else {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "Quick-Tap Fallback",
                    detail = "No NFC coil on device; substitutes 1-tap studio shortcut."
                )
            }
        }

        AndroidDeviceCapabilityChip.STRONGBOX_KEYSTORE -> {
            if (!profile.isHardwareMeasured) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "Keystore Unmeasured",
                    detail = "Probe hardware keystore capability before claiming StrongBox HSM readiness."
                )
            } else if (profile.hasStrongBoxKeystore && !profile.isEmulator) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.HARDWARE_READY,
                    statusLabel = "StrongBox HSM",
                    detail = "Hardware-backed StrongBox Keystore protects PQ vault keys."
                )
            } else {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "TEE / Software Keystore",
                    detail = "No dedicated StrongBox chip; falls back honestly to Android Keystore."
                )
            }
        }

        AndroidDeviceCapabilityChip.ON_DEVICE_STT -> {
            if (!profile.isHardwareMeasured) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "STT Unmeasured",
                    detail = "Probe OS speech recognition posture before claiming on-device STT readiness."
                )
            } else if (profile.sdkInt >= 31 && !profile.isEmulator) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.HARDWARE_READY,
                    statusLabel = "API ${profile.sdkInt} On-Device STT",
                    detail = "Strict offline SpeechRecognizer (cloud fallback hard-blocked)."
                )
            } else if (profile.sdkInt < 31) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "API ${profile.sdkInt} Local 16kHz PCM",
                    detail = "API < 31 guards SpeechRecognizer; uses local 16 kHz PCM capture."
                )
            } else {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "AVD Local PCM Mode",
                    detail = "Emulator uses deterministic local PCM / text prompt fallback."
                )
            }
        }

        AndroidDeviceCapabilityChip.BUDGET_RAM_TIER -> {
            if (!profile.isHardwareMeasured || profile.ramGb <= 0) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "RAM Unmeasured",
                    detail = "Run substrate memory probe before claiming 8 GB Dual-Model readiness."
                )
            } else if (profile.ramGb >= 8) {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.HARDWARE_READY,
                    statusLabel = "${profile.ramGb} GB Dual-Model Ready",
                    detail = "Sufficient measured RAM for resident FunctionGemma + GSQ-4bit LFM3."
                )
            } else {
                AndroidDeviceCapabilityEvaluation(
                    capability = capability,
                    availability = AndroidCapabilityAvailability.GRACEFUL_FALLBACK,
                    statusLabel = "${profile.ramGb} GB 4-bit Sequential",
                    detail = "Budget <= 4 GB tier safely runs sequential 4-bit quantized local inference."
                )
            }
        }
    }

    fun evaluateAll(profile: AndroidDeviceHardwareProfile): List<AndroidDeviceCapabilityEvaluation> =
        AndroidDeviceCapabilityChip.entries.map { evaluate(it, profile) }
}

// MARK: - 5. JEPA 4-Chip Contextual Next-Step Rail

enum class JepaChipCategory(
    val wireId: String,
    val voiceNumber: Int,
    val label: String
) {
    AESTHETIC("aesthetic", 1, "Aesthetic"),
    ADD_OBJECT("add_object", 2, "Add Object"),
    DEVICE_SENSOR_DATA("device_sensor_data", 3, "Device Data"),
    SHARE_LOCK("share_lock", 4, "Share / Lock")
}

sealed interface JepaChipMutationPayload {
    @Immutable
    data class ApplyAesthetic(
        val palette: PaletteGenomeOption,
        val fontPair: FontPairGenomeOption,
        val enableAaa: Boolean,
        val focusSlot: SemanticObjectSlot
    ) : JepaChipMutationPayload

    @Immutable
    data class AddCanvasObject(
        val objectTitle: String,
        val focusSlot: SemanticObjectSlot
    ) : JepaChipMutationPayload

    @Immutable
    data class BindDeviceCapability(
        val capability: AndroidDeviceCapabilityChip,
        val focusSlot: SemanticObjectSlot
    ) : JepaChipMutationPayload

    @Immutable
    data class ShareAndLockBundle(
        val receiptLabel: String,
        val focusSlot: SemanticObjectSlot
    ) : JepaChipMutationPayload
}

@Immutable
data class JepaNextStepChip(
    val number: Int,
    val category: JepaChipCategory,
    val suggestionKey: String,
    val title: String,
    val impactSubtitle: String,
    val mutationPayload: JepaChipMutationPayload,
    val voiceHint: String,
    val wireAction: String
) {
    companion object {
        private data class AestheticCandidate(
            val key: String,
            val title: String,
            val subtitle: String,
            val palette: PaletteGenomeOption,
            val font: FontPairGenomeOption,
            val aaa: Boolean
        )

        private data class AddObjectCandidate(
            val key: String,
            val title: String,
            val subtitle: String,
            val objectName: String,
            val slot: SemanticObjectSlot
        )

        private data class ShareCandidate(
            val key: String,
            val title: String,
            val subtitle: String,
            val receipt: String
        )

        fun orthogonalRail(
            archetype: ArchetypeQuickPreview,
            selectedSlot: SemanticObjectSlot,
            profile: AndroidDeviceHardwareProfile,
            currentPalette: PaletteGenomeOption = PaletteGenomeOption.CALM_TIMELINE,
            highContrastAaa: Boolean = false,
            appliedSuggestionKeys: Set<String> = emptySet(),
            boundCapabilities: Set<AndroidDeviceCapabilityChip> = emptySet()
        ): List<JepaNextStepChip> {
            val aestheticCandidates = listOf(
                AestheticCandidate("aesthetic_warm_paper_aaa", "Warm Paper · AAA", "Warm tone + >= 7:1 contrast", PaletteGenomeOption.WARM_PAPER, FontPairGenomeOption.HIGH_LEGIBILITY, true),
                AestheticCandidate("aesthetic_oled_mono", "OLED Focus · Mono", "Pure dark canvas + tabular digits", PaletteGenomeOption.OLED_FOCUS, FontPairGenomeOption.TERMINAL_MONO, false),
                AestheticCandidate("aesthetic_tactile_grotesk", "Play Cobalt · Grotesk", "Crisp Play/Mockup studio contrast", PaletteGenomeOption.TACTILE_PLAY, FontPairGenomeOption.STUDIO_GROTESK, false),
                AestheticCandidate("aesthetic_swiss_teal", "Swiss Teal · Tabular", "Precision finance grid typography", PaletteGenomeOption.SWISS_FINANCE, FontPairGenomeOption.SWISS_FINANCE, false),
                AestheticCandidate("aesthetic_material_you", "Material You Seed", "Adaptive Android tonal palette", PaletteGenomeOption.MATERIAL_YOU_SEED, FontPairGenomeOption.SYSTEM_CLEAN, false)
            )
            val chosenAesthetic = aestheticCandidates.firstOrNull { cand ->
                cand.key !in appliedSuggestionKeys &&
                    !(cand.palette == currentPalette && cand.aaa == highContrastAaa)
            } ?: aestheticCandidates.first()

            val addCandidates = when (archetype.family) {
                AppArchetypeFamily.HEALTH_FITNESS_BIO -> listOf(
                    AddObjectCandidate("add_pace_split_chart", "+ Pace Split Chart", "Adds split trend card to canvas", "Pace Split Chart", SemanticObjectSlot.PRIMARY_CHART),
                    AddObjectCandidate("add_hrv_baseline_card", "+ Recovery Trend Card", "Tracks 7-day HRV baseline", "Recovery Trend Card", SemanticObjectSlot.MAIN_LIST),
                    AddObjectCandidate("add_symptom_quick_tag", "+ Quick Trigger Pill", "1-tap trigger logging row", "Quick Trigger Pill", SemanticObjectSlot.QUICK_ADD)
                )
                AppArchetypeFamily.SAAS_REVOPS_WORK -> listOf(
                    AddObjectCandidate("add_stage_velocity_chart", "+ Stage Velocity Chart", "Adds conversion funnel card", "Stage Velocity Chart", SemanticObjectSlot.PRIMARY_CHART),
                    AddObjectCandidate("add_next_action_row", "+ Next Action Card", "Pins follow-up checklist row", "Next Action Card", SemanticObjectSlot.MAIN_LIST),
                    AddObjectCandidate("add_sla_alert_banner", "+ SLA Guardrail Pill", "Highlights overdue deals", "SLA Guardrail Pill", SemanticObjectSlot.FILTER_BAR)
                )
                AppArchetypeFamily.FINANCE_LEDGER_PQ -> listOf(
                    AddObjectCandidate("add_cashflow_burn_chart", "+ Cashflow Burn Chart", "Adds 30-day runway bars", "Cashflow Burn Chart", SemanticObjectSlot.PRIMARY_CHART),
                    AddObjectCandidate("add_receipt_ocr_row", "+ Receipt Capture Card", "Adds offline scan slot", "Receipt Capture Card", SemanticObjectSlot.QUICK_ADD),
                    AddObjectCandidate("add_envelope_cap_pill", "+ Budget Cap Guard", "Flags category overspend", "Budget Cap Guard", SemanticObjectSlot.MAIN_LIST)
                )
                else -> listOf(
                    AddObjectCandidate("add_primary_trend_chart", "+ ${archetype.referenceIconName} Trend", "Adds live sparkline chart card", "${archetype.referenceIconName} Trend Chart", SemanticObjectSlot.PRIMARY_CHART),
                    AddObjectCandidate("add_milestone_list_card", "+ Milestone Checklist", "Adds local progress card", "Milestone Checklist", SemanticObjectSlot.MAIN_LIST),
                    AddObjectCandidate("add_quick_filter_bar", "+ Smart Filter Pill", "Adds 1-tap category filter", "Smart Filter Pill", SemanticObjectSlot.FILTER_BAR)
                )
            }
            val chosenAdd = addCandidates.firstOrNull { it.key !in appliedSuggestionKeys } ?: addCandidates.last()

            val deviceOrder = buildList {
                add(archetype.highlightedCapability)
                AndroidDeviceCapabilityChip.entries.forEach { if (it !in this) add(it) }
            }
            val chosenCap = deviceOrder.firstOrNull { cap ->
                "device_bind_${cap.wireId}" !in appliedSuggestionKeys && cap !in boundCapabilities
            } ?: deviceOrder.first()
            val capEval = AndroidDeviceCapabilityGate.evaluate(chosenCap, profile)
            val sensorTitle = if (capEval.isHardwareVerified) {
                if (chosenCap == AndroidDeviceCapabilityChip.BLE_GATT_HEALTH) {
                    "Bind BLE HR Strap"
                } else {
                    "Bind ${chosenCap.title}"
                }
            } else {
                "Local ${chosenCap.title} Mode"
            }
            val sensorSubtitle = if (capEval.isHardwareVerified) {
                "${capEval.statusLabel} · ${profile.label}"
            } else {
                "Fallback: ${capEval.statusLabel}"
            }

            // Honest staged draft labels until an actual Rust FFI sign/lock/DLP operation succeeds
            // (AGENTS.md Rule 3 parity with iOS LiveUiSculptorView.swift).
            val shareCandidates = listOf(
                ShareCandidate("share_export_swzip", "Export Signed .swzip", "Stages ML-DSA-65 .swzip (unverified until signed)", "STAGED .SWZIP EXPORT · UNVERIFIED"),
                ShareCandidate("share_pq_vault_lock", "Lock PQ Vault", "Stages StrongBox / Keystore lock (unverified)", "STAGED PQ VAULT LOCK · UNVERIFIED"),
                ShareCandidate("share_verify_dlp_clean", "Run DLP Receipt Check", "Stages local DLP scan (unverified until run)", "STAGED DLP CHECK · UNVERIFIED")
            )
            val chosenShare = shareCandidates.firstOrNull { it.key !in appliedSuggestionKeys } ?: shareCandidates.last()

            return listOf(
                JepaNextStepChip(
                    number = 1,
                    category = JepaChipCategory.AESTHETIC,
                    suggestionKey = chosenAesthetic.key,
                    title = chosenAesthetic.title,
                    impactSubtitle = chosenAesthetic.subtitle,
                    mutationPayload = JepaChipMutationPayload.ApplyAesthetic(
                        palette = chosenAesthetic.palette,
                        fontPair = chosenAesthetic.font,
                        enableAaa = chosenAesthetic.aaa,
                        focusSlot = selectedSlot
                    ),
                    voiceHint = "do number 1",
                    wireAction = "jepa_aesthetic key=${chosenAesthetic.key} ${selectedSlot.wireTag}"
                ),
                JepaNextStepChip(
                    number = 2,
                    category = JepaChipCategory.ADD_OBJECT,
                    suggestionKey = chosenAdd.key,
                    title = chosenAdd.title,
                    impactSubtitle = chosenAdd.subtitle,
                    mutationPayload = JepaChipMutationPayload.AddCanvasObject(
                        objectTitle = chosenAdd.objectName,
                        focusSlot = chosenAdd.slot
                    ),
                    voiceHint = "do number 2",
                    wireAction = "jepa_add_object key=${chosenAdd.key} app=${archetype.id} ${chosenAdd.slot.wireTag}"
                ),
                JepaNextStepChip(
                    number = 3,
                    category = JepaChipCategory.DEVICE_SENSOR_DATA,
                    suggestionKey = "device_bind_${chosenCap.wireId}",
                    title = sensorTitle,
                    impactSubtitle = sensorSubtitle,
                    mutationPayload = JepaChipMutationPayload.BindDeviceCapability(
                        capability = chosenCap,
                        focusSlot = SemanticObjectSlot.DEVICE_HUD
                    ),
                    voiceHint = "do number 3",
                    wireAction = "jepa_bind_device cap=${chosenCap.wireId}"
                ),
                JepaNextStepChip(
                    number = 4,
                    category = JepaChipCategory.SHARE_LOCK,
                    suggestionKey = chosenShare.key,
                    title = chosenShare.title,
                    impactSubtitle = chosenShare.subtitle,
                    mutationPayload = JepaChipMutationPayload.ShareAndLockBundle(
                        receiptLabel = chosenShare.receipt,
                        focusSlot = SemanticObjectSlot.BOTTOM_CTA
                    ),
                    voiceHint = "do number 4",
                    wireAction = "jepa_share_lock key=${chosenShare.key} app=${archetype.id} egress=unmeasured"
                )
            )
        }

        fun parseVoiceSelectionNumber(utterance: String): Int? {
            val lower = utterance.lowercase(Locale.US)
            val patterns = listOf(
                1 to listOf("number 1", "number one", "option 1", "chip 1", "pick 1", "first one"),
                2 to listOf("number 2", "number two", "option 2", "chip 2", "pick 2", "second one"),
                3 to listOf("number 3", "number three", "option 3", "chip 3", "pick 3", "third one"),
                4 to listOf("number 4", "number four", "option 4", "chip 4", "pick 4", "fourth one")
            )
            for ((num, triggers) in patterns) {
                if (triggers.any { lower.contains(it) }) return num
            }
            return null
        }
    }
}

// MARK: - 6. Immutable Live Sculptor State & Undo Snapshot Stack

@Immutable
data class StudioSculptSnapshot(
    val version: Int,
    val archetypeId: String,
    val selectedSlot: SemanticObjectSlot,
    val palette: PaletteGenomeOption,
    val surfaceMaterial: SurfaceMaterial = palette.recommendedMaterial,
    val fontPair: FontPairGenomeOption,
    val density: DensityOption,
    val highContrastAaa: Boolean,
    val addedObjects: List<String> = emptyList(),
    val boundCapabilities: Set<AndroidDeviceCapabilityChip> = emptySet(),
    val exportReceiptLabel: String? = null,
    val exportReceiptVerified: Boolean = false,
    val appliedSuggestionKeys: Set<String> = emptySet(),
    val lastActionSummary: String = "Initial Canvas"
) {
    val addedCardCount: Int get() = addedObjects.size
}

@Immutable
data class LiveUiSculptorState(
    val current: StudioSculptSnapshot,
    val undoStack: List<StudioSculptSnapshot> = emptyList(),
    val hardwareProfile: AndroidDeviceHardwareProfile = AndroidDeviceHardwareProfile.runtimeDefault(),
    val measuredCloudEgressBytes: Long? = null
) {
    companion object {
        fun initial(
            archetypeId: String = "tiimo_visual_timeline",
            selectedSlot: SemanticObjectSlot = SemanticObjectSlot.HERO_KPI,
            hardwareProfile: AndroidDeviceHardwareProfile = AndroidDeviceHardwareProfile.runtimeDefault(),
            measuredCloudEgressBytes: Long? = null
        ): LiveUiSculptorState {
            val arch = ArchetypeCatalogV47.archetypeById(archetypeId) ?: ArchetypeCatalogV47.catalog100.first()
            return LiveUiSculptorState(
                current = StudioSculptSnapshot(
                    version = 1,
                    archetypeId = arch.id,
                    selectedSlot = selectedSlot,
                    palette = arch.defaultPalette,
                    fontPair = arch.defaultFont,
                    density = arch.defaultDensity,
                    highContrastAaa = arch.defaultPalette == PaletteGenomeOption.HIGH_LEGIBILITY,
                    lastActionSummary = "Loaded ${arch.referenceIconName}"
                ),
                undoStack = emptyList(),
                hardwareProfile = hardwareProfile,
                measuredCloudEgressBytes = measuredCloudEgressBytes
            )
        }
    }

    val activeArchetype: ArchetypeQuickPreview
        get() = ArchetypeCatalogV47.archetypeById(current.archetypeId) ?: ArchetypeCatalogV47.catalog100.first()

    val effectivePalette: PaletteGenomeOption
        get() = if (current.highContrastAaa) PaletteGenomeOption.HIGH_LEGIBILITY else current.palette

    val resolvedTokens: PaletteGenomeTokens
        get() = effectivePalette.tokens

    val wireContext: SelectedObjectWireContext
        get() = SelectedObjectWireContext(
            archetypeId = current.archetypeId,
            selectedSlot = current.selectedSlot,
            palette = effectivePalette,
            fontPair = current.fontPair,
            density = current.density,
            highContrastAaa = current.highContrastAaa,
            version = current.version
        )

    val canUndo: Boolean get() = undoStack.isNotEmpty()

    val undoButtonLabel: String
        get() = undoStack.lastOrNull()?.let { prev ->
            "Undo v${current.version} -> v${prev.version}"
        } ?: "v${current.version} · Base"

    val jepaChips: List<JepaNextStepChip>
        get() = JepaNextStepChip.orthogonalRail(
            archetype = activeArchetype,
            selectedSlot = current.selectedSlot,
            profile = hardwareProfile,
            currentPalette = effectivePalette,
            highContrastAaa = current.highContrastAaa,
            appliedSuggestionKeys = current.appliedSuggestionKeys,
            boundCapabilities = current.boundCapabilities
        )

    val deviceCapabilities: List<AndroidDeviceCapabilityEvaluation>
        get() = AndroidDeviceCapabilityGate.evaluateAll(hardwareProfile)

    private fun commit(next: StudioSculptSnapshot): LiveUiSculptorState {
        val nextStack = (undoStack + current).takeLast(48)
        return copy(current = next, undoStack = nextStack)
    }

    fun selectSlot(slot: SemanticObjectSlot): LiveUiSculptorState {
        if (slot == current.selectedSlot) return this
        return commit(
            current.copy(
                version = current.version + 1,
                selectedSlot = slot,
                lastActionSummary = "Focused ${slot.wireTag}"
            )
        )
    }

    fun selectArchetype(id: String): LiveUiSculptorState {
        val nextArch = ArchetypeCatalogV47.archetypeById(id) ?: return this
        if (nextArch.id == current.archetypeId) return this
        return commit(
            StudioSculptSnapshot(
                version = current.version + 1,
                archetypeId = nextArch.id,
                selectedSlot = SemanticObjectSlot.HERO_KPI,
                palette = nextArch.defaultPalette,
                fontPair = nextArch.defaultFont,
                density = nextArch.defaultDensity,
                highContrastAaa = current.highContrastAaa,
                addedObjects = emptyList(),
                boundCapabilities = emptySet(),
                exportReceiptLabel = null,
                appliedSuggestionKeys = emptySet(),
                lastActionSummary = "Switched to ${nextArch.referenceIconName}"
            )
        )
    }

    fun setPalette(palette: PaletteGenomeOption): LiveUiSculptorState {
        if (palette == current.palette && (!current.highContrastAaa || palette == PaletteGenomeOption.HIGH_LEGIBILITY)) {
            return this
        }
        return commit(
            current.copy(
                version = current.version + 1,
                palette = palette,
                surfaceMaterial = palette.recommendedMaterial,
                highContrastAaa = palette == PaletteGenomeOption.HIGH_LEGIBILITY,
                lastActionSummary = "Palette -> ${palette.displayName}"
            )
        )
    }

    fun setSurfaceMaterial(material: SurfaceMaterial): LiveUiSculptorState {
        if (material == current.surfaceMaterial) return this
        return commit(
            current.copy(
                version = current.version + 1,
                surfaceMaterial = material,
                lastActionSummary = "Surface -> ${material.displayName}"
            )
        )
    }

    fun applyWarmer(): LiveUiSculptorState {
        val next = effectivePalette.warmerNeighbor()
        return commit(
            current.copy(
                version = current.version + 1,
                palette = next,
                highContrastAaa = false,
                lastActionSummary = "Warmer -> ${next.displayName}"
            )
        )
    }

    fun applyCooler(): LiveUiSculptorState {
        val next = effectivePalette.coolerNeighbor()
        return commit(
            current.copy(
                version = current.version + 1,
                palette = next,
                highContrastAaa = false,
                lastActionSummary = "Cooler -> ${next.displayName}"
            )
        )
    }

    fun toggleHighContrastAaa(): LiveUiSculptorState {
        val nextAaa = !current.highContrastAaa
        return commit(
            current.copy(
                version = current.version + 1,
                fontPair = if (nextAaa) FontPairGenomeOption.HIGH_LEGIBILITY else current.fontPair,
                density = if (nextAaa) DensityOption.RELAXED_A11Y else current.density,
                highContrastAaa = nextAaa,
                lastActionSummary = if (nextAaa) "AAA Contrast Enabled" else "AAA Contrast Restored"
            )
        )
    }

    fun setFontPair(fontPair: FontPairGenomeOption): LiveUiSculptorState {
        if (fontPair == current.fontPair) return this
        return commit(
            current.copy(
                version = current.version + 1,
                fontPair = fontPair,
                lastActionSummary = "Font -> ${fontPair.displayName}"
            )
        )
    }

    fun setDensity(density: DensityOption): LiveUiSculptorState {
        if (density == current.density) return this
        return commit(
            current.copy(
                version = current.version + 1,
                density = density,
                lastActionSummary = "Density -> ${density.shortCode}"
            )
        )
    }

    fun applyJepaChip(number: Int): Pair<LiveUiSculptorState, JepaNextStepChip?> {
        val chip = jepaChips.firstOrNull { it.number == number } ?: return this to null
        val nextKeys = current.appliedSuggestionKeys + chip.suggestionKey
        val updated = when (val payload = chip.mutationPayload) {
            is JepaChipMutationPayload.ApplyAesthetic -> commit(
                current.copy(
                    version = current.version + 1,
                    selectedSlot = payload.focusSlot,
                    palette = payload.palette,
                    fontPair = payload.fontPair,
                    density = if (payload.enableAaa) DensityOption.RELAXED_A11Y else current.density,
                    highContrastAaa = payload.enableAaa,
                    appliedSuggestionKeys = nextKeys,
                    lastActionSummary = "1-Click #1: ${chip.title}"
                )
            )
            is JepaChipMutationPayload.AddCanvasObject -> commit(
                current.copy(
                    version = current.version + 1,
                    selectedSlot = payload.focusSlot,
                    addedObjects = current.addedObjects + payload.objectTitle,
                    appliedSuggestionKeys = nextKeys,
                    lastActionSummary = "1-Click #2: ${chip.title}"
                )
            )
            is JepaChipMutationPayload.BindDeviceCapability -> commit(
                current.copy(
                    version = current.version + 1,
                    selectedSlot = payload.focusSlot,
                    boundCapabilities = current.boundCapabilities + payload.capability,
                    appliedSuggestionKeys = nextKeys,
                    lastActionSummary = "1-Click #3: ${chip.title}"
                )
            )
            is JepaChipMutationPayload.ShareAndLockBundle -> commit(
                current.copy(
                    version = current.version + 1,
                    selectedSlot = payload.focusSlot,
                    exportReceiptLabel = payload.receiptLabel,
                    exportReceiptVerified = false,
                    appliedSuggestionKeys = nextKeys,
                    lastActionSummary = "1-Click #4: ${chip.title}"
                )
            )
        }
        return updated to chip
    }

    fun undo(): LiveUiSculptorState {
        val previous = undoStack.lastOrNull() ?: return this
        return copy(current = previous, undoStack = undoStack.dropLast(1))
    }
}

// MARK: - 7. Material 3 Live UI Sculptor Studio Screen (1-Pane Phone + Foldable Dual-Pane Posture)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LiveUiSculptorSheet(
    initialState: LiveUiSculptorState = LiveUiSculptorState.initial(),
    isDualPane: Boolean = false,
    onDismiss: () -> Unit,
    onWireContextChanged: (SelectedObjectWireContext) -> Unit = {},
    onJepaChipTriggered: (JepaNextStepChip) -> Unit = {},
    modifier: Modifier = Modifier,
    initialChromeCollapsed: Boolean = false
) {
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var studioState by remember(initialState.current.archetypeId, initialState.hardwareProfile) {
        mutableStateOf(initialState)
    }
    val liveTokens = studioState.resolvedTokens
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = liveTokens.canvas,
        contentColor = liveTokens.textPrimary,
        dragHandle = {
            BottomSheetDefaults.DragHandle(
                color = liveTokens.textSecondary.copy(alpha = 0.45f)
            )
        },
        modifier = modifier
    ) {
        LiveUiSculptorStudioScreen(
            initialState = initialState,
            isDualPane = isDualPane,
            onWireContextChanged = onWireContextChanged,
            onJepaChipTriggered = onJepaChipTriggered,
            initialChromeCollapsed = initialChromeCollapsed,
            onClose = onDismiss,
            stateOverride = studioState,
            onStateChange = { studioState = it }
        )
    }
}

/**
 * Native Material 3 100-App Voice Studio UI:
 * - Supports responsive **BoxWithConstraints >= 700dp 2-Column Bento / Foldable Dual-Pane Posture**
 *   (tablets & foldables split live semantic canvas and side tuner/inspector with zero overlap).
 * - Full-Pixel collapsible studio chrome via floating bottom **Thumb Capsule + Quiet Pulse Dot**
 *   (`isChromeCollapsed`) freeing `> 92%` of vertical pixels on compact `360dp` phones.
 * - Tappable semantic object cards with high-contrast animated focus ring emitting `sel=<slot>`.
 * - Honest Android device capability strip (Material You, Foldable Dual-Pane, ML Kit OCR, BLE GATT,
 *   NFC NDEF, StrongBox HSM, API 31+ On-Device STT vs API 29-30 local PCM, Budget 4 GB tier).
 * - JEPA 4-Chip contextual next-step rail numbered `1`–`4` for tap or voice selection.
 * - 120 Hz Live Tuner Strip (`>= 48.dp` targets, 10 palettes, Warmer/Cooler/AAA, 8 fonts, S/M/L density, 1-tap Undo `vN -> vN-1`).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun LiveUiSculptorStudioScreen(
    initialState: LiveUiSculptorState = LiveUiSculptorState.initial(),
    isDualPane: Boolean = false,
    onWireContextChanged: (SelectedObjectWireContext) -> Unit = {},
    onJepaChipTriggered: (JepaNextStepChip) -> Unit = {},
    modifier: Modifier = Modifier,
    initialChromeCollapsed: Boolean = false,
    onClose: (() -> Unit)? = null,
    stateOverride: LiveUiSculptorState? = null,
    onStateChange: ((LiveUiSculptorState) -> Unit)? = null,
    reduceMotion: Boolean = false
) {
    var internalState by remember(initialState.current.archetypeId, initialState.hardwareProfile) {
        mutableStateOf(initialState)
    }
    val studioState = stateOverride ?: internalState
    val updateStudioState: (LiveUiSculptorState) -> Unit = { next ->
        internalState = next
        onStateChange?.invoke(next)
    }
    var isChromeCollapsed by remember(initialChromeCollapsed) {
        mutableStateOf(initialChromeCollapsed)
    }

    LaunchedEffect(studioState.wireContext) {
        onWireContextChanged(studioState.wireContext)
    }

    val tokens = studioState.resolvedTokens
    val badgePalette = if (tokens.isDark) SelfwarePalette.Dark else SelfwarePalette.Light
    val fontScale = LocalDensity.current.fontScale

    SyncSystemBarAppearance(isDarkSurface = tokens.isDark)

    CompositionLocalProvider(LocalSelfwarePalette provides badgePalette) {
        BoxWithConstraints(
            modifier = modifier
                .fillMaxSize()
                .background(tokens.canvas)
                .safeDrawingPadding()
                .testTag("live_ui_sculptor_studio")
        ) {
            val effectiveDualPane = FullPixelSpatialLayout.shouldUseDualPaneBento(
                availableWidthDp = maxWidth.value,
                isDualPaneOverride = isDualPane,
                fontScale = fontScale
            )
            val collapsedCanvasBentoCols = FullPixelSpatialLayout.resolveBentoColumns(
                availableWidthDp = maxWidth.value,
                fontScale = fontScale,
                maxColumns = 2
            )
            val pixelBudget = FullPixelSpatialLayout.computeStudioPixelBudget(
                viewportHeightDp = maxHeight.value,
                isChromeCollapsed = isChromeCollapsed
            )

            Column(modifier = Modifier.fillMaxSize()) {
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxWidth()
                ) {
                    if (isChromeCollapsed) {
                        Column(
                            modifier = Modifier
                                .fillMaxSize()
                                .verticalScroll(rememberScrollState())
                                .padding(horizontal = 14.dp, vertical = 10.dp)
                                .testTag("sculptor_full_pixel_canvas"),
                            verticalArrangement = Arrangement.spacedBy(studioState.current.density.sectionSpacingDp)
                        ) {
                            SemanticCanvasSection(
                                studioState = studioState,
                                tokens = tokens,
                                bentoColumns = collapsedCanvasBentoCols,
                                onSelectSlot = { updateStudioState(studioState.selectSlot(it)) }
                            )
                        }
                    } else if (effectiveDualPane) {
                        Row(
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sculptor_dual_pane_root")
                        ) {
                            Column(
                                modifier = Modifier
                                    .weight(1.12f)
                                    .fillMaxHeight()
                                    .verticalScroll(rememberScrollState())
                                    .padding(16.dp)
                                    .testTag("sculptor_dual_pane_canvas"),
                                verticalArrangement = Arrangement.spacedBy(studioState.current.density.sectionSpacingDp + 4.dp)
                            ) {
                                StudioHeaderSection(
                                    studioState = studioState,
                                    tokens = tokens,
                                    onClose = onClose
                                )
                                ArchetypeSwitcherSection(
                                    studioState = studioState,
                                    tokens = tokens,
                                    onSelectArchetype = { updateStudioState(studioState.selectArchetype(it)) }
                                )
                                SemanticCanvasSection(
                                    studioState = studioState,
                                    tokens = tokens,
                                    bentoColumns = 1,
                                    onSelectSlot = { updateStudioState(studioState.selectSlot(it)) }
                                )
                            }

                            Box(
                                modifier = Modifier
                                    .width(4.dp)
                                    .fillMaxHeight()
                                    .background(tokens.hairline)
                                    .testTag("sculptor_dual_pane_hinge_divider")
                            )

                            Column(
                                modifier = Modifier
                                    .weight(0.88f)
                                    .fillMaxHeight()
                                    .verticalScroll(rememberScrollState())
                                    .padding(16.dp)
                                    .testTag("sculptor_dual_pane_inspector"),
                                verticalArrangement = Arrangement.spacedBy(studioState.current.density.sectionSpacingDp + 4.dp)
                            ) {
                                JepaNextStepRailSection(
                                    studioState = studioState,
                                    tokens = tokens,
                                    onTriggerChip = { num ->
                                        val (nextState, chip) = studioState.applyJepaChip(num)
                                        updateStudioState(nextState)
                                        if (chip != null) onJepaChipTriggered(chip)
                                    }
                                )
                                AndroidCapabilityStripSection(studioState = studioState, tokens = tokens)
                                LiveTunerStripSection(
                                    studioState = studioState,
                                    tokens = tokens,
                                    onWarmer = { updateStudioState(studioState.applyWarmer()) },
                                    onCooler = { updateStudioState(studioState.applyCooler()) },
                                    onToggleAaa = { updateStudioState(studioState.toggleHighContrastAaa()) },
                                    onSelectPalette = { updateStudioState(studioState.setPalette(it)) },
                                    onSelectSurfaceMaterial = { updateStudioState(studioState.setSurfaceMaterial(it)) },
                                    onSelectFont = { updateStudioState(studioState.setFontPair(it)) },
                                    onSelectDensity = { updateStudioState(studioState.setDensity(it)) },
                                    onUndo = { updateStudioState(studioState.undo()) }
                                )
                            }
                        }
                    } else {
                        Column(
                            modifier = Modifier
                                .fillMaxSize()
                                .verticalScroll(rememberScrollState())
                                .padding(horizontal = 16.dp, vertical = 14.dp)
                                .testTag("sculptor_single_pane_column"),
                            verticalArrangement = Arrangement.spacedBy(studioState.current.density.sectionSpacingDp + 4.dp)
                        ) {
                            StudioHeaderSection(
                                studioState = studioState,
                                tokens = tokens,
                                onClose = onClose
                            )
                            JepaNextStepRailSection(
                                studioState = studioState,
                                tokens = tokens,
                                onTriggerChip = { num ->
                                    val (nextState, chip) = studioState.applyJepaChip(num)
                                    updateStudioState(nextState)
                                    if (chip != null) onJepaChipTriggered(chip)
                                }
                            )
                            ArchetypeSwitcherSection(
                                studioState = studioState,
                                tokens = tokens,
                                onSelectArchetype = { updateStudioState(studioState.selectArchetype(it)) }
                            )
                            SemanticCanvasSection(
                                studioState = studioState,
                                tokens = tokens,
                                bentoColumns = 1,
                                onSelectSlot = { updateStudioState(studioState.selectSlot(it)) }
                            )
                            AndroidCapabilityStripSection(studioState = studioState, tokens = tokens)
                            LiveTunerStripSection(
                                studioState = studioState,
                                tokens = tokens,
                                onWarmer = { updateStudioState(studioState.applyWarmer()) },
                                onCooler = { updateStudioState(studioState.applyCooler()) },
                                onToggleAaa = { updateStudioState(studioState.toggleHighContrastAaa()) },
                                onSelectPalette = { updateStudioState(studioState.setPalette(it)) },
                                onSelectSurfaceMaterial = { updateStudioState(studioState.setSurfaceMaterial(it)) },
                                onSelectFont = { updateStudioState(studioState.setFontPair(it)) },
                                onSelectDensity = { updateStudioState(studioState.setDensity(it)) },
                                onUndo = { updateStudioState(studioState.undo()) }
                            )
                        }
                    }
                }

                StudioThumbCapsuleBar(
                    studioState = studioState,
                    tokens = tokens,
                    badgePalette = badgePalette,
                    isChromeCollapsed = isChromeCollapsed,
                    pixelBudget = pixelBudget,
                    reduceMotion = reduceMotion,
                    onToggleChrome = { isChromeCollapsed = !isChromeCollapsed },
                    onClose = onClose
                )
            }
        }
    }
}

@Composable
private fun StudioThumbCapsuleBar(
    studioState: LiveUiSculptorState,
    tokens: PaletteGenomeTokens,
    badgePalette: SelfwarePalette,
    isChromeCollapsed: Boolean,
    pixelBudget: StudioPixelBudget,
    reduceMotion: Boolean = false,
    onToggleChrome: () -> Unit,
    onClose: (() -> Unit)?
) {
    val isLargeFont = LocalDensity.current.fontScale >= FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD
    val pulseAlpha: Float = if (reduceMotion) {
        0.85f
    } else {
        val pulseTransition = rememberInfiniteTransition(label = "quiet_pulse_dot")
        val animated by pulseTransition.animateFloat(
            initialValue = 0.52f,
            targetValue = 1.0f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 1800),
                repeatMode = RepeatMode.Reverse
            ),
            label = "quiet_pulse_alpha"
        )
        animated
    }
    val canvasPct = (pixelBudget.canvasHeightRatio * 100f).toInt().coerceIn(0, 100)

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.canvas)
            .padding(horizontal = 12.dp, vertical = 4.dp)
            .testTag("sculptor_thumb_capsule_bar"),
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Surface(
            color = tokens.panel,
            shape = RoundedCornerShape(12.dp),
            border = BorderStroke(1.2.dp, if (isChromeCollapsed) tokens.accent else tokens.hairline),
            shadowElevation = 4.dp,
            modifier = Modifier
                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                .clip(RoundedCornerShape(12.dp))
                .clickable(onClick = onToggleChrome)
                .testTag("sculptor_thumb_capsule_toggle")
                .semantics {
                    role = Role.Button
                    selected = isChromeCollapsed
                    contentDescription = if (isChromeCollapsed) {
                        "Expand studio controls. Canvas currently using $canvasPct percent of height."
                    } else {
                        "Collapse top studio chrome for full-pixel canvas."
                    }
                }
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                val (capsuleEgressLabel, capsuleDotColor) = when (val bytes = studioState.measuredCloudEgressBytes) {
                    null -> "Egress Unmeasured" to badgePalette.statusPartial
                    0L -> ZERO_BYTES_NBSP to badgePalette.statusVerified
                    else -> "$bytes B" to badgePalette.statusBlocked
                }
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .alpha(pulseAlpha)
                        .clip(CircleShape)
                        .background(capsuleDotColor)
                        .testTag("sculptor_quiet_pulse_dot")
                )
                Text(
                    text = if (isChromeCollapsed) {
                        ltrToken("Studio Controls · $canvasPct%")
                    } else if (isLargeFont) {
                        "Full Canvas"
                    } else {
                        ltrToken("Full Canvas · v${studioState.current.version} · $capsuleEgressLabel")
                    },
                    color = tokens.textPrimary,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                    fontSize = 12.sp,
                    maxLines = 2,
                    softWrap = true,
                    overflow = TextOverflow.Ellipsis
                )
                Icon(
                    imageVector = if (isChromeCollapsed) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                    contentDescription = null,
                    tint = tokens.accentInk,
                    modifier = Modifier.size(18.dp)
                )
            }
        }
        if (isChromeCollapsed && onClose != null) {
            Spacer(modifier = Modifier.width(8.dp))
            IconButton(
                onClick = onClose,
                modifier = Modifier
                    .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                    .testTag("sculptor_capsule_close_button")
                    .semantics { contentDescription = "Close Live UI Sculptor Studio" }
            ) {
                Icon(
                    imageVector = Icons.Default.Close,
                    contentDescription = null,
                    tint = tokens.textSecondary
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun StudioHeaderSection(
    studioState: LiveUiSculptorState,
    tokens: PaletteGenomeTokens,
    onClose: (() -> Unit)? = null
) {
    val arch = studioState.activeArchetype
    val fontFamily = studioState.current.fontPair.composeFontFamily
    val isLargeFont = LocalDensity.current.fontScale >= 1.5f

    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        if (isLargeFont) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        text = arch.displayName,
                        color = tokens.textPrimary,
                        fontFamily = fontFamily,
                        fontWeight = FontWeight.Bold,
                        fontSize = 18.sp,
                        modifier = Modifier
                            .weight(1f)
                            .testTag("sculptor_archetype_title")
                            .semantics { heading() }
                    )
                    if (onClose != null) {
                        IconButton(
                            onClick = onClose,
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .testTag("sculptor_close_button")
                                .semantics { contentDescription = "Close Live UI Sculptor Studio" }
                        ) {
                            Icon(
                                imageVector = Icons.Default.Close,
                                contentDescription = null,
                                tint = tokens.textSecondary
                            )
                        }
                    }
                }
                WireSelectionPill(
                    wireTag = studioState.wireContext.compactSelectionTag,
                    tokens = tokens
                )
            }
        } else {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text(
                    text = arch.displayName,
                    color = tokens.textPrimary,
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.Bold,
                    fontSize = 18.sp,
                    modifier = Modifier
                        .weight(1f)
                        .testTag("sculptor_archetype_title")
                        .semantics { heading() }
                )
                WireSelectionPill(
                    wireTag = studioState.wireContext.compactSelectionTag,
                    tokens = tokens
                )
                if (onClose != null) {
                    IconButton(
                        onClick = onClose,
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag("sculptor_close_button")
                            .semantics { contentDescription = "Close Live UI Sculptor Studio" }
                    ) {
                        Icon(
                            imageVector = Icons.Default.Close,
                            contentDescription = null,
                            tint = tokens.textSecondary
                        )
                    }
                }
            }
        }

        Text(
            text = ltrToken("${arch.family.displayName} · #${arch.index}/100 · ${studioState.current.lastActionSummary}"),
            color = tokens.textSecondary,
            fontFamily = fontFamily,
            fontSize = 12.sp,
            modifier = Modifier.testTag("sculptor_archetype_subtitle")
        )

        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            HonestStatusBadge(
                label = "100 ARCHETYPES · 10 FAMILIES",
                level = HonestStatusLevel.INFO,
                modifier = Modifier.testTag("sculptor_catalog_badge")
            )
            val (egressLabel, egressLevel) = when (val bytes = studioState.measuredCloudEgressBytes) {
                null -> "EGRESS UNMEASURED" to HonestStatusLevel.PARTIAL
                0L -> "0 B CLOUD" to HonestStatusLevel.VERIFIED
                else -> "$bytes B CLOUD" to HonestStatusLevel.BLOCKED
            }
            HonestStatusBadge(
                label = egressLabel,
                level = egressLevel,
                modifier = Modifier.testTag("sculptor_egress_badge")
            )
            FoxWaxSealStamp(
                state = if (studioState.current.exportReceiptVerified) {
                    FoxWaxSealState.SEALED_VERIFIED
                } else {
                    FoxWaxSealState.IDLE_BREATHING
                },
                palette = if (studioState.current.highContrastAaa) {
                    FoxWaxSealPalette.OBSIDIAN_AAA
                } else {
                    FoxWaxSealPalette.CRIMSON_CLASSIC
                },
                size = 48.dp
            )
            DeviceSiliconMotionBadge(
                hardwareProfile = studioState.hardwareProfile,
                accentColor = tokens.accentInk,
                panelColor = tokens.panel,
                textColor = tokens.textPrimary
            )
            if (studioState.effectivePalette.isMaterialYouDynamicSeed) {
                HonestStatusBadge(
                    label = if (studioState.hardwareProfile.sdkInt >= 31) {
                        "MATERIAL YOU SEED"
                    } else {
                        "STATIC TONAL SEED"
                    },
                    level = if (studioState.hardwareProfile.sdkInt >= 31) {
                        HonestStatusLevel.VERIFIED
                    } else {
                        HonestStatusLevel.PARTIAL
                    },
                    modifier = Modifier.testTag("sculptor_material_you_badge")
                )
            }
            if (studioState.current.highContrastAaa) {
                HonestStatusBadge(
                    label = "WCAG AAA >= 7:1",
                    level = HonestStatusLevel.VERIFIED,
                    modifier = Modifier.testTag("sculptor_aaa_badge")
                )
            }
            studioState.current.exportReceiptLabel?.let { receipt ->
                HonestStatusBadge(
                    label = receipt,
                    level = if (studioState.current.exportReceiptVerified) {
                        HonestStatusLevel.VERIFIED
                    } else {
                        HonestStatusLevel.PARTIAL
                    },
                    modifier = Modifier.testTag("sculptor_export_receipt_badge")
                )
            }
        }
    }
}

@Composable
private fun WireSelectionPill(
    wireTag: String,
    tokens: PaletteGenomeTokens
) {
    Text(
        text = ltrToken(wireTag),
        color = tokens.onAccent,
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Bold,
        fontSize = 12.sp,
        maxLines = 2,
        softWrap = true,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier
            .clip(RoundedCornerShape(12.dp))
            .background(tokens.accent)
            .padding(horizontal = 10.dp, vertical = 6.dp)
            .testTag("sculptor_wire_sel_tag")
            .semantics { contentDescription = "Selected FunctionGemma slot $wireTag" }
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ArchetypeSwitcherSection(
    studioState: LiveUiSculptorState,
    tokens: PaletteGenomeTokens,
    onSelectArchetype: (String) -> Unit
) {
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Text(
            text = "APP STUDIO PRESETS",
            color = tokens.textSecondary,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.Bold,
            fontSize = 11.sp
        )
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            ArchetypeCatalogV47.featuredShowcase.take(6).forEach { item ->
                val isSelected = item.id == studioState.activeArchetype.id
                StudioSelectablePill(
                    tag = "sculptor_archetype_pill_${item.id}",
                    label = item.referenceIconName,
                    isSelected = isSelected,
                    tokens = tokens,
                    fontFamily = studioState.current.fontPair.composeFontFamily,
                    onClick = { onSelectArchetype(item.id) }
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SemanticCanvasSection(
    studioState: LiveUiSculptorState,
    tokens: PaletteGenomeTokens,
    bentoColumns: Int = 1,
    onSelectSlot: (SemanticObjectSlot) -> Unit
) {
    val arch = studioState.activeArchetype
    val fontFamily = studioState.current.fontPair.composeFontFamily
    val spacing = studioState.current.density.sectionSpacingDp

    val cards: List<@Composable () -> Unit> = listOf(
        {
            SemanticObjectCard(
                slot = SemanticObjectSlot.HERO_KPI,
                selectedSlot = studioState.current.selectedSlot,
                tokens = tokens,
                cardPadding = studioState.current.density.cardPaddingDp,
                onClick = { onSelectSlot(SemanticObjectSlot.HERO_KPI) }
            ) {
                Text(
                    text = ltrToken(arch.heroMetricLabel),
                    color = tokens.textSecondary,
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 12.sp
                )
                Text(
                    text = ltrToken(arch.heroMetricValue),
                    color = tokens.textPrimary,
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.Bold,
                    fontSize = 22.sp
                )
            }
        },
        {
            SemanticObjectCard(
                slot = SemanticObjectSlot.PRIMARY_CHART,
                selectedSlot = studioState.current.selectedSlot,
                tokens = tokens,
                cardPadding = studioState.current.density.cardPaddingDp,
                onClick = { onSelectSlot(SemanticObjectSlot.PRIMARY_CHART) }
            ) {
                Text(
                    text = ltrToken(arch.chartSummary),
                    color = tokens.textSecondary,
                    fontFamily = fontFamily,
                    fontSize = 12.sp
                )
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(34.dp),
                    verticalAlignment = Alignment.Bottom,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    listOf(0.42f, 0.65f, 0.54f, 0.82f, 0.71f, 0.94f, 0.87f).forEach { ratio ->
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .height((ratio * 32f).dp.coerceAtLeast(10.dp))
                                .clip(RoundedCornerShape(4.dp))
                                .background(tokens.accent)
                        )
                    }
                }
            }
        },
        {
            SemanticObjectCard(
                slot = SemanticObjectSlot.FILTER_BAR,
                selectedSlot = studioState.current.selectedSlot,
                tokens = tokens,
                cardPadding = studioState.current.density.cardPaddingDp,
                onClick = { onSelectSlot(SemanticObjectSlot.FILTER_BAR) }
            ) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    listOf("Today", "7D", "Offline", arch.family.displayName).forEach { label ->
                        Text(
                            text = label,
                            color = tokens.accentInk,
                            fontFamily = fontFamily,
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 11.sp,
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier
                                .clip(RoundedCornerShape(12.dp))
                                .background(tokens.panelAlt)
                                .padding(horizontal = 8.dp, vertical = 4.dp)
                        )
                    }
                }
            }
        },
        {
            SemanticObjectCard(
                slot = SemanticObjectSlot.QUICK_ADD,
                selectedSlot = studioState.current.selectedSlot,
                tokens = tokens,
                cardPadding = studioState.current.density.cardPaddingDp,
                onClick = { onSelectSlot(SemanticObjectSlot.QUICK_ADD) }
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Icon(
                        imageVector = Icons.Default.AddCircle,
                        contentDescription = null,
                        tint = tokens.accentInk,
                        modifier = Modifier.size(20.dp)
                    )
                    Text(
                        text = arch.quickAddLabel,
                        color = tokens.textPrimary,
                        fontFamily = fontFamily,
                        fontWeight = FontWeight.SemiBold,
                        fontSize = 14.sp,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        },
        {
            SemanticObjectCard(
                slot = SemanticObjectSlot.MAIN_LIST,
                selectedSlot = studioState.current.selectedSlot,
                tokens = tokens,
                cardPadding = studioState.current.density.cardPaddingDp,
                onClick = { onSelectSlot(SemanticObjectSlot.MAIN_LIST) }
            ) {
                arch.sampleItems.forEachIndexed { idx, row ->
                    Text(
                        text = ltrToken("${idx + 1}. $row"),
                        color = tokens.textPrimary,
                        fontFamily = fontFamily,
                        fontSize = 13.sp
                    )
                }
                if (studioState.current.addedObjects.isNotEmpty()) {
                    studioState.current.addedObjects.forEachIndexed { idx, added ->
                        Text(
                            text = ltrToken("+ [${idx + 1}] $added · Added locally"),
                            color = tokens.accentInk,
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 12.sp,
                            modifier = Modifier.testTag("sculptor_added_object_$idx")
                        )
                    }
                }
            }
        },
        {
            SemanticObjectCard(
                slot = SemanticObjectSlot.DEVICE_HUD,
                selectedSlot = studioState.current.selectedSlot,
                tokens = tokens,
                cardPadding = studioState.current.density.cardPaddingDp,
                onClick = { onSelectSlot(SemanticObjectSlot.DEVICE_HUD) }
            ) {
                val eval = AndroidDeviceCapabilityGate.evaluate(
                    arch.highlightedCapability,
                    studioState.hardwareProfile
                )
                Text(
                    text = ltrToken("${eval.capability.title} · ${studioState.hardwareProfile.label}"),
                    color = tokens.textPrimary,
                    fontFamily = fontFamily,
                    fontWeight = FontWeight.Bold,
                    fontSize = 13.sp
                )
                Text(
                    text = ltrToken("${eval.statusLabel} — ${eval.detail}"),
                    color = tokens.textSecondary,
                    fontFamily = fontFamily,
                    fontSize = 12.sp
                )
            }
        },
        {
            SemanticObjectCard(
                slot = SemanticObjectSlot.BOTTOM_CTA,
                selectedSlot = studioState.current.selectedSlot,
                tokens = tokens,
                cardPadding = studioState.current.density.cardPaddingDp,
                onClick = { onSelectSlot(SemanticObjectSlot.BOTTOM_CTA) }
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .sizeIn(minHeight = 48.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .background(tokens.accent)
                        .padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Icon(
                        imageVector = Icons.Default.Bolt,
                        contentDescription = null,
                        tint = tokens.onAccent,
                        modifier = Modifier.size(18.dp)
                    )
                    Text(
                        text = arch.bottomCtaLabel,
                        color = tokens.onAccent,
                        fontFamily = fontFamily,
                        fontWeight = FontWeight.Bold,
                        fontSize = 14.sp,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
    )

    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(spacing)
    ) {
        Text(
            text = ltrToken("TAP ANY OBJECT TO SCULPT (${studioState.wireContext.compactSelectionTag})"),
            color = tokens.textSecondary,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.Bold,
            fontSize = 11.sp
        )

        if (bentoColumns >= 2) {
            cards.chunked(2).forEach { rowCards ->
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(spacing)
                ) {
                    rowCards.forEach { cardContent ->
                        Box(modifier = Modifier.weight(1f)) {
                            cardContent()
                        }
                    }
                    if (rowCards.size < 2) {
                        Spacer(modifier = Modifier.weight(1f))
                    }
                }
            }
        } else {
            cards.forEach { cardContent ->
                cardContent()
            }
        }
    }
}

@Composable
private fun SemanticObjectCard(
    slot: SemanticObjectSlot,
    selectedSlot: SemanticObjectSlot,
    tokens: PaletteGenomeTokens,
    cardPadding: Dp,
    onClick: () -> Unit,
    content: @Composable () -> Unit
) {
    val isFocused = slot == selectedSlot
    val borderColor by animateColorAsState(
        targetValue = if (isFocused) tokens.focusRing else tokens.hairline,
        animationSpec = tween(durationMillis = 160),
        label = "focusRingBorder"
    )
    val isLargeFont = LocalDensity.current.fontScale >= 1.5f

    Surface(
        color = tokens.panel,
        shape = RoundedCornerShape(14.dp),
        border = BorderStroke(if (isFocused) 2.5.dp else 1.dp, borderColor),
        shadowElevation = if (isFocused) 4.dp else 0.dp,
        modifier = Modifier
            .fillMaxWidth()
            .sizeIn(minWidth = 48.dp, minHeight = 52.dp)
            .clip(RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .testTag("sculptor_slot_${slot.wireId}")
            .semantics {
                role = Role.Button
                selected = isFocused
                contentDescription = "${slot.displayName} semantic card ${slot.wireTag}"
            }
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(cardPadding),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            if (isLargeFont) {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(
                        text = slot.displayName.uppercase(Locale.US),
                        color = tokens.textSecondary,
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp
                    )
                    if (isFocused) {
                        SlotFocusBadge(slot = slot, tokens = tokens)
                    }
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        text = slot.displayName.uppercase(Locale.US),
                        color = tokens.textSecondary,
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        modifier = Modifier.weight(1f)
                    )
                    if (isFocused) {
                        SlotFocusBadge(slot = slot, tokens = tokens)
                    }
                }
            }
            content()
        }
    }
}

@Composable
private fun SlotFocusBadge(slot: SemanticObjectSlot, tokens: PaletteGenomeTokens) {
    Text(
        text = ltrToken(slot.wireTag),
        color = tokens.onAccent,
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Bold,
        fontSize = 11.sp,
        maxLines = 2,
        softWrap = true,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier
            .clip(RoundedCornerShape(12.dp))
            .background(tokens.accent)
            .padding(horizontal = 8.dp, vertical = 3.dp)
            .testTag("sculptor_focus_badge_${slot.wireId}")
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AndroidCapabilityStripSection(
    studioState: LiveUiSculptorState,
    tokens: PaletteGenomeTokens
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(tokens.panelAlt)
            .border(1.dp, tokens.hairline, RoundedCornerShape(12.dp))
            .padding(studioState.current.density.cardPaddingDp)
            .testTag("sculptor_device_capability_strip"),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Text(
            text = ltrToken("ANDROID CAPABILITIES · ${studioState.hardwareProfile.label.uppercase(Locale.US)}"),
            color = tokens.textSecondary,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.Bold,
            fontSize = 11.sp
        )
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            studioState.deviceCapabilities.forEach { eval ->
                val isBound = eval.capability in studioState.current.boundCapabilities
                val suffix = when {
                    !isBound -> ""
                    eval.isHardwareVerified -> " · BOUND"
                    else -> " · BOUND (FALLBACK)"
                }
                HonestStatusBadge(
                    label = "${eval.capability.title}: ${eval.statusLabel}$suffix",
                    level = eval.badgeLevel,
                    modifier = Modifier.testTag("sculptor_android_cap_${eval.capability.wireId}")
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun JepaNextStepRailSection(
    studioState: LiveUiSculptorState,
    tokens: PaletteGenomeTokens,
    onTriggerChip: (Int) -> Unit
) {
    val isLargeFont = LocalDensity.current.fontScale >= 1.5f
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(tokens.panelAlt)
            .border(1.2.dp, tokens.accent.copy(alpha = 0.35f), RoundedCornerShape(14.dp))
            .padding(studioState.current.density.cardPaddingDp)
            .testTag("sculptor_jepa_rail"),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        if (isLargeFont) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = ltrToken("ONE-CLICK NEXT STEPS · SAY \"DO NUMBER 1–4\""),
                    color = tokens.textPrimary,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                    fontSize = 11.sp
                )
                Text(
                    text = ltrToken("v${studioState.current.version}"),
                    color = tokens.accentInk,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                    fontSize = 11.sp,
                    modifier = Modifier.testTag("sculptor_rail_version_tag")
                )
            }
        } else {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.weight(1f)
                ) {
                    Icon(
                        imageVector = Icons.Default.AutoAwesome,
                        contentDescription = null,
                        tint = tokens.accentInk,
                        modifier = Modifier.size(16.dp)
                    )
                    Text(
                        text = ltrToken("ONE-CLICK NEXT STEPS · SAY \"DO NUMBER 1–4\""),
                        color = tokens.textPrimary,
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp
                    )
                }
                Text(
                    text = ltrToken("v${studioState.current.version}"),
                    color = tokens.accentInk,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                    fontSize = 11.sp,
                    maxLines = 1,
                    softWrap = false,
                    modifier = Modifier.testTag("sculptor_rail_version_tag")
                )
            }
        }

        val badgeSize = scaledCircularBadgeSize(24.dp)
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            studioState.jepaChips.forEach { chip ->
                val chipIcon = when (chip.category) {
                    JepaChipCategory.AESTHETIC -> Icons.Default.Palette
                    JepaChipCategory.ADD_OBJECT -> Icons.Default.AddBox
                    JepaChipCategory.DEVICE_SENSOR_DATA -> Icons.Default.Sensors
                    JepaChipCategory.SHARE_LOCK -> Icons.Default.Lock
                }
                Surface(
                    color = tokens.panel,
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(1.4.dp, tokens.accent.copy(alpha = 0.45f)),
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 52.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .clickable { onTriggerChip(chip.number) }
                        .testTag("sculptor_jepa_chip_${chip.number}")
                        .semantics {
                            role = Role.Button
                            contentDescription = "Option ${chip.number}, ${chip.title}. ${chip.impactSubtitle}"
                        }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.Top,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Box(
                            modifier = Modifier
                                .testTag("sculptor_jepa_chip_badge_${chip.number}")
                                .defaultMinSize(minWidth = badgeSize, minHeight = badgeSize)
                                .clip(CircleShape)
                                .background(tokens.accent)
                                .padding(horizontal = 4.dp, vertical = 2.dp),
                            contentAlignment = Alignment.Center
                        ) {
                            Text(
                                text = ltrToken("${chip.number}"),
                                color = tokens.onAccent,
                                fontFamily = FontFamily.Monospace,
                                fontWeight = FontWeight.ExtraBold,
                                fontSize = 12.sp,
                                lineHeight = 16.sp,
                                maxLines = 1,
                                softWrap = false
                            )
                        }
                        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(4.dp)
                            ) {
                                Icon(
                                    imageVector = chipIcon,
                                    contentDescription = null,
                                    tint = tokens.accentInk,
                                    modifier = Modifier.size(14.dp)
                                )
                                Text(
                                    text = ltrToken(chip.title),
                                    color = tokens.textPrimary,
                                    fontFamily = studioState.current.fontPair.composeFontFamily,
                                    fontWeight = FontWeight.Bold,
                                    fontSize = 12.sp,
                                    modifier = Modifier.testTag("sculptor_jepa_chip_title_${chip.number}")
                                )
                            }
                            Text(
                                text = ltrToken(chip.impactSubtitle),
                                color = tokens.textSecondary,
                                fontFamily = studioState.current.fontPair.composeFontFamily,
                                fontWeight = FontWeight.Medium,
                                fontSize = 11.sp,
                                modifier = Modifier.testTag("sculptor_jepa_chip_subtitle_${chip.number}")
                            )
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun LiveTunerStripSection(
    studioState: LiveUiSculptorState,
    tokens: PaletteGenomeTokens,
    onWarmer: () -> Unit,
    onCooler: () -> Unit,
    onToggleAaa: () -> Unit,
    onSelectPalette: (PaletteGenomeOption) -> Unit,
    onSelectSurfaceMaterial: (SurfaceMaterial) -> Unit,
    onSelectFont: (FontPairGenomeOption) -> Unit,
    onSelectDensity: (DensityOption) -> Unit,
    onUndo: () -> Unit
) {
    val fontFamily = studioState.current.fontPair.composeFontFamily

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(tokens.panelAlt)
            .border(1.2.dp, tokens.hairline, RoundedCornerShape(16.dp))
            .padding(studioState.current.density.cardPaddingDp)
            .testTag("sculptor_live_tuner_strip"),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            TunerTitleRow(
                tokens = tokens,
                modifier = Modifier
                    .align(Alignment.CenterVertically)
                    .padding(end = 8.dp)
            )
            UndoVersionChip(
                studioState = studioState,
                tokens = tokens,
                onUndo = onUndo,
                modifier = Modifier.align(Alignment.CenterVertically)
            )
        }

        // Quick Tone / Contrast pills
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            TunerQuickActionChip(
                tag = "sculptor_tuner_warmer",
                label = "Warmer",
                icon = Icons.Default.WbSunny,
                isActive = false,
                tokens = tokens,
                onClick = onWarmer
            )
            TunerQuickActionChip(
                tag = "sculptor_tuner_cooler",
                label = "Cooler",
                icon = Icons.Default.AcUnit,
                isActive = false,
                tokens = tokens,
                onClick = onCooler
            )
            TunerQuickActionChip(
                tag = "sculptor_tuner_aaa",
                label = if (studioState.current.highContrastAaa) "AAA On" else "AAA Contrast",
                icon = Icons.Default.Contrast,
                isActive = studioState.current.highContrastAaa,
                tokens = tokens,
                onClick = onToggleAaa
            )
        }

        // 16 Palettes (10 core + 6 fresh v0.9.17)
        Text(
            text = "PALETTE GENOME (16)",
            color = tokens.textSecondary,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.Bold,
            fontSize = 11.sp
        )
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            PaletteGenomeOption.entries.forEach { option ->
                val isSelected = studioState.effectivePalette == option
                Surface(
                    color = if (isSelected) tokens.accent else tokens.panel,
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(
                        width = if (isSelected) 2.dp else 1.dp,
                        color = if (isSelected) tokens.focusRing else tokens.hairline
                    ),
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .clickable { onSelectPalette(option) }
                        .testTag("sculptor_palette_${option.wireId}")
                        .semantics {
                            role = Role.Button
                            selected = isSelected
                            contentDescription = "Palette ${option.displayName}"
                        }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Box(
                            modifier = Modifier
                                .size(14.dp)
                                .clip(CircleShape)
                                .background(option.tokens.accent)
                                .border(1.dp, option.tokens.textPrimary, CircleShape)
                        )
                        Text(
                            text = option.displayName,
                            color = if (isSelected) tokens.onAccent else tokens.textPrimary,
                            fontFamily = fontFamily,
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 12.sp,
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }
            }
        }

        // 6 Surface Materials (Fresh Styles parity)
        Text(
            text = "SURFACE MATERIAL (6)",
            color = tokens.textSecondary,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.Bold,
            fontSize = 11.sp
        )
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            SurfaceMaterial.entries.forEach { material ->
                StudioSelectablePill(
                    tag = "sculptor_material_${material.wireId}",
                    label = material.displayName,
                    isSelected = studioState.current.surfaceMaterial == material,
                    tokens = tokens,
                    fontFamily = fontFamily,
                    onClick = { onSelectSurfaceMaterial(material) }
                )
            }
        }

        // 8 Typography Genomes
        Text(
            text = "FONT GENOME",
            color = tokens.textSecondary,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.Bold,
            fontSize = 11.sp
        )
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            FontPairGenomeOption.entries.forEach { option ->
                StudioSelectablePill(
                    tag = "sculptor_font_${option.wireId}",
                    label = option.displayName,
                    isSelected = studioState.current.fontPair == option,
                    tokens = tokens,
                    fontFamily = option.composeFontFamily,
                    onClick = { onSelectFont(option) }
                )
            }
        }

        // 3 Density Pills (S / M / L)
        Text(
            text = "DENSITY",
            color = tokens.textSecondary,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.Bold,
            fontSize = 11.sp
        )
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            DensityOption.entries.forEach { option ->
                StudioSelectablePill(
                    tag = "sculptor_density_${option.wireId}",
                    label = option.displayName,
                    isSelected = studioState.current.density == option,
                    tokens = tokens,
                    fontFamily = FontFamily.Monospace,
                    onClick = { onSelectDensity(option) }
                )
            }
        }
    }
}

@Composable
private fun TunerTitleRow(
    tokens: PaletteGenomeTokens,
    modifier: Modifier = Modifier
) {
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Icon(
            imageVector = Icons.Default.Tune,
            contentDescription = null,
            tint = tokens.accentInk,
            modifier = Modifier.size(18.dp)
        )
        Text(
            text = ltrToken("LIVE TUNER · 120 HZ"),
            color = tokens.textPrimary,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.Bold,
            fontSize = 12.sp
        )
    }
}

@Composable
private fun UndoVersionChip(
    studioState: LiveUiSculptorState,
    tokens: PaletteGenomeTokens,
    onUndo: () -> Unit,
    modifier: Modifier = Modifier
) {
    val enabled = studioState.canUndo
    val isLargeFont = LocalDensity.current.fontScale >= FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD
    val compactDisplayLabel = studioState.undoStack.lastOrNull()?.let { prev ->
        "Undo v${prev.version}"
    } ?: "v${studioState.current.version} · Base"
    Surface(
        color = if (enabled) tokens.accent else tokens.panel,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, tokens.hairline),
        modifier = modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(enabled = enabled, onClick = onUndo)
            .testTag("sculptor_undo_btn")
            .semantics {
                role = Role.Button
                contentDescription = studioState.undoButtonLabel
            }
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Icon(
                imageVector = Icons.AutoMirrored.Filled.Undo,
                contentDescription = null,
                tint = if (enabled) tokens.onAccent else tokens.textSecondary,
                modifier = Modifier.size(16.dp)
            )
            Text(
                text = ltrToken(compactDisplayLabel),
                color = if (enabled) tokens.onAccent else tokens.textSecondary,
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Bold,
                fontSize = 12.sp,
                maxLines = if (isLargeFont) 2 else 1,
                softWrap = isLargeFont,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

@Composable
private fun TunerQuickActionChip(
    tag: String,
    label: String,
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    isActive: Boolean,
    tokens: PaletteGenomeTokens,
    onClick: () -> Unit
) {
    Surface(
        color = if (isActive) tokens.accent else tokens.panel,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(if (isActive) 2.dp else 1.dp, if (isActive) tokens.focusRing else tokens.hairline),
        modifier = Modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .testTag(tag)
            .semantics {
                role = Role.Button
                selected = isActive
                contentDescription = label
            }
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = if (isActive) tokens.onAccent else tokens.accentInk,
                modifier = Modifier.size(16.dp)
            )
            Text(
                text = label,
                color = if (isActive) tokens.onAccent else tokens.textPrimary,
                fontWeight = FontWeight.Bold,
                fontSize = 12.sp,
                maxLines = 2,
                softWrap = true,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

@Composable
private fun StudioSelectablePill(
    tag: String,
    label: String,
    isSelected: Boolean,
    tokens: PaletteGenomeTokens,
    fontFamily: FontFamily,
    onClick: () -> Unit
) {
    Surface(
        color = if (isSelected) tokens.accent else tokens.panel,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(
            width = if (isSelected) 2.dp else 1.dp,
            color = if (isSelected) tokens.focusRing else tokens.hairline
        ),
        modifier = Modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .testTag(tag)
            .semantics {
                role = Role.Button
                selected = isSelected
                contentDescription = label
            }
    ) {
        Box(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
            contentAlignment = Alignment.Center
        ) {
            Text(
                text = label,
                color = if (isSelected) tokens.onAccent else tokens.textPrimary,
                fontFamily = fontFamily,
                fontWeight = FontWeight.SemiBold,
                fontSize = 12.sp,
                maxLines = 2,
                softWrap = true,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}
