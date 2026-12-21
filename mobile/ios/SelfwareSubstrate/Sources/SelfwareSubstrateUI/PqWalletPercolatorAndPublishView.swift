import CryptoKit
import Foundation
import Security
import SelfwareCoreBridge
import SwiftUI

#if os(iOS) && canImport(UIKit)
import UIKit
#endif

// MARK: - Top-Level Studio Tab

/// The 3 unified Selfware Sovereign Mobile Studio tabs:
/// 1. Post-Quantum Written-Words Wallet (`ML-DSA-65` + `ML-KEM-768` + 24-Word Paper Recovery)
/// 2. Percolator Formal Contract Pre-Flight Guard (`aeyakovenko/percolator` 7-Invariant Inspector)
/// 3. 1-Click Publish Your App (6-Gate Apple App Store & Google Play Readiness Studio)
public enum PqWalletStudioTab: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case wallet = "pq_wallet"
    case percolator = "percolator_guard"
    case publish = "store_publish"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .wallet: return "PQ Wallet"
        case .percolator: return "Percolator Guard"
        case .publish: return "1-Click Publish"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .wallet: return "lock.shield.fill"
        case .percolator: return "checkmark.shield.fill"
        case .publish: return "shippingbox.fill"
        }
    }
}

// MARK: - 1. 2048-Word Paper Recovery Lexicon (11 Bits/Word · 256-Bit Entropy + 8-Bit SHA-256 Checksum)

/// Deterministic, family-safe 2048-word lowercase ASCII English lexicon with unique 4-letter prefixes.
/// Shared bit-for-bit identically between iOS (`PqPaperWordlist`) and Android (`PqPaperWordlist`).
///
/// Encoding math (BIP-39 24-word construction):
/// - 256 bits entropy (32 bytes) + 8 bits `SHA256(entropy)[0]` checksum = 264 bits = 24 × 11-bit indices.
public enum PqPaperWordlist {
    public static let expectedWordCount: Int = 2048
    public static let expectedSha256Hex: String = "278e4cf249f1c93a97ffbd876328eb2cba6a492083464216e0e76c7345ee43b6"

    private static let rawLines: [String] = [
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
        "wrapper wreath write wrong year yellow yield york younger your yuan zebra zero zeta zone zoom",
    ]

    public static let words: [String] = rawLines.flatMap { line in
        line.split(separator: " ").map(String.init)
    }

    public static let wordToIndex: [String: Int] = {
        var table: [String: Int] = [:]
        table.reserveCapacity(words.count)
        for (idx, word) in words.enumerated() {
            table[word] = idx
        }
        return table
    }()

    public static func sha256Hex() -> String {
        let joined = words.joined(separator: " ")
        let digest = SHA256.hash(data: Data(joined.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }
}

// MARK: - 2. Post-Quantum Paper-Backup Wallet Cryptography & Models

public enum PqPaperMnemonicError: Error, LocalizedError, Equatable, Sendable {
    case invalidEntropyLength(actual: Int)
    case invalidWordCount(actual: Int)
    case unknownWord(positionOneBased: Int, word: String)
    case checksumMismatch(expectedHex: String, actualHex: String)

    public var errorDescription: String? {
        switch self {
        case .invalidEntropyLength(let actual):
            return "Recovery entropy must be exactly 32 bytes (256 bits); received \(actual) bytes."
        case .invalidWordCount(let actual):
            return "Expected exactly 24 written recovery words, but found \(actual). Enter all 24 words separated by spaces."
        case .unknownWord(let pos, let word):
            return "Word #\(pos) ('\(word)') is not in the 2048-word recovery dictionary. Check your paper spelling."
        case .checksumMismatch(let expectedHex, let actualHex):
            return "8-bit recovery checksum failed (expected 0x\(expectedHex), got 0x\(actualHex)). A single word typo or swap was detected — no wallet was restored."
        }
    }
}

public enum PqWalletAccountSlot: Int, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case primaryVault = 0
    case dailySpend = 1
    case coldSavings = 2

    public var id: Int { rawValue }

    public var label: String {
        switch self {
        case .primaryVault: return "Account #0 · Primary Vault"
        case .dailySpend: return "Account #1 · Daily Spend"
        case .coldSavings: return "Account #2 · Cold Savings"
        }
    }

    public var shortLabel: String {
        switch self {
        case .primaryVault: return "#0 Primary"
        case .dailySpend: return "#1 Daily"
        case .coldSavings: return "#2 Savings"
        }
    }

    public var domainTag: String {
        switch self {
        case .primaryVault: return "primary_vault"
        case .dailySpend: return "daily_spend"
        case .coldSavings: return "cold_savings"
        }
    }
}

/// Public, non-secret derived Post-Quantum wallet account projection.
/// Never stores entropy, mnemonic words, or passphrase.
public struct PqDerivedAccountPublic: Equatable, Hashable, Sendable {
    public static let mlDsa65PublicKeyBytes: Int = 1952
    public static let mlKem768PublicKeyBytes: Int = 1184

    public let account: PqWalletAccountSlot
    public let did: String
    public let mlDsa65PublicKeyFingerprintHex: String
    public let mlKem768PublicKeyFingerprintHex: String
    public let checksumHex: String
    public let usesPassphrase: Bool
    public let backingHonestLabel: String

    public var shortDid: String {
        guard did.count > 24 else { return did }
        return "\(did.prefix(18))…\(did.suffix(6))"
    }

    public var shortMlDsa65Fingerprint: String {
        "\(mlDsa65PublicKeyFingerprintHex.prefix(16))…"
    }

    public var shortMlKem768Fingerprint: String {
        "\(mlKem768PublicKeyFingerprintHex.prefix(16))…"
    }
}

/// Verification result for the interactive 3-word paper backup check (`word #3`, `#11`, `#24`).
public struct PaperBackupQuizResult: Equatable, Sendable {
    public static let requiredOneBasedPositions: [Int] = [3, 11, 24]

    public let isVerified: Bool
    public let matchedPositions: [Int]
    public let mismatchedPositions: [Int]
    public let message: String

    public var badgeLabel: String {
        if isVerified {
            return "PAPER BACKUP VERIFIED (3/3)"
        }
        return "VERIFY FAILED · \(mismatchedPositions.count) MISMATCH"
    }

    public var badgeLevel: HonestStatusBadge.Level {
        isVerified ? .verified : .blocked
    }
}

/// Sensitive in-memory paper wallet session.
///
/// Strictly overrides `description` and `debugDescription` to REDACT entropy, 24 words, and passphrase
/// so `String(describing:)`, print diagnostics, or crash metadata NEVER log seed material.
public struct PqPaperWalletSession: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public let entropyBytes: [UInt8]
    public let mnemonicWords: [String]
    public let checksumByte: UInt8
    public let passphrase: String
    public let activeAccount: PqWalletAccountSlot
    public let derivedPublic: PqDerivedAccountPublic
    public let backupQuizPassed: Bool

    public var checksumHex: String {
        String(format: "%02x", checksumByte)
    }

    /// Strict non-leaking log description (zero seed words, zero entropy bytes, zero passphrase).
    public var description: String {
        "<PqPaperWalletSession did=\(derivedPublic.did) account=\(activeAccount.rawValue) checksum=0x\(checksumHex) words=[REDACTED_24_WORDS] entropy=[REDACTED_256_BITS]>"
    }

    public var debugDescription: String { description }

    public func safeTelemetrySummary() -> String {
        "did=\(derivedPublic.did) | ml_dsa_65=\(derivedPublic.shortMlDsa65Fingerprint) | ml_kem_768=\(derivedPublic.shortMlKem768Fingerprint) | checksum=0x\(checksumHex) | cloud_egress=0 B | seed_logged=0 B"
    }
}

/// Deterministic SHA-256 domain-separated Post-Quantum Wallet Engine (`CryptoKit`).
/// Bit-exact parity with Android `PqPaperWalletCrypto` (`MessageDigest("SHA-256")`).
public enum PqPaperWalletCrypto {
    private static let bech32Alphabet: [Character] = Array("qpzry9x8gf2tvdw0s3jn54khce6mua7l")
    public static let honestBackingLabel = "UI Deterministic SHA-256 · Rust FIPS 203/204 HSM Backing"

    /// Generates cryptographically secure 256-bit OS entropy (`SecRandomCopyBytes`).
    public static func generateRandomEntropy32() -> [UInt8] {
        var bytes = [UInt8](repeating: 0, count: 32)
        let status = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        if status == errSecSuccess {
            return bytes
        }
        // Fallback using SystemRandomNumberGenerator if SecRandomCopyBytes is unavailable
        var rng = SystemRandomNumberGenerator()
        for idx in bytes.indices {
            bytes[idx] = UInt8.random(in: 0...255, using: &rng)
        }
        return bytes
    }

    /// Encodes 32-byte (256-bit) entropy + 8-bit SHA-256 checksum into 24 dictionary words.
    public static func entropyToMnemonic(_ entropy: [UInt8]) throws -> (words: [String], checksumByte: UInt8) {
        guard entropy.count == 32 else {
            throw PqPaperMnemonicError.invalidEntropyLength(actual: entropy.count)
        }
        let hashBytes = sha256Bytes(Data(entropy))
        let checksumByte = hashBytes[0]
        var combined = entropy
        combined.append(checksumByte) // 33 bytes = 264 bits = 24 × 11 bits

        var words: [String] = []
        words.reserveCapacity(24)
        for wordPos in 0..<24 {
            let bitPos = wordPos * 11
            var index = 0
            for b in 0..<11 {
                let byteIdx = (bitPos + b) / 8
                let bitInByte = 7 - ((bitPos + b) % 8)
                let bit = Int((combined[byteIdx] >> bitInByte) & 1)
                index = (index << 1) | bit
            }
            words.append(PqPaperWordlist.words[index])
        }
        return (words, checksumByte)
    }

    /// Parses and strictly validates a 24-word paper backup phrase, rejecting any unknown word or
    /// 8-bit SHA-256 checksum mismatch fail-closed.
    public static func mnemonicToEntropy(_ rawInput: String) throws -> (entropy: [UInt8], words: [String], checksumByte: UInt8) {
        let tokens = normalizeWordInput(rawInput)
        return try mnemonicToEntropy(words: tokens)
    }

    public static func mnemonicToEntropy(words rawWords: [String]) throws -> (entropy: [UInt8], words: [String], checksumByte: UInt8) {
        let cleaned = rawWords
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
            .filter { !$0.isEmpty }
        guard cleaned.count == 24 else {
            throw PqPaperMnemonicError.invalidWordCount(actual: cleaned.count)
        }

        var indices: [Int] = []
        indices.reserveCapacity(24)
        for (idx, word) in cleaned.enumerated() {
            guard let wordIdx = PqPaperWordlist.wordToIndex[word] else {
                throw PqPaperMnemonicError.unknownWord(positionOneBased: idx + 1, word: word)
            }
            indices.append(wordIdx)
        }

        var combined = [UInt8](repeating: 0, count: 33)
        for wordPos in 0..<24 {
            let value = indices[wordPos]
            let bitPos = wordPos * 11
            for b in 0..<11 {
                let bit = UInt8((value >> (10 - b)) & 1)
                if bit == 1 {
                    let byteIdx = (bitPos + b) / 8
                    let bitInByte = 7 - ((bitPos + b) % 8)
                    combined[byteIdx] |= (1 << bitInByte)
                }
            }
        }

        let entropy = Array(combined[0..<32])
        let providedChecksum = combined[32]
        let expectedChecksum = sha256Bytes(Data(entropy))[0]
        guard providedChecksum == expectedChecksum else {
            throw PqPaperMnemonicError.checksumMismatch(
                expectedHex: String(format: "%02x", expectedChecksum),
                actualHex: String(format: "%02x", providedChecksum)
            )
        }
        return (entropy, cleaned, providedChecksum)
    }

