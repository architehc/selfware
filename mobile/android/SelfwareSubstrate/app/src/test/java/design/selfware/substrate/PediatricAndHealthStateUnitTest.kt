package design.selfware.substrate

import design.selfware.substrate.ui.PediatricFeverInputValidator
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PediatricAndHealthStateUnitTest {

    @Test
    fun pediatricValidatorRejectsBlankMalformedHexCommaAndZeroWithoutSilentDefaults() {
        val invalidCases = listOf(
            "" to "36",
            "   " to "36",
            "14,5" to "36",
            "0x10" to "36",
            "+0x10" to "36",
            "-0x10" to "36",
            "NaN" to "36",
            "Infinity" to "36",
            "0" to "36",
            "-5.0" to "36",
            "12 kg" to "36",
            "14.0" to "",
            "14.0" to "   ",
            "14.0" to "18.5",
            "14.0" to "-3",
            "14.0" to "2 mo",
            "14.0" to "99999",
            "14.0" to "\u0663\u0666"
        )
        for ((weight, age) in invalidCases) {
            val res = PediatricFeverInputValidator.validate(weightText = weight, ageText = age)
            assertTrue("Expected failure for weight='$weight', age='$age'", res.isFailure)
        }
    }

    @Test
    fun pediatricValidatorAcceptsValidPositiveWeightAndWholeMonthAge() {
        val res = PediatricFeverInputValidator.validate(weightText = " 14.5 ", ageText = " 36 ")
        assertTrue(res.isSuccess)
        val (w, a) = res.getOrThrow()
        assertEquals(14.5, w, 0.0001)
        assertEquals(36, a)

        val infantZeroMonths = PediatricFeverInputValidator.validate(weightText = "3.8", ageText = "0")
        assertTrue("0 months should pass client parse so Rust clinical_safety_guard emits urgent escalation", infantZeroMonths.isSuccess)
        assertEquals(0, infantZeroMonths.getOrThrow().second)
    }
}
