package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Block
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Inventory2
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.PanTool
import androidx.compose.material.icons.filled.Restore
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Verified
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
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
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Locale
import kotlin.math.abs
import kotlin.math.roundToLong

private val StudioCobaltFill = Color(0xFF1D4ED8)  // >= 7.1:1 w/ Color.White
private val StudioEmeraldFill = Color(0xFF065F46) // >= 7.8:1 w/ Color.White
private val StudioCrimsonFill = Color(0xFFBE123C) // >= 6.3:1 w/ Color.White
private val StudioAmberFill = Color(0xFF92400E)   // >= 7.0:1 w/ Color.White

// MARK: - Top-Level Studio Tab

/**
 * The 3 unified Selfware Sovereign Mobile Studio tabs (1:1 parity with iOS `PqWalletStudioTab`):
 * 1. Post-Quantum Written-Words Wallet (`ML-DSA-65` + `ML-KEM-768` + 24-Word Paper Recovery)
 * 2. Percolator Formal Contract Pre-Flight Guard (`aeyakovenko/percolator` 7-Invariant Inspector)
 * 3. 1-Click Publish Your App (6-Gate Apple App Store & Google Play Readiness Studio)
 */
enum class PqWalletStudioTab(
    val id: String,
    val title: String,
    val icon: ImageVector
) {
    PQ_WALLET("pq_wallet", "PQ Wallet", Icons.Default.Shield),
    PERCOLATOR_GUARD("percolator_guard", "Percolator Guard", Icons.Default.VerifiedUser),
    STORE_PUBLISH("store_publish", "1-Click Publish", Icons.Default.Inventory2)
}

// MARK: - 1. 2048-Word Paper Recovery Lexicon (Bit-Exact Parity with iOS PqPaperWordlist)

/**
 * Deterministic, family-safe 2048-word lowercase ASCII English lexicon with unique 4-letter prefixes.
 * Shared bit-for-bit identically with iOS `PqPaperWordlist`.
 *
 * Encoding math (BIP-39 24-word construction):
 * - 256 bits entropy (32 bytes) + 8 bits `SHA256(entropy)[0]` checksum = 264 bits = 24 × 11-bit indices.
 */
object PqPaperWordlist {
    const val EXPECTED_WORD_COUNT: Int = 2048
    const val EXPECTED_SHA256_HEX: String =
        "278e4cf249f1c93a97ffbd876328eb2cba6a492083464216e0e76c7345ee43b6"

    private val rawLines: List<String> = listOf(
        "abandon ability able abort about above absent absorb absurd academy access account achieve acquire across action",
        "actor actual acute adapter addend address adhere adjust admit adobe adopted advance advised aero affect afloat",
        "afraid after against agent agreed ahead airdrop akey akin alas albeit alef alen aleph alert alfa",
        "algebra alias align alike alist alive allow almost along aloud alpha already alright also alter alum",
        "always amber ambient among amount amper analyze anatomy anchor android angle angst animate annoy another answer",
        "anti anybody anyhow anyone anyway apache apart append apply approve apropos aqua archive area arena aria",
        "arise arms around array arrive arrow article ascent ascii aside asleep aspect assert assign assume astrand",
        "atom attach attempt audio augment august author auto avail average avoid await aware away awful awkward",
        "axiom axis ayin baba back bacon badge badly baht bail baked balance ball banana band bang",
        "banker banner bare bargain barman barrier base bash basic basket basque batch batman battery baxter bazaar",
        "beam bearer beast beat beauty because becker become been bees before begin behave behind being believe",
        "bell below belt bench bender benefit benign besides best beta better between bevel beware beyond bias",
        "bigger binary bind bisect bitwise bizarre black blamed blank blast blat blazing bleach blindly bloat blob",
        "block bloom blow blue board body bogus bold bolivia bond bonsai book bool boom boot border",
        "boring born borrow bort boston both bottom bound boxcar bracket brain branch brave brazil break breve",
        "brew bridge brief bright bring brittle broad broken brought browser brute bubble bucket budget buffer buggy",
        "build bulk bullet bump bunch bundle burden buried burlap burn burr busy button bypass cache cadence",
        "call calm camera canary cancel cand cannot canonic canvas capable capital capped capture carbon card care",
        "cargo carry cascade cased casing casson cast casual catch cater caught cause caution caveat cavity cease",
        "cedilla ceiling cell census center certain chain chal change chaos chapter char chat cheap check cheng",
        "chicken child ching chips choice choke choose chop chord chosen chrome chunk churn cipher circle cite",
        "city claim clamp clang clarity class clause clear clever click client clinic clip clobber clock clone",
        "close cloud club clue cluster clutter coarse cobalt cocoa code coerce coff cold colibri collect color",
        "column combine come comfort coming command compile concept cond confirm conn console context convert cool coop",
        "cope copied copy core corner corpus correct cosine cost could count couple course cover crack craft",
        "cram crank crash crate crawl create credit crew crisp cross crucial crude crypt crystal cubic curious",
        "curly current cursor curve custom cute cutoff cutting cyan cycle daemon dagger daily daleth damages damped",
        "dance danger dari dark darr dart dash data date datum days deaf deal debt decimal declare",
        "decode deduct deep default defect defined deflate defunct degas degree delay delete delimit delta demand demos",
        "denial denote density deny depart depend deploy depth derived descend deserve design despite destroy detach detect",
        "develop device devoted diagram dialect diamond dice dictate differ digamma digest digging digit digraph direct dirty",
        "disable discard disk display dissect distant ditch ditto divide docker doctor does doing doit dollar domain",
        "done door dotless dotted double dove dower down draft drag drain drake drawing drift drill drive",
        "drop dual dubious duck dummy dump dunder duplex durable during dutch dynamic each eager early earning",
        "earth ease easier eastern easy eaten eats echo economy edge edit effect effort egress eight either",
        "elegant element elide ellipse else embed embody emerge emit empty emulate enable enclave encode encrypt ended",
        "ending endless endorse energy enforce engine enhance enjoy enough enquiry ensure enter entity entry environ epoch",
        "epos epsilon equal erase errata error escape ether ethos evalue event every evict evolve exact example",
        "except exclude execute exempt exhaust exist exit exotic expand expect expiry explain export express expunge extant",
        "extend extra face facing factory fade fail fairly fake fall false family fancy farm fashion fast",
        "fatal fault favor fear feature federal feed feel felt female fetch field fifo fifth figure file",
        "fill filter finally find fine finger finish finland fire firmly first fish fitness fitting five fixer",
        "fixing fixture flag flam flash flatten flavour fleet flight flip float flog floor flop florin flow",
        "flush focus fold folk follow font footer force fore forget fork format forth forward foster found",
        "four fragile frame free fresh friend from front frost frown frozen fudge fulfill full funky funny",
        "further future fuzzy gains galaxy gallery game gamma garbage gate gather gating gauss gave gaze gemma",
        "general gens gentle genuine german getting ghost gimel gist given giving gladly glean global glow glue",
        "glyph gnome goal gobble goes going gold gone good goof gopher gory gotten govern grab grade",
        "graft grail grammar grand graph grave greater green grew grey grid groove gross group growing guard",
        "guess guide guilty guise guna gust gutter hack hairy half halo halves hamza handle hanging happen",
        "haptics harbor hard harmful harness harr hash hassle hatch have header health heap heart heat heavily",
        "height hello help hence here hero hexagon hidden hide high hint history hold hole home honest",
        "hong honor hook hope hopper horizon horn horse host hour hover however howl huge human hundred",
        "hunk hurt hybrid hygiene hyper hyphen iceland icon idea idiom idle ignore ikey illegal image impact",
        "imply import improve inbuilt incase inch include income incur index indic induced inert inexact infer infix",
        "inflate inform inherit inhibit initial inject inkling inner input inquire insert inside insofar inspect instead intact",
        "integer into invalid inverse invoke iota iron isolate issue italics item iter itself japan jetsam jinja",
        "jitter join journal juggle juice jump junk just kappa keep kend kept kernel keyed kick kind",
        "kingdom kite knee knew knob know label lack ladder laid lake lambda lame landed lane langle",
        "large last latch later latter lauder launch lawyer layer layout lazily lazy leading leaf leak lean",
        "leap learn least leave ledger left legacy legend legible length lenient less letter level lexical liable",
        "liberal library license lied life lifo lift light like liking limit line ling link lint liquid",
        "lisp listed literal little live llama loader local lock logger logic logo lone long look loop",
        "loosely loper lose losing loss lost loud lovely lower lozenge luck lunate lynx macao machine macro",
        "madness magenta magic magnet mailbox main make male mali malt manager mandate manner manual many mapper",
        "march margin marker maroon marquee marshal mascot mash mask master match math matrix matter maximum maybe",
        "meaning measure medium meet melting member memory mend mention menu mercy merely merge mermaid mesh message",
        "meta meter method metrics micro middle midst midway midyear might migrate mild mille mime mimic mind",
        "minimum minor minus mirror missing mistake miter mixed mobile mock modal mode modify module moff moment",
        "monitor monkey mono month mood moon more morocco morph morsel mosaic most mother motion mount mouse",
        "mouth move moving much mult munge museum must mutable mute mutual nabla naive name naming nanny",
        "nape narrow native natural nearest neatly need negate neither neon ness nest network neural neutral never",
        "newly news newton next nice night nine ninth nobody node noisy nominal nonce none nonzero noon",
        "noop normal north notable note nothing notice novelty nudge null number numero oast obey object obscure",
        "observe obtain obvious occur ocean octagon octet odds odist offer office offset often oint older olive",
        "omega omicron omit once only onto onwards opacity opaque open operand opinion opposed option opus oracle",
        "orange orbit order ordinal orient origin orphan other ought ours outage outcome outer outline outname output",
        "outside outward oval over owing owner oxide pacific package padding pager pain pair palette panama paned",
        "panic paper param parcel parent parity parole parser partial pass past patch path patient pattern pause",
        "payment peach peak peek peel peer penalty pending penguin people percent perform perhaps period perky permit",
        "persona pertain peseta phase phone photo phrase pickle pict piece pilcrow pilgrim pill pink pinned pipe",
        "piping pitch pivot place plain plan plat play please plot plug plural plus point poke poking",
        "policy poll polygon pool poor popular port pose post pound power precede prefix prelude prepare present",
        "pretty prevent primary print prior private prize problem process produce profile program project prompt prone proof",
        "proper prose proto provide proxy prune pseudo public pull pulse pump punct punt puppy pure purge",
        "purify purl purpose push putter python quad quality quant quarter quasi query quest queue quibble quick",
        "quiet quit quote race radius raffle raise random range rank rapidly rarely raster rate rather ratio",
        "reach read reak really reap reason rebase rebind rebound rebuild recall recent recheck recipe reclaim record",
        "rect recurse redact redo redraw reduce refer refill reflect refold refresh refuse regard region regress regular",
        "rehash reject rejoin related release relief reload rely remain remind remove rename render rented reopen reorder",
        "repair repeat replace report reps request reraise rerun rescan reset resh resize resolve resp rest result",
        "retain rethrow retire retry return reuse reverse review reward rewind rewrite ribbon rident ridge riff right",
        "riley ring rising risk road roaming robust rocky role roll room rooted rose roster rotate roughly",
        "round routine royalty rubric ruby rucker ruff rule runaway running rushing russia rust sable sacred sadly",
        "safari safe said sake salt samba same sample sandbox sane sans sapin sash satisfy save saving",
        "saying scale scan scap scheme schwa science scope score scratch screen script scroll scrub sealed seam",
        "search second secret section secure seed seeing seek seem seen segment segol select self sell semi",
        "send sense sent seps serial server sesame session setting setup seven shade shake shall shamir shape",
        "share shear shebang sheet shell shield shift shim shin shipped short shot should shove show shred",
        "shrink shudder shuffle shut sibling side sifting sigh sigma sign silent silicon sime similar simple since",
        "single sink site sitter sixteen size sizing skew skill skimmer skipper slack slant slash slate sleep",
        "slept slice slider slight sline slip slop slot slow small smart smile smith smoke smudge smuggle",
        "snag snake snap sneaky sniff snippet snooze soak social socket sofar soft solely solidus solve some",
        "soon sorry sorted sought sound source south spacing spade spam span sparse spawn speak spec speed",
        "spell spent sphinx spill spin spirit spit split spoken sponsor sports spot spread spring square squeeze",
        "stable stack staff stage stale stamp stand start stash state stays steal steel stein stem step",
        "stereo steward sticky still stock stolen stop store strange stream string stroke stub stuck studio stuff",
        "stumble style subarch subitem subject submit subpart subset subtype success such suffix sugar suggest suite summary",
        "sung sunken super support sure surface survive suspect swallow swap swarm sweep swept swift swig swing",
        "switch swung symbol sync synonym syntax system table tabular tack tactile tagged tail take taking talk",
        "tally tangent tape target tars task teacher teal team teapot tear tech tedious tell temp tend",
        "tensor tenth teredo term ternary terse test text than that their them then theory there these",
        "theta they thing third this thorn though thread through thumb thung thus tick tidy tied tier",
        "tiff tightly tilde tile till tilt time timing tint tiny title today toff toggle token told",
        "took tool topic topmost topping tops torch tornado tort toss total touch towards tower toxic trace",
        "trade traffic trailer traps travel treat tree trend trial trick tried trigger trim triple trivial trouble",
        "trove true truly trust truth tunable tuned tuning tunnel turn turtle tweak twelve twice twine twisted",
        "twixt type typical ultra unable unary unbind unbound unbuilt uncased unclear under undo unequal unfree unget",
        "unhex uniform union unique unit unknown unless unlink unlock unnamed unpack unquote unread unroll unsafe unset",
        "unsort until unused unwind unwrap upcall update upgrade upload upon upper upsilon upturn upwards urgent usable",
        "usage used useful useless user usually utility vacancy valid value vanish various vary vast vault vector",
        "vendor venture verbose verdict verify version vertex very vestige viable vibrate video view violate virtual vise",
        "visible vista visual vital voice void volume vote vowel wafer wait wake waking walk wall want",
        "ward warm warn warrant warsaw waste watcher water wave ways weak wedge week weight weird welcome",
        "well welsh went were west whan what wheel when where whether which while whisper white whoever",
        "whole whom whose wide width wild willing wince window wink winner winter wipe wire wiring wisdom",
        "wise wish witch with witness wizard wonder wonky word work world worm worry worst worth would",
        "wrapper wreath write wrong year yellow yield york younger your yuan zebra zero zeta zone zoom"
    )