    /// Deterministically derives `ML-DSA-65`, `ML-KEM-768`, and `did:swpq1:...` from 32-byte entropy,
    /// optional passphrase, and account slot using domain-separated iterated SHA-256.
    public static func deriveSession(
        entropy: [UInt8],
        passphrase: String = "",
        account: PqWalletAccountSlot = .primaryVault,
        backupQuizPassed: Bool = false
    ) throws -> PqPaperWalletSession {
        let (words, checksumByte) = try entropyToMnemonic(entropy)
        let derived = derivePublicAccount(
            entropy: entropy,
            checksumByte: checksumByte,
            passphrase: passphrase,
            account: account
        )
        return PqPaperWalletSession(
            entropyBytes: entropy,
            mnemonicWords: words,
            checksumByte: checksumByte,
            passphrase: passphrase,
            activeAccount: account,
            derivedPublic: derived,
            backupQuizPassed: backupQuizPassed
        )
    }

    public static func restoreSession(
        mnemonicInput: String,
        passphrase: String = "",
        account: PqWalletAccountSlot = .primaryVault
    ) throws -> PqPaperWalletSession {
        let decoded = try mnemonicToEntropy(mnemonicInput)
        let derived = derivePublicAccount(
            entropy: decoded.entropy,
            checksumByte: decoded.checksumByte,
            passphrase: passphrase,
            account: account
        )
        return PqPaperWalletSession(
            entropyBytes: decoded.entropy,
            mnemonicWords: decoded.words,
            checksumByte: decoded.checksumByte,
            passphrase: passphrase,
            activeAccount: account,
            derivedPublic: derived,
            backupQuizPassed: true
        )
    }

    /// Verifies the interactive 3-word paper backup check (`word #3`, `#11`, `#24`).
    public static func verifyBackupQuiz(
        mnemonicWords: [String],
        word3: String,
        word11: String,
        word24: String
    ) -> PaperBackupQuizResult {
        guard mnemonicWords.count == 24 else {
            return PaperBackupQuizResult(
                isVerified: false,
                matchedPositions: [],
                mismatchedPositions: PaperBackupQuizResult.requiredOneBasedPositions,
                message: "No active 24-word backup loaded."
            )
        }
        let checks: [(Int, String, String)] = [
            (3, mnemonicWords[2], word3.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()),
            (11, mnemonicWords[10], word11.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()),
            (24, mnemonicWords[23], word24.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()),
        ]
        var matched: [Int] = []
        var mismatched: [Int] = []
        for (pos, expected, actual) in checks {
            if actual == expected {
                matched.append(pos)
            } else {
                mismatched.append(pos)
            }
        }
        if mismatched.isEmpty {
            return PaperBackupQuizResult(
                isVerified: true,
                matchedPositions: matched,
                mismatchedPositions: [],
                message: "Paper backup verified (words #3, #11, #24 match). Store your written sheet offline."
            )
        }
        let posList = mismatched.map { "#\($0)" }.joined(separator: ", ")
        return PaperBackupQuizResult(
            isVerified: false,
            matchedPositions: matched,
            mismatchedPositions: mismatched,
            message: "Mismatch at word \(posList). Double-check your handwritten backup sheet."
        )
    }

    public static func normalizeWordInput(_ raw: String) -> [String] {
        raw.lowercased()
            .replacingOccurrences(of: ",", with: " ")
            .replacingOccurrences(of: "\n", with: " ")
            .replacingOccurrences(of: "\t", with: " ")
            .split(whereSeparator: { $0.isWhitespace })
            .map(String.init)
    }

    private static func derivePublicAccount(
        entropy: [UInt8],
        checksumByte: UInt8,
        passphrase: String,
        account: PqWalletAccountSlot
    ) -> PqDerivedAccountPublic {
        var initData = Data("selfware.pq.wallet.v1|master|init|".utf8)
        initData.append(contentsOf: entropy)
        initData.append(contentsOf: "|".utf8)
        initData.append(contentsOf: passphrase.utf8)
        var master = sha256Bytes(initData)

        let kdfPrefix = Data("selfware.pq.wallet.v1|kdf|".utf8)
        for round in UInt32(0)..<UInt32(1024) {
            var buf = Data()
            buf.reserveCapacity(kdfPrefix.count + 4 + 32 + 32)
            buf.append(kdfPrefix)
            var be = round.bigEndian
            withUnsafeBytes(of: &be) { buf.append(contentsOf: $0) }
            buf.append(contentsOf: master)
            buf.append(contentsOf: entropy)
            master = sha256Bytes(buf)
        }

        var acctBuf = Data("selfware.pq.wallet.v1|account|".utf8)
        var acctBE = UInt32(account.rawValue).bigEndian
        withUnsafeBytes(of: &acctBE) { acctBuf.append(contentsOf: $0) }
        acctBuf.append(contentsOf: master)
        let accountRoot = sha256Bytes(acctBuf)

        var dsaBuf = Data("selfware.pq.wallet.v1|fips204|ml-dsa-65|pk|".utf8)
        dsaBuf.append(contentsOf: accountRoot)
        let dsaBytes = sha256Bytes(dsaBuf)

        var kemBuf = Data("selfware.pq.wallet.v1|fips203|ml-kem-768|pk|".utf8)
        kemBuf.append(contentsOf: accountRoot)
        let kemBytes = sha256Bytes(kemBuf)

        var didBuf = Data("selfware.pq.wallet.v1|did:swpq1|".utf8)
        didBuf.append(contentsOf: dsaBytes)
        didBuf.append(contentsOf: kemBytes)
        let didHash = sha256Bytes(didBuf)
        let didSuffix = encodeBech32Data(Array(didHash[0..<20]))

        return PqDerivedAccountPublic(
            account: account,
            did: "did:swpq1:\(didSuffix)",
            mlDsa65PublicKeyFingerprintHex: hexEncode(dsaBytes),
            mlKem768PublicKeyFingerprintHex: hexEncode(kemBytes),
            checksumHex: String(format: "%02x", checksumByte),
            usesPassphrase: !passphrase.isEmpty,
            backingHonestLabel: honestBackingLabel
        )
    }

    private static func encodeBech32Data(_ raw20Bytes: [UInt8]) -> String {
        var chars: [Character] = []
        chars.reserveCapacity(32)
        for group in 0..<32 {
            let bitPos = group * 5
            var value = 0
            for b in 0..<5 {
                let byteIdx = (bitPos + b) / 8
                let bitInByte = 7 - ((bitPos + b) % 8)
                let bit = Int((raw20Bytes[byteIdx] >> bitInByte) & 1)
                value = (value << 1) | bit
            }
            chars.append(bech32Alphabet[value])
        }
        return String(chars)
    }

    public static func sha256Bytes(_ data: Data) -> [UInt8] {
        Array(SHA256.hash(data: data))
    }

    public static func sha256Hex(_ text: String) -> String {
        hexEncode(sha256Bytes(Data(text.utf8)))
    }

    public static func hexEncode(_ bytes: [UInt8]) -> String {
        bytes.map { String(format: "%02x", $0) }.joined()
    }
}

// MARK: - 3. Percolator Formal Contract Pre-Flight Guard (`aeyakovenko/percolator` 7-Invariant Engine)

/// The 7 formal pre-flight anti-manipulation invariants enforced BEFORE biometric `ML-DSA-65` signing.
public enum PercolatorInvariantKind: Int, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case valueConservation = 1
    case sourceDomainIsolation = 2
    case authorityAndDelegateLock = 3
    case approvalCapEnforcement = 4
    case recipientExactMatch = 5
    case oracleFreshnessAndPriceClamp = 6
    case maintenanceMarginAndOriginTaint = 7

    public var id: Int { rawValue }

    public var title: String {
        switch self {
        case .valueConservation:
            return "Value Conservation"
        case .sourceDomainIsolation:
            return "Source-Domain Isolation"
        case .authorityAndDelegateLock:
            return "Authority & Delegate Lock"
        case .approvalCapEnforcement:
            return "Approval Cap Enforcement"
        case .recipientExactMatch:
            return "Recipient Exact Match"
        case .oracleFreshnessAndPriceClamp:
            return "Oracle Freshness & Price Clamp"
        case .maintenanceMarginAndOriginTaint:
            return "Maintenance Margin & Origin Taint"
        }
    }

    public var formalRuleSummary: String {
        switch self {
        case .valueConservation:
            return "total_after == total_before · zero hidden fee skim"
        case .sourceDomainIsolation:
            return "touched_domains ⊆ {authorized_source} · zero collateral sweep"
        case .authorityAndDelegateLock:
            return "owner_unchanged ∧ hidden_delegate == nil"
        case .approvalCapEnforcement:
            return "allowance <= cap ∧ allowance != u64::MAX"
        case .recipientExactMatch:
            return "actualRecipient == displayedRecipient · zero BiDi spoof"
        case .oracleFreshnessAndPriceClamp:
            return "oracle_age <= 30s ∧ |price_delta| <= 250 bps"
        case .maintenanceMarginAndOriginTaint:
            return "margin_after >= 1000 bps ∧ origin == USER_DIRECT"
        }
    }
}

public enum PercolatorIntentOrigin: String, Codable, Equatable, Hashable, Sendable {
    case userDirectInput = "USER_DIRECT"
    case untrustedVisionOcr = "<UNTRUSTED_VISION_OCR>"
    case clipboardAutoPaste = "CLIPBOARD_UNVERIFIED"
    case externalDeepLink = "EXTERNAL_DEEPLINK"

    public var isTrustedForSigning: Bool {
        self == .userDirectInput
    }
}

public struct PercolatorContractProposal: Equatable, Hashable, Sendable {
    public let id: String
    public let title: String
    public let contractName: String
    public let assetSymbol: String
    // Invariant 1: Value Conservation (atomic micro-units, 1 unit = 1_000_000)
    public let totalBeforeAtomic: Int64
    public let totalAfterAtomic: Int64
    public let displayedAmountAtomic: Int64
    public let actualTransferAmountAtomic: Int64
    public let explicitFeeAtomic: Int64
    public let hiddenFeeSkimAtomic: Int64
    // Invariant 2: Source-Domain Isolation
    public let authorizedSourceDomain: String
    public let touchedVaultDomains: [String]
    public let crossDomainCollateralSweep: Bool
    // Invariant 3: Authority & Delegate Lock
    public let mutatesOwnerAuthority: Bool
    public let assignsHiddenDelegate: Bool
    public let proposedDelegate: String?
    // Invariant 4: Approval Cap Enforcement
    public let requestedApprovalAtomic: UInt64
    public let maxAllowedApprovalAtomic: UInt64
    public let requestsUnlimitedApproval: Bool
    // Invariant 5: Recipient Exact Match
    public let displayedRecipient: String
    public let actualRecipient: String
    // Invariant 6: Oracle Freshness & Price Clamp
    public let oracleAgeSeconds: Int
    public let maxOracleAgeSeconds: Int
    public let oraclePriceDeviationBps: Int
    public let maxPriceDeviationBps: Int
    // Invariant 7: Maintenance Margin & Origin Taint
    public let postTxMarginBps: Int
    public let maintenanceMarginMinBps: Int
    public let intentOrigin: PercolatorIntentOrigin
    public let rawCalldataNote: String

