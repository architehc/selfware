package design.selfware.substrate.bridge

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.ProviderException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Hardware-wrapped storage slot for an optional BYO read-only X API v2 Bearer token.
 *
 * Strictly zero cookies, zero cloud sync, excluded from Android backups (`noBackupFilesDir`),
 * and wiped atomically by [deleteToken] during Panic Kill-Switch / Account Shred.
 */
class SocialByoTokenKeystoreStore(
    private val context: Context,
    private val keyAlias: String = SOCIAL_BYO_KEY_ALIAS,
    private val filename: String = SOCIAL_BYO_FILENAME
) {
    private val wrappedFile: File
        get() = File(context.noBackupFilesDir, filename)

    fun storeBearerToken(token: String) {
        val raw = token.trim().toByteArray(Charsets.UTF_8)
        require(raw.isNotEmpty()) { "BYO read-only Bearer token must not be empty." }
        try {
            val key = getOrCreateKey()
            val cipher = Cipher.getInstance(AES_GCM)
            cipher.init(Cipher.ENCRYPT_MODE, key)
            val iv = cipher.iv
            val ct = cipher.doFinal(raw)
            wrappedFile.parentFile?.mkdirs()
            val tmp = File(wrappedFile.parentFile, "$filename.tmp")
            tmp.writeBytes(iv + ct)
            check(tmp.renameTo(wrappedFile)) { "Failed to persist wrapped social BYO token." }
        } finally {
            raw.fill(0)
        }
    }

    fun loadBearerToken(): String? {
        val file = wrappedFile
        if (!file.exists()) return null
        val payload = file.readBytes()
        if (payload.size <= GCM_IV_BYTES) return null
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val key = keyStore.getKey(keyAlias, null) as? SecretKey ?: return null
        val iv = payload.copyOfRange(0, GCM_IV_BYTES)
        val ct = payload.copyOfRange(GCM_IV_BYTES, payload.size)
        val cipher = Cipher.getInstance(AES_GCM)
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(GCM_TAG_BITS, iv))
        val plain = cipher.doFinal(ct)
        return try {
            String(plain, Charsets.UTF_8)
        } finally {
            plain.fill(0)
        }
    }

    fun deleteToken(): Boolean {
        val fileRemoved = overwriteAndDelete(wrappedFile) &&
            overwriteAndDelete(File(context.noBackupFilesDir, "$filename.tmp"))
        val aliasRemoved = runCatching {
            val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            if (ks.containsAlias(keyAlias)) {
                ks.deleteEntry(keyAlias)
            }
            !ks.containsAlias(keyAlias)
        }.getOrDefault(false)
        return fileRemoved && aliasRemoved
    }

    private fun getOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        (ks.getKey(keyAlias, null) as? SecretKey)?.let { return it }
        return try {
            generateKey(useStrongBox = true)
        } catch (_: StrongBoxUnavailableException) {
            generateKey(useStrongBox = false)
        } catch (_: ProviderException) {
            generateKey(useStrongBox = false)
        } catch (_: GeneralSecurityException) {
            generateKey(useStrongBox = false)
        }
    }

    private fun generateKey(useStrongBox: Boolean): SecretKey {
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            keyAlias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(true)
            .setIsStrongBoxBacked(useStrongBox)
            .build()
        gen.init(spec)
        return gen.generateKey()
    }

    private fun overwriteAndDelete(target: File): Boolean {
        if (!target.exists()) return true
        return runCatching {
            if (target.isFile) {
                val len = target.length().coerceAtLeast(64L).toInt()
                FileOutputStream(target, false).use { fos ->
                    fos.write(ByteArray(len))
                    fos.fd.sync()
                }
            }
            target.delete()
            !target.exists()
        }.getOrDefault(false)
    }

    companion object {
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
        const val SOCIAL_BYO_KEY_ALIAS = "design.selfware.substrate.social.byo.v1"
        const val SOCIAL_BYO_FILENAME = "selfware_social_byo_v1.gcm"
        private const val AES_GCM = "AES/GCM/NoPadding"
        private const val GCM_IV_BYTES = 12
        private const val GCM_TAG_BITS = 128
    }
}

/**
 * Android native transport & Share Sheet bridge for the Sacred-Space Social Airlock.
 *
 * Invariants:
 * - Zero tracking SDKs, zero WebViews, zero cookies.
 * - Tier 1 uses native `Intent.ACTION_SEND` / `x://post?text=` (`0 B` cloud egress).
 * - Tier 2 uses `HttpURLConnection` with `instanceFollowRedirects = false`, `useCaches = false`,
 *   `requestMethod = "GET"`, and hard streaming byte caps authorized by Rust.
 */