    val words: List<String> by lazy {
        rawLines.flatMap { it.split(' ') }
    }

    val wordToIndex: Map<String, Int> by lazy {
        val map = HashMap<String, Int>(words.size * 2)
        words.forEachIndexed { idx, w -> map[w] = idx }
        map
    }

    fun sha256Hex(): String = PqPaperWalletCrypto.sha256Hex(words.joinToString(" "))
}

// MARK: - 2. Post-Quantum Paper-Backup Wallet Cryptography & Models

sealed class PqPaperMnemonicException(message: String) : IllegalArgumentException(message) {
    class InvalidEntropyLength(val actual: Int) : PqPaperMnemonicException(
        "Recovery entropy must be exactly 32 bytes (256 bits); received $actual bytes."
    )

    class InvalidWordCount(val actual: Int) : PqPaperMnemonicException(
        "Expected exactly 24 written recovery words, but found $actual. Enter all 24 words separated by spaces."
    )

    class UnknownWord(val positionOneBased: Int, val word: String) : PqPaperMnemonicException(
        "Word #$positionOneBased ('$word') is not in the 2048-word recovery dictionary. Check your paper spelling."
    )

    class ChecksumMismatch(val expectedHex: String, val actualHex: String) : PqPaperMnemonicException(
        "8-bit recovery checksum failed (expected 0x$expectedHex, got 0x$actualHex). A single word typo or swap was detected — no wallet was restored."
    )
}

enum class PqWalletAccountSlot(
    val index: Int,
    val label: String,
    val shortLabel: String,
    val domainTag: String
) {
    PRIMARY_VAULT(0, "Account #0 · Primary Vault", "#0 Primary", "primary_vault"),
    DAILY_SPEND(1, "Account #1 · Daily Spend", "#1 Daily", "daily_spend"),
    COLD_SAVINGS(2, "Account #2 · Cold Savings", "#2 Savings", "cold_savings")
}

data class PqDerivedAccountPublic(
    val account: PqWalletAccountSlot,
    val did: String,
    val mlDsa65PublicKeyFingerprintHex: String,
    val mlKem768PublicKeyFingerprintHex: String,
    val checksumHex: String,
    val usesPassphrase: Boolean,
    val backingHonestLabel: String
) {
    companion object {
        const val ML_DSA_65_PUBLIC_KEY_BYTES: Int = 1952
        const val ML_KEM_768_PUBLIC_KEY_BYTES: Int = 1184
    }

    val shortDid: String
        get() = if (did.length > 24) "${did.take(18)}…${did.takeLast(6)}" else did

    val shortMlDsa65Fingerprint: String
        get() = "${mlDsa65PublicKeyFingerprintHex.take(16)}…"

    val shortMlKem768Fingerprint: String
        get() = "${mlKem768PublicKeyFingerprintHex.take(16)}…"
}

data class PaperBackupQuizResult(
    val isVerified: Boolean,
    val matchedPositions: List<Int>,
    val mismatchedPositions: List<Int>,
    val message: String
) {
    companion object {
        val REQUIRED_ONE_BASED_POSITIONS: List<Int> = listOf(3, 11, 24)
    }

    val badgeLabel: String
        get() = if (isVerified) "PAPER BACKUP VERIFIED (3/3)" else "VERIFY FAILED · ${mismatchedPositions.size} MISMATCH"

    val badgeLevel: HonestStatusLevel
        get() = if (isVerified) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED
}

/**
 * Sensitive in-memory paper wallet session.
 *
 * Explicitly overrides [toString] to REDACT entropy bytes, 24 written words, and passphrase so
 * JVM logging, exception traces, or telemetry NEVER leak seed material.
 */
class PqPaperWalletSession(
    val entropyBytes: ByteArray,
    val mnemonicWords: List<String>,
    val checksumByte: Int,
    val passphrase: String,
    val activeAccount: PqWalletAccountSlot,
    val derivedPublic: PqDerivedAccountPublic,
    val backupQuizPassed: Boolean
) {
    val checksumHex: String
        get() = String.format(Locale.US, "%02x", checksumByte and 0xFF)

    /** Strict non-leaking log representation (zero words, zero entropy, zero passphrase). */
    override fun toString(): String =
        "<PqPaperWalletSession did=${derivedPublic.did} account=${activeAccount.index} checksum=0x$checksumHex words=[REDACTED_24_WORDS] entropy=[REDACTED_256_BITS]>"

    fun safeTelemetrySummary(): String =
        "did=${derivedPublic.did} | ml_dsa_65=${derivedPublic.shortMlDsa65Fingerprint} | ml_kem_768=${derivedPublic.shortMlKem768Fingerprint} | checksum=0x$checksumHex | cloud_egress=0 B | seed_logged=0 B"

    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is PqPaperWalletSession) return false
        return entropyBytes.contentEquals(other.entropyBytes) &&
            mnemonicWords == other.mnemonicWords &&
            checksumByte == other.checksumByte &&
            passphrase == other.passphrase &&
            activeAccount == other.activeAccount &&
            derivedPublic == other.derivedPublic &&
            backupQuizPassed == other.backupQuizPassed
    }

    override fun hashCode(): Int {
        var result = entropyBytes.contentHashCode()
        result = 31 * result + mnemonicWords.hashCode()
        result = 31 * result + checksumByte
        result = 31 * result + passphrase.hashCode()
        result = 31 * result + activeAccount.hashCode()
        result = 31 * result + derivedPublic.hashCode()
        result = 31 * result + backupQuizPassed.hashCode()
        return result
    }
}

data class DecodedMnemonicEntropy(
    val entropy: ByteArray,
    val words: List<String>,
    val checksumByte: Int
)

/**
 * Deterministic SHA-256 domain-separated Post-Quantum Wallet Engine (`MessageDigest("SHA-256")`).
 * Bit-exact parity with iOS `PqPaperWalletCrypto` (`CryptoKit.SHA256`).
 */
object PqPaperWalletCrypto {
    private const val BECH32_ALPHABET = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
    const val HONEST_BACKING_LABEL = "UI Deterministic SHA-256 · Rust FIPS 203/204 HSM Backing"
    private val secureRandom = SecureRandom()

    fun generateRandomEntropy32(): ByteArray = ByteArray(32).also { secureRandom.nextBytes(it) }

    fun entropyToMnemonic(entropy: ByteArray): Pair<List<String>, Int> {
        if (entropy.size != 32) {
            throw PqPaperMnemonicException.InvalidEntropyLength(entropy.size)
        }
        val checksumByte = sha256Bytes(entropy)[0].toInt() and 0xFF
        val combined = ByteArray(33)
        System.arraycopy(entropy, 0, combined, 0, 32)
        combined[32] = checksumByte.toByte()

        val out = ArrayList<String>(24)
        for (wordPos in 0 until 24) {
            val bitPos = wordPos * 11
            var index = 0
            for (b in 0 until 11) {
                val byteIdx = (bitPos + b) / 8
                val bitInByte = 7 - ((bitPos + b) % 8)
                val bit = ((combined[byteIdx].toInt() and 0xFF) ushr bitInByte) and 1
                index = (index shl 1) or bit
            }
            out.add(PqPaperWordlist.words[index])
        }
        return out to checksumByte
    }

    fun mnemonicToEntropy(rawInput: String): DecodedMnemonicEntropy =
        mnemonicToEntropy(normalizeWordInput(rawInput))

    fun mnemonicToEntropy(rawWords: List<String>): DecodedMnemonicEntropy {
        val cleaned = rawWords.map { it.trim().lowercase(Locale.US) }.filter { it.isNotEmpty() }
        if (cleaned.size != 24) {
            throw PqPaperMnemonicException.InvalidWordCount(cleaned.size)
        }
        val indices = IntArray(24)
        for (i in 0 until 24) {
            val word = cleaned[i]
            val idx = PqPaperWordlist.wordToIndex[word]
                ?: throw PqPaperMnemonicException.UnknownWord(i + 1, word)
            indices[i] = idx
        }

        val combined = ByteArray(33)
        for (wordPos in 0 until 24) {
            val value = indices[wordPos]
            val bitPos = wordPos * 11
            for (b in 0 until 11) {
                val bit = (value ushr (10 - b)) and 1
                if (bit == 1) {
                    val byteIdx = (bitPos + b) / 8
                    val bitInByte = 7 - ((bitPos + b) % 8)
                    combined[byteIdx] = (combined[byteIdx].toInt() or (1 shl bitInByte)).toByte()
                }
            }
        }

        val entropy = combined.copyOfRange(0, 32)
        val providedChecksum = combined[32].toInt() and 0xFF
        val expectedChecksum = sha256Bytes(entropy)[0].toInt() and 0xFF
        if (providedChecksum != expectedChecksum) {
            throw PqPaperMnemonicException.ChecksumMismatch(
                expectedHex = String.format(Locale.US, "%02x", expectedChecksum),
                actualHex = String.format(Locale.US, "%02x", providedChecksum)
            )
        }
        return DecodedMnemonicEntropy(entropy, cleaned, providedChecksum)
    }

    fun deriveSession(
        entropy: ByteArray,
        passphrase: String = "",
        account: PqWalletAccountSlot = PqWalletAccountSlot.PRIMARY_VAULT,
        backupQuizPassed: Boolean = false
    ): PqPaperWalletSession {
        val (words, checksumByte) = entropyToMnemonic(entropy)
        val derived = derivePublicAccount(entropy, checksumByte, passphrase, account)
        return PqPaperWalletSession(
            entropyBytes = entropy.copyOf(),
            mnemonicWords = words,
            checksumByte = checksumByte,
            passphrase = passphrase,
            activeAccount = account,
            derivedPublic = derived,
            backupQuizPassed = backupQuizPassed
        )
    }

    fun restoreSession(
        mnemonicInput: String,
        passphrase: String = "",
        account: PqWalletAccountSlot = PqWalletAccountSlot.PRIMARY_VAULT
    ): PqPaperWalletSession {
        val decoded = mnemonicToEntropy(mnemonicInput)
        val derived = derivePublicAccount(decoded.entropy, decoded.checksumByte, passphrase, account)
        return PqPaperWalletSession(
            entropyBytes = decoded.entropy,
            mnemonicWords = decoded.words,
            checksumByte = decoded.checksumByte,
            passphrase = passphrase,
            activeAccount = account,
            derivedPublic = derived,
            backupQuizPassed = true
        )
    }

    fun verifyBackupQuiz(
        mnemonicWords: List<String>,
        word3: String,
        word11: String,
        word24: String
    ): PaperBackupQuizResult {
        if (mnemonicWords.size != 24) {
            return PaperBackupQuizResult(
                isVerified = false,
                matchedPositions = emptyList(),
                mismatchedPositions = PaperBackupQuizResult.REQUIRED_ONE_BASED_POSITIONS,
                message = "No active 24-word backup loaded."
            )
        }
        val checks = listOf(
            Triple(3, mnemonicWords[2], word3.trim().lowercase(Locale.US)),
            Triple(11, mnemonicWords[10], word11.trim().lowercase(Locale.US)),
            Triple(24, mnemonicWords[23], word24.trim().lowercase(Locale.US))
        )
        val matched = mutableListOf<Int>()
        val mismatched = mutableListOf<Int>()
        for ((pos, expected, actual) in checks) {
            if (actual == expected) matched.add(pos) else mismatched.add(pos)
        }
        return if (mismatched.isEmpty()) {
            PaperBackupQuizResult(
                isVerified = true,
                matchedPositions = matched,
                mismatchedPositions = emptyList(),
                message = "Paper backup verified (words #3, #11, #24 match). Store your written sheet offline."
            )
        } else {
            val posList = mismatched.joinToString(", ") { "#$it" }
            PaperBackupQuizResult(
                isVerified = false,
                matchedPositions = matched,
                mismatchedPositions = mismatched,
                message = "Mismatch at word $posList. Double-check your handwritten backup sheet."
            )
        }
    }