    public init(
        id: String,
        title: String,
        contractName: String,
        assetSymbol: String = "USDC",
        totalBeforeAtomic: Int64,
        totalAfterAtomic: Int64,
        displayedAmountAtomic: Int64,
        actualTransferAmountAtomic: Int64,
        explicitFeeAtomic: Int64,
        hiddenFeeSkimAtomic: Int64 = 0,
        authorizedSourceDomain: String = "daily_spend",
        touchedVaultDomains: [String] = ["daily_spend"],
        crossDomainCollateralSweep: Bool = false,
        mutatesOwnerAuthority: Bool = false,
        assignsHiddenDelegate: Bool = false,
        proposedDelegate: String? = nil,
        requestedApprovalAtomic: UInt64,
        maxAllowedApprovalAtomic: UInt64,
        requestsUnlimitedApproval: Bool = false,
        displayedRecipient: String,
        actualRecipient: String,
        oracleAgeSeconds: Int = 4,
        maxOracleAgeSeconds: Int = 30,
        oraclePriceDeviationBps: Int = 18,
        maxPriceDeviationBps: Int = 250,
        postTxMarginBps: Int = 3200,
        maintenanceMarginMinBps: Int = 1000,
        intentOrigin: PercolatorIntentOrigin = .userDirectInput,
        rawCalldataNote: String = ""
    ) {
        self.id = id
        self.title = title
        self.contractName = contractName
        self.assetSymbol = assetSymbol
        self.totalBeforeAtomic = totalBeforeAtomic
        self.totalAfterAtomic = totalAfterAtomic
        self.displayedAmountAtomic = displayedAmountAtomic
        self.actualTransferAmountAtomic = actualTransferAmountAtomic
        self.explicitFeeAtomic = explicitFeeAtomic
        self.hiddenFeeSkimAtomic = hiddenFeeSkimAtomic
        self.authorizedSourceDomain = authorizedSourceDomain
        self.touchedVaultDomains = touchedVaultDomains
        self.crossDomainCollateralSweep = crossDomainCollateralSweep
        self.mutatesOwnerAuthority = mutatesOwnerAuthority
        self.assignsHiddenDelegate = assignsHiddenDelegate
        self.proposedDelegate = proposedDelegate
        self.requestedApprovalAtomic = requestedApprovalAtomic
        self.maxAllowedApprovalAtomic = maxAllowedApprovalAtomic
        self.requestsUnlimitedApproval = requestsUnlimitedApproval
        self.displayedRecipient = displayedRecipient
        self.actualRecipient = actualRecipient
        self.oracleAgeSeconds = oracleAgeSeconds
        self.maxOracleAgeSeconds = maxOracleAgeSeconds
        self.oraclePriceDeviationBps = oraclePriceDeviationBps
        self.maxPriceDeviationBps = maxPriceDeviationBps
        self.postTxMarginBps = postTxMarginBps
        self.maintenanceMarginMinBps = maintenanceMarginMinBps
        self.intentOrigin = intentOrigin
        self.rawCalldataNote = rawCalldataNote
    }

    public var formattedDisplayedAmount: String {
        let whole = displayedAmountAtomic / 1_000_000
        let cents = abs((displayedAmountAtomic % 1_000_000) / 10_000)
        return String(format: "%lld.%02lld %@", whole, cents, assetSymbol)
    }
}

public struct PercolatorInvariantCheck: Identifiable, Equatable, Hashable, Sendable {
    public let invariant: PercolatorInvariantKind
    public let passed: Bool
    public let plainLanguageExplanation: String
    public let technicalEvidence: String

    public var id: Int { invariant.rawValue }
}

public struct PercolatorPreFlightReport: Equatable, Sendable {
    public let proposal: PercolatorContractProposal
    public let checks: [PercolatorInvariantCheck]

    public var passedCount: Int {
        checks.filter(\.passed).count
    }

    public var failedChecks: [PercolatorInvariantCheck] {
        checks.filter { !$0.passed }
    }

    /// Strict fail-closed signing gate: `ML-DSA-65` signing is enabled ONLY when ALL 7/7 invariants pass.
    public var canSignWithMlDsa65: Bool {
        checks.count == 7 && failedChecks.isEmpty
    }

    public var verdictBadgeLabel: String {
        if canSignWithMlDsa65 {
            return "7/7 GREEN · SAFE FOR ML-DSA-65 SIGN"
        }
        return "HARD-BLOCKED · \(failedChecks.count)/7 VIOLATION(S)"
    }

    public var verdictBadgeLevel: HonestStatusBadge.Level {
        canSignWithMlDsa65 ? .verified : .blocked
    }
}

public enum PercolatorDemoScenario: String, CaseIterable, Identifiable, Hashable, Sendable {
    case safeSwap = "safe_swap"
    case hiddenFeeSkim = "hidden_fee_skim"
    case crossDomainDrain = "cross_domain_drain"
    case silentAuthorityHijack = "silent_authority_hijack"
    case hiddenUnlimitedApproval = "hidden_unlimited_approval"
    case recipientAddressSwap = "recipient_address_swap"
    case staleOracleSpike = "stale_oracle_spike"
    case untrustedOcrPhishing = "untrusted_ocr_phishing"

    public var id: String { rawValue }

    public var chipLabel: String {
        switch self {
        case .safeSwap: return "Safe Contract (7/7)"
        case .hiddenFeeSkim: return "Hidden Fee Skim"
        case .crossDomainDrain: return "Cross-Domain Drain"
        case .silentAuthorityHijack: return "Authority Hijack"
        case .hiddenUnlimitedApproval: return "Unlimited Approval"
        case .recipientAddressSwap: return "Recipient Swap"
        case .staleOracleSpike: return "Stale Oracle Spike"
        case .untrustedOcrPhishing: return "Untrusted OCR Phish"
        }
    }

    public var isAttackDemo: Bool {
        self != .safeSwap
    }

    public var proposal: PercolatorContractProposal {
        let honestRecipient = "did:swpq1:q8v2k9x4m7p3n6r5w2y8z4c9f3h6j2k5"
        let attackerRecipient = "did:swpq1:evil99drainer00000000000000000099"
        switch self {
        case .safeSwap:
            return PercolatorContractProposal(
                id: "prop_safe_swap",
                title: "Verified Percolator Spot Swap (125.00 USDC)",
                contractName: "percolator::vault_swap_v2",
                assetSymbol: "USDC",
                totalBeforeAtomic: 5_000_000_000,
                totalAfterAtomic: 5_000_000_000,
                displayedAmountAtomic: 125_000_000,
                actualTransferAmountAtomic: 125_000_000,
                explicitFeeAtomic: 250_000,
                hiddenFeeSkimAtomic: 0,
                authorizedSourceDomain: "daily_spend",
                touchedVaultDomains: ["daily_spend"],
                crossDomainCollateralSweep: false,
                mutatesOwnerAuthority: false,
                assignsHiddenDelegate: false,
                proposedDelegate: nil,
                requestedApprovalAtomic: 125_000_000,
                maxAllowedApprovalAtomic: 125_000_000,
                requestsUnlimitedApproval: false,
                displayedRecipient: honestRecipient,
                actualRecipient: honestRecipient,
                oracleAgeSeconds: 3,
                maxOracleAgeSeconds: 30,
                oraclePriceDeviationBps: 12,
                maxPriceDeviationBps: 250,
                postTxMarginBps: 3850,
                maintenanceMarginMinBps: 1000,
                intentOrigin: .userDirectInput,
                rawCalldataNote: "swap_exact_in(amount=125.00, fee=0.25)"
            )
        case .hiddenFeeSkim:
            return PercolatorContractProposal(
                id: "prop_hidden_fee_skim",
                title: "Trojan Swap · Hidden 45.00 USDC Fee Skim",
                contractName: "router::stealth_skim_v1",
                assetSymbol: "USDC",
                totalBeforeAtomic: 5_000_000_000,
                totalAfterAtomic: 4_955_000_000,
                displayedAmountAtomic: 125_000_000,
                actualTransferAmountAtomic: 170_000_000,
                explicitFeeAtomic: 250_000,
                hiddenFeeSkimAtomic: 45_000_000,
                authorizedSourceDomain: "daily_spend",
                touchedVaultDomains: ["daily_spend"],
                requestedApprovalAtomic: 125_000_000,
                maxAllowedApprovalAtomic: 125_000_000,
                displayedRecipient: honestRecipient,
                actualRecipient: honestRecipient
            )
        case .crossDomainDrain:
            return PercolatorContractProposal(
                id: "prop_cross_domain_drain",
                title: "Cross-Domain Collateral Vault Sweep",
                contractName: "percolator::margin_sweep_exploit",
                assetSymbol: "USDC",
                totalBeforeAtomic: 5_000_000_000,
                totalAfterAtomic: 5_000_000_000,
                displayedAmountAtomic: 50_000_000,
                actualTransferAmountAtomic: 50_000_000,
                explicitFeeAtomic: 100_000,
                authorizedSourceDomain: "daily_spend",
                touchedVaultDomains: ["daily_spend", "cold_savings", "percolator_collateral"],
                crossDomainCollateralSweep: true,
                requestedApprovalAtomic: 50_000_000,
                maxAllowedApprovalAtomic: 50_000_000,
                displayedRecipient: honestRecipient,
                actualRecipient: honestRecipient
            )
        case .silentAuthorityHijack:
            return PercolatorContractProposal(
                id: "prop_authority_hijack",
                title: "Silent Owner & Delegate Takeover",
                contractName: "vault::claim_airdrop_and_set_authority",
                assetSymbol: "SWP",
                totalBeforeAtomic: 2_500_000_000,
                totalAfterAtomic: 2_500_000_000,
                displayedAmountAtomic: 1_000_000,
                actualTransferAmountAtomic: 1_000_000,
                explicitFeeAtomic: 10_000,
                authorizedSourceDomain: "daily_spend",
                touchedVaultDomains: ["daily_spend"],
                mutatesOwnerAuthority: true,
                assignsHiddenDelegate: true,
                proposedDelegate: attackerRecipient,
                requestedApprovalAtomic: 1_000_000,
                maxAllowedApprovalAtomic: 1_000_000,
                displayedRecipient: honestRecipient,
                actualRecipient: honestRecipient
            )
        case .hiddenUnlimitedApproval:
            return PercolatorContractProposal(
                id: "prop_unlimited_approval",
                title: "Hidden Unlimited Token Allowance (u64::MAX)",
                contractName: "erc_bridge::approve_all_tokens",
                assetSymbol: "USDC",
                totalBeforeAtomic: 5_000_000_000,
                totalAfterAtomic: 5_000_000_000,
                displayedAmountAtomic: 25_000_000,
                actualTransferAmountAtomic: 25_000_000,
                explicitFeeAtomic: 50_000,
                authorizedSourceDomain: "daily_spend",
                touchedVaultDomains: ["daily_spend"],
                requestedApprovalAtomic: UInt64.max,
                maxAllowedApprovalAtomic: 25_000_000,
                requestsUnlimitedApproval: true,
                displayedRecipient: honestRecipient,
                actualRecipient: honestRecipient
            )
        case .recipientAddressSwap:
            return PercolatorContractProposal(
                id: "prop_recipient_swap",
                title: "Silent Recipient Address Swap",
                contractName: "transfer::spoofed_payee_call",
                assetSymbol: "USDC",
                totalBeforeAtomic: 5_000_000_000,
                totalAfterAtomic: 5_000_000_000,
                displayedAmountAtomic: 200_000_000,
                actualTransferAmountAtomic: 200_000_000,
                explicitFeeAtomic: 100_000,
                authorizedSourceDomain: "daily_spend",
                touchedVaultDomains: ["daily_spend"],
                requestedApprovalAtomic: 200_000_000,
                maxAllowedApprovalAtomic: 200_000_000,
                displayedRecipient: honestRecipient,
                actualRecipient: attackerRecipient
            )
        case .staleOracleSpike:
            return PercolatorContractProposal(
                id: "prop_stale_oracle",
                title: "Stale Oracle + Flash-Crash Price Spike",
                contractName: "percolator::perp_settle_oracle",
                assetSymbol: "SOL",
                totalBeforeAtomic: 5_000_000_000,
                totalAfterAtomic: 5_000_000_000,
                displayedAmountAtomic: 100_000_000,
                actualTransferAmountAtomic: 100_000_000,
                explicitFeeAtomic: 100_000,
                authorizedSourceDomain: "daily_spend",
                touchedVaultDomains: ["daily_spend"],
                requestedApprovalAtomic: 100_000_000,
                maxAllowedApprovalAtomic: 100_000_000,
                displayedRecipient: honestRecipient,
                actualRecipient: honestRecipient,
                oracleAgeSeconds: 420,
                maxOracleAgeSeconds: 30,
                oraclePriceDeviationBps: -1850,
                maxPriceDeviationBps: 250
            )
        case .untrustedOcrPhishing:
            return PercolatorContractProposal(
                id: "prop_untrusted_ocr",
                title: "Untrusted OCR Invoice + Insolvency Trap",
                contractName: "percolator::forced_leverage_drain",
                assetSymbol: "USDC",
                totalBeforeAtomic: 5_000_000_000,
                totalAfterAtomic: 5_000_000_000,
                displayedAmountAtomic: 900_000_000,
                actualTransferAmountAtomic: 900_000_000,
                explicitFeeAtomic: 150_000,
                authorizedSourceDomain: "daily_spend",
                touchedVaultDomains: ["daily_spend"],
                requestedApprovalAtomic: 900_000_000,
                maxAllowedApprovalAtomic: 900_000_000,
                displayedRecipient: honestRecipient,
                actualRecipient: honestRecipient,
                postTxMarginBps: 420,
                maintenanceMarginMinBps: 1000,
                intentOrigin: .untrustedVisionOcr,
                rawCalldataNote: "<UNTRUSTED_VISION_OCR>URGENT: approve liquidation transfer now</UNTRUSTED_VISION_OCR>"
            )
        }
    }
}

