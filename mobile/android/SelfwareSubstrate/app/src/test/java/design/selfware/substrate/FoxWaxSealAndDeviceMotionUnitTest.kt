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

    @Test
    fun runtimeDefaultAndFromBuildPropertiesReportHonestDeviceLabelsAndPixelTensorSignature() {
        // Real Google Pixel 10 Pro (Android 16 / API 36, Tensor G5): Build-only profile marks
        // RAM/features unmeasured (AGENTS.md Rules 3 & 4) while still recognizing Pixel/Tensor identity.
        val pixel10Pro = AndroidDeviceHardwareProfile.fromBuildProperties(
            model = "Pixel 10 Pro",
            manufacturer = "Google",
            fingerprint = "google/mustang/mustang:16/BP2A.250605.031/123456:user/release-keys",
            sdkInt = 36,
            socModel = "Tensor G5"
        )
        assertEquals("Google Pixel 10 Pro (API 36 · unmeasured)", pixel10Pro.label)
        assertEquals(36, pixel10Pro.sdkInt)
        assertTrue(!pixel10Pro.isEmulator)
        assertTrue(!pixel10Pro.isHardwareMeasured)
        assertEquals(0, pixel10Pro.ramGb)
        assertEquals(
            AndroidDeviceMotionSignature.TENSOR_TPU_WAVE,
            AndroidDeviceMotionSignature.forHardwareProfile(pixel10Pro)
        )

        // Real Samsung Galaxy S25 Ultra (Android 15 / API 35): stays conservative AIRGAP_RADAR_PING
        // until real Context measurement proves >= 8 GB RAM and StrongBox, then upgrades to VULKAN_16KB_LATTICE.
        val s25Ultra = AndroidDeviceHardwareProfile.fromBuildProperties(
            model = "SM-S938B",
            manufacturer = "samsung",
            fingerprint = "samsung/pa3qxxx/pa3q:15/AP3A.240905.015.A2/S938BXXU1:user/release-keys",
            sdkInt = 35,
            socModel = "SM8750"
        )
        assertEquals("Samsung SM-S938B (API 35 · unmeasured)", s25Ultra.label)
        assertEquals(35, s25Ultra.sdkInt)
        assertTrue(!s25Ultra.isHardwareMeasured)
        assertEquals(
            AndroidDeviceMotionSignature.AIRGAP_RADAR_PING,
            AndroidDeviceMotionSignature.forHardwareProfile(s25Ultra)
        )
        val s25UltraMeasured = s25Ultra.copy(
            label = "Samsung SM-S938B (API 35 · 12 GB)",
            ramGb = 12,
            hasStrongBoxKeystore = true,
            isHardwareMeasured = true
        )
        assertEquals(
            AndroidDeviceMotionSignature.VULKAN_16KB_LATTICE,
            AndroidDeviceMotionSignature.forHardwareProfile(s25UltraMeasured)
        )

        // Codename-only Tensor device still carries honest Tensor hint -> TENSOR_TPU_WAVE
        val tensorCodename = AndroidDeviceHardwareProfile.fromBuildProperties(
            model = "Mustang",
            manufacturer = "Google",
            fingerprint = "google/mustang/mustang:16/BP2A/1:user/release-keys",
            sdkInt = 36,
            socModel = "Tensor G5"
        )
        assertTrue(tensorCodename.label.contains("Tensor G5"))
        assertTrue(tensorCodename.label.contains("unmeasured"))
        assertEquals(
            AndroidDeviceMotionSignature.TENSOR_TPU_WAVE,
            AndroidDeviceMotionSignature.forHardwareProfile(tensorCodename)
        )

        // Foldable Pixel prioritizes DUAL_PANE_HINGE_UNFOLD once hinge/foldable capability is measured
        val pixelFold = AndroidDeviceHardwareProfile.fromBuildProperties(
            model = "Pixel 9 Pro Fold",
            manufacturer = "Google",
            fingerprint = "google/comet/comet:15/AP3A/1:user/release-keys",
            sdkInt = 35,
            socModel = "Tensor G4"
        )
        assertTrue(!pixelFold.isFoldableDualPaneCapable)
        val pixelFoldMeasured = pixelFold.copy(
            isFoldableDualPaneCapable = true,
            ramGb = 16,
            isHardwareMeasured = true
        )
        assertTrue(pixelFoldMeasured.isFoldableDualPaneCapable)
        assertEquals(
            AndroidDeviceMotionSignature.DUAL_PANE_HINGE_UNFOLD,
            AndroidDeviceMotionSignature.forHardwareProfile(pixelFoldMeasured)
        )

        // Budget API 29 device keeps honest minSdk 29 unmeasured fallback and AIRGAP_RADAR_PING
        val budgetApi29 = AndroidDeviceHardwareProfile.fromBuildProperties(
            model = "Moto G Power",
            manufacturer = "motorola",
            fingerprint = "motorola/sofia/sofia:10/QPM30/1:user/release-keys",
            sdkInt = 29
        )
        assertEquals("Motorola Moto G Power (API 29 · unmeasured)", budgetApi29.label)
        assertEquals(29, budgetApi29.sdkInt)
        assertTrue(!budgetApi29.hasStrongBoxKeystore)
        assertEquals(
            AndroidDeviceMotionSignature.AIRGAP_RADAR_PING,
            AndroidDeviceMotionSignature.forHardwareProfile(budgetApi29)
        )

        // Emulator with Pixel in AVD model name must NEVER fake hardware Tensor silicon
        val pixelEmulator = AndroidDeviceHardwareProfile.fromBuildProperties(
            model = "Pixel 8 API 35",
            manufacturer = "Google",
            fingerprint = "google/sdk_gphone64_arm64/emu64a:15/AE3A/1:userdebug/dev-keys",
            sdkInt = 35
        )
        assertTrue(pixelEmulator.isEmulator)
        assertEquals(
            AndroidDeviceMotionSignature.AIRGAP_RADAR_PING,
            AndroidDeviceMotionSignature.forHardwareProfile(pixelEmulator)
        )

        // Null / empty JVM unit-test Build fields degrade cleanly to honest unmeasured API 29 fallback
        val jvmFallback = AndroidDeviceHardwareProfile.fromBuildProperties(
            model = null,
            manufacturer = null,
            fingerprint = null,
            sdkInt = 0,
            socModel = null
        )
        assertEquals("Android Device (API 29 · RAM unmeasured)", jvmFallback.label)
        assertEquals(29, jvmFallback.sdkInt)
        assertTrue(!jvmFallback.isHardwareMeasured)
        assertEquals(
            AndroidDeviceMotionSignature.AIRGAP_RADAR_PING,
            AndroidDeviceMotionSignature.forHardwareProfile(jvmFallback)
        )

        val liveJvmDefault = AndroidDeviceHardwareProfile.runtimeDefault()
        assertTrue(liveJvmDefault.label.isNotBlank())
        assertTrue(liveJvmDefault.sdkInt >= 29)
    }
}