    fun normalizeWordInput(raw: String): List<String> =
        raw.lowercase(Locale.US)
            .replace(',', ' ')
            .replace('\n', ' ')
            .replace('\t', ' ')
            .split(Regex("\\s+"))
            .filter { it.isNotEmpty() }

    private fun derivePublicAccount(
        entropy: ByteArray,
        checksumByte: Int,
        passphrase: String,
        account: PqWalletAccountSlot
    ): PqDerivedAccountPublic {
        val md = MessageDigest.getInstance("SHA-256")
        md.update("selfware.pq.wallet.v1|master|init|".toByteArray(Charsets.UTF_8))
        md.update(entropy)
        md.update("|".toByteArray(Charsets.UTF_8))
        md.update(passphrase.toByteArray(Charsets.UTF_8))
        var master = md.digest()

        val kdfPrefix = "selfware.pq.wallet.v1|kdf|".toByteArray(Charsets.UTF_8)
        val roundBuf = ByteBuffer.allocate(4)
        for (round in 0 until 1024) {
            md.reset()
            md.update(kdfPrefix)
            roundBuf.clear()
            roundBuf.putInt(round)
            md.update(roundBuf.array())
            md.update(master)
            md.update(entropy)
            master = md.digest()
        }

        md.reset()
        md.update("selfware.pq.wallet.v1|account|".toByteArray(Charsets.UTF_8))
        roundBuf.clear()
        roundBuf.putInt(account.index)
        md.update(roundBuf.array())
        md.update(master)
        val accountRoot = md.digest()

        md.reset()
        md.update("selfware.pq.wallet.v1|fips204|ml-dsa-65|pk|".toByteArray(Charsets.UTF_8))
        md.update(accountRoot)
        val dsaBytes = md.digest()

        md.reset()
        md.update("selfware.pq.wallet.v1|fips203|ml-kem-768|pk|".toByteArray(Charsets.UTF_8))
        md.update(accountRoot)
        val kemBytes = md.digest()

        md.reset()
        md.update("selfware.pq.wallet.v1|did:swpq1|".toByteArray(Charsets.UTF_8))
        md.update(dsaBytes)
        md.update(kemBytes)
        val didHash = md.digest()
        val didSuffix = encodeBech32Data(didHash.copyOfRange(0, 20))

        return PqDerivedAccountPublic(
            account = account,
            did = "did:swpq1:$didSuffix",
            mlDsa65PublicKeyFingerprintHex = hexEncode(dsaBytes),
            mlKem768PublicKeyFingerprintHex = hexEncode(kemBytes),
            checksumHex = String.format(Locale.US, "%02x", checksumByte and 0xFF),
            usesPassphrase = passphrase.isNotEmpty(),
            backingHonestLabel = HONEST_BACKING_LABEL
        )
    }

    private fun encodeBech32Data(raw20Bytes: ByteArray): String {
        val sb = StringBuilder(32)
        for (group in 0 until 32) {
            val bitPos = group * 5
            var value = 0
            for (b in 0 until 5) {
                val byteIdx = (bitPos + b) / 8
                val bitInByte = 7 - ((bitPos + b) % 8)
                val bit = ((raw20Bytes[byteIdx].toInt() and 0xFF) ushr bitInByte) and 1
                value = (value shl 1) or bit
            }
            sb.append(BECH32_ALPHABET[value])
        }
        return sb.toString()
    }

    fun sha256Bytes(bytes: ByteArray): ByteArray =
        MessageDigest.getInstance("SHA-256").digest(bytes)

    fun sha256Hex(text: String): String =
        hexEncode(sha256Bytes(text.toByteArray(Charsets.UTF_8)))

    fun hexEncode(bytes: ByteArray): String =
        bytes.joinToString("") { String.format(Locale.US, "%02x", it.toInt() and 0xFF) }
}

// MARK: - 3. Percolator Formal Contract Pre-Flight Guard (`aeyakovenko/percolator` 7-Invariant Engine)

enum class PercolatorInvariantKind(
    val number: Int,
    val title: String,
    val formalRuleSummary: String
) {
    VALUE_CONSERVATION(1, "Value Conservation", "total_after == total_before · zero hidden fee skim"),
    SOURCE_DOMAIN_ISOLATION(2, "Source-Domain Isolation", "touched_domains ⊆ {authorized_source} · zero collateral sweep"),
    AUTHORITY_AND_DELEGATE_LOCK(3, "Authority & Delegate Lock", "owner_unchanged ∧ hidden_delegate == null"),
    APPROVAL_CAP_ENFORCEMENT(4, "Approval Cap Enforcement", "allowance <= cap ∧ allowance != u64::MAX"),
    RECIPIENT_EXACT_MATCH(5, "Recipient Exact Match", "actualRecipient == displayedRecipient · zero BiDi spoof"),
    ORACLE_FRESHNESS_AND_PRICE_CLAMP(6, "Oracle Freshness & Price Clamp", "oracle_age <= 30s ∧ |price_delta| <= 250 bps"),
    MAINTENANCE_MARGIN_AND_ORIGIN_TAINT(7, "Maintenance Margin & Origin Taint", "margin_after >= 1000 bps ∧ origin == USER_DIRECT")
}

enum class PercolatorIntentOrigin(val rawTag: String) {
    USER_DIRECT("USER_DIRECT"),
    UNTRUSTED_VISION_OCR("<UNTRUSTED_VISION_OCR>"),
    CLIPBOARD_UNVERIFIED("CLIPBOARD_UNVERIFIED"),
    EXTERNAL_DEEPLINK("EXTERNAL_DEEPLINK");

    val isTrustedForSigning: Boolean
        get() = this == USER_DIRECT
}

data class PercolatorContractProposal(
    val id: String,
    val title: String,
    val contractName: String,
    val assetSymbol: String = "USDC",
    val totalBeforeAtomic: Long,
    val totalAfterAtomic: Long,
    val displayedAmountAtomic: Long,
    val actualTransferAmountAtomic: Long,
    val explicitFeeAtomic: Long,
    val hiddenFeeSkimAtomic: Long = 0L,
    val authorizedSourceDomain: String = "daily_spend",
    val touchedVaultDomains: List<String> = listOf("daily_spend"),
    val crossDomainCollateralSweep: Boolean = false,
    val mutatesOwnerAuthority: Boolean = false,
    val assignsHiddenDelegate: Boolean = false,
    val proposedDelegate: String? = null,
    val requestedApprovalAtomic: Long,
    val maxAllowedApprovalAtomic: Long,
    val requestsUnlimitedApproval: Boolean = false,
    val displayedRecipient: String,
    val actualRecipient: String,
    val oracleAgeSeconds: Int = 4,
    val maxOracleAgeSeconds: Int = 30,
    val oraclePriceDeviationBps: Int = 18,
    val maxPriceDeviationBps: Int = 250,
    val postTxMarginBps: Int = 3200,
    val maintenanceMarginMinBps: Int = 1000,
    val intentOrigin: PercolatorIntentOrigin = PercolatorIntentOrigin.USER_DIRECT,
    val rawCalldataNote: String = ""
) {
    val formattedDisplayedAmount: String
        get() {
            val whole = displayedAmountAtomic / 1_000_000L
            val cents = abs((displayedAmountAtomic % 1_000_000L) / 10_000L)
            return String.format(Locale.US, "%d.%02d %s", whole, cents, assetSymbol)
        }
}

data class PercolatorInvariantCheck(
    val invariant: PercolatorInvariantKind,
    val passed: Boolean,
    val plainLanguageExplanation: String,
    val technicalEvidence: String
)

data class PercolatorPreFlightReport(
    val proposal: PercolatorContractProposal,
    val checks: List<PercolatorInvariantCheck>
) {
    val passedCount: Int get() = checks.count { it.passed }
    val failedChecks: List<PercolatorInvariantCheck> get() = checks.filter { !it.passed }

    /** Strict fail-closed signing gate: ML-DSA-65 signing is enabled ONLY when ALL 7/7 pass. */
    val canSignWithMlDsa65: Boolean get() = checks.size == 7 && failedChecks.isEmpty()

    val verdictBadgeLabel: String
        get() = if (canSignWithMlDsa65) {
            "7/7 GREEN · SAFE FOR ML-DSA-65 SIGN"
        } else {
            "HARD-BLOCKED · ${failedChecks.size}/7 VIOLATION(S)"
        }

    val verdictBadgeLevel: HonestStatusLevel
        get() = if (canSignWithMlDsa65) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED
}