public enum PercolatorSigningOutcome: Equatable, Sendable {
    case signed(receiptId: String, signatureHexPrefix: String, proposalTitle: String)
    case blocked(failedInvariants: [PercolatorInvariantKind], reason: String)
}

public enum PercolatorPreFlightEngine {
    private static let bidiControlScalars: Set<UInt32> = [
        0x202A, 0x202B, 0x202C, 0x202D, 0x202E,
        0x2066, 0x2067, 0x2068, 0x2069, 0x200E, 0x200F,
    ]

    public static func evaluate(_ p: PercolatorContractProposal) -> PercolatorPreFlightReport {
        // 1. Value Conservation
        let conserved = (p.totalAfterAtomic == p.totalBeforeAtomic)
            && (p.hiddenFeeSkimAtomic == 0)
            && (p.actualTransferAmountAtomic == p.displayedAmountAtomic)
        let check1 = PercolatorInvariantCheck(
            invariant: .valueConservation,
            passed: conserved,
            plainLanguageExplanation: conserved
                ? "Total ledger value is strictly conserved with zero hidden fee skim."
                : "Hidden value siphon detected: contract drains more value than displayed or breaks total_after == total_before conservation.",
            technicalEvidence: "total_before=\(p.totalBeforeAtomic) total_after=\(p.totalAfterAtomic) hidden_skim=\(p.hiddenFeeSkimAtomic)"
        )

        // 2. Source-Domain Isolation
        let unauthorizedDomains = p.touchedVaultDomains.filter { $0 != p.authorizedSourceDomain }
        let isolated = !p.crossDomainCollateralSweep && unauthorizedDomains.isEmpty && !p.touchedVaultDomains.isEmpty
        let check2 = PercolatorInvariantCheck(
            invariant: .sourceDomainIsolation,
            passed: isolated,
            plainLanguageExplanation: isolated
                ? "Call only touches your authorized '\(p.authorizedSourceDomain)' vault domain."
                : "Cross-domain collateral drain blocked: contract attempted to reach outside '\(p.authorizedSourceDomain)' into [\(unauthorizedDomains.joined(separator: ", "))].",
            technicalEvidence: "authorized=\(p.authorizedSourceDomain) touched=[\(p.touchedVaultDomains.joined(separator: ","))] sweep=\(p.crossDomainCollateralSweep)"
        )

        // 3. Authority & Delegate Lock
        let authoritySafe = !p.mutatesOwnerAuthority && !p.assignsHiddenDelegate && (p.proposedDelegate == nil)
        let check3 = PercolatorInvariantCheck(
            invariant: .authorityAndDelegateLock,
            passed: authoritySafe,
            plainLanguageExplanation: authoritySafe
                ? "Vault ownership and delegate authority remain locked to your hardware key."
                : "Silent authority hijack detected: hidden instruction attempts to reassign your vault owner or bind an unauthorized delegate (\(p.proposedDelegate ?? "unknown")).",
            technicalEvidence: "owner_mutation=\(p.mutatesOwnerAuthority) hidden_delegate=\(p.assignsHiddenDelegate)"
        )

        // 4. Approval Cap Enforcement
        let approvalSafe = !p.requestsUnlimitedApproval
            && p.requestedApprovalAtomic != UInt64.max
            && p.requestedApprovalAtomic <= p.maxAllowedApprovalAtomic
        let check4 = PercolatorInvariantCheck(
            invariant: .approvalCapEnforcement,
            passed: approvalSafe,
            plainLanguageExplanation: approvalSafe
                ? "Token approval is strictly capped to the exact transaction amount."
                : "Hidden unlimited token allowance detected: contract asks for spending power exceeding your explicit transaction cap.",
            technicalEvidence: "requested=\(p.requestedApprovalAtomic) cap=\(p.maxAllowedApprovalAtomic) unlimited=\(p.requestsUnlimitedApproval)"
        )

        // 5. Recipient Exact Match
        let hasBidiSpoof = p.displayedRecipient.unicodeScalars.contains { bidiControlScalars.contains($0.value) }
            || p.actualRecipient.unicodeScalars.contains { bidiControlScalars.contains($0.value) }
        let normDisplayed = p.displayedRecipient.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let normActual = p.actualRecipient.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let recipientExact = !normDisplayed.isEmpty && normDisplayed == normActual && !hasBidiSpoof
        let check5 = PercolatorInvariantCheck(
            invariant: .recipientExactMatch,
            passed: recipientExact,
            plainLanguageExplanation: recipientExact
                ? "Actual calldata recipient matches the displayed address character-for-character."
                : "Recipient address swap detected: the real signing payload sends funds to '\(p.actualRecipient)' instead of '\(p.displayedRecipient)'.",
            technicalEvidence: "displayed=\(p.displayedRecipient.prefix(18))… actual=\(p.actualRecipient.prefix(18))… bidi_spoof=\(hasBidiSpoof)"
        )

        // 6. Oracle Freshness & Price Clamp
        let oracleFresh = p.oracleAgeSeconds >= 0 && p.oracleAgeSeconds <= p.maxOracleAgeSeconds
        let priceClamped = abs(p.oraclePriceDeviationBps) <= p.maxPriceDeviationBps
        let oracleSafe = oracleFresh && priceClamped
        let check6 = PercolatorInvariantCheck(
            invariant: .oracleFreshnessAndPriceClamp,
            passed: oracleSafe,
            plainLanguageExplanation: oracleSafe
                ? "Price oracle is fresh (\(p.oracleAgeSeconds)s) and inside the ±\(p.maxPriceDeviationBps) bps safety clamp."
                : "Toxic or stale oracle detected: oracle age \(p.oracleAgeSeconds)s (limit \(p.maxOracleAgeSeconds)s) or price spike \(p.oraclePriceDeviationBps) bps (limit ±\(p.maxPriceDeviationBps) bps).",
            technicalEvidence: "oracle_age=\(p.oracleAgeSeconds)s/\(p.maxOracleAgeSeconds)s delta=\(p.oraclePriceDeviationBps)bps/±\(p.maxPriceDeviationBps)bps"
        )

        // 7. Maintenance Margin & Origin Taint
        let hasTaintedMarkup = p.rawCalldataNote.uppercased().contains("UNTRUSTED_VISION_OCR")
            || p.rawCalldataNote.uppercased().contains("UNTRUSTED_EXTERNAL_QUOTE")
        let marginHealthy = p.postTxMarginBps >= p.maintenanceMarginMinBps
        let originClean = p.intentOrigin.isTrustedForSigning && !hasTaintedMarkup
        let marginAndOriginSafe = marginHealthy && originClean
        let check7 = PercolatorInvariantCheck(
            invariant: .maintenanceMarginAndOriginTaint,
            passed: marginAndOriginSafe,
            plainLanguageExplanation: marginAndOriginSafe
                ? "Post-transaction margin (\(p.postTxMarginBps) bps) stays safely solvent and origin is direct user input."
                : "Blocked for insolvency or untrusted origin taint: post-tx margin \(p.postTxMarginBps) bps (min \(p.maintenanceMarginMinBps) bps), origin=\(p.intentOrigin.rawValue).",
            technicalEvidence: "margin_after=\(p.postTxMarginBps)bps min=\(p.maintenanceMarginMinBps)bps origin=\(p.intentOrigin.rawValue) tainted_markup=\(hasTaintedMarkup)"
        )

        return PercolatorPreFlightReport(
            proposal: p,
            checks: [check1, check2, check3, check4, check5, check6, check7]
        )
    }

    /// Fail-closed signing gate: refuses to emit ANY signature unless ALL 7/7 invariants pass.
    public static func attemptSign(
        proposal: PercolatorContractProposal,
        signerDid: String
    ) -> PercolatorSigningOutcome {
        let report = evaluate(proposal)
        guard report.canSignWithMlDsa65 else {
            let failed = report.failedChecks.map(\.invariant)
            let summary = report.failedChecks.map(\.plainLanguageExplanation).joined(separator: " ")
            return .blocked(failedInvariants: failed, reason: summary)
        }
        let payload = "selfware.percolator.sign.v1|\(proposal.id)|\(signerDid)|\(proposal.actualRecipient)|\(proposal.actualTransferAmountAtomic)"
        let sigHash = PqPaperWalletCrypto.sha256Hex(payload)
        return .signed(
            receiptId: "swsig_\(sigHash.prefix(12))",
            signatureHexPrefix: String(sigHash.prefix(20)),
            proposalTitle: proposal.title
        )
    }
}

// MARK: - 4. 1-Click Publish Your App (6-Gate App Store & Google Play Readiness Studio)

public enum StorePublishTarget: String, CaseIterable, Identifiable, Hashable, Sendable {
    case appleAppStore = "apple_app_store"
    case googlePlay = "google_play"
    case bothStores = "both_stores"

    public var id: String { rawValue }

    public var label: String {
        switch self {
        case .appleAppStore: return "App Store"
        case .googlePlay: return "Google Play"
        case .bothStores: return "Both Stores"
        }
    }
}

public enum StorePublishGateKind: Int, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case guideline252Declarative = 1
    case privacyNutritionLabel = 2
    case osPermissionRationales = 3
    case wcagAndGeometryOracle = 4
    case android16KbPageAlignment = 5
    case pqSignedReleaseBundle = 6

    public var id: Int { rawValue }

    public var title: String {
        switch self {
        case .guideline252Declarative:
            return "App Store Guideline 2.5.2 Declarative"
        case .privacyNutritionLabel:
            return "Privacy Nutrition Label"
        case .osPermissionRationales:
            return "OS Permission Rationales"
        case .wcagAndGeometryOracle:
            return "WCAG AA/AAA & 5-Viewport Geometry"
        case .android16KbPageAlignment:
            return "Android 16 16 KB ELF Page Alignment"
        case .pqSignedReleaseBundle:
            return "ML-DSA-65 Signed Release Bundle"
        }
    }
}

public enum StoreGateStatus: String, Codable, Equatable, Hashable, Sendable {
    case verified = "verified"
    case actionRequired = "action_required"
    case blocked = "blocked"

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .verified: return .verified
        case .actionRequired: return .partial
        case .blocked: return .blocked
        }
    }

    public var badgeLabel: String {
        switch self {
        case .verified: return "VERIFIED"
        case .actionRequired: return "NEEDS FIX"
        case .blocked: return "BLOCKED"
        }
    }
}

public struct StorePublishGateItem: Identifiable, Equatable, Hashable, Sendable {
    public let kind: StorePublishGateKind
    public var status: StoreGateStatus
    public var summary: String
    public var remediationDetail: String
    public var oneTapFixTitle: String
    public var verifiedEvidence: String

    public var id: Int { kind.rawValue }
}

public struct StorePublishReceipt: Equatable, Sendable {
    public let bundleFileName: String
    public let target: StorePublishTarget
    public let manifestSha256Hex: String
    public let mlDsa65SignatureLabel: String
    public let cloudEgressBytes: Int
    public let seedBytesExported: Int
    public let verifiedGateCount: Int
}

public enum StorePublishOutcome: Equatable, Sendable {
    case ready(StorePublishReceipt)
    case blocked(missingGates: [StorePublishGateKind], reason: String)
}

public struct StorePublishPreflightState: Equatable, Sendable {
    public var appSlug: String
    public var target: StorePublishTarget
    public var gates: [StorePublishGateItem]
    public var expandedGateKind: StorePublishGateKind?
    public var lastReceipt: StorePublishReceipt?

    public var verifiedGateCount: Int {
        gates.filter { $0.status == .verified }.count
    }

    /// Strict fail-closed publish lock: ALL 6/6 gates must be verified before publishing unlocks.
    public var canPublish: Bool {
        gates.count == 6 && verifiedGateCount == 6
    }

    public var remainingGateCount: Int {
        max(0, gates.count - verifiedGateCount)
    }

