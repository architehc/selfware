package design.selfware.substrate

import design.selfware.substrate.ui.AndroidDeviceHardwareProfile
import design.selfware.substrate.ui.AndroidDeviceMotionSignature
import design.selfware.substrate.ui.FoxWaxSealGeometry
import design.selfware.substrate.ui.FoxWaxSealPalette
import design.selfware.substrate.ui.FoxWaxSealState
import design.selfware.substrate.ui.FreshStylesMaterialKit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class FoxWaxSealAndDeviceMotionUnitTest {
    @Test
    fun foxWaxSealGeometryIsDeterministicClosedAndWithinUnitBounds() {
        val contour = FoxWaxSealGeometry.waxContourPoints()
        assertEquals(FoxWaxSealGeometry.CONTOUR_SAMPLE_COUNT, contour.size)
        assertEquals(12, FoxWaxSealGeometry.SCALLOP_LOBES)
        assertEquals(contour, FoxWaxSealGeometry.waxContourPoints())

        for (pt in contour) {
            assertTrue(pt.x > 0.0 && pt.x < 1.0)
            assertTrue(pt.y > 0.0 && pt.y < 1.0)
        }
        assertEquals(10, FoxWaxSealGeometry.foxHeadOutline.size)
        for (pt in FoxWaxSealGeometry.foxHeadOutline) {
            assertTrue(pt.x in 0.20..0.80)
            assertTrue(pt.y in 0.20..0.80)
        }
    }

    @Test
    fun allFoxWaxSealPalettesClearWcagReliefContrast() {
        assertEquals(4, FoxWaxSealPalette.entries.size)
        for (pal in FoxWaxSealPalette.entries) {
            val ratio = FreshStylesMaterialKit.wcagContrastRatio(pal.foxReliefHex, pal.waxInnerHex)
            assertTrue(
                "Fox wax seal palette '${pal.wireId}' failed WCAG AA 4.5:1 (got $ratio)",
                ratio >= 4.5
            )
        }
        val aaaRatio = FreshStylesMaterialKit.wcagContrastRatio(
            FoxWaxSealPalette.OBSIDIAN_AAA.foxReliefHex,
            FoxWaxSealPalette.OBSIDIAN_AAA.waxInnerHex
        )
        assertTrue("OBSIDIAN_AAA must clear >= 7.0:1 (got $aaaRatio)", aaaRatio >= 7.0)
    }

    @Test
    fun allAndroidHardwareProfilesMapToDistinctHonestMotionSignatures() {
        assertEquals(
            AndroidDeviceMotionSignature.DUAL_PANE_HINGE_UNFOLD,
            AndroidDeviceMotionSignature.forHardwareProfile(AndroidDeviceHardwareProfile.FLAGSHIP_FOLDABLE)
        )
        assertEquals(
            AndroidDeviceMotionSignature.VULKAN_16KB_LATTICE,
            AndroidDeviceMotionSignature.forHardwareProfile(AndroidDeviceHardwareProfile.FLAGSHIP_PHONE)
        )
        val pixelProfile = AndroidDeviceHardwareProfile.FLAGSHIP_PHONE.copy(label = "Google Pixel 10 Pro (Tensor G5)")
        assertEquals(
            AndroidDeviceMotionSignature.TENSOR_TPU_WAVE,
            AndroidDeviceMotionSignature.forHardwareProfile(pixelProfile)
        )
        val budgetProfile = AndroidDeviceHardwareProfile(
            label = "Moto G71 5G (API 31 · 6 GB)",
            sdkInt = 31,
            ramGb = 6,
            isFoldableDualPaneCapable = false,
            hasBleGatt = true,
            hasNfcHardware = true,
            hasStrongBoxKeystore = false
        )
        assertEquals(
            AndroidDeviceMotionSignature.AIRGAP_RADAR_PING,
            AndroidDeviceMotionSignature.forHardwareProfile(budgetProfile)
        )
        assertTrue(AndroidDeviceMotionSignature.AIRGAP_RADAR_PING.prefersLowPowerBudget)
        assertEquals(30, AndroidDeviceMotionSignature.AIRGAP_RADAR_PING.frameRateCapHz)
        assertEquals(4, FoxWaxSealState.entries.size)
    }
}