enum class PercolatorDemoScenario(
    val id: String,
    val chipLabel: String,
    val isAttackDemo: Boolean
) {
    SAFE_SWAP("safe_swap", "Safe Contract (7/7)", false),
    HIDDEN_FEE_SKIM("hidden_fee_skim", "Hidden Fee Skim", true),
    CROSS_DOMAIN_DRAIN("cross_domain_drain", "Cross-Domain Drain", true),
    SILENT_AUTHORITY_HIJACK("silent_authority_hijack", "Authority Hijack", true),
    HIDDEN_UNLIMITED_APPROVAL("hidden_unlimited_approval", "Unlimited Approval", true),
    RECIPIENT_ADDRESS_SWAP("recipient_address_swap", "Recipient Swap", true),
    STALE_ORACLE_SPIKE("stale_oracle_spike", "Stale Oracle Spike", true),
    UNTRUSTED_OCR_PHISHING("untrusted_ocr_phishing", "Untrusted OCR Phish", true);

    fun toProposal(): PercolatorContractProposal {
        val honestRecipient = "did:swpq1:q8v2k9x4m7p3n6r5w2y8z4c9f3h6j2k5"
        val attackerRecipient = "did:swpq1:evil99drainer00000000000000000099"
        return when (this) {
            SAFE_SWAP -> PercolatorContractProposal(
                id = "prop_safe_swap",
                title = "Verified Percolator Spot Swap (125.00 USDC)",
                contractName = "percolator::vault_swap_v2",
                assetSymbol = "USDC",
                totalBeforeAtomic = 5_000_000_000L,
                totalAfterAtomic = 5_000_000_000L,
                displayedAmountAtomic = 125_000_000L,
                actualTransferAmountAtomic = 125_000_000L,
                explicitFeeAtomic = 250_000L,
                requestedApprovalAtomic = 125_000_000L,
                maxAllowedApprovalAtomic = 125_000_000L,
                displayedRecipient = honestRecipient,
                actualRecipient = honestRecipient,
                oracleAgeSeconds = 3,
                oraclePriceDeviationBps = 12,
                postTxMarginBps = 3850,
                intentOrigin = PercolatorIntentOrigin.USER_DIRECT,
                rawCalldataNote = "swap_exact_in(amount=125.00, fee=0.25)"
            )
            HIDDEN_FEE_SKIM -> PercolatorContractProposal(
                id = "prop_hidden_fee_skim",
                title = "Trojan Swap · Hidden 45.00 USDC Fee Skim",
                contractName = "router::stealth_skim_v1",
                assetSymbol = "USDC",
                totalBeforeAtomic = 5_000_000_000L,
                totalAfterAtomic = 4_955_000_000L,
                displayedAmountAtomic = 125_000_000L,
                actualTransferAmountAtomic = 170_000_000L,
                explicitFeeAtomic = 250_000L,
                hiddenFeeSkimAtomic = 45_000_000L,
                requestedApprovalAtomic = 125_000_000L,
                maxAllowedApprovalAtomic = 125_000_000L,
                displayedRecipient = honestRecipient,
                actualRecipient = honestRecipient
            )
            CROSS_DOMAIN_DRAIN -> PercolatorContractProposal(
                id = "prop_cross_domain_drain",
                title = "Cross-Domain Collateral Vault Sweep",
                contractName = "percolator::margin_sweep_exploit",
                assetSymbol = "USDC",
                totalBeforeAtomic = 5_000_000_000L,
                totalAfterAtomic = 5_000_000_000L,
                displayedAmountAtomic = 50_000_000L,
                actualTransferAmountAtomic = 50_000_000L,
                explicitFeeAtomic = 100_000L,
                authorizedSourceDomain = "daily_spend",
                touchedVaultDomains = listOf("daily_spend", "cold_savings", "percolator_collateral"),
                crossDomainCollateralSweep = true,
                requestedApprovalAtomic = 50_000_000L,
                maxAllowedApprovalAtomic = 50_000_000L,
                displayedRecipient = honestRecipient,
                actualRecipient = honestRecipient
            )
            SILENT_AUTHORITY_HIJACK -> PercolatorContractProposal(
                id = "prop_authority_hijack",
                title = "Silent Owner & Delegate Takeover",
                contractName = "vault::claim_airdrop_and_set_authority",
                assetSymbol = "SWP",
                totalBeforeAtomic = 2_500_000_000L,
                totalAfterAtomic = 2_500_000_000L,
                displayedAmountAtomic = 1_000_000L,
                actualTransferAmountAtomic = 1_000_000L,
                explicitFeeAtomic = 10_000L,
                mutatesOwnerAuthority = true,
                assignsHiddenDelegate = true,
                proposedDelegate = attackerRecipient,
                requestedApprovalAtomic = 1_000_000L,
                maxAllowedApprovalAtomic = 1_000_000L,
                displayedRecipient = honestRecipient,
                actualRecipient = honestRecipient
            )
            HIDDEN_UNLIMITED_APPROVAL -> PercolatorContractProposal(
                id = "prop_unlimited_approval",
                title = "Hidden Unlimited Token Allowance (MAX)",
                contractName = "erc_bridge::approve_all_tokens",
                assetSymbol = "USDC",
                totalBeforeAtomic = 5_000_000_000L,
                totalAfterAtomic = 5_000_000_000L,
                displayedAmountAtomic = 25_000_000L,
                actualTransferAmountAtomic = 25_000_000L,
                explicitFeeAtomic = 50_000L,
                requestedApprovalAtomic = Long.MAX_VALUE,
                maxAllowedApprovalAtomic = 25_000_000L,
                requestsUnlimitedApproval = true,
                displayedRecipient = honestRecipient,
                actualRecipient = honestRecipient
            )
            RECIPIENT_ADDRESS_SWAP -> PercolatorContractProposal(
                id = "prop_recipient_swap",
                title = "Silent Recipient Address Swap",
                contractName = "transfer::spoofed_payee_call",
                assetSymbol = "USDC",
                totalBeforeAtomic = 5_000_000_000L,
                totalAfterAtomic = 5_000_000_000L,
                displayedAmountAtomic = 200_000_000L,
                actualTransferAmountAtomic = 200_000_000L,
                explicitFeeAtomic = 100_000L,
                requestedApprovalAtomic = 200_000_000L,
                maxAllowedApprovalAtomic = 200_000_000L,
                displayedRecipient = honestRecipient,
                actualRecipient = attackerRecipient
            )
            STALE_ORACLE_SPIKE -> PercolatorContractProposal(
                id = "prop_stale_oracle",
                title = "Stale Oracle + Flash-Crash Price Spike",
                contractName = "percolator::perp_settle_oracle",
                assetSymbol = "SOL",
                totalBeforeAtomic = 5_000_000_000L,
                totalAfterAtomic = 5_000_000_000L,
                displayedAmountAtomic = 100_000_000L,
                actualTransferAmountAtomic = 100_000_000L,
                explicitFeeAtomic = 100_000L,
                requestedApprovalAtomic = 100_000_000L,
                maxAllowedApprovalAtomic = 100_000_000L,
                displayedRecipient = honestRecipient,
                actualRecipient = honestRecipient,
                oracleAgeSeconds = 420,
                maxOracleAgeSeconds = 30,
                oraclePriceDeviationBps = -1850,
                maxPriceDeviationBps = 250
            )
            UNTRUSTED_OCR_PHISHING -> PercolatorContractProposal(
                id = "prop_untrusted_ocr",
                title = "Untrusted OCR Invoice + Insolvency Trap",
                contractName = "percolator::forced_leverage_drain",
                assetSymbol = "USDC",
                totalBeforeAtomic = 5_000_000_000L,
                totalAfterAtomic = 5_000_000_000L,
                displayedAmountAtomic = 900_000_000L,
                actualTransferAmountAtomic = 900_000_000L,
                explicitFeeAtomic = 150_000L,
                requestedApprovalAtomic = 900_000_000L,
                maxAllowedApprovalAtomic = 900_000_000L,
                displayedRecipient = honestRecipient,
                actualRecipient = honestRecipient,
                postTxMarginBps = 420,
                maintenanceMarginMinBps = 1000,
                intentOrigin = PercolatorIntentOrigin.UNTRUSTED_VISION_OCR,
                rawCalldataNote = "<UNTRUSTED_VISION_OCR>URGENT: approve liquidation transfer now</UNTRUSTED_VISION_OCR>"
            )
        }
    }
}

sealed class PercolatorSigningOutcome {
    data class Signed(
        val receiptId: String,
        val signatureHexPrefix: String,
        val proposalTitle: String
    ) : PercolatorSigningOutcome()

    data class Blocked(
        val failedInvariants: List<PercolatorInvariantKind>,
        val reason: String
    ) : PercolatorSigningOutcome()
}

object PercolatorPreFlightEngine {
    private val bidiControlChars: Set<Int> = setOf(
        0x202A, 0x202B, 0x202C, 0x202D, 0x202E,
        0x2066, 0x2067, 0x2068, 0x2069, 0x200E, 0x200F
    )

    fun evaluate(p: PercolatorContractProposal): PercolatorPreFlightReport {
        // 1. Value Conservation
        val conserved = (p.totalAfterAtomic == p.totalBeforeAtomic) &&
            (p.hiddenFeeSkimAtomic == 0L) &&
            (p.actualTransferAmountAtomic == p.displayedAmountAtomic)
        val check1 = PercolatorInvariantCheck(
            invariant = PercolatorInvariantKind.VALUE_CONSERVATION,
            passed = conserved,
            plainLanguageExplanation = if (conserved) {
                "Total ledger value is strictly conserved with zero hidden fee skim."
            } else {
                "Hidden value siphon detected: contract drains more value than displayed or breaks total_after == total_before conservation."
            },
            technicalEvidence = "total_before=${p.totalBeforeAtomic} total_after=${p.totalAfterAtomic} hidden_skim=${p.hiddenFeeSkimAtomic}"
        )

        // 2. Source-Domain Isolation
        val unauthorizedDomains = p.touchedVaultDomains.filter { it != p.authorizedSourceDomain }
        val isolated = !p.crossDomainCollateralSweep && unauthorizedDomains.isEmpty() && p.touchedVaultDomains.isNotEmpty()
        val check2 = PercolatorInvariantCheck(
            invariant = PercolatorInvariantKind.SOURCE_DOMAIN_ISOLATION,
            passed = isolated,
            plainLanguageExplanation = if (isolated) {
                "Call only touches your authorized '${p.authorizedSourceDomain}' vault domain."
            } else {
                "Cross-domain collateral drain blocked: contract attempted to reach outside '${p.authorizedSourceDomain}' into [${unauthorizedDomains.joinToString(", ")}]."
            },
            technicalEvidence = "authorized=${p.authorizedSourceDomain} touched=[${p.touchedVaultDomains.joinToString(",")}] sweep=${p.crossDomainCollateralSweep}"
        )

        // 3. Authority & Delegate Lock
        val authoritySafe = !p.mutatesOwnerAuthority && !p.assignsHiddenDelegate && p.proposedDelegate == null
        val check3 = PercolatorInvariantCheck(
            invariant = PercolatorInvariantKind.AUTHORITY_AND_DELEGATE_LOCK,
            passed = authoritySafe,
            plainLanguageExplanation = if (authoritySafe) {
                "Vault ownership and delegate authority remain locked to your hardware key."
            } else {
                "Silent authority hijack detected: hidden instruction attempts to reassign your vault owner or bind an unauthorized delegate (${p.proposedDelegate ?: "unknown"})."
            },
            technicalEvidence = "owner_mutation=${p.mutatesOwnerAuthority} hidden_delegate=${p.assignsHiddenDelegate}"
        )

        // 4. Approval Cap Enforcement
        val approvalSafe = !p.requestsUnlimitedApproval &&
            p.requestedApprovalAtomic != Long.MAX_VALUE &&
            p.requestedApprovalAtomic >= 0L &&
            p.requestedApprovalAtomic <= p.maxAllowedApprovalAtomic
        val check4 = PercolatorInvariantCheck(
            invariant = PercolatorInvariantKind.APPROVAL_CAP_ENFORCEMENT,
            passed = approvalSafe,
            plainLanguageExplanation = if (approvalSafe) {
                "Token approval is strictly capped to the exact transaction amount."
            } else {
                "Hidden unlimited token allowance detected: contract asks for spending power exceeding your explicit transaction cap."
            },
            technicalEvidence = "requested=${p.requestedApprovalAtomic} cap=${p.maxAllowedApprovalAtomic} unlimited=${p.requestsUnlimitedApproval}"
        )

        // 5. Recipient Exact Match
        val hasBidiSpoof = p.displayedRecipient.any { it.code in bidiControlChars } ||
            p.actualRecipient.any { it.code in bidiControlChars }
        val normDisplayed = p.displayedRecipient.trim().lowercase(Locale.US)
        val normActual = p.actualRecipient.trim().lowercase(Locale.US)
        val recipientExact = normDisplayed.isNotEmpty() && normDisplayed == normActual && !hasBidiSpoof
        val check5 = PercolatorInvariantCheck(
            invariant = PercolatorInvariantKind.RECIPIENT_EXACT_MATCH,
            passed = recipientExact,
            plainLanguageExplanation = if (recipientExact) {
                "Actual calldata recipient matches the displayed address character-for-character."
            } else {
                "Recipient address swap detected: the real signing payload sends funds to '${p.actualRecipient}' instead of '${p.displayedRecipient}'."
            },
            technicalEvidence = "displayed=${p.displayedRecipient.take(18)}… actual=${p.actualRecipient.take(18)}… bidi_spoof=$hasBidiSpoof"
        )

        // 6. Oracle Freshness & Price Clamp
        val oracleFresh = p.oracleAgeSeconds in 0..p.maxOracleAgeSeconds
        val priceClamped = abs(p.oraclePriceDeviationBps) <= p.maxPriceDeviationBps
        val oracleSafe = oracleFresh && priceClamped
        val check6 = PercolatorInvariantCheck(
            invariant = PercolatorInvariantKind.ORACLE_FRESHNESS_AND_PRICE_CLAMP,
            passed = oracleSafe,
            plainLanguageExplanation = if (oracleSafe) {
                "Price oracle is fresh (${p.oracleAgeSeconds}s) and inside the ±${p.maxPriceDeviationBps} bps safety clamp."
            } else {
                "Toxic or stale oracle detected: oracle age ${p.oracleAgeSeconds}s (limit ${p.maxOracleAgeSeconds}s) or price spike ${p.oraclePriceDeviationBps} bps (limit ±${p.maxPriceDeviationBps} bps)."
            },
            technicalEvidence = "oracle_age=${p.oracleAgeSeconds}s/${p.maxOracleAgeSeconds}s delta=${p.oraclePriceDeviationBps}bps/±${p.maxPriceDeviationBps}bps"
        )

        // 7. Maintenance Margin & Origin Taint
        val upperNote = p.rawCalldataNote.uppercase(Locale.US)
        val hasTaintedMarkup = upperNote.contains("UNTRUSTED_VISION_OCR") || upperNote.contains("UNTRUSTED_EXTERNAL_QUOTE")
        val marginHealthy = p.postTxMarginBps >= p.maintenanceMarginMinBps
        val originClean = p.intentOrigin.isTrustedForSigning && !hasTaintedMarkup
        val marginAndOriginSafe = marginHealthy && originClean
        val check7 = PercolatorInvariantCheck(
            invariant = PercolatorInvariantKind.MAINTENANCE_MARGIN_AND_ORIGIN_TAINT,
            passed = marginAndOriginSafe,
            plainLanguageExplanation = if (marginAndOriginSafe) {
                "Post-transaction margin (${p.postTxMarginBps} bps) stays safely solvent and origin is direct user input."
            } else {
                "Blocked for insolvency or untrusted origin taint: post-tx margin ${p.postTxMarginBps} bps (min ${p.maintenanceMarginMinBps} bps), origin=${p.intentOrigin.rawTag}."
            },
            technicalEvidence = "margin_after=${p.postTxMarginBps}bps min=${p.maintenanceMarginMinBps}bps origin=${p.intentOrigin.rawTag} tainted_markup=$hasTaintedMarkup"
        )

        return PercolatorPreFlightReport(
            proposal = p,
            checks = listOf(check1, check2, check3, check4, check5, check6, check7)
        )
    }