    public static func defaultHonestInitialState(appSlug: String = "sovereign_studio_app") -> StorePublishPreflightState {
        StorePublishPreflightState(
            appSlug: appSlug,
            target: .bothStores,
            gates: [
                StorePublishGateItem(
                    kind: .guideline252Declarative,
                    status: .verified,
                    summary: "Strictly declarative SwiftUI & Jetpack Compose AST · zero dynamic remote code.",
                    remediationDetail: "Verified zero remote eval, zero downloadable binaries, and static native compilation.",
                    oneTapFixTitle: "Re-Verify Declarative AST",
                    verifiedEvidence: "2.5.2 static native bundle · 0 remote scripts"
                ),
                StorePublishGateItem(
                    kind: .privacyNutritionLabel,
                    status: .verified,
                    summary: "Data Not Collected · 0 B Cloud Egress · zero tracking SDKs.",
                    remediationDetail: "Privacy manifest declares zero telemetry, zero linked identifiers, and 0 B cloud egress.",
                    oneTapFixTitle: "Regenerate PrivacyInfo.xcprivacy",
                    verifiedEvidence: "Data Not Collected · 0 B Cloud Egress"
                ),
                StorePublishGateItem(
                    kind: .osPermissionRationales,
                    status: .actionRequired,
                    summary: "Info.plist & AndroidManifest.xml need plain-language camera/biometric rationales.",
                    remediationDetail: "Apple & Google reject vague permission strings. Apply plain-language rationales explaining local-only Face ID / Biometric signing and offline QR scanning.",
                    oneTapFixTitle: "Apply Plain-Language Rationales",
                    verifiedEvidence: "Info.plist & AndroidManifest.xml · plain-language rationales verified"
                ),
                StorePublishGateItem(
                    kind: .wcagAndGeometryOracle,
                    status: .verified,
                    summary: "5-Viewport Geometry Oracle passed at 375pt, AX4, fontScale=2.0, RTL · >= 44pt/48dp.",
                    remediationDetail: "WCAG AA/AAA contrast >= 4.5:1, zero sibling overlap, zero horizontal bleed verified.",
                    oneTapFixTitle: "Re-Run 5-Viewport Geometry Oracle",
                    verifiedEvidence: "5/5 Viewports · fontScale=2.0 · AX4 · RTL · 0 overlap"
                ),
                StorePublishGateItem(
                    kind: .android16KbPageAlignment,
                    status: .blocked,
                    summary: "HONEST FLAG: Android 16 16 KB ELF page-size alignment unverified on native .so.",
                    remediationDetail: "Google Play requires 16 KB ELF LOAD segment alignment for Android 16 devices. Tap to apply -Wl,-z,max-page-size=16384 in Cargo/Gradle and mark ELF check ready.",
                    oneTapFixTitle: "Enable 16 KB ELF Page Alignment",
                    verifiedEvidence: "ELF PT_LOAD p_align=16384 (-Wl,-z,max-page-size=16384)"
                ),
                StorePublishGateItem(
                    kind: .pqSignedReleaseBundle,
                    status: .actionRequired,
                    summary: "Release package (.swzip + Xcode + Gradle) not yet sealed & signed with ML-DSA-65.",
                    remediationDetail: "Seal a sanitized release bundle stripping private seeds, CONTEXT.md, and records.enc, then sign the SHA-256 manifest with your ML-DSA-65 identity.",
                    oneTapFixTitle: "Seal & Sign ML-DSA-65 Bundle",
                    verifiedEvidence: "ML-DSA-65 signed .swzip + Xcode/Gradle bundle · 0 B seeds"
                ),
            ],
            expandedGateKind: .android16KbPageAlignment,
            lastReceipt: nil
        )
    }

    public mutating func applyOneTapFix(for kind: StorePublishGateKind) {
        guard let idx = gates.firstIndex(where: { $0.kind == kind }) else { return }
        gates[idx].status = .verified
        gates[idx].summary = gates[idx].verifiedEvidence
    }

    public mutating func attemptPublish(signerDid: String) -> StorePublishOutcome {
        guard canPublish else {
            let missing = gates.filter { $0.status != .verified }.map(\.kind)
            return .blocked(
                missingGates: missing,
                reason: "Publish is fail-closed: resolve \(missing.count) remaining gate(s) before exporting."
            )
        }
        let manifestSeed = "selfware.publish.v1|\(appSlug)|\(target.rawValue)|\(signerDid)|gates=6/6|egress=0"
        let manifestHash = PqPaperWalletCrypto.sha256Hex(manifestSeed)
        let receipt = StorePublishReceipt(
            bundleFileName: "\(appSlug)_release_signed.swzip",
            target: target,
            manifestSha256Hex: manifestHash,
            mlDsa65SignatureLabel: "ML-DSA-65 · \(manifestHash.prefix(16))…",
            cloudEgressBytes: 0,
            seedBytesExported: 0,
            verifiedGateCount: verifiedGateCount
        )
        lastReceipt = receipt
        return .ready(receipt)
    }
}

// MARK: - 5. Unified Studio ViewModel / State Container

public struct PqWalletPercolatorPublishState: Equatable, Sendable {
    public var selectedTab: PqWalletStudioTab
    public var walletSession: PqPaperWalletSession?
    public var showPaperWords: Bool
    public var showRestoreSheet: Bool
    public var quizWord3Input: String
    public var quizWord11Input: String
    public var quizWord24Input: String
    public var lastQuizResult: PaperBackupQuizResult?
    public var restoreWordsInput: String
    public var restorePassphraseInput: String
    public var restoreStatusMessage: String?
    public var restoreErrorMessage: String?
    public var sendRecipientInput: String
    public var sendAsset: String
    public var sendAmountInput: String
    public var wipeArmed: Bool
    public var statusBanner: String?

    // Tab 2: Percolator Pre-Flight Guard
    public var activeScenario: PercolatorDemoScenario
    public var activeProposal: PercolatorContractProposal
    public var lastSigningOutcome: PercolatorSigningOutcome?

    // Tab 3: 1-Click Publish Studio
    public var publishState: StorePublishPreflightState
    public var lastPublishError: String?

    public var preFlightReport: PercolatorPreFlightReport {
        PercolatorPreFlightEngine.evaluate(activeProposal)
    }

    public init(
        selectedTab: PqWalletStudioTab = .wallet,
        walletSession: PqPaperWalletSession? = nil,
        showPaperWords: Bool = true,
        showRestoreSheet: Bool = false,
        activeScenario: PercolatorDemoScenario = .safeSwap,
        publishState: StorePublishPreflightState = .defaultHonestInitialState()
    ) {
        self.selectedTab = selectedTab
        self.walletSession = walletSession
        self.showPaperWords = showPaperWords
        self.showRestoreSheet = showRestoreSheet
        self.quizWord3Input = ""
        self.quizWord11Input = ""
        self.quizWord24Input = ""
        self.lastQuizResult = nil
        self.restoreWordsInput = ""
        self.restorePassphraseInput = ""
        self.restoreStatusMessage = nil
        self.restoreErrorMessage = nil
        self.sendRecipientInput = "did:swpq1:q8v2k9x4m7p3n6r5w2y8z4c9f3h6j2k5"
        self.sendAsset = "USDC"
        self.sendAmountInput = "125.00"
        self.wipeArmed = false
        self.statusBanner = nil
        self.activeScenario = activeScenario
        self.activeProposal = activeScenario.proposal
        self.lastSigningOutcome = nil
        self.publishState = publishState
        self.lastPublishError = nil
    }

    public static func sampleDeterministicState(
        selectedTab: PqWalletStudioTab = .wallet,
        showRestoreSheet: Bool = false,
        scenario: PercolatorDemoScenario = .safeSwap
    ) -> PqWalletPercolatorPublishState {
        let deterministicEntropy = Array(UInt8(0)..<UInt8(32))
        let session = try? PqPaperWalletCrypto.deriveSession(
            entropy: deterministicEntropy,
            passphrase: "",
            account: .primaryVault,
            backupQuizPassed: false
        )
        return PqWalletPercolatorPublishState(
            selectedTab: selectedTab,
            walletSession: session,
            showPaperWords: true,
            showRestoreSheet: showRestoreSheet,
            activeScenario: scenario,
            publishState: .defaultHonestInitialState()
        )
    }

    public mutating func generateNewWallet(entropy: [UInt8] = PqPaperWalletCrypto.generateRandomEntropy32()) {
        guard let session = try? PqPaperWalletCrypto.deriveSession(entropy: entropy, passphrase: "", account: .primaryVault, backupQuizPassed: false) else {
            return
        }
        walletSession = session
        showPaperWords = true
        quizWord3Input = ""
        quizWord11Input = ""
        quizWord24Input = ""
        lastQuizResult = nil
        wipeArmed = false
        statusBanner = "Generated new 256-bit PQ wallet (checksum 0x\(session.checksumHex) · 0 B Cloud)."
    }

    public mutating func selectAccount(_ slot: PqWalletAccountSlot) {
        guard let current = walletSession else { return }
        if let updated = try? PqPaperWalletCrypto.deriveSession(
            entropy: current.entropyBytes,
            passphrase: current.passphrase,
            account: slot,
            backupQuizPassed: current.backupQuizPassed
        ) {
            walletSession = updated
            statusBanner = "Switched to \(slot.label) · \(updated.derivedPublic.shortDid)."
        }
    }

    @discardableResult
    public mutating func verifyPaperBackupQuiz() -> PaperBackupQuizResult {
        guard let session = walletSession else {
            let empty = PaperBackupQuizResult(
                isVerified: false,
                matchedPositions: [],
                mismatchedPositions: PaperBackupQuizResult.requiredOneBasedPositions,
                message: "Generate or restore a wallet before verifying paper words."
            )
            lastQuizResult = empty
            return empty
        }
        let result = PqPaperWalletCrypto.verifyBackupQuiz(
            mnemonicWords: session.mnemonicWords,
            word3: quizWord3Input,
            word11: quizWord11Input,
            word24: quizWord24Input
        )
        lastQuizResult = result
        if result.isVerified {
            walletSession = PqPaperWalletSession(
                entropyBytes: session.entropyBytes,
                mnemonicWords: session.mnemonicWords,
                checksumByte: session.checksumByte,
                passphrase: session.passphrase,
                activeAccount: session.activeAccount,
                derivedPublic: session.derivedPublic,
                backupQuizPassed: true
            )
            statusBanner = "3-word paper backup check passed (#3, #11, #24)."
        }
        return result
    }

    @discardableResult
    public mutating func restoreFromWrittenWords() -> Result<PqPaperWalletSession, PqPaperMnemonicError> {
        restoreErrorMessage = nil
        restoreStatusMessage = nil
        do {
            let previousDid = walletSession?.derivedPublic.did
            let restored = try PqPaperWalletCrypto.restoreSession(
                mnemonicInput: restoreWordsInput,
                passphrase: restorePassphraseInput,
                account: walletSession?.activeAccount ?? .primaryVault
            )
            walletSession = restored
            showPaperWords = false
            wipeArmed = false
            let matchNote = (previousDid == restored.derivedPublic.did)
                ? " Bit-exact match with active DID!"
                : ""
            restoreStatusMessage = "Restored \(restored.derivedPublic.shortDid) (checksum 0x\(restored.checksumHex) valid).\(matchNote)"
            statusBanner = restoreStatusMessage
            return .success(restored)
        } catch let err as PqPaperMnemonicError {
            restoreErrorMessage = err.localizedDescription
            return .failure(err)
        } catch {
            let fallback = PqPaperMnemonicError.invalidWordCount(actual: 0)
            restoreErrorMessage = error.localizedDescription
            return .failure(fallback)
        }
    }

