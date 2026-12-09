package design.selfware.substrate.ui

import design.selfware.substrate.bridge.AppLayoutTemplate
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CustomizeAppSheetDraftTest {
    @Test
    fun curatedAccentSwatchesMatch12WcagAaHexPalette() {
        assertEquals(12, CURATED_ACCENT_SWATCHES.size)
        val uniqueHex = CURATED_ACCENT_SWATCHES.map { it.hex }.toSet()
        assertEquals(12, uniqueHex.size)
        for (swatch in CURATED_ACCENT_SWATCHES) {
            assertTrue("Expected #RRGGBB hex for ${swatch.name}", swatch.hex.matches(Regex("^#[0-9A-F]{6}$")))
        }
    }

    @Test
    fun layoutLockDetectionProtectsThreeClinicalTemplates() {
        assertTrue(DirectAppEditPatchDraft.isLayoutLocked("elder_eob_scam_shield"))
        assertTrue(DirectAppEditPatchDraft.isLayoutLocked("polypharmacy_slate"))
        assertTrue(DirectAppEditPatchDraft.isLayoutLocked("pediatric_fever_board"))
        assertFalse(DirectAppEditPatchDraft.isLayoutLocked("default_reminders_nfc"))
        assertFalse(DirectAppEditPatchDraft.isLayoutLocked("prod_focus_pomodoro"))
    }

    @Test
    fun draftEncodesDirectAppEditPatchJsonWithQuickCardAndClampedColumns() {
        val draft = DirectAppEditPatchDraft(
            title = "Tablet Pantry Studio",
            description = "Customized directly in <2ms",
            accentHex = "#059669",
            layoutTemplate = AppLayoutTemplate.MASTER_DETAIL_SPLIT,
            compactColumns = 9, // clamps to 4
            tabletColumns = 12, // clamps to 6
            includeQuickCard = true,
            quickCardKind = QuickCardKind.TIMER,
            quickCardTitle = "Oolong Steep",
            quickCardBody = "3 min tea",
            quickCardDurationSeconds = 180
        )
        val parsed = JSONObject(draft.toPatchJson())
        assertEquals("Tablet Pantry Studio", parsed.getString("title"))
        assertEquals("#059669", parsed.getString("accent_hex"))
        assertEquals("master_detail_split", parsed.getString("layout_template"))
        assertEquals(4, parsed.getInt("compact_columns"))
        assertEquals(6, parsed.getInt("tablet_columns"))

        val card = parsed.getJSONObject("add_quick_card")
        assertEquals("oolong_steep", card.getString("id_suffix"))
        assertEquals("timer", card.getString("kind"))
        assertEquals(180, card.getInt("duration_seconds"))
    }
}