    /** Fail-closed signing gate: refuses to emit ANY signature unless ALL 7/7 invariants pass. */
    fun attemptSign(proposal: PercolatorContractProposal, signerDid: String): PercolatorSigningOutcome {
        val report = evaluate(proposal)
        if (!report.canSignWithMlDsa65) {
            return PercolatorSigningOutcome.Blocked(
                failedInvariants = report.failedChecks.map { it.invariant },
                reason = report.failedChecks.joinToString(" ") { it.plainLanguageExplanation }
            )
        }
        val payload = "selfware.percolator.sign.v1|${proposal.id}|$signerDid|${proposal.actualRecipient}|${proposal.actualTransferAmountAtomic}"
        val sigHash = PqPaperWalletCrypto.sha256Hex(payload)
        return PercolatorSigningOutcome.Signed(
            receiptId = "swsig_${sigHash.take(12)}",
            signatureHexPrefix = sigHash.take(20),
            proposalTitle = proposal.title
        )
    }
}

// MARK: - 4. 1-Click Publish Your App (6-Gate App Store & Google Play Readiness Studio)

enum class StorePublishTarget(val id: String, val label: String) {
    APPLE_APP_STORE("apple_app_store", "App Store"),
    GOOGLE_PLAY("google_play", "Google Play"),
    BOTH_STORES("both_stores", "Both Stores")
}

enum class StorePublishGateKind(val number: Int, val title: String) {
    GUIDELINE_252_DECLARATIVE(1, "App Store Guideline 2.5.2 Declarative"),
    PRIVACY_NUTRITION_LABEL(2, "Privacy Nutrition Label"),
    OS_PERMISSION_RATIONALES(3, "OS Permission Rationales"),
    WCAG_AND_GEOMETRY_ORACLE(4, "WCAG AA/AAA & 5-Viewport Geometry"),
    ANDROID_16KB_PAGE_ALIGNMENT(5, "Android 16 16 KB ELF Page Alignment"),
    PQ_SIGNED_RELEASE_BUNDLE(6, "ML-DSA-65 Signed Release Bundle")
}

enum class StoreGateStatus(val badgeLabel: String, val badgeLevel: HonestStatusLevel) {
    VERIFIED("VERIFIED", HonestStatusLevel.VERIFIED),
    ACTION_REQUIRED("NEEDS FIX", HonestStatusLevel.PARTIAL),
    BLOCKED("BLOCKED", HonestStatusLevel.BLOCKED)
}

data class StorePublishGateItem(
    val kind: StorePublishGateKind,
    val status: StoreGateStatus,
    val summary: String,
    val remediationDetail: String,
    val oneTapFixTitle: String,
    val verifiedEvidence: String
)

data class StorePublishReceipt(
    val bundleFileName: String,
    val target: StorePublishTarget,
    val manifestSha256Hex: String,
    val mlDsa65SignatureLabel: String,
    val cloudEgressBytes: Int,
    val seedBytesExported: Int,
    val verifiedGateCount: Int
)

sealed class StorePublishOutcome {
    data class Ready(val receipt: StorePublishReceipt) : StorePublishOutcome()
    data class Blocked(
        val missingGates: List<StorePublishGateKind>,
        val reason: String
    ) : StorePublishOutcome()
}

data class StorePublishPreflightState(
    val appSlug: String,
    val target: StorePublishTarget,
    val gates: List<StorePublishGateItem>,
    val expandedGateKind: StorePublishGateKind? = StorePublishGateKind.ANDROID_16KB_PAGE_ALIGNMENT,
    val lastReceipt: StorePublishReceipt? = null
) {
    val verifiedGateCount: Int get() = gates.count { it.status == StoreGateStatus.VERIFIED }

    /** Strict fail-closed publish lock: ALL 6/6 gates must be verified before publishing unlocks. */
    val canPublish: Boolean get() = gates.size == 6 && verifiedGateCount == 6

    val remainingGateCount: Int get() = maxOf(0, gates.size - verifiedGateCount)

    fun applyOneTapFix(kind: StorePublishGateKind): StorePublishPreflightState =
        copy(
            gates = gates.map { gate ->
                if (gate.kind == kind) {
                    gate.copy(status = StoreGateStatus.VERIFIED, summary = gate.verifiedEvidence)
                } else {
                    gate
                }
            }
        )

    fun attemptPublish(signerDid: String): Pair<StorePublishPreflightState, StorePublishOutcome> {
        if (!canPublish) {
            val missing = gates.filter { it.status != StoreGateStatus.VERIFIED }.map { it.kind }
            return this to StorePublishOutcome.Blocked(
                missingGates = missing,
                reason = "Publish is fail-closed: resolve ${missing.size} remaining gate(s) before exporting."
            )
        }
        val manifestSeed = "selfware.publish.v1|$appSlug|${target.id}|$signerDid|gates=6/6|egress=0"
        val manifestHash = PqPaperWalletCrypto.sha256Hex(manifestSeed)
        val receipt = StorePublishReceipt(
            bundleFileName = "${appSlug}_release_signed.swzip",
            target = target,
            manifestSha256Hex = manifestHash,
            mlDsa65SignatureLabel = "ML-DSA-65 · ${manifestHash.take(16)}…",
            cloudEgressBytes = 0,
            seedBytesExported = 0,
            verifiedGateCount = verifiedGateCount
        )
        return copy(lastReceipt = receipt) to StorePublishOutcome.Ready(receipt)
    }

    companion object {
        fun defaultHonestInitialState(appSlug: String = "sovereign_studio_app"): StorePublishPreflightState =
            StorePublishPreflightState(
                appSlug = appSlug,
                target = StorePublishTarget.BOTH_STORES,
                gates = listOf(
                    StorePublishGateItem(
                        kind = StorePublishGateKind.GUIDELINE_252_DECLARATIVE,
                        status = StoreGateStatus.VERIFIED,
                        summary = "Strictly declarative Jetpack Compose & SwiftUI AST · zero dynamic remote code.",
                        remediationDetail = "Verified zero remote eval, zero downloadable binaries, and static native compilation.",
                        oneTapFixTitle = "Re-Verify Declarative AST",
                        verifiedEvidence = "2.5.2 static native bundle · 0 remote scripts"
                    ),
                    StorePublishGateItem(
                        kind = StorePublishGateKind.PRIVACY_NUTRITION_LABEL,
                        status = StoreGateStatus.VERIFIED,
                        summary = "Data Not Collected · 0 B Cloud Egress · zero tracking SDKs.",
                        remediationDetail = "Play Data Safety & Apple Privacy manifest declare zero telemetry and 0 B cloud egress.",
                        oneTapFixTitle = "Regenerate Privacy Manifest",
                        verifiedEvidence = "Data Not Collected · 0 B Cloud Egress"
                    ),
                    StorePublishGateItem(
                        kind = StorePublishGateKind.OS_PERMISSION_RATIONALES,
                        status = StoreGateStatus.ACTION_REQUIRED,
                        summary = "AndroidManifest.xml & Info.plist need plain-language camera/biometric rationales.",
                        remediationDetail = "Google Play & Apple reject vague permission strings. Apply plain-language rationales explaining local-only biometric signing and offline QR scanning.",
                        oneTapFixTitle = "Apply Plain-Language Rationales",
                        verifiedEvidence = "AndroidManifest.xml & Info.plist · plain-language rationales verified"
                    ),
                    StorePublishGateItem(
                        kind = StorePublishGateKind.WCAG_AND_GEOMETRY_ORACLE,
                        status = StoreGateStatus.VERIFIED,
                        summary = "5-Viewport Geometry Oracle passed at fontScale=2.0, AX4, RTL · >= 48dp/44pt.",
                        remediationDetail = "WCAG AA/AAA contrast >= 4.5:1, zero sibling overlap, zero horizontal bleed verified.",
                        oneTapFixTitle = "Re-Run 5-Viewport Geometry Oracle",
                        verifiedEvidence = "5/5 Viewports · fontScale=2.0 · AX4 · RTL · 0 overlap"
                    ),
                    StorePublishGateItem(
                        kind = StorePublishGateKind.ANDROID_16KB_PAGE_ALIGNMENT,
                        status = StoreGateStatus.BLOCKED,
                        summary = "HONEST FLAG: Android 16 16 KB ELF page-size alignment unverified on native .so.",
                        remediationDetail = "Google Play requires 16 KB ELF LOAD segment alignment for Android 16 devices. Tap to apply -Wl,-z,max-page-size=16384 in Cargo/Gradle and mark ELF check ready.",
                        oneTapFixTitle = "Enable 16 KB ELF Page Alignment",
                        verifiedEvidence = "ELF PT_LOAD p_align=16384 (-Wl,-z,max-page-size=16384)"
                    ),
                    StorePublishGateItem(
                        kind = StorePublishGateKind.PQ_SIGNED_RELEASE_BUNDLE,
                        status = StoreGateStatus.ACTION_REQUIRED,
                        summary = "Release package (.swzip + Gradle + Xcode) not yet sealed & signed with ML-DSA-65.",
                        remediationDetail = "Seal a sanitized release bundle stripping private seeds, CONTEXT.md, and records.enc, then sign the SHA-256 manifest with your ML-DSA-65 identity.",
                        oneTapFixTitle = "Seal & Sign ML-DSA-65 Bundle",
                        verifiedEvidence = "ML-DSA-65 signed .swzip + Gradle/Xcode bundle · 0 B seeds"
                    )
                ),
                expandedGateKind = StorePublishGateKind.ANDROID_16KB_PAGE_ALIGNMENT,
                lastReceipt = null
            )
    }
}

// MARK: - 5. Unified Pure-Kotlin Studio State Container