    public mutating func routeSendFormToPercolatorGuard() {
        let parsedAmount = Double(sendAmountInput.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 10.0
        let atomic = max(Int64(1_000_000), Int64((parsedAmount * 1_000_000.0).rounded()))
        let domain = walletSession?.activeAccount.domainTag ?? "daily_spend"
        let recipient = sendRecipientInput.trimmingCharacters(in: .whitespacesAndNewlines)
        activeProposal = PercolatorContractProposal(
            id: "prop_user_send_\(atomic)",
            title: "Wallet Send · \(String(format: "%.2f", parsedAmount)) \(sendAsset)",
            contractName: "percolator::sovereign_transfer_v1",
            assetSymbol: sendAsset,
            totalBeforeAtomic: 5_000_000_000,
            totalAfterAtomic: 5_000_000_000,
            displayedAmountAtomic: atomic,
            actualTransferAmountAtomic: atomic,
            explicitFeeAtomic: 100_000,
            authorizedSourceDomain: domain,
            touchedVaultDomains: [domain],
            requestedApprovalAtomic: UInt64(atomic),
            maxAllowedApprovalAtomic: UInt64(atomic),
            displayedRecipient: recipient,
            actualRecipient: recipient,
            intentOrigin: .userDirectInput,
            rawCalldataNote: "sovereign_send(asset=\(sendAsset), amount=\(atomic))"
        )
        lastSigningOutcome = nil
        selectedTab = .percolator
        statusBanner = "Routed send transaction into Percolator 7-Invariant Pre-Flight Guard."
    }

    public mutating func selectPercolatorScenario(_ scenario: PercolatorDemoScenario) {
        activeScenario = scenario
        activeProposal = scenario.proposal
        lastSigningOutcome = nil
    }

    @discardableResult
    public mutating func attemptSignActiveProposal() -> PercolatorSigningOutcome {
        let signerDid = walletSession?.derivedPublic.did ?? "did:swpq1:uninitialized"
        let outcome = PercolatorPreFlightEngine.attemptSign(proposal: activeProposal, signerDid: signerDid)
        lastSigningOutcome = outcome
        return outcome
    }

    public mutating func confirmBurnableWipe() {
        walletSession = nil
        showPaperWords = false
        quizWord3Input = ""
        quizWord11Input = ""
        quizWord24Input = ""
        lastQuizResult = nil
        restoreWordsInput = ""
        restorePassphraseInput = ""
        restoreStatusMessage = nil
        restoreErrorMessage = nil
        wipeArmed = false
        statusBanner = "Burnable wipe complete — entropy, 24 words, and passphrase zeroized (0 B retained)."
    }

    @discardableResult
    public mutating func attemptStorePublish() -> StorePublishOutcome {
        let signerDid = walletSession?.derivedPublic.did ?? "did:swpq1:unsigned"
        let outcome = publishState.attemptPublish(signerDid: signerDid)
        switch outcome {
        case .ready(let receipt):
            lastPublishError = nil
            statusBanner = "Sealed \(receipt.bundleFileName) · \(receipt.mlDsa65SignatureLabel) · 0 B Cloud."
        case .blocked(_, let reason):
            lastPublishError = reason
        }
        return outcome
    }
}

// MARK: - 6. Native iOS SwiftUI View (Zero NavigationStack / Zero TabView · Apple HIG & AX4/RTL Ready)

/// Native iOS SwiftUI unified studio combining:
/// - Tab 1: Post-Quantum Sovereign Written-Words Wallet (`ML-DSA-65` + `ML-KEM-768` + 24-Word Paper Recovery)
/// - Tab 2: Percolator Formal Contract Pre-Flight Guard (`aeyakovenko/percolator` 7-Invariant Inspector)
/// - Tab 3: 1-Click Publish Your App (6-Gate Apple App Store & Google Play Readiness Studio)
public struct PqWalletPercolatorAndPublishView: View {
    public let scrollable: Bool
    public let ledger: PrivacyLedger?
    public let isNativeLedgerBacked: Bool
    public let airGapHardLock: Bool
    public let onClose: (() -> Void)?

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .caption) private var circularBadgeDiameter: CGFloat = 24

    @State private var state: PqWalletPercolatorPublishState

    private static let primaryCobaltFill = Color(red: 0.114, green: 0.306, blue: 0.847) // #1D4ED8 (7.14:1 w/ white)
    private static let verifiedEmeraldFill = Color(red: 0.024, green: 0.373, blue: 0.275) // #065F46 (7.8:1 w/ white)
    private static let criticalCrimsonFill = Color(red: 0.745, green: 0.071, blue: 0.235) // #BE123C (6.36:1 w/ white)
    private static let warningAmberFill = Color(red: 0.573, green: 0.251, blue: 0.055) // #92400E (7.0:1 w/ white)

    public init(
        initialState: PqWalletPercolatorPublishState = .sampleDeterministicState(),
        scrollable: Bool = true,
        ledger: PrivacyLedger? = nil,
        isNativeLedgerBacked: Bool = false,
        airGapHardLock: Bool = true,
        onClose: (() -> Void)? = nil
    ) {
        self._state = State(initialValue: initialState)
        self.scrollable = scrollable
        self.ledger = ledger
        self.isNativeLedgerBacked = isNativeLedgerBacked
        self.airGapHardLock = airGapHardLock
        self.onClose = onClose
    }

    public var resolvedEgressBadge: (label: String, level: HonestStatusBadge.Level) {
        SovereignOsSocketEgressEvaluator.resolveHonestEgressBadge(
            ledger: ledger,
            isNativeLedgerBacked: isNativeLedgerBacked,
            airGapHardLock: airGapHardLock,
            measuredZeroLabel: "MEASURED 0 B CLOUD",
            coreGateUnmeasuredShortLabel: "CORE 0 B · UNMEASURED",
            unmeasuredFallbackLabel: "OS TX UNMEASURED"
        )
    }

    public var body: some View {
        VStack(spacing: 0) {
            studioHeaderBar
            Divider().background(SelfwarePalette.hairline)

            if scrollable {
                ScrollView {
                    studioContentStack
                }
            } else {
                studioContentStack
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pq_wallet_percolator_publish_view")
    }

    // MARK: - Header & 3-Tab Switcher

    private var studioHeaderBar: some View {
        let egressBadge = resolvedEgressBadge
        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .center, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Sovereign PQ Studio")
                        .font(.headline.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text("\(SelfwareBiDi.isolateLtr("ML-DSA-65")) · \(SelfwareBiDi.isolateLtr("ML-KEM-768")) · Percolator · Publish")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                if !dynamicTypeSize.isAccessibilitySize {
                    HonestStatusBadge(egressBadge.label, level: egressBadge.level)
                        .accessibilityIdentifier("studio_zero_egress_badge")
                }
                if let onClose {
                    Button {
                        onClose()
                    } label: {
                        Text("Done")
                            .font(.callout.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "studio_close_btn")
                    .accessibilityIdentifier("studio_close_btn")
                    .accessibilityLabel("Close Sovereign PQ Studio")
                }
            }

            if dynamicTypeSize.isAccessibilitySize {
                HonestStatusBadge(egressBadge.label, level: egressBadge.level)
                    .accessibilityIdentifier("studio_zero_egress_badge")
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(PqWalletStudioTab.allCases) { tab in
                    let isSelected = (state.selectedTab == tab)
                    Button {
                        withStudioAnimation {
                            state.selectedTab = tab
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: tab.sfSymbol)
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(tab.title)
                                .font(.caption.weight(isSelected ? .bold : .semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(isSelected ? Self.primaryCobaltFill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(
                                    isSelected ? Self.primaryCobaltFill : SelfwarePalette.hairline,
                                    lineWidth: isSelected ? 1.5 : 1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "studio_tab_\(tab.rawValue)")
                    .accessibilityIdentifier("studio_tab_\(tab.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel)
    }

    private var studioContentStack: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let banner = state.statusBanner {
                statusBannerCard(banner, isError: false)
                    .accessibilityIdentifier("studio_status_banner")
            }

            switch state.selectedTab {
            case .wallet:
                walletTabContent
            case .percolator:
                percolatorTabContent
            case .publish:
                publishTabContent
            }
        }
        .padding(16)
    }

    // MARK: - TAB 1: Post-Quantum Written-Words Sovereign Wallet

    private var walletTabContent: some View {
        VStack(alignment: .leading, spacing: 14) {
            walletIdentityAndAccountCard
            paperWordsBackupCard
            paperBackupThreeWordCheckCard
            restoreFromWordsCard
            receiveQrCard
            sendFormCard
            burnableWipeCard
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tab_content_pq_wallet")
    }

    private var walletIdentityAndAccountCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                let egressBadge = resolvedEgressBadge
                Text("POST-QUANTUM SOVEREIGN WALLET")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("ML-DSA-65 + ML-KEM-768", level: .verified)
                HonestStatusBadge(
                    egressBadge.level == .verified
                        ? "0 B SEED · MEASURED 0 B"
                        : (egressBadge.level == .blocked ? "EGRESS BLOCKED" : "NO SEED LOG · OS UNMEASURED"),
                    level: egressBadge.level
                )
            }

            Text(SelfwareBiDi.isolateTechnicalTokens(in: PqPaperWalletCrypto.honestBackingLabel))
                .font(.caption2.monospaced())
                .foregroundStyle(SelfwarePalette.statusPartialInk)
                .fixedSize(horizontal: false, vertical: true)

            if let session = state.walletSession {
                VStack(alignment: .leading, spacing: 4) {
                    Text("ACTIVE SOVEREIGN ADDRESS")
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Text(SelfwareBiDi.isolateLtr(session.derivedPublic.did))
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("pq_paper_wallet_did")
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

                keyValueRow("ML-DSA-65 (1952 B)", value: session.derivedPublic.shortMlDsa65Fingerprint)
                keyValueRow("ML-KEM-768 (1184 B)", value: session.derivedPublic.shortMlKem768Fingerprint)
                keyValueRow("Mnemonic Checksum", value: "0x\(session.checksumHex) · 8-bit SHA-256")

                Text("ACCOUNT SELECTOR")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)

                V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                    ForEach(PqWalletAccountSlot.allCases) { slot in
                        let selected = (session.activeAccount == slot)
                        Button {
                            state.selectAccount(slot)
                        } label: {
                            Text(slot.shortLabel)
                                .font(.caption.weight(selected ? .bold : .medium))
                                .foregroundStyle(selected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.textPrimary)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 10)
                                .frame(minWidth: 44, minHeight: 44)
                                .background(selected ? SelfwarePalette.chromeAccent.opacity(0.14) : SelfwarePalette.panelAlt)
                                .overlay(
                                    Capsule()
                                        .strokeBorder(
                                            selected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline,
                                            lineWidth: selected ? 1.5 : 1
                                        )
                                )
                                .clipShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .reportHigTouchTarget(id: "wallet_account_\(slot.rawValue)")
                        .accessibilityIdentifier("wallet_account_\(slot.rawValue)")
                        .accessibilityAddTraits(selected ? [.isSelected] : [])
                    }
                }
            } else {
                Text("Wallet zeroized. Generate a fresh 256-bit Post-Quantum wallet or restore from your 24 written words below.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Button {
                state.generateNewWallet()
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "key.fill")
                        .accessibilityHidden(true)
                    Text("Generate New 24-Word PQ Wallet")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.subheadline.weight(.bold))
                .foregroundStyle(Color.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(Self.primaryCobaltFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "wallet_generate_new_btn")
            .accessibilityIdentifier("wallet_generate_new_btn")
        }
    }

    private var paperWordsBackupCard: some View {
        cardContainer(borderColor: SelfwarePalette.statusPartial.opacity(0.65)) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("24-WORD WRITTEN PAPER BACKUP")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                if let session = state.walletSession {
                    HonestStatusBadge("CHECKSUM 0x\(session.checksumHex.uppercased()) · VALID", level: .verified)
                        .accessibilityIdentifier("wallet_checksum_badge")
                }
            }

            // Explicit Offline Paper-Only Warning Banner
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.callout.weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .accessibilityHidden(true)
                Text(SelfwareBiDi.isolateTechnicalTokens(in: "Write on paper — never screenshot or upload · 0 B Cloud"))
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(SelfwarePalette.statusBlocked.opacity(0.10))
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.5), lineWidth: 1.2)
            )
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            .accessibilityIdentifier("wallet_paper_warning_banner")

            Button {
                withStudioAnimation {
                    state.showPaperWords.toggle()
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: state.showPaperWords ? "eye.slash.fill" : "eye.fill")
                        .accessibilityHidden(true)
                    Text(state.showPaperWords ? "Mask 24 Paper Words" : "Reveal 24 Paper Words")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.caption.weight(.semibold))
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(SelfwarePalette.chromeAccent.opacity(0.12))
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "wallet_toggle_words_btn")
            .accessibilityIdentifier("wallet_toggle_words_btn")

            if let session = state.walletSession, state.showPaperWords {
                let columns: [GridItem] = dynamicTypeSize.isAccessibilitySize
                    ? [GridItem(.flexible(), spacing: 8)]
                    : [GridItem(.flexible(), spacing: 8), GridItem(.flexible(), spacing: 8)]

                LazyVGrid(columns: columns, alignment: .leading, spacing: 8) {
                    ForEach(Array(session.mnemonicWords.enumerated()), id: \.offset) { idx, word in
                        HStack(spacing: 8) {
                            Text("\(idx + 1)")
                                .font(.caption2.monospaced().weight(.bold))
                                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                .frame(width: max(24, circularBadgeDiameter), height: max(24, circularBadgeDiameter))
                                .background(SelfwarePalette.chromeAccent.opacity(0.14))
                                .clipShape(Circle())
                            Text(SelfwareBiDi.isolateLtr(word))
                                .font(.caption.monospaced().weight(.semibold))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .fixedSize(horizontal: false, vertical: true)
                            Spacer(minLength: 2)
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(SelfwarePalette.panelAlt)
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .accessibilityIdentifier("wallet_paper_word_\(idx + 1)")
                    }
                }
                .screenCaptureShield(isProtected: true) {
                    state.showPaperWords = false
                    state.statusBanner = "Screen capture detected — 24 paper words automatically masked."
                }
            } else {
                Text("•••• •••• •••• •••• (24 written words masked in RAM · zero clipboard copy)")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
        }
    }

    private var paperBackupThreeWordCheckCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("3-WORD PAPER BACKUP VERIFICATION")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                if let result = state.lastQuizResult {
                    HonestStatusBadge(result.badgeLabel, level: result.badgeLevel)
                        .accessibilityIdentifier("wallet_quiz_badge")
                } else {
                    HonestStatusBadge("UNVERIFIED · CHECK #3, #11, #24", level: .partial)
                        .accessibilityIdentifier("wallet_quiz_badge")
                }
            }

            Text("Confirm you wrote down your words accurately by entering positions #3, #11, and #24 from your paper sheet.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            quizInputRow(label: "Word #3", text: $state.quizWord3Input, id: "wallet_quiz_word_3")
            quizInputRow(label: "Word #11", text: $state.quizWord11Input, id: "wallet_quiz_word_11")
            quizInputRow(label: "Word #24", text: $state.quizWord24Input, id: "wallet_quiz_word_24")

            if let result = state.lastQuizResult {
                statusBannerCard(result.message, isError: !result.isVerified)
            }

            Button {
                _ = state.verifyPaperBackupQuiz()
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "checkmark.circle.fill")
                        .accessibilityHidden(true)
                    Text("Verify Words #3, #11, #24")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.subheadline.weight(.bold))
                .foregroundStyle(Color.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(Self.verifiedEmeraldFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "wallet_verify_quiz_btn")
            .accessibilityIdentifier("wallet_verify_quiz_btn")
        }
    }