class SocialAirlockBridge(
    private val context: Context,
    private val tokenStore: SocialByoTokenKeystoreStore = SocialByoTokenKeystoreStore(context)
) {
    /**
     * Tier 1 (`0 B` egress): Build a native OS Share Sheet chooser [Intent] strictly from a
     * Rust-approved `OutboundShareReceipt` JSON object. Returns `null` when hard-blocked.
     */
    fun buildShareSheetIntent(receiptJson: JSONObject, scrubbedImageUri: Uri? = null): Intent? {
        val receipt = receiptJson.optJSONObject("receipt") ?: receiptJson
        if (!receipt.optBoolean("allowed", false)) {
            return null
        }
        val text = receipt.optString("sanitized_text", "")
        val sendIntent = Intent(Intent.ACTION_SEND).apply {
            if (scrubbedImageUri != null) {
                type = "image/*"
                putExtra(Intent.EXTRA_STREAM, scrubbedImageUri)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                if (text.isNotEmpty()) {
                    putExtra(Intent.EXTRA_TEXT, text)
                }
            } else {
                type = "text/plain"
                putExtra(Intent.EXTRA_TEXT, text)
            }
        }
        return Intent.createChooser(sendIntent, "Share privately (0 B Selfware cloud egress)")
    }

    /**
     * Tier 1 (`0 B` egress): Optional native `x://post?text=...` deep-link intent when allowed.
     */
    fun buildXDeeplinkIntent(receiptJson: JSONObject): Intent? {
        val receipt = receiptJson.optJSONObject("receipt") ?: receiptJson
        if (!receipt.optBoolean("allowed", false)) return null
        val uri = receipt.optString("x_handoff_uri", "")
        if (!uri.startsWith("x://post?text=")) return null
        return Intent(Intent.ACTION_VIEW, Uri.parse(uri))
    }

    /**
     * Tier 2: Execute a Rust-authorized strict `GET` pull over cookie-free, non-redirecting
     * [HttpURLConnection] with a hard streaming byte ceiling, then ingest into Rust quarantine.
     */
    fun executeAuthorizedPull(
        client: SelfwareSubstrateClient,
        grantId: String,
        url: String
    ): JSONObject {
        val authRoot = client.authorizeSocialFetch(grantId = grantId, method = "GET", url = url)
        val fetch = authRoot.getJSONObject("fetch")
        require(fetch.getString("method") == "GET") { "Social Airlock strictly allows GET only." }
        require(!fetch.getBoolean("allow_redirects")) { "Redirects must be disabled." }
        require(!fetch.getBoolean("allow_cookies")) { "Cookies must be disabled." }

        val channel = fetch.getString("channel")
        val targetUrl = fetch.getString("url")
        val maxBytes = fetch.getInt("max_response_bytes")
        val requiresByo = fetch.optBoolean("requires_byo_bearer_header", false)
        val headersObj = fetch.optJSONObject("static_headers")

        val conn = (URL(targetUrl).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            instanceFollowRedirects = false
            useCaches = false
            doInput = true
            doOutput = false
            connectTimeout = 10_000
            readTimeout = 15_000
            if (headersObj != null) {
                val keys = headersObj.keys()
                while (keys.hasNext()) {
                    val k = keys.next()
                    setRequestProperty(k, headersObj.getString(k))
                }
            }
            if (requiresByo) {
                val token = tokenStore.loadBearerToken()
                    ?: error("Missing hardware-wrapped BYO read-only Bearer token.")
                setRequestProperty("Authorization", "Bearer $token")
            }
        }

        val rawBody = try {
            val code = conn.responseCode
            require(code in 200..299) {
                "Social airlock HTTP pull rejected or redirected (status $code)."
            }
            conn.inputStream.use { input ->
                val out = ByteArrayOutputStream()
                val buf = ByteArray(8192)
                var total = 0
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    total += n
                    require(total <= maxBytes) {
                        "Social response exceeded max_response_bytes cap ($maxBytes B)."
                    }
                    out.write(buf, 0, n)
                }
                out.toString(Charsets.UTF_8.name())
            }
        } finally {
            conn.disconnect()
        }

        return client.ingestSocialDigestPrompt(channel = channel, rawBody = rawBody)
    }

    /**
     * Instant Panic Kill-Switch & Shred: deletes StrongBox/TEE BYO token alias and wipes
     * Rust grants, RAM tokens, and `SocialQuarantineStore`.
     */
    fun panicRevokeAndShred(client: SelfwareSubstrateClient): JSONObject {
        tokenStore.deleteToken()
        return client.panicWipeSocialAirlock()
    }
}