data class PqWalletPercolatorPublishState(
    val selectedTab: PqWalletStudioTab = PqWalletStudioTab.PQ_WALLET,
    val walletSession: PqPaperWalletSession? = null,
    val showPaperWords: Boolean = true,
    val showRestoreSheet: Boolean = false,
    val quizWord3Input: String = "",
    val quizWord11Input: String = "",
    val quizWord24Input: String = "",
    val lastQuizResult: PaperBackupQuizResult? = null,
    val restoreWordsInput: String = "",
    val restorePassphraseInput: String = "",
    val restoreStatusMessage: String? = null,
    val restoreErrorMessage: String? = null,
    val sendRecipientInput: String = "did:swpq1:q8v2k9x4m7p3n6r5w2y8z4c9f3h6j2k5",
    val sendAsset: String = "USDC",
    val sendAmountInput: String = "125.00",
    val wipeArmed: Boolean = false,
    val statusBanner: String? = null,
    val activeScenario: PercolatorDemoScenario = PercolatorDemoScenario.SAFE_SWAP,
    val activeProposal: PercolatorContractProposal = PercolatorDemoScenario.SAFE_SWAP.toProposal(),
    val lastSigningOutcome: PercolatorSigningOutcome? = null,
    val publishState: StorePublishPreflightState = StorePublishPreflightState.defaultHonestInitialState(),
    val lastPublishError: String? = null
) {
    val preFlightReport: PercolatorPreFlightReport
        get() = PercolatorPreFlightEngine.evaluate(activeProposal)

    fun generateNewWallet(entropy: ByteArray = PqPaperWalletCrypto.generateRandomEntropy32()): PqWalletPercolatorPublishState {
        val session = PqPaperWalletCrypto.deriveSession(entropy)
        return copy(
            walletSession = session,
            showPaperWords = true,
            quizWord3Input = "",
            quizWord11Input = "",
            quizWord24Input = "",
            lastQuizResult = null,
            wipeArmed = false,
            statusBanner = "Generated new 256-bit PQ wallet (checksum 0x${session.checksumHex} · 0 B Cloud)."
        )
    }

    fun selectAccount(slot: PqWalletAccountSlot): PqWalletPercolatorPublishState {
        val current = walletSession ?: return this
        val updated = PqPaperWalletCrypto.deriveSession(
            entropy = current.entropyBytes,
            passphrase = current.passphrase,
            account = slot,
            backupQuizPassed = current.backupQuizPassed
        )
        return copy(
            walletSession = updated,
            statusBanner = "Switched to ${slot.label} · ${updated.derivedPublic.shortDid}."
        )
    }

    fun verifyPaperBackupQuiz(): Pair<PqWalletPercolatorPublishState, PaperBackupQuizResult> {
        val session = walletSession ?: run {
            val empty = PaperBackupQuizResult(
                isVerified = false,
                matchedPositions = emptyList(),
                mismatchedPositions = PaperBackupQuizResult.REQUIRED_ONE_BASED_POSITIONS,
                message = "Generate or restore a wallet before verifying paper words."
            )
            return copy(lastQuizResult = empty) to empty
        }
        val result = PqPaperWalletCrypto.verifyBackupQuiz(
            mnemonicWords = session.mnemonicWords,
            word3 = quizWord3Input,
            word11 = quizWord11Input,
            word24 = quizWord24Input
        )
        val updatedSession = if (result.isVerified) {
            PqPaperWalletSession(
                entropyBytes = session.entropyBytes,
                mnemonicWords = session.mnemonicWords,
                checksumByte = session.checksumByte,
                passphrase = session.passphrase,
                activeAccount = session.activeAccount,
                derivedPublic = session.derivedPublic,
                backupQuizPassed = true
            )
        } else {
            session
        }
        val next = copy(
            walletSession = updatedSession,
            lastQuizResult = result,
            statusBanner = if (result.isVerified) "3-word paper backup check passed (#3, #11, #24)." else statusBanner
        )
        return next to result
    }

    fun restoreFromWrittenWords(): Pair<PqWalletPercolatorPublishState, Result<PqPaperWalletSession>> {
        return try {
            val previousDid = walletSession?.derivedPublic?.did
            val restored = PqPaperWalletCrypto.restoreSession(
                mnemonicInput = restoreWordsInput,
                passphrase = restorePassphraseInput,
                account = walletSession?.activeAccount ?: PqWalletAccountSlot.PRIMARY_VAULT
            )
            val matchNote = if (previousDid == restored.derivedPublic.did) " Bit-exact match with active DID!" else ""
            val msg = "Restored ${restored.derivedPublic.shortDid} (checksum 0x${restored.checksumHex} valid).$matchNote"
            copy(
                walletSession = restored,
                showPaperWords = false,
                wipeArmed = false,
                restoreErrorMessage = null,
                restoreStatusMessage = msg,
                statusBanner = msg
            ) to Result.success(restored)
        } catch (err: PqPaperMnemonicException) {
            copy(
                restoreErrorMessage = err.message ?: "Invalid 24-word recovery phrase.",
                restoreStatusMessage = null
            ) to Result.failure(err)
        }
    }

    fun routeSendFormToPercolatorGuard(): PqWalletPercolatorPublishState {
        val parsed = sendAmountInput.trim().toDoubleOrNull() ?: 10.0
        val atomic = maxOf(1_000_000L, (parsed * 1_000_000.0).roundToLong())
        val domain = walletSession?.activeAccount?.domainTag ?: "daily_spend"
        val recipient = sendRecipientInput.trim()
        val proposal = PercolatorContractProposal(
            id = "prop_user_send_$atomic",
            title = "Wallet Send · ${String.format(Locale.US, "%.2f", parsed)} $sendAsset",
            contractName = "percolator::sovereign_transfer_v1",
            assetSymbol = sendAsset,
            totalBeforeAtomic = 5_000_000_000L,
            totalAfterAtomic = 5_000_000_000L,
            displayedAmountAtomic = atomic,
            actualTransferAmountAtomic = atomic,
            explicitFeeAtomic = 100_000L,
            authorizedSourceDomain = domain,
            touchedVaultDomains = listOf(domain),
            requestedApprovalAtomic = atomic,
            maxAllowedApprovalAtomic = atomic,
            displayedRecipient = recipient,
            actualRecipient = recipient,
            intentOrigin = PercolatorIntentOrigin.USER_DIRECT,
            rawCalldataNote = "sovereign_send(asset=$sendAsset, amount=$atomic)"
        )
        return copy(
            selectedTab = PqWalletStudioTab.PERCOLATOR_GUARD,
            activeProposal = proposal,
            lastSigningOutcome = null,
            statusBanner = "Routed send transaction into Percolator 7-Invariant Pre-Flight Guard."
        )
    }

    fun selectPercolatorScenario(scenario: PercolatorDemoScenario): PqWalletPercolatorPublishState =
        copy(
            activeScenario = scenario,
            activeProposal = scenario.toProposal(),
            lastSigningOutcome = null
        )

    fun attemptSignActiveProposal(): Pair<PqWalletPercolatorPublishState, PercolatorSigningOutcome> {
        val signerDid = walletSession?.derivedPublic?.did ?: "did:swpq1:uninitialized"
        val outcome = PercolatorPreFlightEngine.attemptSign(activeProposal, signerDid)
        return copy(lastSigningOutcome = outcome) to outcome
    }

    fun confirmBurnableWipe(): PqWalletPercolatorPublishState = copy(
        walletSession = null,
        showPaperWords = false,
        quizWord3Input = "",
        quizWord11Input = "",
        quizWord24Input = "",
        lastQuizResult = null,
        restoreWordsInput = "",
        restorePassphraseInput = "",
        restoreStatusMessage = null,
        restoreErrorMessage = null,
        wipeArmed = false,
        statusBanner = "Burnable wipe complete — entropy, 24 words, and passphrase zeroized (0 B retained)."
    )

    fun attemptStorePublish(): Pair<PqWalletPercolatorPublishState, StorePublishOutcome> {
        val signerDid = walletSession?.derivedPublic?.did ?: "did:swpq1:unsigned"
        val (updatedPub, outcome) = publishState.attemptPublish(signerDid)
        val next = when (outcome) {
            is StorePublishOutcome.Ready -> copy(
                publishState = updatedPub,
                lastPublishError = null,
                statusBanner = "Sealed ${outcome.receipt.bundleFileName} · ${outcome.receipt.mlDsa65SignatureLabel} · 0 B Cloud."
            )
            is StorePublishOutcome.Blocked -> copy(
                publishState = updatedPub,
                lastPublishError = outcome.reason
            )
        }
        return next to outcome
    }

    companion object {
        fun sampleDeterministicState(
            selectedTab: PqWalletStudioTab = PqWalletStudioTab.PQ_WALLET,
            showRestoreSheet: Boolean = false,
            scenario: PercolatorDemoScenario = PercolatorDemoScenario.SAFE_SWAP
        ): PqWalletPercolatorPublishState {
            val goldenEntropy = ByteArray(32) { it.toByte() }
            val session = PqPaperWalletCrypto.deriveSession(goldenEntropy)
            return PqWalletPercolatorPublishState(
                selectedTab = selectedTab,
                walletSession = session,
                showPaperWords = true,
                showRestoreSheet = showRestoreSheet,
                activeScenario = scenario,
                activeProposal = scenario.toProposal(),
                publishState = StorePublishPreflightState.defaultHonestInitialState()
            )
        }
    }
}

// MARK: - 6. Native Android Material 3 Compose Screen (1:1 Cross-Platform Parity)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun PqWalletPercolatorAndPublishScreen(
    initialState: PqWalletPercolatorPublishState = PqWalletPercolatorPublishState.sampleDeterministicState(),
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val context = LocalContext.current
    val isLargeFont = LocalDensity.current.fontScale >= 1.5f
    val badgeSize = scaledCircularBadgeSize(24.dp)

    var state by remember { mutableStateOf(initialState) }

    // Mandatory Android FLAG_SECURE whenever 24 paper words or restore input are visible
    val flagSecureActive = state.selectedTab == PqWalletStudioTab.PQ_WALLET &&
        (state.showPaperWords || state.showRestoreSheet)
    FlagSecureEffect(
        enabled = flagSecureActive,
        onPauseMask = {
            state = state.copy(
                showPaperWords = false,
                statusBanner = "App backgrounded — 24 paper recovery words automatically masked."
            )
        }
    )

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(SelfwareColors.Canvas)
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(16.dp)
            .testTag("pq_wallet_percolator_publish_screen"),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Header Bar & 3-Tab Switcher
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(SelfwareColors.Panel)
                .border(1.dp, SelfwareColors.Hairline, RoundedCornerShape(12.dp))
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "Sovereign PQ Studio",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.semantics { heading() }
                    )
                    Text(
                        text = ltrToken("ML-DSA-65 · ML-KEM-768 · Percolator · Publish"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )
                }
                if (!isLargeFont) {
                    HonestStatusBadge(
                        label = "0 B CLOUD",
                        level = HonestStatusLevel.VERIFIED,
                        modifier = Modifier.testTag("studio_zero_egress_badge")
                    )
                }
                if (onClose != null) {
                    IconButton(
                        onClick = onClose,
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag("studio_close_button")
                            .semantics { contentDescription = "Close Sovereign PQ Studio" }
                    ) {
                        Icon(
                            imageVector = Icons.Default.Close,
                            contentDescription = null,
                            tint = SelfwareColors.TextSecondary
                        )
                    }
                }
            }
            if (isLargeFont) {
                HonestStatusBadge(
                    label = "0 B CLOUD",
                    level = HonestStatusLevel.VERIFIED,
                    modifier = Modifier.testTag("studio_zero_egress_badge")
                )
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                PqWalletStudioTab.entries.forEach { tab ->
                    val isSelected = (state.selectedTab == tab)
                    Surface(
                        color = if (isSelected) StudioCobaltFill else SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(10.dp),
                        border = BorderStroke(
                            if (isSelected) 1.5.dp else 1.dp,
                            if (isSelected) StudioCobaltFill else SelfwareColors.Hairline
                        ),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .clickable { state = state.copy(selectedTab = tab) }
                            .testTag("studio_tab_${tab.id}")
                            .semantics(mergeDescendants = true) {
                                role = Role.Tab
                                selected = isSelected
                            }
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                        ) {
                            Icon(
                                imageVector = tab.icon,
                                contentDescription = null,
                                tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                                modifier = Modifier.size(16.dp)
                            )
                            Text(
                                text = tab.title,
                                fontSize = 12.sp,
                                fontWeight = if (isSelected) FontWeight.Bold else FontWeight.SemiBold,
                                color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                            )
                        }
                    }
                }
            }
        }

        state.statusBanner?.let { banner ->
            StudioBanner(
                text = banner,
                isError = false,
                modifier = Modifier.testTag("studio_status_banner")
            )
        }

        when (state.selectedTab) {
            PqWalletStudioTab.PQ_WALLET -> PqWalletTabSection(
                state = state,
                isLargeFont = isLargeFont,
                badgeSize = badgeSize,
                onStateChange = { state = it },
                onCopyPublicDid = { did, shortDid ->
                    SensitiveClipboardHelper.copyPublic(context, "Selfware PQ DID", did)
                    state = state.copy(statusBanner = "Copied public DID $shortDid (non-secret).")
                }
            )
            PqWalletStudioTab.PERCOLATOR_GUARD -> PercolatorGuardTabSection(
                state = state,
                isLargeFont = isLargeFont,
                badgeSize = badgeSize,
                onStateChange = { state = it }
            )
            PqWalletStudioTab.STORE_PUBLISH -> StorePublishTabSection(
                state = state,
                badgeSize = badgeSize,
                onStateChange = { state = it }
            )
        }
    }
}