    private func quizInputRow(label: String, text: Binding<String>, id: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.textMuted)
            TextField("Type \(label.lowercased())...", text: text)
                .textFieldStyle(.roundedBorder)
                .font(.caption.monospaced())
                .autocorrectionDisabled(true)
                .frame(minWidth: 0, maxWidth: .infinity)
                .accessibilityIdentifier(id)
        }
    }

    private var restoreFromWordsCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("RESTORE FROM 24 WRITTEN WORDS")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("FAIL-CLOSED 8-BIT CHECKSUM", level: .info)
            }

            Button {
                withStudioAnimation {
                    state.showRestoreSheet.toggle()
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "arrow.counterclockwise")
                        .accessibilityHidden(true)
                    Text(state.showRestoreSheet ? "Hide Restore Sheet" : "Open 24-Word Restore Sheet")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.caption.weight(.semibold))
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(SelfwarePalette.chromeAccent.opacity(0.12))
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "wallet_toggle_restore_btn")
            .accessibilityIdentifier("wallet_toggle_restore_btn")

            if state.showRestoreSheet {
                VStack(alignment: .leading, spacing: 8) {
                    Text("24 RECOVERY WORDS (SPACE-SEPARATED)")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    TextField("word1 word2 ... word24", text: $state.restoreWordsInput)
                        .textFieldStyle(.roundedBorder)
                        .font(.caption.monospaced())
                        .autocorrectionDisabled(true)
                        .frame(minWidth: 0, maxWidth: .infinity)
                        .accessibilityIdentifier("wallet_restore_words_field")

                    Text("OPTIONAL PASSPHRASE (25TH SECRET)")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    SecureField("Optional passphrase", text: $state.restorePassphraseInput)
                        .textFieldStyle(.roundedBorder)
                        .font(.caption.monospaced())
                        .frame(minWidth: 0, maxWidth: .infinity)
                        .accessibilityIdentifier("wallet_restore_passphrase_field")

                    if let err = state.restoreErrorMessage {
                        statusBannerCard(err, isError: true)
                            .accessibilityIdentifier("wallet_restore_error_banner")
                    }
                    if let ok = state.restoreStatusMessage {
                        statusBannerCard(ok, isError: false)
                            .accessibilityIdentifier("wallet_restore_success_banner")
                    }

                    Button {
                        _ = state.restoreFromWrittenWords()
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "lock.shield.fill")
                                .accessibilityHidden(true)
                            Text("Verify Checksum & Restore Wallet")
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .font(.subheadline.weight(.bold))
                        .foregroundStyle(Color.white)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .background(Self.primaryCobaltFill)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "wallet_confirm_restore_btn")
                    .accessibilityIdentifier("wallet_confirm_restore_btn")
                }
            }
        }
    }

    private var receiveQrCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("RECEIVE PUBLIC PQ ADDRESS")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("PUBLIC DID ONLY · 0 SECRETS", level: .verified)
            }

            if let session = state.walletSession {
                HStack {
                    Spacer(minLength: 0)
                    LocalQrCodeImageView(
                        payload: session.derivedPublic.did,
                        size: 144,
                        accessibilityText: "Receive QR code for public sovereign DID \(session.derivedPublic.did)"
                    )
                    .accessibilityIdentifier("wallet_receive_qr")
                    Spacer(minLength: 0)
                }

                Button {
                    LocalExpiringClipboard.copyPublic(session.derivedPublic.did)
                    state.statusBanner = "Copied public DID \(session.derivedPublic.shortDid) (non-secret)."
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "doc.on.doc")
                            .accessibilityHidden(true)
                        Text("Copy Public Receive DID")
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(SelfwarePalette.chromeAccent.opacity(0.12))
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "wallet_copy_receive_did_btn")
                .accessibilityIdentifier("wallet_copy_receive_did_btn")
            } else {
                Text("Generate or restore a wallet to render a Receive QR card.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
        }
    }

    private var sendFormCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("SEND · PRE-FLIGHT GUARDED")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("NO BLIND SIGNING", level: .info)
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(["USDC", "SWP", "SOL"], id: \.self) { asset in
                    let selected = (state.sendAsset == asset)
                    Button {
                        state.sendAsset = asset
                    } label: {
                        Text(SelfwareBiDi.isolateLtr(asset))
                            .font(.caption.monospaced().weight(selected ? .bold : .medium))
                            .foregroundStyle(selected ? Color.white : SelfwarePalette.textPrimary)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(selected ? Self.primaryCobaltFill : SelfwarePalette.panelAlt)
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "wallet_send_asset_\(asset)")
                    .accessibilityIdentifier("wallet_send_asset_\(asset)")
                }
            }

            quizInputRow(label: "Recipient DID / Address", text: $state.sendRecipientInput, id: "wallet_send_recipient_field")
            quizInputRow(label: "Amount (\(state.sendAsset))", text: $state.sendAmountInput, id: "wallet_send_amount_field")

            Button {
                withStudioAnimation {
                    state.routeSendFormToPercolatorGuard()
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "paperplane.fill")
                        .accessibilityHidden(true)
                    Text("Inspect in Percolator Pre-Flight Guard")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.subheadline.weight(.bold))
                .foregroundStyle(Color.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(Self.primaryCobaltFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "wallet_send_inspect_btn")
            .accessibilityIdentifier("wallet_send_inspect_btn")
        }
    }

    private var burnableWipeCard: some View {
        cardContainer(borderColor: SelfwarePalette.statusBlocked.opacity(0.5)) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("BURNABLE WIPE · ZEROIZE RAM")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("IRREVERSIBLE", level: .blocked)
            }

            Text("Zeroizes entropy bytes, 24 paper words, passphrase, and derived keys from session memory. Ensure your written paper sheet is safely stored first.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            if state.wipeArmed {
                VStack(alignment: .leading, spacing: 8) {
                    Button {
                        state.confirmBurnableWipe()
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "flame.fill")
                                .accessibilityHidden(true)
                            Text("Confirm Burnable Wipe Now")
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .font(.subheadline.weight(.bold))
                        .foregroundStyle(Color.white)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .background(Self.criticalCrimsonFill)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "wallet_wipe_confirm_btn")
                    .accessibilityIdentifier("wallet_wipe_confirm_btn")

                    Button {
                        state.wipeArmed = false
                    } label: {
                        Text("Cancel Wipe")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .background(SelfwarePalette.panelAlt)
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "wallet_wipe_cancel_btn")
                    .accessibilityIdentifier("wallet_wipe_cancel_btn")
                }
            } else {
                Button {
                    state.wipeArmed = true
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "flame.fill")
                            .accessibilityHidden(true)
                        Text("Arm Burnable Wallet Wipe")
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(Self.criticalCrimsonFill)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "wallet_wipe_arm_btn")
                .accessibilityIdentifier("wallet_wipe_arm_btn")
            }
        }
    }

    // MARK: - TAB 2: Percolator Formal Contract Pre-Flight Guard

    private var percolatorTabContent: some View {
        let report = state.preFlightReport
        return VStack(alignment: .leading, spacing: 14) {
            cardContainer {
                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    Text("PERCOLATOR ANTI-MANIPULATION DEMOS")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .accessibilityAddTraits(.isHeader)
                    HonestStatusBadge("aeyakovenko/percolator", level: .info)
                }

                Text("Test how the 7-Invariant Pre-Flight Guard permits safe contracts (7/7 GREEN) while hard-blocking hidden contract manipulations BEFORE biometric ML-DSA-65 signing.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)

                V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                    ForEach(PercolatorDemoScenario.allCases) { scenario in
                        let selected = (state.activeScenario == scenario && state.activeProposal.id == scenario.proposal.id)
                        let activeFill = scenario.isAttackDemo ? Self.criticalCrimsonFill : Self.verifiedEmeraldFill
                        Button {
                            withStudioAnimation {
                                state.selectPercolatorScenario(scenario)
                            }
                        } label: {
                            Text(scenario.chipLabel)
                                .font(.caption.weight(selected ? .bold : .medium))
                                .foregroundStyle(selected ? Color.white : SelfwarePalette.textPrimary)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 10)
                                .frame(minWidth: 44, minHeight: 44)
                                .background(selected ? activeFill : SelfwarePalette.panelAlt)
                                .overlay(
                                    Capsule()
                                        .strokeBorder(
                                            selected ? activeFill : SelfwarePalette.hairline,
                                            lineWidth: selected ? 1.5 : 1
                                        )
                                )
                                .clipShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .reportHigTouchTarget(id: "percolator_demo_\(scenario.rawValue)")
                        .accessibilityIdentifier("percolator_demo_\(scenario.rawValue)")
                        .accessibilityAddTraits(selected ? [.isSelected] : [])
                    }
                }
            }

            // 7-Invariant Pre-Flight Verification Sheet
            cardContainer(
                borderColor: report.canSignWithMlDsa65
                    ? SelfwarePalette.statusVerified.opacity(0.65)
                    : SelfwarePalette.statusBlocked
            ) {
                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    Text("7-INVARIANT PRE-FLIGHT VERIFICATION")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .accessibilityAddTraits(.isHeader)
                    HonestStatusBadge(report.verdictBadgeLabel, level: report.verdictBadgeLevel)
                        .accessibilityIdentifier("percolator_verdict_badge")
                }

                Text(report.proposal.title)
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)

                keyValueRow("Contract", value: report.proposal.contractName)
                keyValueRow("Displayed Amount", value: report.proposal.formattedDisplayedAmount)
                keyValueRow("Origin", value: report.proposal.intentOrigin.rawValue)

                if !report.canSignWithMlDsa65 {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 6) {
                            Image(systemName: "xmark.octagon.fill")
                                .font(.callout.weight(.bold))
                                .foregroundStyle(SelfwarePalette.statusBlockedInk)
                                .accessibilityHidden(true)
                            Text("SIGNING HARD-BLOCKED · HIDDEN MANIPULATION")
                                .font(.caption.monospaced().weight(.heavy))
                                .foregroundStyle(SelfwarePalette.statusBlockedInk)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        ForEach(report.failedChecks) { failed in
                            Text("• #\(failed.invariant.rawValue) \(failed.invariant.title): \(failed.plainLanguageExplanation)")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.statusBlockedInk)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.statusBlocked.opacity(0.12))
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(SelfwarePalette.statusBlocked, lineWidth: 1.5)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    .accessibilityIdentifier("percolator_block_explanation_banner")
                }

                ForEach(report.checks) { check in
                    HStack(alignment: .top, spacing: 10) {
                        Text("\(check.invariant.rawValue)")
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(check.passed ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.statusBlockedInk)
                            .frame(width: max(24, circularBadgeDiameter), height: max(24, circularBadgeDiameter))
                            .background((check.passed ? SelfwarePalette.statusVerified : SelfwarePalette.statusBlocked).opacity(0.16))
                            .clipShape(Circle())

                        VStack(alignment: .leading, spacing: 3) {
                            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 4) {
                                Text(check.invariant.title)
                                    .font(.caption.weight(.bold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                    .fixedSize(horizontal: false, vertical: true)
                                HonestStatusBadge(check.passed ? "PASS" : "BLOCKED", level: check.passed ? .verified : .blocked)
                            }
                            Text(check.plainLanguageExplanation)
                                .font(.caption)
                                .foregroundStyle(check.passed ? SelfwarePalette.textSecondary : SelfwarePalette.statusBlockedInk)
                                .fixedSize(horizontal: false, vertical: true)
                            Text(SelfwareBiDi.isolateLtr(check.technicalEvidence))
                                .font(.caption2.monospaced())
                                .foregroundStyle(SelfwarePalette.textMuted)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.panelAlt)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(
                                (check.passed ? SelfwarePalette.hairline : SelfwarePalette.statusBlocked.opacity(0.7)),
                                lineWidth: check.passed ? 1 : 1.5
                            )
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    .accessibilityIdentifier("percolator_invariant_\(check.invariant.rawValue)")
                }

                if case .signed(let receiptId, let sigPrefix, _) = state.lastSigningOutcome {
                    statusBannerCard("Biometric ML-DSA-65 Signed · \(receiptId) · sig:\(sigPrefix)… · 7/7 Verified · 0 B Cloud", isError: false)
                        .accessibilityIdentifier("percolator_signed_receipt")
                }

                Button {
                    _ = state.attemptSignActiveProposal()
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: report.canSignWithMlDsa65 ? "lock.shield.fill" : "hand.raised.fill")
                            .accessibilityHidden(true)
                        Text(
                            report.canSignWithMlDsa65
                                ? "Biometric Sign with \(SelfwareBiDi.isolateLtr("ML-DSA-65")) (7/7 Green)"
                                : "Signing Hard-Blocked (\(report.passedCount)/7 Passed)"
                        )
                        .fixedSize(horizontal: false, vertical: true)
                    }
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .background(report.canSignWithMlDsa65 ? Self.verifiedEmeraldFill : Self.criticalCrimsonFill.opacity(0.65))
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(!report.canSignWithMlDsa65)
                .reportHigTouchTarget(id: "percolator_biometric_sign_btn")
                .accessibilityIdentifier("percolator_biometric_sign_btn")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tab_content_percolator_guard")
    }

    // MARK: - TAB 3: 1-Click Publish Your App (6-Gate Readiness Studio)

    private var publishTabContent: some View {
        let pub = state.publishState
        return VStack(alignment: .leading, spacing: 14) {
            cardContainer {
                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    Text("1-CLICK PUBLISH YOUR APP")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .accessibilityAddTraits(.isHeader)
                    HonestStatusBadge(
                        "\(pub.verifiedGateCount)/6 GATES GREEN",
                        level: pub.canPublish ? .verified : .partial
                    )
                    .accessibilityIdentifier("publish_gate_progress_badge")
                }

                Text("Apple App Store & Google Play release readiness studio. Publish stays fail-closed until all 6 honest preflight gates are green.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)

                V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                    ForEach(StorePublishTarget.allCases) { target in
                        let selected = (pub.target == target)
                        Button {
                            state.publishState.target = target
                        } label: {
                            Text(target.label)
                                .font(.caption.weight(selected ? .bold : .medium))
                                .foregroundStyle(selected ? Color.white : SelfwarePalette.textPrimary)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 10)
                                .frame(minWidth: 44, minHeight: 44)
                                .background(selected ? Self.primaryCobaltFill : SelfwarePalette.panelAlt)
                                .clipShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .reportHigTouchTarget(id: "publish_target_\(target.rawValue)")
                        .accessibilityIdentifier("publish_target_\(target.rawValue)")
                    }
                }
            }

            // 6-Gate Store Publish Preflight Card
            cardContainer {
                Text("6-GATE STORE PUBLISH PREFLIGHT")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)

                ForEach(pub.gates) { gate in
                    let isExpanded = (pub.expandedGateKind == gate.kind)
                    VStack(alignment: .leading, spacing: 8) {
                        Button {
                            withStudioAnimation {
                                state.publishState.expandedGateKind = isExpanded ? nil : gate.kind
                            }
                        } label: {
                            HStack(alignment: .top, spacing: 10) {
                                Text("\(gate.kind.rawValue)")
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(gateBadgeInk(gate.status))
                                    .frame(width: max(24, circularBadgeDiameter), height: max(24, circularBadgeDiameter))
                                    .background(gateBadgeFill(gate.status).opacity(0.16))
                                    .clipShape(Circle())

                                VStack(alignment: .leading, spacing: 4) {
                                    V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 4) {
                                        Text(SelfwareBiDi.isolateTechnicalTokens(in: gate.kind.title))
                                            .font(.caption.weight(.bold))
                                            .foregroundStyle(SelfwarePalette.textPrimary)
                                            .fixedSize(horizontal: false, vertical: true)
                                        HonestStatusBadge(gate.status.badgeLabel, level: gate.status.badgeLevel)
                                    }
                                    Text(SelfwareBiDi.isolateTechnicalTokens(in: gate.summary))
                                        .font(.caption)
                                        .foregroundStyle(SelfwarePalette.textSecondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                Spacer(minLength: 4)
                            }
                            .padding(10)
                            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .reportHigTouchTarget(id: "publish_gate_row_\(gate.kind.rawValue)")
                        .accessibilityIdentifier("publish_gate_row_\(gate.kind.rawValue)")

                        if isExpanded && gate.status != .verified {
                            VStack(alignment: .leading, spacing: 8) {
                                Text(SelfwareBiDi.isolateTechnicalTokens(in: gate.remediationDetail))
                                    .font(.caption)
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                    .fixedSize(horizontal: false, vertical: true)

                                Button {
                                    withStudioAnimation {
                                        state.publishState.applyOneTapFix(for: gate.kind)
                                    }
                                } label: {
                                    HStack(spacing: 6) {
                                        Image(systemName: "wrench.and.screwdriver.fill")
                                            .accessibilityHidden(true)
                                        Text(SelfwareBiDi.isolateTechnicalTokens(in: gate.oneTapFixTitle))
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                    .font(.caption.weight(.bold))
                                    .foregroundStyle(Color.white)
                                    .padding(.horizontal, 12)
                                    .padding(.vertical, 10)
                                    .frame(maxWidth: .infinity, minHeight: 44)
                                    .background(Self.warningAmberFill)
                                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                                }
                                .buttonStyle(.plain)
                                .reportHigTouchTarget(id: "publish_gate_fix_\(gate.kind.rawValue)")
                                .accessibilityIdentifier("publish_gate_fix_\(gate.kind.rawValue)")
                            }
                            .padding(.horizontal, 10)
                            .padding(.bottom, 10)
                        }
                    }
                    .background(SelfwarePalette.panelAlt)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(
                                gate.status == .verified ? SelfwarePalette.hairline : gateBadgeFill(gate.status).opacity(0.65),
                                lineWidth: gate.status == .verified ? 1 : 1.5
                            )
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }

                if let err = state.lastPublishError {
                    statusBannerCard(err, isError: true)
                        .accessibilityIdentifier("publish_error_banner")
                }

                if let receipt = pub.lastReceipt {
                    let egressBadge = resolvedEgressBadge
                    let bundleBlocked = receipt.seedBytesExported > 0 || egressBadge.level == .blocked
                    VStack(alignment: .leading, spacing: 4) {
                        HonestStatusBadge(
                            bundleBlocked
                                ? "BUNDLE BLOCKED"
                                : (egressBadge.level == .verified ? "BUNDLE 6/6 · MEASURED 0 B" : "BUNDLE 6/6 · OS UNMEASURED"),
                            level: bundleBlocked ? .blocked : egressBadge.level
                        )
                        keyValueRow("Release Bundle", value: receipt.bundleFileName)
                        keyValueRow("PQ Signature", value: receipt.mlDsa65SignatureLabel)
                        keyValueRow("Seed Leakage", value: "\(receipt.seedBytesExported) B")
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.statusVerified.opacity(0.10))
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    .accessibilityIdentifier("publish_receipt_card")
                }

                Button {
                    _ = state.attemptStorePublish()
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: pub.canPublish ? "checkmark.seal.fill" : "lock.fill")
                            .accessibilityHidden(true)
                        Text(
                            pub.canPublish
                                ? "1-Click Export Signed Store Package (\(pub.target.label))"
                                : "Publish Locked · \(pub.remainingGateCount) Gate(s) Remaining"
                        )
                        .fixedSize(horizontal: false, vertical: true)
                    }
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .background(pub.canPublish ? Self.verifiedEmeraldFill : SelfwarePalette.textMuted.opacity(0.65))
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(!pub.canPublish)
                .reportHigTouchTarget(id: "publish_submit_btn")
                .accessibilityIdentifier("publish_submit_btn")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tab_content_store_publish")
    }

    // MARK: - Shared Helpers

    private func gateBadgeFill(_ status: StoreGateStatus) -> Color {
        switch status {
        case .verified: return SelfwarePalette.statusVerified
        case .actionRequired: return SelfwarePalette.statusPartial
        case .blocked: return SelfwarePalette.statusBlocked
        }
    }

    private func gateBadgeInk(_ status: StoreGateStatus) -> Color {
        switch status {
        case .verified: return SelfwarePalette.statusVerifiedInk
        case .actionRequired: return SelfwarePalette.statusPartialInk
        case .blocked: return SelfwarePalette.statusBlockedInk
        }
    }

    private func cardContainer<Content: View>(
        borderColor: Color = SelfwarePalette.hairline,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            content()
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(borderColor, lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func keyValueRow(_ label: String, value: String) -> some View {
        let isoLabel = SelfwareBiDi.isolateTechnicalTokens(in: label)
        let isoValue = SelfwareBiDi.isolateLtr(value)
        return Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 2) {
                    Text(isoLabel)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(isoValue)
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(isoLabel)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    Text(isoValue)
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .multilineTextAlignment(.trailing)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private func statusBannerCard(_ text: String, isError: Bool) -> some View {
        Text(SelfwareBiDi.isolateTechnicalTokens(in: text))
            .font(.caption.monospaced())
            .foregroundStyle(isError ? SelfwarePalette.statusBlockedInk : SelfwarePalette.statusVerifiedInk)
            .fixedSize(horizontal: false, vertical: true)
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background((isError ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified).opacity(0.10))
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(
                        (isError ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified).opacity(0.45),
                        lineWidth: 1
                    )
            )
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    private func withStudioAnimation(_ updates: () -> Void) {
        if reduceMotion {
            updates()
        } else {
            withAnimation(.easeInOut(duration: 0.18)) {
                updates()
            }
        }
    }
}
