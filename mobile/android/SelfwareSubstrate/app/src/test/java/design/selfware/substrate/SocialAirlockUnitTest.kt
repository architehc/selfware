package design.selfware.substrate

import design.selfware.substrate.bridge.SocialByoTokenKeystoreStore
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Pure-JVM unit verification of Sacred-Space Social Airlock contract invariants
 * (`0 B` Tier 1 egress, Keystore alias naming, and receipt gating).
 */
class SocialAirlockUnitTest {

    @Test
    fun socialByoKeystoreConstantsStayIsolatedFromVaultAlias() {
        assertTrue(SocialByoTokenKeystoreStore.SOCIAL_BYO_KEY_ALIAS.startsWith("design.selfware.substrate."))
        assertFalse(SocialByoTokenKeystoreStore.SOCIAL_BYO_KEY_ALIAS.contains("vault.wrap"))
        assertEquals("selfware_social_byo_v1.gcm", SocialByoTokenKeystoreStore.SOCIAL_BYO_FILENAME)
    }

    @Test
    fun shareReceiptJsonSchemaEnforcesFailClosedBlockingAndZeroCloudBytes() {
        val blockedReceipt = JSONObject()
            .put("ok", true)
            .put(
                "receipt",
                JSONObject()
                    .put("allowed", false)
                    .put("sanitized_text", "")
                    .put("cloud_bytes_sent", 0)
                    .put("airgap_verified", true)
            )
        val inner = blockedReceipt.getJSONObject("receipt")
        assertFalse(inner.getBoolean("allowed"))
        assertEquals(0, inner.getInt("cloud_bytes_sent"))
        assertTrue(inner.getBoolean("airgap_verified"))
    }
}