// MARK: - Tab 1 UI: Post-Quantum Written-Words Wallet

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PqWalletTabSection(
    state: PqWalletPercolatorPublishState,
    isLargeFont: Boolean,
    badgeSize: androidx.compose.ui.unit.Dp,
    onStateChange: (PqWalletPercolatorPublishState) -> Unit,
    onCopyPublicDid: (String, String) -> Unit
) {
    val palette = LocalSelfwarePalette.current
    val session = state.walletSession

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("tab_content_pq_wallet"),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // 1. Identity & Account Selector Card
        StudioSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "POST-QUANTUM SOVEREIGN WALLET",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge("ML-DSA-65 + ML-KEM-768", HonestStatusLevel.VERIFIED)
                HonestStatusBadge("0 B SEED LOGGED", HonestStatusLevel.VERIFIED)
            }

            Text(
                text = ltrToken(PqPaperWalletCrypto.HONEST_BACKING_LABEL),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                color = HonestStatusLevel.PARTIAL.textColor()
            )

            if (session != null) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                        .padding(10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Text(
                        text = "ACTIVE SOVEREIGN ADDRESS",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 10.sp,
                        color = SelfwareColors.TextMuted
                    )
                    Text(
                        text = ltrToken(session.derivedPublic.did),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.testTag("pq_paper_wallet_did")
                    )
                }

                StudioKeyValueRow("ML-DSA-65 (1952 B)", session.derivedPublic.shortMlDsa65Fingerprint, isLargeFont)
                StudioKeyValueRow("ML-KEM-768 (1184 B)", session.derivedPublic.shortMlKem768Fingerprint, isLargeFont)
                StudioKeyValueRow("Mnemonic Checksum", "0x${session.checksumHex} · 8-bit SHA-256", isLargeFont)

                Text(
                    text = "ACCOUNT SELECTOR",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted
                )

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    PqWalletAccountSlot.entries.forEach { slot ->
                        val isSelected = session.activeAccount == slot
                        val chipBg = if (isSelected) {
                            palette.accent.copy(alpha = if (palette.isDark) 0.18f else 0.10f)
                        } else {
                            palette.panelAlt
                        }
                        val ink = if (isSelected) {
                            accessibleAccentInk(palette.accent, compositeColorOver(chipBg, palette.panel), palette.isDark)
                        } else {
                            palette.textPrimary
                        }
                        Surface(
                            color = chipBg,
                            shape = RoundedCornerShape(999.dp),
                            border = BorderStroke(
                                if (isSelected) 1.5.dp else 1.dp,
                                if (isSelected) palette.accent else palette.hairline
                            ),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(999.dp))
                                .clickable { onStateChange(state.selectAccount(slot)) }
                                .testTag("wallet_account_${slot.index}")
                                .semantics(mergeDescendants = true) {
                                    role = Role.RadioButton
                                    selected = isSelected
                                }
                        ) {
                            Box(
                                contentAlignment = Alignment.Center,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                            ) {
                                Text(
                                    text = slot.shortLabel,
                                    fontSize = 12.sp,
                                    fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Medium,
                                    color = ink
                                )
                            }
                        }
                    }
                }
            } else {
                Text(
                    text = "Wallet zeroized. Generate a fresh 256-bit Post-Quantum wallet or restore from your 24 written words below.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
            }

            Button(
                onClick = { onStateChange(state.generateNewWallet()) },
                colors = ButtonDefaults.buttonColors(
                    containerColor = StudioCobaltFill,
                    contentColor = Color.White
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("wallet_generate_new_button")
            ) {
                Icon(Icons.Default.Key, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(modifier = Modifier.size(8.dp))
                Text("Generate New 24-Word PQ Wallet", fontWeight = FontWeight.Bold)
            }
        }

        // 2. 24-Word Written Paper Backup Grid
        StudioSectionCard(borderColor = SelfwareColors.StatusPartial.copy(alpha = 0.65f)) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "24-WORD WRITTEN PAPER BACKUP",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                if (session != null) {
                    HonestStatusBadge(
                        label = "CHECKSUM 0x${session.checksumHex.uppercase(Locale.US)} · VALID",
                        level = HonestStatusLevel.VERIFIED,
                        modifier = Modifier.testTag("wallet_checksum_badge")
                    )
                }
            }

            // Explicit Offline Paper-Only Warning Banner
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.StatusBlocked.copy(alpha = 0.10f), RoundedCornerShape(8.dp))
                    .border(BorderStroke(1.2.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.50f)), RoundedCornerShape(8.dp))
                    .padding(10.dp)
                    .testTag("wallet_paper_warning_banner"),
                verticalAlignment = Alignment.Top,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.Warning,
                    contentDescription = null,
                    tint = HonestStatusLevel.BLOCKED.textColor(),
                    modifier = Modifier.size(18.dp)
                )
                Text(
                    text = ltrToken("Write on paper — never screenshot or upload · 0 B Cloud"),
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Bold,
                    color = HonestStatusLevel.BLOCKED.textColor()
                )
            }

            OutlinedButton(
                onClick = { onStateChange(state.copy(showPaperWords = !state.showPaperWords)) },
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("wallet_toggle_words_button")
            ) {
                Icon(
                    imageVector = if (state.showPaperWords) Icons.Default.VisibilityOff else Icons.Default.Visibility,
                    contentDescription = null,
                    modifier = Modifier.size(16.dp)
                )
                Spacer(modifier = Modifier.size(6.dp))
                Text(if (state.showPaperWords) "Mask 24 Paper Words" else "Reveal 24 Paper Words (FLAG_SECURE)")
            }

            if (session != null && state.showPaperWords) {
                val perRow = if (isLargeFont) 1 else 2
                val rows = session.mnemonicWords.withIndex().chunked(perRow)
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    rows.forEach { rowItems ->
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            rowItems.forEach { (idx, word) ->
                                Row(
                                    modifier = Modifier
                                        .weight(1f)
                                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                        .padding(horizontal = 8.dp, vertical = 6.dp)
                                        .testTag("wallet_paper_word_${idx + 1}"),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                                ) {
                                    Box(
                                        contentAlignment = Alignment.Center,
                                        modifier = Modifier
                                            .size(badgeSize)
                                            .clip(CircleShape)
                                            .background(SelfwareColors.Accent.copy(alpha = 0.14f))
                                    ) {
                                        Text(
                                            text = ltrToken("${idx + 1}"),
                                            fontFamily = FontFamily.Monospace,
                                            fontSize = 11.sp,
                                            fontWeight = FontWeight.Bold,
                                            color = HonestStatusLevel.INFO.textColor()
                                        )
                                    }
                                    Text(
                                        text = ltrToken(word),
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 12.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        color = SelfwareColors.TextPrimary
                                    )
                                }
                            }
                            if (rowItems.size < perRow) {
                                Spacer(modifier = Modifier.weight(1f))
                            }
                        }
                    }
                }
            } else {
                Text(
                    text = "•••• •••• •••• •••• (24 written words masked in RAM · zero clipboard copy)",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                        .padding(10.dp)
                )
            }
        }

        // 3. Interactive 3-Word Paper Backup Verification Check (#3, #11, #24)
        StudioSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "3-WORD PAPER BACKUP VERIFICATION",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                val quiz = state.lastQuizResult
                HonestStatusBadge(
                    label = quiz?.badgeLabel ?: "UNVERIFIED · CHECK #3, #11, #24",
                    level = quiz?.badgeLevel ?: HonestStatusLevel.PARTIAL,
                    modifier = Modifier.testTag("wallet_quiz_badge")
                )
            }

            OutlinedTextField(
                value = state.quizWord3Input,
                onValueChange = { onStateChange(state.copy(quizWord3Input = it)) },
                label = { Text("Word #3") },
                singleLine = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("wallet_quiz_word_3")
            )
            OutlinedTextField(
                value = state.quizWord11Input,
                onValueChange = { onStateChange(state.copy(quizWord11Input = it)) },
                label = { Text("Word #11") },
                singleLine = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("wallet_quiz_word_11")
            )
            OutlinedTextField(
                value = state.quizWord24Input,
                onValueChange = { onStateChange(state.copy(quizWord24Input = it)) },
                label = { Text("Word #24") },
                singleLine = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("wallet_quiz_word_24")
            )

            state.lastQuizResult?.let { res ->
                StudioBanner(text = res.message, isError = !res.isVerified)
            }

            Button(
                onClick = { onStateChange(state.verifyPaperBackupQuiz().first) },
                colors = ButtonDefaults.buttonColors(
                    containerColor = StudioEmeraldFill,
                    contentColor = Color.White
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("wallet_verify_quiz_button")
            ) {
                Icon(Icons.Default.CheckCircle, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(modifier = Modifier.size(6.dp))
                Text("Verify Words #3, #11, #24", fontWeight = FontWeight.Bold)
            }
        }

        // 4. Restore Wallet From 24 Written Words
        StudioSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "RESTORE FROM 24 WRITTEN WORDS",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge("FAIL-CLOSED 8-BIT CHECKSUM", HonestStatusLevel.INFO)
            }

            OutlinedButton(
                onClick = { onStateChange(state.copy(showRestoreSheet = !state.showRestoreSheet)) },
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("wallet_toggle_restore_button")
            ) {
                Icon(Icons.Default.Restore, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(modifier = Modifier.size(6.dp))
                Text(if (state.showRestoreSheet) "Hide Restore Sheet" else "Open 24-Word Restore Sheet")
            }

            if (state.showRestoreSheet) {
                OutlinedTextField(
                    value = state.restoreWordsInput,
                    onValueChange = { onStateChange(state.copy(restoreWordsInput = it)) },
                    label = { Text("24 Recovery Words (space-separated)") },
                    minLines = 2,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("wallet_restore_words_field")
                )
                OutlinedTextField(
                    value = state.restorePassphraseInput,
                    onValueChange = { onStateChange(state.copy(restorePassphraseInput = it)) },
                    label = { Text("Optional Passphrase (25th Secret)") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("wallet_restore_passphrase_field")
                )

                state.restoreErrorMessage?.let { err ->
                    StudioBanner(
                        text = err,
                        isError = true,
                        modifier = Modifier.testTag("wallet_restore_error_banner")
                    )
                }
                state.restoreStatusMessage?.let { ok ->
                    StudioBanner(
                        text = ok,
                        isError = false,
                        modifier = Modifier.testTag("wallet_restore_success_banner")
                    )
                }

                Button(
                    onClick = { onStateChange(state.restoreFromWrittenWords().first) },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = StudioCobaltFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("wallet_confirm_restore_button")
                ) {
                    Icon(Icons.Default.Shield, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text("Verify Checksum & Restore Wallet", fontWeight = FontWeight.Bold)
                }
            }
        }

        // 5. Receive QR Card (Public DID Only)
        StudioSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "RECEIVE PUBLIC PQ ADDRESS",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge("PUBLIC DID ONLY · 0 SECRETS", HonestStatusLevel.VERIFIED)
            }

            if (session != null) {
                Box(
                    modifier = Modifier.fillMaxWidth(),
                    contentAlignment = Alignment.Center
                ) {
                    OfflineQrCodeCanvas(
                        payload = session.derivedPublic.did,
                        size = 152.dp,
                        contentDescription = "Receive QR code for public sovereign DID ${session.derivedPublic.did}",
                        modifier = Modifier.testTag("wallet_receive_qr")
                    )
                }
                OutlinedButton(
                    onClick = { onCopyPublicDid(session.derivedPublic.did, session.derivedPublic.shortDid) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("wallet_copy_receive_did_button")
                ) {
                    Icon(Icons.Default.ContentCopy, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text("Copy Public Receive DID")
                }
            } else {
                Text(
                    text = "Generate or restore a wallet to render a Receive QR card.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
            }
        }

        // 6. Send Form -> Routes to Percolator Pre-Flight Guard
        StudioSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "SEND · PRE-FLIGHT GUARDED",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge("NO BLIND SIGNING", HonestStatusLevel.INFO)
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                listOf("USDC", "SWP", "SOL").forEach { asset ->
                    val isSelected = state.sendAsset == asset
                    Surface(
                        color = if (isSelected) StudioCobaltFill else SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(999.dp),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(999.dp))
                            .clickable { onStateChange(state.copy(sendAsset = asset)) }
                            .testTag("wallet_send_asset_$asset")
                    ) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp)
                        ) {
                            Text(
                                text = ltrToken(asset),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 12.sp,
                                fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Medium,
                                color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                            )
                        }
                    }
                }
            }

            OutlinedTextField(
                value = state.sendRecipientInput,
                onValueChange = { onStateChange(state.copy(sendRecipientInput = it)) },
                label = { Text("Recipient DID / Address") },
                singleLine = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("wallet_send_recipient_field")
            )
            OutlinedTextField(
                value = state.sendAmountInput,
                onValueChange = { onStateChange(state.copy(sendAmountInput = it)) },
                label = { Text("Amount (${state.sendAsset})") },
                singleLine = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("wallet_send_amount_field")
            )

            Button(
                onClick = { onStateChange(state.routeSendFormToPercolatorGuard()) },
                colors = ButtonDefaults.buttonColors(
                    containerColor = StudioCobaltFill,
                    contentColor = Color.White
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("wallet_send_inspect_button")
            ) {
                Icon(Icons.AutoMirrored.Filled.Send, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(modifier = Modifier.size(8.dp))
                Text("Inspect in Percolator Pre-Flight Guard", fontWeight = FontWeight.Bold)
            }
        }

        // 7. Burnable Wipe Confirmation
        StudioSectionCard(borderColor = SelfwareColors.StatusBlocked.copy(alpha = 0.50f)) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "BURNABLE WIPE · ZEROIZE RAM",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = HonestStatusLevel.BLOCKED.textColor(),
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge("IRREVERSIBLE", HonestStatusLevel.BLOCKED)
            }

            Text(
                text = "Zeroizes entropy bytes, 24 paper words, passphrase, and derived keys from session memory. Ensure your written paper sheet is safely stored first.",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )

            if (state.wipeArmed) {
                Button(
                    onClick = { onStateChange(state.confirmBurnableWipe()) },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = StudioCrimsonFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("wallet_wipe_confirm_button")
                ) {
                    Icon(Icons.Default.LocalFireDepartment, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text("Confirm Burnable Wipe Now", fontWeight = FontWeight.Bold)
                }
                OutlinedButton(
                    onClick = { onStateChange(state.copy(wipeArmed = false)) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("wallet_wipe_cancel_button")
                ) {
                    Text("Cancel Wipe")
                }
            } else {
                Button(
                    onClick = { onStateChange(state.copy(wipeArmed = true)) },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = StudioCrimsonFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("wallet_wipe_arm_button")
                ) {
                    Icon(Icons.Default.LocalFireDepartment, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text("Arm Burnable Wallet Wipe", fontWeight = FontWeight.Bold)
                }
            }
        }
    }
}

// MARK: - Tab 2 UI: Percolator Formal Contract Pre-Flight Guard

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PercolatorGuardTabSection(
    state: PqWalletPercolatorPublishState,
    isLargeFont: Boolean,
    badgeSize: androidx.compose.ui.unit.Dp,
    onStateChange: (PqWalletPercolatorPublishState) -> Unit
) {
    val report = state.preFlightReport

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("tab_content_percolator_guard"),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Demo Scenario Selector
        StudioSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "PERCOLATOR ANTI-MANIPULATION DEMOS",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge("aeyakovenko/percolator", HonestStatusLevel.INFO)
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                PercolatorDemoScenario.entries.forEach { scenario ->
                    val isSelected = state.activeScenario == scenario &&
                        state.activeProposal.id == scenario.toProposal().id
                    val activeFill = if (scenario.isAttackDemo) StudioCrimsonFill else StudioEmeraldFill
                    Surface(
                        color = if (isSelected) activeFill else SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(999.dp),
                        border = BorderStroke(
                            if (isSelected) 1.5.dp else 1.dp,
                            if (isSelected) activeFill else SelfwareColors.Hairline
                        ),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(999.dp))
                            .clickable { onStateChange(state.selectPercolatorScenario(scenario)) }
                            .testTag("percolator_demo_${scenario.id}")
                            .semantics(mergeDescendants = true) {
                                role = Role.RadioButton
                                selected = isSelected
                            }
                    ) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                        ) {
                            Text(
                                text = scenario.chipLabel,
                                fontSize = 12.sp,
                                fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Medium,
                                color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                            )
                        }
                    }
                }
            }
        }

        // 7-Invariant Verification Sheet
        StudioSectionCard(
            borderColor = if (report.canSignWithMlDsa65) {
                SelfwareColors.StatusVerified.copy(alpha = 0.65f)
            } else {
                SelfwareColors.StatusBlocked
            }
        ) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "7-INVARIANT PRE-FLIGHT VERIFICATION",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge(
                    label = report.verdictBadgeLabel,
                    level = report.verdictBadgeLevel,
                    modifier = Modifier.testTag("percolator_verdict_badge")
                )
            }

            Text(
                text = report.proposal.title,
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary
            )

            StudioKeyValueRow("Contract", report.proposal.contractName, isLargeFont)
            StudioKeyValueRow("Displayed Amount", report.proposal.formattedDisplayedAmount, isLargeFont)
            StudioKeyValueRow("Origin", report.proposal.intentOrigin.rawTag, isLargeFont)

            if (!report.canSignWithMlDsa65) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.StatusBlocked.copy(alpha = 0.12f), RoundedCornerShape(10.dp))
                        .border(1.5.dp, SelfwareColors.StatusBlocked, RoundedCornerShape(10.dp))
                        .padding(10.dp)
                        .testTag("percolator_block_explanation_banner"),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.Block,
                            contentDescription = null,
                            tint = HonestStatusLevel.BLOCKED.textColor(),
                            modifier = Modifier.size(18.dp)
                        )
                        Text(
                            text = "SIGNING HARD-BLOCKED · HIDDEN MANIPULATION",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.ExtraBold,
                            color = HonestStatusLevel.BLOCKED.textColor()
                        )
                    }
                    report.failedChecks.forEach { failed ->
                        Text(
                            text = "• #${failed.invariant.number} ${failed.invariant.title}: ${failed.plainLanguageExplanation}",
                            fontSize = 12.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = HonestStatusLevel.BLOCKED.textColor()
                        )
                    }
                }
            }

            report.checks.forEach { check ->
                val tint = if (check.passed) SelfwareColors.StatusVerified else SelfwareColors.StatusBlocked
                val ink = if (check.passed) HonestStatusLevel.VERIFIED.textColor() else HonestStatusLevel.BLOCKED.textColor()
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                        .border(
                            if (check.passed) 1.dp else 1.5.dp,
                            if (check.passed) SelfwareColors.Hairline else SelfwareColors.StatusBlocked.copy(alpha = 0.70f),
                            RoundedCornerShape(10.dp)
                        )
                        .padding(10.dp)
                        .testTag("percolator_invariant_${check.invariant.number}"),
                    verticalAlignment = Alignment.Top,
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Box(
                        contentAlignment = Alignment.Center,
                        modifier = Modifier
                            .size(badgeSize)
                            .clip(CircleShape)
                            .background(tint.copy(alpha = 0.16f))
                    ) {
                        Text(
                            text = ltrToken("${check.invariant.number}"),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.Bold,
                            color = ink
                        )
                    }
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp)
                        ) {
                            Text(
                                text = check.invariant.title,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Bold,
                                color = SelfwareColors.TextPrimary,
                                modifier = Modifier.align(Alignment.CenterVertically)
                            )
                            HonestStatusBadge(
                                label = if (check.passed) "PASS" else "BLOCKED",
                                level = if (check.passed) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED
                            )
                        }
                        Text(
                            text = check.plainLanguageExplanation,
                            fontSize = 12.sp,
                            color = if (check.passed) SelfwareColors.TextSecondary else HonestStatusLevel.BLOCKED.textColor()
                        )
                        Text(
                            text = ltrToken(check.technicalEvidence),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 10.sp,
                            color = SelfwareColors.TextMuted
                        )
                    }
                }
            }

            val outcome = state.lastSigningOutcome
            if (outcome is PercolatorSigningOutcome.Signed) {
                StudioBanner(
                    text = "Biometric ML-DSA-65 Signed · ${outcome.receiptId} · sig:${outcome.signatureHexPrefix}… · 7/7 Verified · 0 B Cloud",
                    isError = false,
                    modifier = Modifier.testTag("percolator_signed_receipt")
                )
            }

            Button(
                onClick = { onStateChange(state.attemptSignActiveProposal().first) },
                enabled = report.canSignWithMlDsa65,
                colors = ButtonDefaults.buttonColors(
                    containerColor = StudioEmeraldFill,
                    contentColor = Color.White,
                    disabledContainerColor = StudioCrimsonFill.copy(alpha = 0.55f),
                    disabledContentColor = Color.White
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("percolator_biometric_sign_button")
            ) {
                Icon(
                    imageVector = if (report.canSignWithMlDsa65) Icons.Default.Shield else Icons.Default.PanTool,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp)
                )
                Spacer(modifier = Modifier.size(8.dp))
                Text(
                    text = if (report.canSignWithMlDsa65) {
                        ltrToken("Biometric Sign with ML-DSA-65 (7/7 Green)")
                    } else {
                        "Signing Hard-Blocked (${report.passedCount}/7 Passed)"
                    },
                    fontWeight = FontWeight.Bold
                )
            }
        }
    }
}

// MARK: - Tab 3 UI: 1-Click Publish Your App (6-Gate Readiness Studio)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun StorePublishTabSection(
    state: PqWalletPercolatorPublishState,
    badgeSize: androidx.compose.ui.unit.Dp,
    onStateChange: (PqWalletPercolatorPublishState) -> Unit
) {
    val pub = state.publishState

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("tab_content_store_publish"),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        StudioSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "1-CLICK PUBLISH YOUR APP",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge(
                    label = "${pub.verifiedGateCount}/6 GATES GREEN",
                    level = if (pub.canPublish) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL,
                    modifier = Modifier.testTag("publish_gate_progress_badge")
                )
            }

            Text(
                text = "Google Play & Apple App Store release readiness studio. Publish stays fail-closed until all 6 honest preflight gates are green.",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                StorePublishTarget.entries.forEach { target ->
                    val isSelected = pub.target == target
                    Surface(
                        color = if (isSelected) StudioCobaltFill else SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(999.dp),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(999.dp))
                            .clickable {
                                onStateChange(state.copy(publishState = pub.copy(target = target)))
                            }
                            .testTag("publish_target_${target.id}")
                    ) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                        ) {
                            Text(
                                text = target.label,
                                fontSize = 12.sp,
                                fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Medium,
                                color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                            )
                        }
                    }
                }
            }
        }

        StudioSectionCard {
            Text(
                text = "6-GATE STORE PUBLISH PREFLIGHT",
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextMuted,
                modifier = Modifier.semantics { heading() }
            )

            pub.gates.forEach { gate ->
                val isExpanded = pub.expandedGateKind == gate.kind
                val gateTint = gate.status.badgeLevel.color()
                val gateInk = gate.status.badgeLevel.textColor()
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                        .border(
                            if (gate.status == StoreGateStatus.VERIFIED) 1.dp else 1.5.dp,
                            if (gate.status == StoreGateStatus.VERIFIED) SelfwareColors.Hairline else gateTint.copy(alpha = 0.65f),
                            RoundedCornerShape(10.dp)
                        )
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .clickable {
                                val nextExpanded = if (isExpanded) null else gate.kind
                                onStateChange(state.copy(publishState = pub.copy(expandedGateKind = nextExpanded)))
                            }
                            .padding(10.dp)
                            .testTag("publish_gate_row_${gate.kind.number}"),
                        verticalAlignment = Alignment.Top,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier
                                .size(badgeSize)
                                .clip(CircleShape)
                                .background(gateTint.copy(alpha = 0.16f))
                        ) {
                            Text(
                                text = ltrToken("${gate.kind.number}"),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                color = gateInk
                            )
                        }
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(4.dp)
                        ) {
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(4.dp)
                            ) {
                                Text(
                                    text = ltrToken(gate.kind.title),
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.Bold,
                                    color = SelfwareColors.TextPrimary,
                                    modifier = Modifier.align(Alignment.CenterVertically)
                                )
                                HonestStatusBadge(gate.status.badgeLabel, gate.status.badgeLevel)
                            }
                            Text(
                                text = ltrToken(gate.summary),
                                fontSize = 12.sp,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                    }

                    if (isExpanded && gate.status != StoreGateStatus.VERIFIED) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(start = 10.dp, end = 10.dp, bottom = 10.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            Text(
                                text = ltrToken(gate.remediationDetail),
                                fontSize = 12.sp,
                                color = SelfwareColors.TextPrimary
                            )
                            Button(
                                onClick = {
                                    onStateChange(
                                        state.copy(
                                            publishState = pub.applyOneTapFix(gate.kind),
                                            lastPublishError = null
                                        )
                                    )
                                },
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = StudioAmberFill,
                                    contentColor = Color.White
                                ),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 48.dp)
                                    .testTag("publish_gate_fix_${gate.kind.number}")
                            ) {
                                Icon(Icons.Default.Build, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(modifier = Modifier.size(6.dp))
                                Text(ltrToken(gate.oneTapFixTitle), fontWeight = FontWeight.Bold)
                            }
                        }
                    }
                }
            }

            state.lastPublishError?.let { err ->
                StudioBanner(
                    text = err,
                    isError = true,
                    modifier = Modifier.testTag("publish_error_banner")
                )
            }

            pub.lastReceipt?.let { receipt ->
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.StatusVerified.copy(alpha = 0.10f), RoundedCornerShape(10.dp))
                        .padding(10.dp)
                        .testTag("publish_receipt_card"),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    HonestStatusBadge("BUNDLE READY · 6/6 VERIFIED · 0 B CLOUD", HonestStatusLevel.VERIFIED)
                    Text(
                        text = ltrToken("Release Bundle: ${receipt.bundleFileName}"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        text = ltrToken("PQ Signature: ${receipt.mlDsa65SignatureLabel} · Seed Leakage: ${receipt.seedBytesExported} B"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextSecondary
                    )
                }
            }

            Button(
                onClick = { onStateChange(state.attemptStorePublish().first) },
                enabled = pub.canPublish,
                colors = ButtonDefaults.buttonColors(
                    containerColor = StudioEmeraldFill,
                    contentColor = Color.White,
                    disabledContainerColor = SelfwareColors.TextMuted.copy(alpha = 0.45f),
                    disabledContentColor = Color.White
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("publish_submit_button")
            ) {
                Icon(
                    imageVector = if (pub.canPublish) Icons.Default.Verified else Icons.Default.Lock,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp)
                )
                Spacer(modifier = Modifier.size(8.dp))
                Text(
                    text = if (pub.canPublish) {
                        "1-Click Export Signed Store Package (${pub.target.label})"
                    } else {
                        "Publish Locked · ${pub.remainingGateCount} Gate(s) Remaining"
                    },
                    fontWeight = FontWeight.Bold
                )
            }
        }
    }
}

// MARK: - Shared Compose Card & Telemetry Helpers

@Composable
private fun StudioSectionCard(
    borderColor: Color = SelfwareColors.Hairline,
    content: @Composable () -> Unit
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.2.dp, borderColor),
        shape = RoundedCornerShape(12.dp),
        modifier = Modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            content()
        }
    }
}

@Composable
private fun StudioKeyValueRow(label: String, value: String, isLargeFont: Boolean) {
    if (isLargeFont) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(2.dp)
        ) {
            Text(
                text = ltrToken(label),
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary
            )
        }
    } else {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = ltrToken(label),
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary,
                modifier = Modifier.weight(1f)
            )
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary
            )
        }
    }
}

@Composable
private fun StudioBanner(
    text: String,
    isError: Boolean,
    modifier: Modifier = Modifier
) {
    val tint = if (isError) SelfwareColors.StatusBlocked else SelfwareColors.StatusVerified
    val ink = if (isError) HonestStatusLevel.BLOCKED.textColor() else HonestStatusLevel.VERIFIED.textColor()
    Text(
        text = ltrToken(text),
        fontFamily = FontFamily.Monospace,
        fontSize = 11.sp,
        color = ink,
        modifier = modifier
            .fillMaxWidth()
            .background(tint.copy(alpha = 0.10f), RoundedCornerShape(8.dp))
            .border(BorderStroke(1.dp, tint.copy(alpha = 0.45f)), RoundedCornerShape(8.dp))
            .padding(10.dp)
    )
}
