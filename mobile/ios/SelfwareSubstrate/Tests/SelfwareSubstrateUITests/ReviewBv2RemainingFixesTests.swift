import CryptoKit
import Foundation
import Security
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

// MARK: - Review B v2 Remaining Fixes: B-P2-7 Typed Init Diagnostics, Keychain Staging/Interrupted Fault-Injection & P3 Hardening

final class ReviewBv2RemainingFixesTests: XCTestCase {

    // MARK: - Deterministic Fault-Injecting In-Memory Keychain Backend

    private final class FaultInjectingKeychainBackend: @unchecked Sendable, KeychainItemBackend {
        struct SlotKey: Hashable {
            let secClass: String
            let service: String
            let account: String
            let synchronizable: Bool
        }

        private let lock = NSLock()
        private var store: [SlotKey: [String: Any]] = [:]

        var copyCallCount: Int = 0
        var addCallCount: Int = 0
        var updateCallCount: Int = 0
        var deleteCallCount: Int = 0
        var deleteCallsByAccountAndSync: [String: Int] = [:]

        /// Queued delete statuses per `(account)` (or `"*"` wildcard). Popped FIFO on each `delete(...)` call.
        var queuedDeleteStatusesByAccount: [String: [OSStatus]] = [:]
        /// Queued add statuses per `(account)`. Popped FIFO on each `add(...)` call.
        var queuedAddStatusesByAccount: [String: [OSStatus]] = [:]
        /// Optional override forcing `update(...)` to fail for specific accounts (simulating SecItemUpdate refusing attribute flips).
        var forceUpdateStatusByAccount: [String: OSStatus] = [:]
        /// Optional read-back attribute mutation hook per account (simulating degraded/corrupt Keychain read-back).
        var mutateReadBackAttributesByAccount: [String: ([String: Any]) -> [String: Any]] = [:]

        private static func extractBool(_ raw: Any?) -> Bool? {
            if let b = raw as? Bool { return b }
            if let n = raw as? NSNumber {
                if CFGetTypeID(n) == CFBooleanGetTypeID() {
                    return n.boolValue
                }
                return n.intValue != 0
            }
            return nil
        }

        private static func matchesSyncFilter(_ itemSync: Bool, queryValue: Any?) -> Bool {
            guard let queryValue else {
                return !itemSync
            }
            if let str = queryValue as? String, str == (kSecAttrSynchronizableAny as String) {
                return true
            }
            if let b = extractBool(queryValue) {
                return itemSync == b
            }
            return true
        }

        func seedItem(
            service: String,
            account: String,
            data: Data,
            accessible: CFString,
            synchronizable: Bool,
            comment: String? = nil,
            tokenId: CFString? = nil
        ) {
            lock.lock()
            defer { lock.unlock() }
            let key = SlotKey(
                secClass: kSecClassGenericPassword as String,
                service: service,
                account: account,
                synchronizable: synchronizable
            )
            var attrs: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword as String,
                kSecAttrService as String: service,
                kSecAttrAccount as String: account,
                kSecValueData as String: data,
                kSecAttrAccessible as String: accessible as String,
                kSecAttrSynchronizable as String: synchronizable,
            ]
            if let comment {
                attrs[kSecAttrComment as String] = comment
            }
            if let tokenId {
                attrs[kSecAttrTokenID as String] = tokenId as String
            }
            store[key] = attrs
        }

        func hasSlot(service: String, account: String, synchronizable: Bool) -> Bool {
            lock.lock()
            defer { lock.unlock() }
            let key = SlotKey(
                secClass: kSecClassGenericPassword as String,
                service: service,
                account: account,
                synchronizable: synchronizable
            )
            return store[key] != nil
        }

        func storedAttributes(service: String, account: String, synchronizable: Bool) -> [String: Any]? {
            lock.lock()
            defer { lock.unlock() }
            let key = SlotKey(
                secClass: kSecClassGenericPassword as String,
                service: service,
                account: account,
                synchronizable: synchronizable
            )
            return store[key]
        }

        func copyMatching(_ query: [String: Any]) -> (status: OSStatus, item: Any?) {
            lock.lock()
            defer { lock.unlock() }
            copyCallCount += 1
            let qClass = (query[kSecClass as String] as? String) ?? (kSecClassGenericPassword as String)
            let qService = (query[kSecAttrService as String] as? String) ?? ""
            let qAccount = (query[kSecAttrAccount as String] as? String) ?? ""
            let syncFilter = query[kSecAttrSynchronizable as String]

            // Prefer non-synchronizable slot first if both match `Any`, deterministic order.
            let candidates = store
                .filter { key, _ in
                    key.secClass == qClass
                        && key.service == qService
                        && key.account == qAccount
                        && Self.matchesSyncFilter(key.synchronizable, queryValue: syncFilter)
                }
                .sorted { lhs, rhs in
                    (lhs.key.synchronizable ? 1 : 0) < (rhs.key.synchronizable ? 1 : 0)
                }

            guard var found = candidates.first?.value else {
                return (errSecItemNotFound, nil)
            }
            if let mutator = mutateReadBackAttributesByAccount[qAccount] {
                found = mutator(found)
            }
            let wantsAttrs = Self.extractBool(query[kSecReturnAttributes as String]) == true
            let wantsData = Self.extractBool(query[kSecReturnData as String]) == true
            if wantsAttrs {
                return (errSecSuccess, found)
            }
            if wantsData {
                return (errSecSuccess, found[kSecValueData as String])
            }
            return (errSecSuccess, nil)
        }

        func add(_ attributes: [String: Any]) -> OSStatus {
            lock.lock()
            defer { lock.unlock() }
            addCallCount += 1
            let qClass = (attributes[kSecClass as String] as? String) ?? (kSecClassGenericPassword as String)
            let qService = (attributes[kSecAttrService as String] as? String) ?? ""
            let qAccount = (attributes[kSecAttrAccount as String] as? String) ?? ""
            let syncVal = Self.extractBool(attributes[kSecAttrSynchronizable as String]) ?? false

            if var queue = queuedAddStatusesByAccount[qAccount], !queue.isEmpty {
                let injected = queue.removeFirst()
                queuedAddStatusesByAccount[qAccount] = queue
                if injected != errSecSuccess {
                    return injected
                }
            }

            let key = SlotKey(secClass: qClass, service: qService, account: qAccount, synchronizable: syncVal)
            if store[key] != nil {
                return errSecDuplicateItem
            }
            store[key] = attributes
            return errSecSuccess
        }

        func update(_ query: [String: Any], _ attributesToUpdate: [String: Any]) -> OSStatus {
            lock.lock()
            defer { lock.unlock() }
            updateCallCount += 1
            let qClass = (query[kSecClass as String] as? String) ?? (kSecClassGenericPassword as String)
            let qService = (query[kSecAttrService as String] as? String) ?? ""
            let qAccount = (query[kSecAttrAccount as String] as? String) ?? ""
            let syncFilter = query[kSecAttrSynchronizable as String]

            if let forced = forceUpdateStatusByAccount[qAccount] {
                return forced
            }

            let matchingKeys = store.keys.filter { key in
                key.secClass == qClass
                    && key.service == qService
                    && key.account == qAccount
                    && Self.matchesSyncFilter(key.synchronizable, queryValue: syncFilter)
            }
            guard !matchingKeys.isEmpty else {
                return errSecItemNotFound
            }
            for oldKey in matchingKeys {
                guard var current = store.removeValue(forKey: oldKey) else { continue }
                for (k, v) in attributesToUpdate {
                    current[k] = v
                }
                let newSync = Self.extractBool(current[kSecAttrSynchronizable as String]) ?? oldKey.synchronizable
                let newKey = SlotKey(secClass: qClass, service: qService, account: qAccount, synchronizable: newSync)
                store[newKey] = current
            }
            return errSecSuccess
        }

        func delete(_ query: [String: Any]) -> OSStatus {
            lock.lock()
            defer { lock.unlock() }
            deleteCallCount += 1
            let qClass = (query[kSecClass as String] as? String) ?? (kSecClassGenericPassword as String)
            let qService = (query[kSecAttrService as String] as? String) ?? ""
            let qAccount = (query[kSecAttrAccount as String] as? String) ?? ""
            let syncFilter = query[kSecAttrSynchronizable as String]
            let syncTag: String = {
                if let str = syncFilter as? String, str == (kSecAttrSynchronizableAny as String) {
                    return "any"
                }
                if let b = Self.extractBool(syncFilter) {
                    return b ? "sync_true" : "sync_false"
                }
                return "default"
            }()
            let counterKey = "\(qAccount)|\(syncTag)"
            deleteCallsByAccountAndSync[counterKey, default: 0] += 1

            for lookupKey in ["\(qAccount)|\(syncTag)", qAccount, "*"] {
                if var queue = queuedDeleteStatusesByAccount[lookupKey], !queue.isEmpty {
                    let injected = queue.removeFirst()
                    queuedDeleteStatusesByAccount[lookupKey] = queue
                    if injected != errSecSuccess {
                        return injected
                    }
                    break
                }
            }

            let matchingKeys = store.keys.filter { key in
                key.secClass == qClass
                    && key.service == qService
                    && key.account == qAccount
                    && Self.matchesSyncFilter(key.synchronizable, queryValue: syncFilter)
            }
            guard !matchingKeys.isEmpty else {
                return errSecItemNotFound
            }
            for k in matchingKeys {
                store.removeValue(forKey: k)
            }
            return errSecSuccess
        }
    }

    // MARK: - Helper: Minimal Valid 1x1 PNG With Strip-Eligible `tEXt` Metadata Chunk

    private static func makeMinimalPngWithTextChunk() -> Data {
        func crc32(_ bytes: [UInt8]) -> UInt32 {
            var crc: UInt32 = 0xFFFF_FFFF
            for byte in bytes {
                crc ^= UInt32(byte)
                for _ in 0..<8 {
                    crc = (crc & 1) != 0 ? (crc >> 1) ^ 0xEDB8_8320 : (crc >> 1)
                }
            }
            return ~crc
        }

        func chunk(_ type: String, _ payload: [UInt8]) -> Data {
            var out = Data()
            var lenBE = UInt32(payload.count).bigEndian
            withUnsafeBytes(of: &lenBE) { out.append(contentsOf: $0) }
            let typeBytes = Array(type.utf8)
            out.append(contentsOf: typeBytes)
            out.append(contentsOf: payload)
            var crcBE = crc32(typeBytes + payload).bigEndian
            withUnsafeBytes(of: &crcBE) { out.append(contentsOf: $0) }
            return out
        }

        var png = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
        // IHDR: 1x1, 8-bit grayscale
        png.append(chunk("IHDR", [0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0]))
        // tEXt metadata chunk ("Author\0Alice")
        png.append(chunk("tEXt", Array("Author\0Alice".utf8)))
        // IDAT: zlib stream for 2 bytes [0x00, 0xFF]
        png.append(chunk("IDAT", [0x78, 0x9C, 0x63, 0xF8, 0x0F, 0x00, 0x01, 0x01, 0x01, 0x00]))
        png.append(chunk("IEND", []))
        return png
    }

    // MARK: - 1. B-P2-7: Typed `sw_mobile_init` Failure Diagnostics (`last_init_diagnostic` + Live Rust FFI)

    func testBP2_7_DecodeNativeInitDiagnosticParsesLastInitDiagnosticAndRustDiagnosticEnvelopes() {
        defer {
            SelfwareCoreClient.nativeLastInitErrorProbeOverrideForTesting = nil
            SelfwareCoreClient.clearLastInitDiagnostic()
        }

        // 1. Parse explicit `last_init_diagnostic` envelope (`error_code`, `detail`, `recoverable`, `failed_phase`, `remediation`)
        let lastInitDiagJson = #"""
        {
            "ok": true,
            "query": "__last_init_error__",
            "has_error": true,
            "last_init_diagnostic": {
                "error_code": "invalid_path",
                "detail": "Vault directory permissions rejected open(O_NOFOLLOW)",
                "recoverable": true,
                "failed_phase": "vault_open",
                "remediation": "Verify vault directory permissions and remove symlinks."
            }
        }
        """#
        let parsedDiag = SelfwareCoreClient.decodeNativeInitDiagnostic(fromJson: lastInitDiagJson)
        XCTAssertNotNil(parsedDiag)
        XCTAssertEqual(parsedDiag?.code, .invalidPath)
        XCTAssertEqual(parsedDiag?.errorCode, "invalid_path")
        XCTAssertEqual(parsedDiag?.detail, "Vault directory permissions rejected open(O_NOFOLLOW)")
        XCTAssertEqual(parsedDiag?.recoverable, true)
        XCTAssertEqual(parsedDiag?.retryable, true)
        XCTAssertEqual(parsedDiag?.failedPhase, "vault_open")
        XCTAssertEqual(parsedDiag?.remediation, "Verify vault directory permissions and remove symlinks.")

        SelfwareCoreClient.nativeLastInitErrorProbeOverrideForTesting = { lastInitDiagJson }
        let queriedErr = SelfwareCoreClient.queryTypedNativeInitError()
        guard case let .typedInitializationFailed(code, rawCode, detail) = queriedErr else {
            return XCTFail("Expected .typedInitializationFailed, got \(queriedErr)")
        }
        XCTAssertEqual(code, .invalidPath)
        XCTAssertEqual(rawCode, "invalid_path")
        XCTAssertTrue(detail.contains("Vault directory permissions rejected open(O_NOFOLLOW)"))
        XCTAssertTrue(detail.contains("recoverable=true"))
        XCTAssertTrue(detail.contains("phase=vault_open"))
        XCTAssertEqual(SelfwareCoreClient.lastInitDiagnostic, parsedDiag)
        XCTAssertEqual(queriedErr.initDiagnostic, parsedDiag)

        // 2. Parse Rust FFI `diagnostic` envelope (`retryable: false`, `corrupt_ledger`, `internal_panic`)
        for (wireCode, expectedCase) in [
            ("corrupt_ledger", NativeInitErrorCode.corruptLedger),
            ("migration_failed", NativeInitErrorCode.migrationFailed),
            ("downgrade_blocked", NativeInitErrorCode.downgradeBlocked),
            ("internal_panic", NativeInitErrorCode.internalPanic),
        ] {
            let rustEnvelope = #"""
            {
                "ok": true,
                "query": "__last_init_error__",
                "has_error": true,
                "diagnostic": {
                    "error_code": "\#(wireCode)",
                    "failed_phase": "privacy_ledger_load",
                    "retryable": false,
                    "remediation": "Restore from a verified SWBK1 backup.",
                    "detail": "Integrity failure for \#(wireCode)"
                },
                "error_code": "\#(wireCode)",
                "retryable": false
            }
            """#
            let err = SelfwareCoreClient.decodeNativeInitFailure(fromJson: rustEnvelope)
            guard case let .typedInitializationFailed(c, raw, msg) = err else {
                XCTFail("Expected typedInitializationFailed for \(wireCode)")
                continue
            }
            XCTAssertEqual(c, expectedCase)
            XCTAssertEqual(raw, wireCode)
            XCTAssertTrue(msg.contains("Integrity failure for \(wireCode)"))
            XCTAssertTrue(msg.contains("recoverable=false"))
            XCTAssertEqual(SelfwareCoreClient.lastInitDiagnostic?.recoverable, false)
        }

        // 3. `has_error: false` degrades cleanly to `.initializationFailed` and clears `lastInitDiagnostic`
        let clearEnvelope = #"{"ok":true,"query":"__last_init_error__","has_error":false,"diagnostic":null,"error_code":null}"#
        XCTAssertNil(SelfwareCoreClient.decodeNativeInitDiagnostic(fromJson: clearEnvelope))
        XCTAssertEqual(SelfwareCoreClient.decodeNativeInitFailure(fromJson: clearEnvelope), .initializationFailed)
        XCTAssertNil(SelfwareCoreClient.lastInitDiagnostic)
    }

    func testBP2_7_LiveRustSwMobileInitFailureQueriesLastInitErrorFreesCStringAndClearsOnSuccess() throws {
        defer {
            SelfwareCoreClient.nativeLastInitErrorProbeOverrideForTesting = nil
            SelfwareCoreClient.clearLastInitDiagnostic()
        }

        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-bp27-live-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempRoot.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let backendA = FaultInjectingKeychainBackend()
        let keyA = Data((0..<32).map { UInt8(0x21 + $0) })
        let service = "design.selfware.tests.bp27.\(UUID().uuidString)"
        let account = "vault-key-bp27"
        backendA.seedItem(
            service: service,
            account: account,
            data: keyA,
            accessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            synchronizable: false,
            comment: SelfwareKeychainVaultKey.provenanceCommentV2
        )
        let keychainA = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backendA,
            requireAccessibleAttributeOverride: true
        )

        // 1. Initialize vault cleanly with keyA -> creates encrypted manifest/bundle & clears lastInitDiagnostic
        let client1 = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychainA
        )
        _ = try client1.buildOrEditMicroApp(
            appId: "",
            voiceInstruction: "Create a calm breathing timer"
        ) { _ in true }
        XCTAssertNil(SelfwareCoreClient.lastInitDiagnostic)
        client1.close()

        // 2. Attempt to open the same encrypted vault with a DIFFERENT 32-byte keyB ->
        //    `sw_mobile_init` returns NULL and `queryTypedNativeInitError()` fetches live Rust `__last_init_error__`!
        let backendB = FaultInjectingKeychainBackend()
        let keyB = Data((0..<32).map { UInt8(0x91 + $0) })
        backendB.seedItem(
            service: service,
            account: account,
            data: keyB,
            accessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            synchronizable: false,
            comment: SelfwareKeychainVaultKey.provenanceCommentV2
        )
        let keychainB = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backendB,
            requireAccessibleAttributeOverride: true
        )

        do {
            let unexpected = try SelfwareCoreClient(
                modelsDirectory: modelsDir,
                vaultDirectory: vaultDir,
                keychain: keychainB
            )
            unexpected.close()
            XCTFail("Expected SelfwareCoreClient init with wrong 32-byte vault key to throw typedInitializationFailed")
        } catch let coreErr as SelfwareCoreError {
            guard case let .typedInitializationFailed(code, rawCode, detail) = coreErr else {
                return XCTFail("Expected .typedInitializationFailed, got \(coreErr)")
            }
            XCTAssertEqual(code, .keyAuthFailed)
            XCTAssertEqual(rawCode, "key_auth_failed")
            XCTAssertFalse(detail.isEmpty, "Live Rust diagnostic.detail must be surfaced (never empty)")
            XCTAssertTrue(detail.contains("recoverable=false"))

            let diag = try XCTUnwrap(SelfwareCoreClient.lastInitDiagnostic)
            XCTAssertEqual(diag.code, .keyAuthFailed)
            XCTAssertEqual(diag.errorCode, "key_auth_failed")
            XCTAssertFalse(diag.detail.isEmpty)
            XCTAssertFalse(diag.recoverable)
            XCTAssertNotNil(diag.failedPhase)
            XCTAssertNotNil(diag.remediation)
            XCTAssertEqual(coreErr.initDiagnostic, diag)
        }

        // 3. Re-opening with authentic keyA succeeds and clears `lastInitDiagnostic` back to nil
        let clientRecovered = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychainA
        )
        defer { clientRecovered.close() }
        XCTAssertNil(SelfwareCoreClient.lastInitDiagnostic)
    }

    // MARK: - 2. Review B v2 IO-4 / P3: Keychain Migration Sync, Staging-Slot, Interrupted-Recovery & SEP Fault-Injection Tests

    func testKeychainMigration_SyncBranchAddReadBackDeleteRetryOnceAndStructuredWarning() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-kc-sync-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let service = "design.selfware.tests.kc.sync"
        let account = "vault-master"
        let expectedKey = Data((0..<32).map { UInt8(0x10 + $0) })

        // Case A: Transient legacy-sync delete failure (`errSecIO` once -> `errSecSuccess` on retry-once)
        let backendTransient = FaultInjectingKeychainBackend()
        backendTransient.seedItem(
            service: service,
            account: account,
            data: expectedKey,
            accessible: kSecAttrAccessibleAfterFirstUnlock,
            synchronizable: true
        )
        backendTransient.queuedDeleteStatusesByAccount["\(account)|sync_true"] = [errSecIO, errSecSuccess]

        let kcTransient = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backendTransient,
            requireAccessibleAttributeOverride: true
        )
        let migratedA = try kcTransient.loadOrCreateKey32WithProvenance(vaultDirectory: tempDir)
        XCTAssertEqual(migratedA.key, expectedKey)
        XCTAssertEqual(migratedA.provenance.provenance, .legacyKeychainMigrated)
        XCTAssertEqual(migratedA.provenance.keyOrigin, .legacyMigrated)
        XCTAssertEqual(migratedA.provenance.measuredKeychainSynchronizable, false)
        XCTAssertEqual(migratedA.provenance.measuredKeychainAccessibleClass, "AfterFirstUnlockThisDeviceOnly")
        XCTAssertTrue(backendTransient.hasSlot(service: service, account: account, synchronizable: false))
        XCTAssertFalse(backendTransient.hasSlot(service: service, account: account, synchronizable: true))
        XCTAssertFalse(backendTransient.hasSlot(service: service, account: kcTransient.stagingAccountName, synchronizable: false))
        XCTAssertEqual(backendTransient.deleteCallsByAccountAndSync["\(account)|sync_true"], 2, "Must retry legacy sync delete once")
        XCTAssertEqual(kcTransient.migrationDeleteWarnings.count, 1)
        XCTAssertEqual(kcTransient.migrationDeleteWarnings.first?.branch, "sync_legacy_delete")
        XCTAssertEqual(kcTransient.migrationDeleteWarnings.first?.initialStatus, errSecIO)
        XCTAssertEqual(kcTransient.migrationDeleteWarnings.first?.retryAttempted, true)
        XCTAssertEqual(kcTransient.migrationDeleteWarnings.first?.resolvedOnRetry, true)
        XCTAssertTrue(kcTransient.unresolvedMigrationDeleteWarnings.isEmpty)

        // Case B: Persistent legacy-sync delete failure (`errSecInteractionNotAllowed` on both attempts) ->
        //         surfaces unresolved structured warning diagnostic while keeping migrated ThisDeviceOnly key intact!
        let backendPersistent = FaultInjectingKeychainBackend()
        backendPersistent.seedItem(
            service: service,
            account: account,
            data: expectedKey,
            accessible: kSecAttrAccessibleAfterFirstUnlock,
            synchronizable: true
        )
        backendPersistent.queuedDeleteStatusesByAccount["\(account)|sync_true"] = [
            errSecInteractionNotAllowed,
            errSecInteractionNotAllowed,
        ]
        let kcPersistent = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backendPersistent,
            requireAccessibleAttributeOverride: true
        )
        let migratedB = try kcPersistent.loadOrCreateKey32WithProvenance(vaultDirectory: tempDir)
        XCTAssertEqual(migratedB.key, expectedKey)
        XCTAssertEqual(migratedB.provenance.provenance, .legacyKeychainMigrated)
        XCTAssertEqual(kcPersistent.unresolvedMigrationDeleteWarnings.count, 1)
        let warn = try XCTUnwrap(kcPersistent.lastMigrationDeleteWarning)
        XCTAssertEqual(warn.branch, "sync_legacy_delete")
        XCTAssertEqual(warn.initialStatus, errSecInteractionNotAllowed)
        XCTAssertEqual(warn.finalStatus, errSecInteractionNotAllowed)
        XCTAssertTrue(warn.retryAttempted)
        XCTAssertFalse(warn.resolvedOnRetry)
    }

    func testKeychainMigration_StagingSlotBranchFaultInjectionPreservesPrimaryAndRetriesStagingCleanup() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-kc-staging-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let service = "design.selfware.tests.kc.staging"
        let account = "vault-staging-acct"
        let legacyKey = Data((0..<32).map { UInt8(0x40 + $0) })

        // Fault 1: Staging-slot read-back fails (`ThisDeviceOnly` invariant violated on staging slot) ->
        //          fails closed BEFORE touching legacy primary slot!
        let backendStagingReadFail = FaultInjectingKeychainBackend()
        backendStagingReadFail.seedItem(
            service: service,
            account: account,
            data: legacyKey,
            accessible: kSecAttrAccessibleAfterFirstUnlock, // non-ThisDeviceOnly triggers staging-slot migration
            synchronizable: false
        )
        let kcReadFail = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backendStagingReadFail,
            requireAccessibleAttributeOverride: true
        )
        backendStagingReadFail.mutateReadBackAttributesByAccount[kcReadFail.stagingAccountName] = { attrs in
            var copy = attrs
            copy[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock as String
            return copy
        }
        XCTAssertThrowsError(try kcReadFail.loadOrCreateKey32WithProvenance(vaultDirectory: tempDir)) { err in
            guard case .keyProvisioningLockFailed = err as? SelfwareCoreError else {
                return XCTFail("Expected .keyProvisioningLockFailed on staging read-back mismatch, got \(err)")
            }
        }
        // Legacy primary key MUST remain untouched in Keychain!
        let preservedPrimary = try XCTUnwrap(
            backendStagingReadFail.storedAttributes(service: service, account: account, synchronizable: false)
        )
        XCTAssertEqual(preservedPrimary[kSecValueData as String] as? Data, legacyKey)

        // Fault 2: SecItemUpdate refuses in-place accessible-class flip (`errSecParam`), legacy primary is deleted
        //          for replacement, and primary `SecItemAdd` fails (`errSecIO`) ->
        //          throws `.keychainFailure(errSecIO)` while verified `stagingAccount` survives intact!
        let backendMidCrash = FaultInjectingKeychainBackend()
        backendMidCrash.seedItem(
            service: service,
            account: account,
            data: legacyKey,
            accessible: kSecAttrAccessibleAfterFirstUnlock,
            synchronizable: false
        )
        backendMidCrash.forceUpdateStatusByAccount[account] = errSecParam
        backendMidCrash.queuedAddStatusesByAccount[account] = [errSecIO]

        let kcMidCrash = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backendMidCrash,
            requireAccessibleAttributeOverride: true
        )
        XCTAssertThrowsError(try kcMidCrash.loadOrCreateKey32WithProvenance(vaultDirectory: tempDir)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .keychainFailure(errSecIO))
        }
        XCTAssertFalse(backendMidCrash.hasSlot(service: service, account: account, synchronizable: false))
        XCTAssertTrue(
            backendMidCrash.hasSlot(service: service, account: kcMidCrash.stagingAccountName, synchronizable: false),
            "Verified staging slot MUST survive primary add failure so interrupted-migration recovery never loses the key!"
        )

        // Fault 3: Staging-slot post-migration delete fails once (`errSecIO` -> `errSecSuccess` on retry) AND
        //          persistent failure (`errSecAuthFailed` twice) emits structured `staging_slot_delete` warning!
        for (statuses, expectResolved) in [
            ([errSecIO, errSecSuccess], true),
            ([errSecAuthFailed, errSecAuthFailed], false),
        ] {
            let backendCleanup = FaultInjectingKeychainBackend()
            backendCleanup.seedItem(
                service: service,
                account: account,
                data: legacyKey,
                accessible: kSecAttrAccessibleWhenUnlocked, // non-ThisDeviceOnly, non-sync
                synchronizable: false
            )
            let kcCleanup = SelfwareKeychainVaultKey(
                service: service,
                account: account,
                backend: backendCleanup,
                requireAccessibleAttributeOverride: true
            )
            backendCleanup.forceUpdateStatusByAccount[account] = errSecParam
            backendCleanup.queuedDeleteStatusesByAccount[kcCleanup.stagingAccountName] = statuses

            let migrated = try kcCleanup.loadOrCreateKey32WithProvenance(vaultDirectory: tempDir)
            XCTAssertEqual(migrated.key, legacyKey)
            XCTAssertEqual(migrated.provenance.measuredKeychainAccessibleClass, "AfterFirstUnlockThisDeviceOnly")
            XCTAssertEqual(migrated.provenance.measuredKeychainSynchronizable, false)

            let stagingWarnings = kcCleanup.migrationDeleteWarnings.filter { $0.branch == "staging_slot_delete" }
            XCTAssertEqual(stagingWarnings.count, 1)
            XCTAssertEqual(stagingWarnings.first?.targetAccount, kcCleanup.stagingAccountName)
            XCTAssertEqual(stagingWarnings.first?.retryAttempted, true)
            XCTAssertEqual(stagingWarnings.first?.resolvedOnRetry, expectResolved)
        }
    }

    func testKeychainMigration_InterruptedMigrationCrashRecoveryPromotesStagingFailsClosedOnCorruptAndRetriesDelete() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-kc-interrupted-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let service = "design.selfware.tests.kc.interrupted"
        let account = "vault-interrupted-acct"
        let stagedKey = Data((0..<32).map { UInt8(0x70 + $0) })

        // 1. Corrupt / truncated staging item (16 bytes) when primary is missing MUST fail closed (.invalidVaultKeyLength(16)),
        //    never silently generating a brand-new random 32-byte key!
        let backendCorruptStaging = FaultInjectingKeychainBackend()
        let kcCorrupt = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backendCorruptStaging,
            requireAccessibleAttributeOverride: true
        )
        backendCorruptStaging.seedItem(
            service: service,
            account: kcCorrupt.stagingAccountName,
            data: Data(repeating: 0xAA, count: 16),
            accessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            synchronizable: false,
            comment: "selfware-key-provenance:v2:legacy_migrated"
        )
        XCTAssertThrowsError(try kcCorrupt.loadOrCreateKey32WithProvenance(vaultDirectory: tempDir)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .invalidVaultKeyLength(16))
        }
        XCTAssertFalse(backendCorruptStaging.hasSlot(service: service, account: account, synchronizable: false))

        // 2. Interrupted recovery where primary read-back fails keeps `stagingAccount` intact so next launch recovers!
        let backendRecoveryRetry = FaultInjectingKeychainBackend()
        let kcRecovery = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backendRecoveryRetry,
            requireAccessibleAttributeOverride: true
        )
        backendRecoveryRetry.seedItem(
            service: service,
            account: kcRecovery.stagingAccountName,
            data: stagedKey,
            accessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            synchronizable: false,
            comment: "selfware-key-provenance:v2:legacy_migrated"
        )
        backendRecoveryRetry.mutateReadBackAttributesByAccount[account] = { attrs in
            var bad = attrs
            bad[kSecAttrSynchronizable as String] = true
            return bad
        }
        XCTAssertThrowsError(try kcRecovery.loadOrCreateKey32WithProvenance(vaultDirectory: tempDir))
        XCTAssertTrue(
            backendRecoveryRetry.hasSlot(service: service, account: kcRecovery.stagingAccountName, synchronizable: false),
            "Staging slot must NOT be deleted when primary read-back fails during crash recovery!"
        )

        // Remove primary read-back fault and simulate genuine missing-primary crash recovery with a transient staging delete error
        // (`errSecIO` -> `errSecSuccess` on retry): promotes exact `stagedKey` to primary, retries staging delete once, and cleans up staging!
        let backendCleanInterrupted = FaultInjectingKeychainBackend()
        let kcInterrupted = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backendCleanInterrupted,
            requireAccessibleAttributeOverride: true
        )
        backendCleanInterrupted.seedItem(
            service: service,
            account: kcInterrupted.stagingAccountName,
            data: stagedKey,
            accessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            synchronizable: false,
            comment: "selfware-key-provenance:v2:legacy_migrated"
        )
        backendCleanInterrupted.queuedDeleteStatusesByAccount[kcInterrupted.stagingAccountName] = [errSecIO, errSecSuccess]

        let recovered = try kcInterrupted.loadOrCreateKey32WithProvenance(vaultDirectory: tempDir)
        XCTAssertEqual(recovered.key, stagedKey)
        XCTAssertEqual(recovered.provenance.provenance, .legacyKeychainMigrated)
        XCTAssertEqual(recovered.provenance.keyOrigin, .legacyMigrated)
        XCTAssertEqual(recovered.provenance.measuredKeychainAccessibleClass, "AfterFirstUnlockThisDeviceOnly")
        XCTAssertEqual(recovered.provenance.measuredKeychainSynchronizable, false)
        XCTAssertTrue(backendCleanInterrupted.hasSlot(service: service, account: account, synchronizable: false))
        XCTAssertFalse(backendCleanInterrupted.hasSlot(service: service, account: kcInterrupted.stagingAccountName, synchronizable: false))

        let recoveryWarnings = kcInterrupted.migrationDeleteWarnings.filter {
            $0.branch == "interrupted_recovery_staging_delete"
        }
        XCTAssertEqual(recoveryWarnings.count, 1)
        XCTAssertEqual(recoveryWarnings.first?.initialStatus, errSecIO)
        XCTAssertEqual(recoveryWarnings.first?.retryAttempted, true)
        XCTAssertEqual(recoveryWarnings.first?.resolvedOnRetry, true)
    }

    func testKeychainMigration_SepEnclaveTokenVariantPreservesHardwareProvenanceAndRetriesLegacyDelete() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-kc-sep-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let service = "design.selfware.tests.kc.sep"
        let account = "sep-wrapped-vault-key"
        let sepKey = Data((0..<32).map { UInt8(0xB0 + $0) })

        let backendSep = FaultInjectingKeychainBackend()
        backendSep.seedItem(
            service: service,
            account: account,
            data: sepKey,
            accessible: kSecAttrAccessibleWhenUnlocked, // non-ThisDeviceOnly SEP item
            synchronizable: true,
            tokenId: kSecAttrTokenIDSecureEnclave
        )
        let kcSep = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backendSep,
            requireAccessibleAttributeOverride: true
        )
        backendSep.queuedDeleteStatusesByAccount["\(account)|sync_true"] = [errSecIO, errSecSuccess]
        backendSep.queuedDeleteStatusesByAccount[kcSep.stagingAccountName] = [
            errSecInteractionNotAllowed,
            errSecInteractionNotAllowed,
        ]

        let migratedSep = try kcSep.loadOrCreateKey32WithProvenance(vaultDirectory: tempDir)
        XCTAssertEqual(migratedSep.key, sepKey)
        XCTAssertEqual(migratedSep.provenance.provenance, .secureEnclaveWrapped)
        XCTAssertEqual(migratedSep.provenance.keyOrigin, .secureEnclaveHardware)
        XCTAssertEqual(migratedSep.provenance.measuredKeychainSynchronizable, false)
        XCTAssertEqual(migratedSep.provenance.measuredKeychainAccessibleClass, "AfterFirstUnlockThisDeviceOnly")
        XCTAssertEqual(kcSep.migrationDeleteWarnings.count, 2)
        XCTAssertTrue(kcSep.migrationDeleteWarnings.contains { $0.branch == "sep_sync_legacy_delete" && $0.resolvedOnRetry })
        XCTAssertTrue(kcSep.migrationDeleteWarnings.contains { $0.branch == "sep_staging_slot_delete" && !$0.resolvedOnRetry })
    }

    func testKeychainMigration_SepBiometricManagerAppAttestLegacySyncDeleteRetryAndWarning() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-kc-sep-attest-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let backend = FaultInjectingKeychainBackend()
        let manager = SecureEnclaveBiometricKeyManager(
            keyTag: "design.selfware.tests.se-p256",
            lockDirectory: tempDir,
            appAttestAppId: "TEAMID1234.design.selfware.substrate",
            keychainBackend: backend
        )
        let expectedAccount = "design.selfware.tests.se-p256|TEAMID1234.design.selfware.substrate|iphone-pro-01"
        backend.seedItem(
            service: "design.selfware.substrate.mesh.app-attest-key-id.v1",
            account: expectedAccount,
            data: Data("legacy-sync-key-id".utf8),
            accessible: kSecAttrAccessibleAfterFirstUnlock,
            synchronizable: true
        )
        backend.queuedDeleteStatusesByAccount["\(expectedAccount)|sync_true"] = [errSecIO, errSecSuccess]

        try manager.persistEnrolledAppAttestKeyId("hardened-this-device-key-id", forDeviceId: "iphone-pro-01")
        XCTAssertEqual(manager.persistedAppAttestKeyId(forDeviceId: "iphone-pro-01"), "hardened-this-device-key-id")
        XCTAssertFalse(
            backend.hasSlot(
                service: "design.selfware.substrate.mesh.app-attest-key-id.v1",
                account: expectedAccount,
                synchronizable: true
            )
        )
        XCTAssertEqual(manager.sepMigrationDeleteWarnings.count, 1)
        XCTAssertEqual(manager.sepMigrationDeleteWarnings.first?.branch, "sep_app_attest_sync_legacy_delete")
        XCTAssertEqual(manager.sepMigrationDeleteWarnings.first?.retryAttempted, true)
        XCTAssertEqual(manager.sepMigrationDeleteWarnings.first?.resolvedOnRetry, true)
    }

    // MARK: - 3. P3 Hardening: Zero-Length `stripImageMetadata` Guard, `listMicroApps` Error Surfacing & Off-Main Onboarding PQ Keygen

    func testP3_StripImageMetadataRejectsZeroLengthDataAcrossStaticInstanceAndOptionalHelpers() throws {
        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p3-img-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let backend = FaultInjectingKeychainBackend()
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.p3.img.\(UUID().uuidString)",
            account: "img-key",
            backend: backend,
            requireAccessibleAttributeOverride: true
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: tempRoot.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempRoot.appendingPathComponent("vault", isDirectory: true),
            keychain: keychain
        )
        defer { client.close() }

        // 1. Empty 0-byte Data() is cleanly rejected across all 3 entry points without leaking or returning empty Data
        XCTAssertNil(SelfwareCoreClient.stripImageMetadataOrNil(Data()))
        XCTAssertThrowsError(try SelfwareCoreClient.stripImageMetadata(Data()))
        XCTAssertThrowsError(try client.stripImageMetadata(Data())) { err in
            XCTAssertTrue(err.localizedDescription.lowercased().contains("empty"))
        }

        // 2. Valid 1x1 PNG with a `tEXt` metadata chunk strips metadata cleanly across all 3 entry points
        let pngWithMeta = Self.makeMinimalPngWithTextChunk()
        let (scrubbedStatic, strippedStatic) = try SelfwareCoreClient.stripImageMetadata(pngWithMeta)
        let (scrubbedInstance, strippedInstance) = try client.stripImageMetadata(pngWithMeta)
        let scrubbedOptional = try XCTUnwrap(SelfwareCoreClient.stripImageMetadataOrNil(pngWithMeta))
        XCTAssertEqual(strippedStatic, 1)
        XCTAssertEqual(strippedInstance, 1)
        XCTAssertFalse(scrubbedStatic.isEmpty)
        XCTAssertEqual(scrubbedStatic, scrubbedInstance)
        XCTAssertEqual(scrubbedStatic, scrubbedOptional)
    }

    func testP3_ListMicroAppsSurfacesVaultAndDecodeErrorsDistinctFromEmptyVault() throws {
        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p3-list-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let backend = FaultInjectingKeychainBackend()
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.p3.list.\(UUID().uuidString)",
            account: "list-key",
            backend: backend,
            requireAccessibleAttributeOverride: true
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: tempRoot.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempRoot.appendingPathComponent("vault", isDirectory: true),
            keychain: keychain
        )
        defer { client.close() }

        // 1. Fresh empty vault ("0 apps created yet"): `.success([])` and `lastListMicroAppsError == nil`
        switch client.listMicroAppSummariesResult() {
        case .success(let summaries):
            XCTAssertTrue(summaries.isEmpty)
        case .failure(let err):
            XCTFail("Expected .success([]) on empty vault, got \(err)")
        }
        switch client.listMicroAppsResult() {
        case .success(let apps):
            XCTAssertTrue(apps.isEmpty)
        case .failure(let err):
            XCTFail("Expected .success([]) on empty vault, got \(err)")
        }
        XCTAssertTrue(client.microAppSummariesOrEmpty.isEmpty)
        XCTAssertNil(client.lastListMicroAppsError, "Empty vault MUST keep lastListMicroAppsError == nil")

        // 2. Simulated vault tamper / FFI error envelope: `.failure(...)` + `lastListMicroAppsError != nil`
        client.listMicroAppsJsonOverrideForTesting = {
            #"{"ok":false,"error":"TamperDetected: micro_app manifest authentication tag mismatch"}"#
        }
        switch client.listMicroAppSummariesResult() {
        case .success(let summaries):
            XCTFail("Expected .failure on vault tamper, got \(summaries)")
        case .failure(let err):
            XCTAssertTrue(err.localizedDescription.contains("TamperDetected"))
        }
        XCTAssertTrue(client.microAppSummariesOrEmpty.isEmpty)
        XCTAssertNotNil(
            client.lastListMicroAppsError,
            "Convenience microAppSummariesOrEmpty [] MUST be distinguishable from '0 apps created yet' via lastListMicroAppsError!"
        )

        // 3. Malformed `"apps"` schema in FFI response also surfaces `.decodingFailed` instead of falling through silently
        client.listMicroAppsJsonOverrideForTesting = {
            #"{"ok":true,"apps":"corrupt_non_array"}"#
        }
        if case .failure(let decodeErr) = client.listMicroAppsResult() {
            if case .decodingFailed(let op, _) = decodeErr {
                XCTAssertEqual(op, "sw_mobile_list_micro_apps_json")
            } else {
                XCTFail("Expected .decodingFailed, got \(decodeErr)")
            }
        } else {
            XCTFail("Expected .failure(.decodingFailed) on malformed apps JSON")
        }
        XCTAssertNotNil(client.lastListMicroAppsError)

        // 4. Clearing fault and creating a real micro-app clears `lastListMicroAppsError` back to nil and returns summary
        client.listMicroAppsJsonOverrideForTesting = nil
        let createdBundle = try client.buildOrEditMicroApp(
            appId: "",
            voiceInstruction: "Create a calm breathing timer"
        ) { _ in true }

        let summariesAfterCreate = try client.listMicroAppSummaries()
        XCTAssertEqual(summariesAfterCreate.count, 1)
        XCTAssertEqual(summariesAfterCreate.first?.id, createdBundle.appId)
        XCTAssertNil(client.lastListMicroAppsError)
    }

    @MainActor
    func testP3_OffMainThreadOnboardingPqKeygenExecutesDetachedAndAdvancesProductionFirstBreathStep() async throws {
        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p3-pq-onboard-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let backend = FaultInjectingKeychainBackend()
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.p3.pq.\(UUID().uuidString)",
            account: "pq-onboard-key",
            backend: backend,
            requireAccessibleAttributeOverride: true
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: tempRoot.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempRoot.appendingPathComponent("vault", isDirectory: true),
            keychain: keychain
        )
        defer { client.close() }

        XCTAssertTrue(pthread_main_np() != 0, "@MainActor test entry must start on the main thread")

        // 1. Generic detached helper runs strictly off the main UI thread
        let detachedCheck = try await SovereignOnboardingPqVerifier.runDetachedOffMain {
            pthread_main_np() == 0
        }
        XCTAssertTrue(detachedCheck.value)
        XCTAssertTrue(detachedCheck.executedOffMainThread)

        // 2. Real ML-KEM-768 + ML-DSA-65 identity generation & challenge verification executes off-main via Task.detached
        let pqReceipt = try await SovereignOnboardingPqVerifier.generateAndVerifyPqIdentityOffMain(using: client)
        XCTAssertTrue(pqReceipt.executedOffMainThread, "Onboarding PQ keygen + ML-DSA-65 sign/verify MUST run off main thread!")
        XCTAssertTrue(pqReceipt.challengeVerified)
        XCTAssertEqual(pqReceipt.cloudBytesSent, 0)
        XCTAssertEqual(pqReceipt.signatureBytes, 3309)
        XCTAssertTrue(pqReceipt.didSwpq1.hasPrefix("did:swpq1:"))
        XCTAssertTrue(pqReceipt.isValidZeroEgressPqReceipt)

        // 3. Synthetic / main-thread-blocking / non-zero-egress PQ receipts fail closed
        let mainThreadBlockedReceipt = OnboardingPqKeygenVerificationReceipt(
            didSwpq1: pqReceipt.didSwpq1,
            recoveryFingerprintHex: pqReceipt.recoveryFingerprintHex,
            kemAlgorithm: pqReceipt.kemAlgorithm,
            sigAlgorithm: pqReceipt.sigAlgorithm,
            dsaPublicKeySha256: pqReceipt.dsaPublicKeySha256,
            signatureBytes: pqReceipt.signatureBytes,
            challengeVerified: true,
            cloudBytesSent: 0,
            executedOffMainThread: false
        )
        XCTAssertFalse(mainThreadBlockedReceipt.isValidZeroEgressPqReceipt)

        // 4. Production First-Breath onboarding advances Step 3 (.stampYourFoxWaxSeal) with off-main PQ receipt
        var onboarding = FirstBreathOnboardingState.initial
        onboarding = onboarding.completingCurrentStep(
            with: FirstBreathVerificationReceipts(
                privacyReceipt: PrivacyReceipt(
                    mode: PrivacyMode.sovereignDeviceOnly.displayName,
                    airGapHardLocked: true,
                    transferPolicyHardLocked: true,
                    measuredAppCloudBytes: 0
                ),
                modelReadinessReceipt: ModelReadinessReceipt(
                    posture: "deterministic_offline",
                    deterministicEngineReady: true
                )
            )
        )
        onboarding = onboarding.skippingCurrentStep() // Skip Step 2 -> activeStep is now .stampYourFoxWaxSeal
        XCTAssertEqual(onboarding.activeStep, .stampYourFoxWaxSeal)

        // Rejects main-thread-blocked receipt in production
        let blockedStep3 = onboarding.completingCurrentStep(
            with: FirstBreathVerificationReceipts(pqIdentityReceipt: mainThreadBlockedReceipt)
        )
        XCTAssertEqual(blockedStep3.outcome(for: .stampYourFoxWaxSeal), .pending)

        // Accepts real off-main zero-egress PQ receipt and seals `pqIdentitySealed` milestone!
        let step3Receipts = await SovereignOnboardingPqVerifier.buildFirstBreathPqStepReceiptsOffMain(using: client)
        XCTAssertNotNil(step3Receipts?.pqIdentityReceipt)
        onboarding = onboarding.completingCurrentStep(with: step3Receipts)
        XCTAssertEqual(onboarding.outcome(for: .stampYourFoxWaxSeal), .completed)
        XCTAssertTrue(onboarding.isFlowFinished)
        XCTAssertTrue(onboarding.applying(to: SovereigntyMilestones()).pqIdentitySealed)

        let questVerified = await SovereignOnboardingPqVerifier.verifyPqSealQuestOffMain(using: client)
        XCTAssertTrue(questVerified)
    }

    // MARK: - 4. Wave 20 Blindspots (`P0 #1–3`, `P1 #4–5`, & Senior Review Item #3): Real C-FFI & Golden-Vector Boundary Tests

    private final class Wave20StubLanUrlProtocol: URLProtocol {
        nonisolated(unsafe) static var handler: (@Sendable (URLRequest) throws -> (Int, [String: String], Data))?

        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            guard let handler = Self.handler else {
                client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
                return
            }
            do {
                let (status, headers, body) = try handler(request)
                var allHeaders = headers
                if allHeaders["Content-Type"] == nil {
                    allHeaders["Content-Type"] = "application/json"
                }
                let resp = HTTPURLResponse(
                    url: request.url ?? URL(string: "http://192.168.1.42:7777")!,
                    statusCode: status,
                    httpVersion: "HTTP/1.1",
                    headerFields: allHeaders
                )!
                client?.urlProtocol(self, didReceive: resp, cacheStoragePolicy: .notAllowed)
                client?.urlProtocol(self, didLoad: body)
                client?.urlProtocolDidFinishLoading(self)
            } catch {
                client?.urlProtocol(self, didFailWithError: error)
            }
        }

        override func stopLoading() {}
    }

    private static func loadGoldenVectorsV2Object(
        filePath: StaticString = #filePath
    ) throws -> [String: Any] {
        var repoRoot = URL(fileURLWithPath: "\(filePath)")
        for _ in 0..<6 {
            repoRoot.deleteLastPathComponent()
        }
        let fixtureUrl = repoRoot.appendingPathComponent("tests/fixtures/mesh_protocol_golden_vectors_v2.json")
        XCTAssertTrue(
            FileManager.default.fileExists(atPath: fixtureUrl.path),
            "Expected golden vector fixture at \(fixtureUrl.path)"
        )
        let rawData = try Data(contentsOf: fixtureUrl)
        let obj = try JSONSerialization.jsonObject(with: rawData) as? [String: Any]
        return try XCTUnwrap(obj)
    }

    private static func writeSwmvEncryptedVaultArtifact(
        vaultDir: URL,
        vaultKey32: Data,
        fileName: String,
        aadDomain: String,
        plaintext: Data
    ) throws {
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        _ = Darwin.chmod(vaultDir.path, 0o700)
        let symKey = SymmetricKey(data: vaultKey32)
        let nonce = AES.GCM.Nonce()
        let aad = Data(aadDomain.utf8)
        let sealed = try AES.GCM.seal(plaintext, using: symKey, nonce: nonce, authenticating: aad)
        var blob = Data("SWMV".utf8)
        blob.append(0x01)
        blob.append(Data(nonce))
        blob.append(sealed.ciphertext)
        blob.append(sealed.tag)
        let targetUrl = vaultDir.appendingPathComponent(fileName)
        try blob.write(to: targetUrl, options: .atomic)
        _ = Darwin.chmod(targetUrl.path, 0o600)
    }

    private static func makeRealKeychainAndVaultKey(
        tag: String
    ) -> (backend: FaultInjectingKeychainBackend, keychain: SelfwareKeychainVaultKey, key32: Data) {
        let backend = FaultInjectingKeychainBackend()
        let key32 = Data((0..<32).map { UInt8((0x33 + $0 * 5) & 0xFF) })
        let service = "design.selfware.tests.w20.\(tag).\(UUID().uuidString)"
        let account = "vault-key-\(tag)"
        backend.seedItem(
            service: service,
            account: account,
            data: key32,
            accessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            synchronizable: false,
            comment: SelfwareKeychainVaultKey.provenanceCommentV2
        )
        let keychain = SelfwareKeychainVaultKey(
            service: service,
            account: account,
            backend: backend,
            requireAccessibleAttributeOverride: true
        )
        return (backend, keychain, key32)
    }

    @MainActor
    func testWave20_P0_1_RealCffiRecordNetworkOutcomeAdvancesSplitTxBasisAndMarksLedgerDegradedOnFailure() async throws {
        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-p01-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempRoot.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let (_, keychain, _) = Self.makeRealKeychainAndVaultKey(tag: "p01")
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { client.close() }

        let initialLedger = try client.privacyLedger()
        XCTAssertEqual(initialLedger.lanBytesSent, 0)
        XCTAssertEqual(initialLedger.totalEstimatedHeaderTxBytes, 0)
        XCTAssertEqual(initialLedger.totalMeasuredBodyTxBytes, 0)
        XCTAssertFalse(client.isPrivacyLedgerDegraded)

        // 1. Real C-FFI `recordNetworkOutcome` round-trips `estimated_headers_measured_body` + split TX counters
        let firstOutcome = NetworkSocketOutcome(
            purpose: "mesh_poll",
            url: "http://192.168.1.42:7777/api/mesh/approvals",
            resolvedIp: "192.168.1.42",
            method: "GET",
            statusCode: 200,
            txBytes: 540,
            estimatedHeaderTxBytes: 180,
            measuredBodyTxBytes: 360,
            rxBytes: 1024,
            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
            blocked: false,
            hardLocked: false
        )
        let afterFirst = try XCTUnwrap(try client.recordNetworkOutcome(firstOutcome))
        XCTAssertEqual(afterFirst.lanBytesSent, 540)
        XCTAssertEqual(afterFirst.lanBytesReceived, 1024)
        XCTAssertEqual(afterFirst.estimatedHeaderTxBytes, 180)
        XCTAssertEqual(afterFirst.totalEstimatedHeaderTxBytes, 180)
        XCTAssertEqual(afterFirst.measuredBodyTxBytes, 360)
        XCTAssertEqual(afterFirst.totalMeasuredBodyTxBytes, 360)
        XCTAssertEqual(afterFirst.txAccountingBasis, "estimated_headers_measured_body")
        XCTAssertEqual(afterFirst.osSocketPosture, OsSocketPosture.measuredLanOrPinnedOnly)
        XCTAssertEqual(afterFirst.osSocketMeasurementState, OsSocketMeasurementState.measuredNonZero(osTxBytes: 540))
        XCTAssertTrue(afterFirst.hasMeasuredTxProvenance)
        XCTAssertTrue(client.hasMeasuredTxProvenance)
        XCTAssertEqual(afterFirst.cloudBytesSent, 0)

        let secondOutcome = NetworkSocketOutcome(
            purpose: "sovereign_lan_control",
            url: "http://192.168.1.42:7777/api/mesh/status",
            resolvedIp: "192.168.1.42",
            method: "POST",
            statusCode: 200,
            txBytes: 310,
            estimatedHeaderTxBytes: 110,
            measuredBodyTxBytes: 200,
            rxBytes: 512,
            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
            blocked: false,
            hardLocked: false
        )
        let afterSecond = try XCTUnwrap(try client.recordNetworkOutcome(secondOutcome))
        XCTAssertEqual(afterSecond.lanBytesSent, 850)
        XCTAssertEqual(afterSecond.lanBytesReceived, 1536)
        XCTAssertEqual(afterSecond.totalEstimatedHeaderTxBytes, 290)
        XCTAssertEqual(afterSecond.totalMeasuredBodyTxBytes, 560)
        XCTAssertEqual(afterSecond.txAccountingBasis, "estimated_headers_measured_body")

        // Verify persisted Rust ledger matches on independent `privacyLedger()` query
        let reloadedLedger = try client.privacyLedger()
        XCTAssertEqual(reloadedLedger.lanBytesSent, 850)
        XCTAssertEqual(reloadedLedger.totalEstimatedHeaderTxBytes, 290)
        XCTAssertEqual(reloadedLedger.totalMeasuredBodyTxBytes, 560)
        XCTAssertEqual(reloadedLedger.txAccountingBasis, "estimated_headers_measured_body")
        XCTAssertTrue(reloadedLedger.hasMeasuredTxProvenance)

        // 2. When `sw_mobile_record_network_outcome` returns `ok: false` (e.g., policy violation: non-LAN URL under LAN mode),
        //    `recordNetworkOutcome` throws without silent `try?` swallow AND marks `ledgerDegraded = true`!
        let badWanOutcome = NetworkSocketOutcome(
            purpose: "mesh_poll",
            url: "https://8.8.8.8/exfil",
            resolvedIp: "8.8.8.8",
            method: "POST",
            statusCode: 200,
            txBytes: 128,
            estimatedHeaderTxBytes: 64,
            measuredBodyTxBytes: 64,
            rxBytes: 0,
            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
            blocked: false,
            hardLocked: false
        )
        let netController = AirGapNetworkController(initiallyHardLocked: false, nativeClient: client)
        let store = ControlPlaneStore(
            arguments: [],
            networkController: netController,
            client: client
        )
        XCTAssertFalse(store.isPrivacyLedgerDegraded)
        XCTAssertThrowsError(try netController.emitOutcomeChecked(badWanOutcome))
        XCTAssertTrue(client.isPrivacyLedgerDegraded, "ok: false from sw_mobile_record_network_outcome must set client.isPrivacyLedgerDegraded")
        XCTAssertTrue(netController.isLedgerDegraded)
        XCTAssertTrue(store.isPrivacyLedgerDegraded)
        XCTAssertFalse(client.hasMeasuredTxProvenance, "Degraded ledger must immediately revoke hasMeasuredTxProvenance")
    }

    func testWave20_P0_2_FreshClientAndEstimatedOrBlockedBasisNeverReportMeasuredTxProvenanceOrMeasured0B() throws {
        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-p02-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        // 1. Fresh `SelfwareCoreClient` before any measured OS socket report MUST be unmeasured, NEVER "MEASURED 0 B"
        let (_, airGapKeychain, _) = Self.makeRealKeychainAndVaultKey(tag: "p02-airgap")
        let airGapClient = try SelfwareCoreClient(
            modelsDirectory: tempRoot.appendingPathComponent("models-a", isDirectory: true),
            vaultDirectory: tempRoot.appendingPathComponent("vault-a", isDirectory: true),
            keychain: airGapKeychain,
            privacyMode: .sovereignDeviceOnly
        )
        defer { airGapClient.close() }

        let freshLedger = try airGapClient.privacyLedger()
        XCTAssertEqual(freshLedger.osSocketPosture, .unmeasured)
        XCTAssertEqual(freshLedger.osSocketMeasurementState, .unmeasuredPlatform)
        XCTAssertFalse(freshLedger.hasMeasuredTxProvenance)
        XCTAssertFalse(airGapClient.hasMeasuredTxProvenance)
        XCTAssertFalse(freshLedger.wholeAppZeroEgressVerified)
        XCTAssertEqual(freshLedger.osSocketEgressBadgeLabel, "UNMEASURED")
        XCTAssertNotEqual(freshLedger.osSocketEgressBadgeLabel, "MEASURED 0 B")

        let freshStrict = try airGapClient.strictPrivacySnapshot()
        XCTAssertFalse(freshStrict.hasMeasuredTxProvenance)
        XCTAssertFalse(freshStrict.wholeAppZeroEgressVerified)
        XCTAssertEqual(freshStrict.osSocketPosture, .unmeasured)

        // 2. Blocked pre-connect (`zero_egress_blocked`) without OS socket measurement MUST stay `!hasMeasuredTxProvenance`
        let blockedPreConnect = NetworkSocketOutcome(
            purpose: "mesh_poll",
            url: "http://192.168.1.42:7777/api/mesh/approvals",
            method: "GET",
            txBytes: 0,
            estimatedHeaderTxBytes: 0,
            measuredBodyTxBytes: 0,
            rxBytes: 0,
            txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
            blocked: true,
            blockReason: "air_gap_blocked_preconnect",
            hardLocked: false
        )
        let afterBlocked = try XCTUnwrap(try airGapClient.recordNetworkOutcome(blockedPreConnect))
        XCTAssertEqual(afterBlocked.txAccountingBasis, "zero_egress_blocked")
        XCTAssertGreaterThanOrEqual(afterBlocked.egressBlocks, 1)
        XCTAssertFalse(afterBlocked.hasMeasuredTxProvenance)
        XCTAssertFalse(afterBlocked.wholeAppZeroEgressVerified)
        XCTAssertNotEqual(afterBlocked.osSocketEgressBadgeLabel, "MEASURED 0 B")

        // 3. `txAccountingBasis == "estimated"` (`osSocketMeasured == false`) MUST report `!hasMeasuredTxProvenance`
        let (_, lanKeychain, _) = Self.makeRealKeychainAndVaultKey(tag: "p02-lan")
        let lanClient = try SelfwareCoreClient(
            modelsDirectory: tempRoot.appendingPathComponent("models-b", isDirectory: true),
            vaultDirectory: tempRoot.appendingPathComponent("vault-b", isDirectory: true),
            keychain: lanKeychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { lanClient.close() }

        let estimatedOutcome = NetworkSocketOutcome(
            purpose: "mesh_poll",
            url: "http://192.168.1.42:7777/api/mesh/approvals",
            resolvedIp: "192.168.1.42",
            method: "GET",
            statusCode: 200,
            txBytes: 240,
            estimatedHeaderTxBytes: 240,
            measuredBodyTxBytes: 0,
            rxBytes: 128,
            txAccountingBasis: "estimated",
            blocked: false,
            hardLocked: false,
            osSocketMeasured: false
        )
        let afterEstimated = try XCTUnwrap(try lanClient.recordNetworkOutcome(estimatedOutcome))
        XCTAssertEqual(afterEstimated.txAccountingBasis, "estimated")
        XCTAssertFalse(afterEstimated.hasMeasuredTxProvenance)
        XCTAssertFalse(lanClient.hasMeasuredTxProvenance)

        // 4. Genuine OS-measured zero-egress report (`osSocketMeasuredZero: true`) unlocks `"MEASURED 0 B"`,
        //    and `ledgerDegraded == true` immediately revokes it!
        let measuredZeroOutcome = NetworkSocketOutcome(
            purpose: "sovereign_lan_control",
            url: "",
            method: "AUDIT",
            txBytes: 0,
            estimatedHeaderTxBytes: 0,
            measuredBodyTxBytes: 0,
            rxBytes: 0,
            txAccountingBasis: "measured",
            blocked: false,
            hardLocked: true,
            osSocketMeasured: true,
            osSocketMeasuredZero: true
        )
        let afterMeasuredZero = try XCTUnwrap(try airGapClient.recordNetworkOutcome(measuredZeroOutcome))
        XCTAssertEqual(afterMeasuredZero.osSocketMeasurementState, OsSocketMeasurementState.measuredZero(osTxBytes: 0))
        XCTAssertEqual(afterMeasuredZero.osSocketPosture, OsSocketPosture.measuredZero)
        XCTAssertTrue(afterMeasuredZero.hasMeasuredTxProvenance)
        XCTAssertTrue(afterMeasuredZero.wholeAppZeroEgressVerified)
        XCTAssertEqual(afterMeasuredZero.osSocketEgressBadgeLabel, "MEASURED 0 B")

        airGapClient.markPrivacyLedgerDegraded(true)
        let degradedLedger = try airGapClient.privacyLedger()
        XCTAssertTrue(degradedLedger.ledgerDegraded)
        XCTAssertFalse(degradedLedger.hasMeasuredTxProvenance)
        XCTAssertFalse(degradedLedger.wholeAppZeroEgressVerified)
        XCTAssertNotEqual(degradedLedger.osSocketEgressBadgeLabel, "MEASURED 0 B")
    }

    func testWave20_P0_3_EnrolledHardwareBiometricVaultExecutesPqExportShamirAndShredViaChallengeProofConfirmAndFailsClosedUnsigned() throws {
        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-p03-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempRoot.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let (_, keychain, vaultKey32) = Self.makeRealKeychainAndVaultKey(tag: "p03")
        let enrolledP256Key = P256.Signing.PrivateKey()
        let rogueP256Key = P256.Signing.PrivateKey()
        let rootSpkiShaHex = SovereignLanTranscriptAuthenticator.sha256Hex(enrolledP256Key.publicKey.derRepresentation)
        let taggedRoot65Hex = "00" + rootSpkiShaHex + rootSpkiShaHex
        let enrolledBioJson: [String: Any] = [
            "device_id": "ios-w20-pro",
            "platform": "ios",
            "algorithm": "p256_ecdsa_sha256",
            "key_provenance": "secure_enclave",
            "biometric_pubkey_uncompressed_hex": MeshHexCodec.encodeHex(enrolledP256Key.publicKey.x963Representation),
            "attestation_root_pubkey_uncompressed_hex": taggedRoot65Hex,
            "enrolled_at_ms": UInt64(1_780_000_000_000),
            "attestation_format": "apple_app_attest_cbor_v1",
            "last_app_attest_sign_count": 0,
        ]
        try Self.writeSwmvEncryptedVaultArtifact(
            vaultDir: vaultDir,
            vaultKey32: vaultKey32,
            fileName: "mesh_biometric.enc",
            aadDomain: "selfware-mobile:v1:_mesh_biometric:p256_enrollment",
            plaintext: try JSONSerialization.data(withJSONObject: enrolledBioJson)
        )

        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain
        )
        defer { client.close() }

        let generatedResult = try client.getOrCreatePqIdentity()
        XCTAssertTrue(generatedResult.ok)
        XCTAssertTrue(generatedResult.created)
        XCTAssertTrue(generatedResult.identity.resolvedDid.hasPrefix("did:swpq1:"))

        // 1. Fail-closed unsigned calls MUST throw `.hardwareBiometricAssertionRequired`
        XCTAssertThrowsError(try client.exportPqRecoveryKey()) { err in
            guard case let .hardwareBiometricAssertionRequired(action, _) = err as? SelfwareCoreError else {
                return XCTFail("Expected .hardwareBiometricAssertionRequired on unsigned exportPqRecoveryKey, got \(err)")
            }
            XCTAssertEqual(action, "pq_export_recovery_key")
        }
        XCTAssertThrowsError(try client.splitPqRecoveryShamir(thresholdM: 2, totalN: 3)) { err in
            guard case let .hardwareBiometricAssertionRequired(action, _) = err as? SelfwareCoreError else {
                return XCTFail("Expected .hardwareBiometricAssertionRequired on unsigned splitPqRecoveryShamir, got \(err)")
            }
            XCTAssertEqual(action, "pq_split_shamir")
        }
        XCTAssertThrowsError(try client.shredPqIdentity()) { err in
            guard case let .hardwareBiometricAssertionRequired(action, _) = err as? SelfwareCoreError else {
                return XCTFail("Expected .hardwareBiometricAssertionRequired on unsigned shredPqIdentity, got \(err)")
            }
            XCTAssertEqual(action, "pq_shred_identity")
        }

        // 2. Rogue / unenrolled P-256 signature MUST be rejected by Rust `sw_mobile_confirm_biometric_intent_json`
        XCTAssertThrowsError(
            try client.exportPqRecoveryKey { transcript in
                let sig = try rogueP256Key.signature(for: Data(transcript.utf8))
                return MeshHexCodec.encodeHex(sig.derRepresentation)
            }
        )

        // 3. Valid enrolled P-256 signer executes stage -> sign -> confirm -> exportPqRecoveryKey end-to-end!
        var capturedTranscripts: [String] = []
        let validSigner: (String) throws -> String = { transcript in
            capturedTranscripts.append(transcript)
            let sig = try enrolledP256Key.signature(for: Data(transcript.utf8))
            return MeshHexCodec.encodeHex(sig.derRepresentation)
        }

        let exported = try client.exportPqRecoveryKey(biometricAssertionSigner: validSigner)
        XCTAssertTrue(exported.ok)
        XCTAssertTrue(exported.recovery_key_swpq1.hasPrefix("swpq1"))
        XCTAssertEqual(exported.recovery_fingerprint_hex, generatedResult.identity.recovery_fingerprint_hex)
        XCTAssertEqual(exported.egress_cloud_bytes, 0)
        XCTAssertEqual(capturedTranscripts.count, 1)
        XCTAssertTrue(capturedTranscripts[0].hasPrefix("selfware-critical-intent:v1:"))
        XCTAssertTrue(capturedTranscripts[0].contains(":pq_export_recovery_key:"))

        // 4. Valid enrolled P-256 signer executes Shamir split (`splitPqRecoveryShamir`) & reconstructs cleanly
        let splitResult = try client.splitPqRecoveryShamir(
            thresholdM: 2,
            totalN: 3,
            biometricAssertionSigner: validSigner
        )
        XCTAssertEqual(splitResult.sharesBech32m.count, 3)
        XCTAssertEqual(splitResult.cloudEgressBytes, 0)
        XCTAssertTrue(capturedTranscripts.last?.contains(":pq_split_shamir:") == true)
        let reconstructed = try client.reconstructPqFromShamirShares(
            Array(splitResult.sharesBech32m.prefix(2)),
            persistToVault: false
        )
        XCTAssertEqual(reconstructed.resolvedDid, generatedResult.identity.resolvedDid)

        // 5. Enrolled `SecureEnclaveBiometricKeyManager` fallback on `client` authorizes automatically when parameter is nil!
        let seManager = SecureEnclaveBiometricKeyManager(
            keyTag: "design.selfware.tests.w20.p03.se",
            lockDirectory: tempRoot,
            criticalIntentSignerOverride: { transcript in
                let sig = try enrolledP256Key.signature(for: Data(transcript.utf8))
                return MeshHexCodec.encodeHex(sig.derRepresentation)
            }
        )
        client.enrolledBiometricKeyManager = seManager
        let fallbackExport = try client.exportPqRecoveryKey()
        XCTAssertEqual(fallbackExport.recovery_key_swpq1, exported.recovery_key_swpq1)
        client.enrolledBiometricKeyManager = nil

        // 6. Valid enrolled P-256 signer executes `shredPqIdentity` end-to-end and wipes PQ identity
        let shredResult = try client.shredPqIdentity(biometricAssertionSigner: validSigner)
        XCTAssertTrue(shredResult.ok)
        XCTAssertTrue(shredResult.ram_zeroized)
        XCTAssertGreaterThanOrEqual(shredResult.identity_files_shredded, 1)
        XCTAssertEqual(shredResult.cloud_bytes_sent, 0)
        XCTAssertTrue(capturedTranscripts.last?.contains(":pq_shred_identity:") == true)
        let freshAfterShred = try client.getOrCreatePqIdentity()
        XCTAssertTrue(freshAfterShred.created, "Post-shred getOrCreatePqIdentity must provision a fresh identity")
        XCTAssertNotEqual(
            freshAfterShred.identity.recovery_fingerprint_hex,
            generatedResult.identity.recovery_fingerprint_hex
        )
    }

    @MainActor
    func testWave20_P1_4_And_P1_5_GoldenVectorsV2VerifyThroughSwiftAndRealCffiAndLiveControlPlaneStoreRejectsGitTreeSha256AndUnattestedDeny() async throws {
        let root = try Self.loadGoldenVectorsV2Object()
        XCTAssertEqual(root["schema_version"] as? String, "selfware_mesh_golden_vectors_v2")

        let desktopPk = try XCTUnwrap(root["desktop_public_key_hex"] as? String)
        let desktopFp = try XCTUnwrap(root["desktop_fingerprint_hex"] as? String)
        let desktopSeedHex = try XCTUnwrap(root["desktop_ed25519_seed_hex"] as? String)
        let deviceId = try XCTUnwrap(root["device_id"] as? String)
        let devicePk = try XCTUnwrap(root["device_public_key_hex"] as? String)
        let deviceSeedHex = try XCTUnwrap(root["device_ed25519_seed_hex"] as? String)

        // 1. Verify `pair_ack_v1` and `pair_ack_v2` golden vectors
        for (pairKey, hasChallenge) in [("pair_ack_v1", false), ("pair_ack_v2", true)] {
            let vec = try XCTUnwrap(root[pairKey] as? [String: Any])
            let respObj = try XCTUnwrap(vec["response_json"] as? [String: Any])
            let tsMs = (vec["timestamp_ms"] as? NSNumber)?.uint64Value ?? 0
            let challenge = vec["request_challenge_nonce"] as? String
            let respData = try JSONSerialization.data(withJSONObject: respObj)
            let pairAck = try JSONDecoder().decode(MeshPairAckEnvelope.self, from: respData)

            var reqBody: [String: JsonValue] = [:]
            if hasChallenge, let challenge {
                reqBody["request_challenge_nonce"] = .string(challenge)
            }
            let expectedHandshake = MeshPairHandshakeBundle(
                endpoint: "http://192.168.1.42:7777",
                pairUrl: "http://192.168.1.42:7777/api/mesh/pair",
                desktopPublicKeyHex: desktopPk,
                desktopFingerprintHex: desktopFp,
                deviceId: deviceId,
                devicePublicKeyHex: devicePk,
                deviceFingerprintHex: try XCTUnwrap(root["device_fingerprint_hex"] as? String),
                totpCode: "123456",
                timestampMs: tsMs,
                requestBody: reqBody,
                cloudBytesSent: 0
            )
            XCTAssertNoThrow(try pairAck.verifyDesktopAck(expectedHandshake: expectedHandshake))
        }

        // 2. Verify `poll_ack_v1` golden vector in Swift
        let pollVec = try XCTUnwrap(root["poll_ack_v1"] as? [String: Any])
        let pollReqTs = try XCTUnwrap((pollVec["request_ts_ms"] as? NSNumber)?.uint64Value)
        let pollRespObj = try XCTUnwrap(pollVec["response_json"] as? [String: Any])
        let pollRespData = try JSONSerialization.data(withJSONObject: pollRespObj)
        let pollRespRaw = try XCTUnwrap(String(data: pollRespData, encoding: .utf8))
        let verifiedPoll = try MeshProtocolVerifier.parseAndVerifyMeshPollResponse(
            jsonData: pollRespData,
            expectedDesktopPubkeyHex: desktopPk,
            expectedDeviceId: deviceId,
            expectedRequestTimestampMs: pollReqTs
        )
        XCTAssertEqual(verifiedPoll.approvals.count, 2)

        // 3. Verify all 3 positive `selfware-mesh-decide-ack:v2` golden vectors (`once` workspace, `once` closure, `deny`)
        for posKey in ["decide_ack_v2_once_workspace", "decide_ack_v2_once_closure", "decide_ack_v2_deny"] {
            let vec = try XCTUnwrap(root[posKey] as? [String: Any])
            let respObj = try XCTUnwrap(vec["response_json"] as? [String: Any])
            let respData = try JSONSerialization.data(withJSONObject: respObj)
            let decidedAt = try XCTUnwrap((vec["decided_at_unix_ms"] as? NSNumber)?.uint64Value)
            let expiresAt = try XCTUnwrap((vec["expires_at_ms"] as? NSNumber)?.uint64Value)
            let ack = try MeshProtocolVerifier.parseAndVerifyMeshDecisionAck(
                jsonData: respData,
                expectedDesktopPubkeyHex: desktopPk,
                expectedApprovalId: try XCTUnwrap(vec["approval_id"] as? String),
                expectedDeviceId: deviceId,
                expectedDecision: try XCTUnwrap(vec["decision"] as? String),
                expectedPayloadSha256: try XCTUnwrap(vec["payload_sha256"] as? String),
                expectedApprovalExpiresAtMs: expiresAt,
                clientNowUnixMs: decidedAt + 200
            )
            XCTAssertTrue(ack.biometricVerified)
            XCTAssertTrue(ack.hardwareAttestationVerified)
        }

        // 4. Reject negative golden vectors in Swift (`"git_tree_sha256"` AND `deny` with `hardware_attestation_verified: false`)
        let negVectors = try XCTUnwrap(root["negative_vectors"] as? [String: Any])
        for negKey in ["invalid_toctou_mode_git_tree_sha256", "deny_with_false_hardware_attestation"] {
            let negVec = try XCTUnwrap(negVectors[negKey] as? [String: Any])
            let negRespObj = try XCTUnwrap(negVec["response_json"] as? [String: Any])
            let negData = try JSONSerialization.data(withJSONObject: negRespObj)
            let decidedAt = try XCTUnwrap((negVec["decided_at_unix_ms"] as? NSNumber)?.uint64Value)
            let expiresAt = try XCTUnwrap((negVec["expires_at_ms"] as? NSNumber)?.uint64Value)
            XCTAssertThrowsError(
                try MeshProtocolVerifier.parseAndVerifyMeshDecisionAck(
                    jsonData: negData,
                    expectedDesktopPubkeyHex: desktopPk,
                    expectedApprovalId: try XCTUnwrap(negVec["approval_id"] as? String),
                    expectedDeviceId: deviceId,
                    expectedDecision: try XCTUnwrap(negVec["decision"] as? String),
                    expectedPayloadSha256: try XCTUnwrap(negVec["payload_sha256"] as? String),
                    expectedApprovalExpiresAtMs: expiresAt,
                    clientNowUnixMs: decidedAt + 200
                ),
                "Swift MeshProtocolVerifier MUST reject negative golden vector \(negKey)"
            )
        }

        // 5. Verify positive & negative golden vectors end-to-end through REAL Rust C FFI (`client.recordNetworkOutcome`)!
        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-p14-golden-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempRoot.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let (_, keychain, vaultKey32) = Self.makeRealKeychainAndVaultKey(tag: "p14-golden")
        let deviceSeedBytes = try XCTUnwrap(MeshHexCodec.decodeHex(deviceSeedHex))
        try Self.writeSwmvEncryptedVaultArtifact(
            vaultDir: vaultDir,
            vaultKey32: vaultKey32,
            fileName: "mesh_identity.enc",
            aadDomain: "selfware-mobile:v1:_mesh_identity:ed25519_seed",
            plaintext: deviceSeedBytes
        )
        let enrolledP256Key = P256.Signing.PrivateKey()
        let rootSpkiShaHex = SovereignLanTranscriptAuthenticator.sha256Hex(enrolledP256Key.publicKey.derRepresentation)
        let enrolledBioJson: [String: Any] = [
            "device_id": deviceId,
            "platform": "ios",
            "algorithm": "p256_ecdsa_sha256",
            "key_provenance": "secure_enclave",
            "biometric_pubkey_uncompressed_hex": MeshHexCodec.encodeHex(enrolledP256Key.publicKey.x963Representation),
            "attestation_root_pubkey_uncompressed_hex": "00" + rootSpkiShaHex + rootSpkiShaHex,
            "enrolled_at_ms": UInt64(1_780_000_100_000),
            "attestation_format": "apple_app_attest_cbor_v1",
            "last_app_attest_sign_count": 0,
        ]
        try Self.writeSwmvEncryptedVaultArtifact(
            vaultDir: vaultDir,
            vaultKey32: vaultKey32,
            fileName: "mesh_biometric.enc",
            aadDomain: "selfware-mobile:v1:_mesh_biometric:p256_enrollment",
            plaintext: try JSONSerialization.data(withJSONObject: enrolledBioJson)
        )
        let pairV1Sig = try XCTUnwrap((root["pair_ack_v1"] as? [String: Any])?["desktop_signature_hex"] as? String)
        let pairedSessionJson: [String: Any] = [
            "device_id": deviceId,
            "device_public_key_hex": devicePk,
            "desktop_endpoint": "http://192.168.1.42:7777",
            "desktop_public_key_hex": desktopPk,
            "desktop_fingerprint_hex": desktopFp,
            "paired_timestamp_ms": UInt64(1_780_000_100_000),
            "desktop_ack_signature_hex": pairV1Sig,
            "desktop_ack_verified": true,
            "biometric_hardware_attested": true,
        ]
        try Self.writeSwmvEncryptedVaultArtifact(
            vaultDir: vaultDir,
            vaultKey32: vaultKey32,
            fileName: "mesh_paired_session.enc",
            aadDomain: "selfware-mobile:v1:_mesh_session:paired_ack",
            plaintext: try JSONSerialization.data(withJSONObject: pairedSessionJson)
        )

        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { client.close() }
        XCTAssertEqual(client.currentQrPinnedSession?.desktopAckVerified, true)

        // Real C-FFI verification of `poll_ack_v1`
        let cffiPollOutcome = NetworkSocketOutcome(
            purpose: "mesh_poll",
            url: "http://192.168.1.42:7777/api/mesh/approvals",
            resolvedIp: "192.168.1.42",
            method: "GET",
            statusCode: 200,
            txBytes: 220,
            estimatedHeaderTxBytes: 220,
            measuredBodyTxBytes: 0,
            rxBytes: UInt64(pollRespData.count),
            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
            blocked: false,
            hardLocked: false,
            deviceId: deviceId,
            desktopPublicKeyHex: desktopPk,
            desktopFingerprintHex: desktopFp,
            desktopSignatureHex: verifiedPoll.desktopSignatureHex,
            pollResponseJson: pollRespRaw,
            expectedPollRequestTimestampMs: pollReqTs
        )
        let ledgerAfterGoldenPoll = try XCTUnwrap(try client.recordNetworkOutcome(cffiPollOutcome))
        XCTAssertEqual(ledgerAfterGoldenPoll.txAccountingBasis, "estimated_headers_measured_body")

        // Real C-FFI verification of positive `decide_ack_v2` golden vectors
        for posKey in ["decide_ack_v2_once_workspace", "decide_ack_v2_once_closure", "decide_ack_v2_deny"] {
            let vec = try XCTUnwrap(root[posKey] as? [String: Any])
            let respObj = try XCTUnwrap(vec["response_json"] as? [String: Any])
            let respData = try JSONSerialization.data(withJSONObject: respObj)
            let rawJson = try XCTUnwrap(String(data: respData, encoding: .utf8))
            let decidedAt = try XCTUnwrap((vec["decided_at_unix_ms"] as? NSNumber)?.uint64Value)
            let expiresAt = try XCTUnwrap((vec["expires_at_ms"] as? NSNumber)?.uint64Value)

            let decideOutcome = NetworkSocketOutcome(
                purpose: "mesh_decide",
                url: "http://192.168.1.42:7777/api/mesh/approvals/\(vec["approval_id"] as! String)/decide",
                resolvedIp: "192.168.1.42",
                method: "POST",
                statusCode: 200,
                txBytes: 640,
                estimatedHeaderTxBytes: 180,
                measuredBodyTxBytes: 460,
                rxBytes: UInt64(respData.count),
                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                blocked: false,
                hardLocked: false,
                deviceId: deviceId,
                desktopPublicKeyHex: desktopPk,
                desktopFingerprintHex: desktopFp,
                desktopSignatureHex: vec["desktop_signature_hex"] as? String,
                decideResponseJson: rawJson,
                expectedApprovalId: vec["approval_id"] as? String,
                expectedDecision: vec["decision"] as? String,
                expectedPayloadSha256: vec["payload_sha256"] as? String,
                expectedApprovalExpiresAtMs: expiresAt,
                clientNowUnixMs: decidedAt + 200
            )
            XCTAssertNoThrow(try client.recordNetworkOutcome(decideOutcome), "Positive vector \(posKey) must verify in real C FFI")
        }

        // Real C-FFI rejection of negative `decide_ack_v2` golden vectors
        for negKey in ["invalid_toctou_mode_git_tree_sha256", "deny_with_false_hardware_attestation"] {
            let negVec = try XCTUnwrap(negVectors[negKey] as? [String: Any])
            let negRespObj = try XCTUnwrap(negVec["response_json"] as? [String: Any])
            let negData = try JSONSerialization.data(withJSONObject: negRespObj)
            let negRawJson = try XCTUnwrap(String(data: negData, encoding: .utf8))
            let decidedAt = try XCTUnwrap((negVec["decided_at_unix_ms"] as? NSNumber)?.uint64Value)
            let expiresAt = try XCTUnwrap((negVec["expires_at_ms"] as? NSNumber)?.uint64Value)

            let badDecideOutcome = NetworkSocketOutcome(
                purpose: "mesh_decide",
                url: "http://192.168.1.42:7777/api/mesh/approvals/\(negVec["approval_id"] as! String)/decide",
                resolvedIp: "192.168.1.42",
                method: "POST",
                statusCode: 200,
                txBytes: 640,
                estimatedHeaderTxBytes: 180,
                measuredBodyTxBytes: 460,
                rxBytes: UInt64(negData.count),
                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                blocked: false,
                hardLocked: false,
                deviceId: deviceId,
                desktopPublicKeyHex: desktopPk,
                desktopFingerprintHex: desktopFp,
                desktopSignatureHex: negVec["desktop_signature_hex"] as? String,
                decideResponseJson: negRawJson,
                expectedApprovalId: negVec["approval_id"] as? String,
                expectedDecision: negVec["decision"] as? String,
                expectedPayloadSha256: negVec["payload_sha256"] as? String,
                expectedApprovalExpiresAtMs: expiresAt,
                clientNowUnixMs: decidedAt + 200
            )
            XCTAssertThrowsError(
                try client.recordNetworkOutcome(badDecideOutcome),
                "Real Rust C FFI recordNetworkOutcome MUST reject negative vector \(negKey)"
            )
        }

        // 6. Shipping UI `ControlPlaneStore.submitApprovalDecision` (`P1 #4`) routes `/decide` through hardened FFI
        //    `decide_response_json` BEFORE mutating UI approval state!
        let desktopSigningKey = try Curve25519.Signing.PrivateKey(
            rawRepresentation: try XCTUnwrap(MeshHexCodec.decodeHex(desktopSeedHex))
        )
        let appAttestCredKey = P256.Signing.PrivateKey()
        let appAttestRpIdHash = Data(SHA256.hash(data: Data("TEAMID1234.design.selfware.substrate".utf8)))

        final class LiveTestHardwareSigner: @unchecked Sendable, BiometricAssertionSigning {
            let p256Key: P256.Signing.PrivateKey
            let credKey: P256.Signing.PrivateKey
            let rpIdHash: Data
            private let lock = NSLock()
            private var signCount: UInt32 = 0

            init(p256Key: P256.Signing.PrivateKey, credKey: P256.Signing.PrivateKey, rpIdHash: Data) {
                self.p256Key = p256Key
                self.credKey = credKey
                self.rpIdHash = rpIdHash
            }

            func enrollHardwareBiometricKey(deviceId: String, timestampMs: UInt64) async throws -> BiometricHardwareEnrollment {
                throw MeshProtocolError.appAttestUnsupported("already enrolled in vault")
            }

            func signApprovalAssertion(
                deviceId: String,
                approval: MobilePendingApproval,
                decision: String,
                timestampMs: UInt64
            ) async throws -> BiometricHardwareAssertion {
                let modality = "face_id"
                let tx = MeshProtocolSchemas.buildBiometricAssertionTranscript(
                    deviceId: deviceId,
                    approvalId: approval.approvalId,
                    biometricChallengeNonce: approval.biometricChallengeNonce,
                    payloadSha256: approval.payloadSha256,
                    decision: decision,
                    timestampMs: timestampMs,
                    biometricModality: modality
                )
                let sig = try p256Key.signature(for: Data(tx.utf8))

                let countBE: UInt32 = lock.withLock {
                    signCount += 1
                    return signCount.bigEndian
                }

                var authData = Data(rpIdHash)
                authData.append(0x01) // flags: UP == 1, AT == 0, ED == 0
                withUnsafeBytes(of: countBE) { authData.append(contentsOf: $0) }
                let clientDataHash = Data(SHA256.hash(data: Data(tx.utf8)))
                var composite = Data(authData)
                composite.append(clientDataHash)
                let assertionNonce = Data(SHA256.hash(data: composite))
                let credSigDer = try credKey.signature(for: assertionNonce).derRepresentation

                var cbor = Data([0xA2, 0x71])
                cbor.append(contentsOf: "authenticatorData".utf8)
                cbor.append(contentsOf: [0x58, UInt8(authData.count)])
                cbor.append(authData)
                cbor.append(0x69)
                cbor.append(contentsOf: "signature".utf8)
                if credSigDer.count < 24 {
                    cbor.append(0x40 | UInt8(credSigDer.count))
                } else {
                    cbor.append(contentsOf: [0x58, UInt8(credSigDer.count)])
                }
                cbor.append(credSigDer)

                return BiometricHardwareAssertion(
                    provenance: .secureEnclaveHardware,
                    biometricModality: modality,
                    p256PublicKeyX963Hex: MeshHexCodec.encodeHex(p256Key.publicKey.x963Representation),
                    p256PublicKeyDerHex: MeshHexCodec.encodeHex(p256Key.publicKey.derRepresentation),
                    signatureDerHex: MeshHexCodec.encodeHex(sig.derRepresentation),
                    signatureRawHex: MeshHexCodec.encodeHex(sig.rawRepresentation),
                    transcript: tx,
                    timestampMs: timestampMs,
                    appAttestAssertionB64: cbor.base64EncodedString()
                )
            }
        }
        var cborEnrolledBioJson = enrolledBioJson
        cborEnrolledBioJson["attestation_format"] = "apple_app_attest_cbor_v1"
        cborEnrolledBioJson["app_attest_cred_p256_pubkey_hex"] = MeshHexCodec.encodeHex(appAttestCredKey.publicKey.x963Representation)
        cborEnrolledBioJson["app_attest_rp_id_hash_hex"] = MeshHexCodec.encodeHex(appAttestRpIdHash)
        cborEnrolledBioJson["last_app_attest_sign_count"] = 0
        try Self.writeSwmvEncryptedVaultArtifact(
            vaultDir: vaultDir,
            vaultKey32: vaultKey32,
            fileName: "mesh_biometric.enc",
            aadDomain: "selfware-mobile:v1:_mesh_biometric:p256_enrollment",
            plaintext: try JSONSerialization.data(withJSONObject: cborEnrolledBioJson)
        )
        let liveClient = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { liveClient.close() }

        let urlConfig = URLSessionConfiguration.ephemeral
        urlConfig.protocolClasses = [Wave20StubLanUrlProtocol.self]
        let netController = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: urlConfig,
            dnsResolver: { _ in ["192.168.1.42"] },
            nativeClient: liveClient
        )
        defer { Wave20StubLanUrlProtocol.handler = nil }

        let store = ControlPlaneStore(
            arguments: [],
            networkController: netController,
            client: liveClient,
            biometricSigner: LiveTestHardwareSigner(
                p256Key: enrolledP256Key,
                credKey: appAttestCredKey,
                rpIdHash: appAttestRpIdHash
            )
        )
        XCTAssertTrue(store.hasVerifiedQrPinnedSession)

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let diffText = "- fn old() {}\n+ fn new() {}"
        let liveCard = MobilePendingApproval(
            approvalId: "appr_live_w20_01",
            toolName: "file_edit",
            riskLabel: "[writes workspace]",
            summary: "Edit src/lib.rs",
            diffOrPreview: diffText,
            payloadSha256: MobilePendingApproval.computeCanonicalPayloadSha256(toolName: "file_edit", diffOrPreview: diffText),
            biometricChallengeNonce: "11223344556677889900aabbccddeeff",
            toctouMode: "workspace_files",
            createdAtMs: nowMs - 1_000,
            expiresAtMs: nowMs + 180_000
        )
        store.pendingApprovals = [liveCard]
        store.activeApprovalSheet = liveCard

        let cardId = liveCard.approvalId
        let cardSha = liveCard.payloadSha256
        let buildSignedLiveDecideAckData: @Sendable (String, String, Bool, Bool, Bool) throws -> Data = {
            decision, toctouMode, toctouVerified, workspaceVerified, hardwareAttested in
            let ackTs = UInt64(Date().timeIntervalSince1970 * 1000)
            let tx = "selfware-mesh-decide-ack:v2:\(cardId):\(deviceId):\(decision):\(decision):\(cardSha.lowercased()):\(toctouMode):\(toctouVerified):\(workspaceVerified):false:false:\(hardwareAttested):\(ackTs):0"
            let sig = try desktopSigningKey.signature(for: Data(tx.utf8))
            let obj: [String: Any] = [
                "status": "decided",
                "approval_id": cardId,
                "decided_by_device_id": deviceId,
                "decision": decision,
                "permission_answer": decision,
                "payload_sha256": cardSha,
                "toctou_mode": toctouMode,
                "toctou_verified": toctouVerified,
                "workspace_toctou_verified": workspaceVerified,
                "closure_toctou_verified": false,
                "idempotent_replay": false,
                "biometric_key_signature_valid": true,
                "hardware_attestation_verified": hardwareAttested,
                "biometric_verified": true,
                "decided_at_ms": ackTs,
                "decided_at_unix_ms": ackTs,
                "server_commit_timestamp_ms": ackTs,
                "desktop_public_key_hex": desktopPk,
                "desktop_fingerprint_hex": desktopFp,
                "desktop_signature_hex": MeshHexCodec.encodeHex(sig),
                "cloud_bytes_sent": 0,
            ]
            return try JSONSerialization.data(withJSONObject: obj)
        }

        // 6a. Reject `"git_tree_sha256"` BEFORE mutating UI approval state
        Wave20StubLanUrlProtocol.handler = { _ in
            (
                200,
                [:],
                try buildSignedLiveDecideAckData("once", "git_tree_sha256", true, true, true)
            )
        }
        let gitTreeAttempt = await store.submitApprovalDecision(for: liveCard, decision: "once")
        if case .success = gitTreeAttempt {
            XCTFail("submitApprovalDecision MUST reject unknown toctou_mode 'git_tree_sha256'")
        }
        XCTAssertEqual(store.pendingApprovals.count, 1, "Rejected git_tree_sha256 ack must NOT evict pending approval")
        XCTAssertEqual(store.activeApprovalSheet?.approvalId, liveCard.approvalId)

        // 6b. Reject `"deny"` with `hardware_attestation_verified: false` BEFORE mutating UI approval state
        Wave20StubLanUrlProtocol.handler = { _ in
            (
                200,
                [:],
                try buildSignedLiveDecideAckData("deny", "workspace_files", false, false, false)
            )
        }
        let unattestedDenyAttempt = await store.submitApprovalDecision(for: liveCard, decision: "deny")
        if case .success = unattestedDenyAttempt {
            XCTFail("submitApprovalDecision MUST reject 'deny' ack when hardware_attestation_verified == false")
        }
        XCTAssertEqual(store.pendingApprovals.count, 1, "Unattested deny ack must NOT evict pending approval")

        // 6c. Valid hardware-attested `"deny"` ack verifies through hardened FFI `decide_response_json` and evicts cleanly!
        Wave20StubLanUrlProtocol.handler = { _ in
            (
                200,
                [:],
                try buildSignedLiveDecideAckData("deny", "workspace_files", false, false, true)
            )
        }
        let validDenyAttempt = await store.submitApprovalDecision(for: liveCard, decision: "deny")
        switch validDenyAttempt {
        case .success(let ack):
            XCTAssertEqual(ack.decision, "deny")
            XCTAssertTrue(ack.hardwareAttestationVerified)
            XCTAssertTrue(ack.biometricVerified)
        case .failure(let err):
            XCTFail("Expected valid hardware-attested deny ack to succeed through real C FFI, got \(err)")
        }
        XCTAssertTrue(store.pendingApprovals.isEmpty)
        XCTAssertNil(store.activeApprovalSheet)
        XCTAssertEqual(store.submissionState(for: liveCard.approvalId), ApprovalSubmissionState.verifiedAccepted)
    }

    @MainActor
    func testWave20_SeniorReviewItem3_MeshPollRejectsStrippedEnvelopeSignatureFieldsFailClosed() async throws {
        let root = try Self.loadGoldenVectorsV2Object()
        let desktopPk = try XCTUnwrap(root["desktop_public_key_hex"] as? String)
        let desktopFp = try XCTUnwrap(root["desktop_fingerprint_hex"] as? String)
        let deviceId = try XCTUnwrap(root["device_id"] as? String)
        let devicePk = try XCTUnwrap(root["device_public_key_hex"] as? String)
        let deviceSeedHex = try XCTUnwrap(root["device_ed25519_seed_hex"] as? String)
        let pollVec = try XCTUnwrap(root["poll_ack_v1"] as? [String: Any])
        let pollReqTs = try XCTUnwrap((pollVec["request_ts_ms"] as? NSNumber)?.uint64Value)
        let fullPollObj = try XCTUnwrap(pollVec["response_json"] as? [String: Any])
        let fullPollData = try JSONSerialization.data(withJSONObject: fullPollObj)

        // Baseline: intact 4-field envelope signature succeeds
        XCTAssertNoThrow(
            try MeshProtocolVerifier.parseAndVerifyMeshPollResponse(
                jsonData: fullPollData,
                expectedDesktopPubkeyHex: desktopPk,
                expectedDeviceId: deviceId,
                expectedRequestTimestampMs: pollReqTs
            )
        )

        // Even passing `requireEnvelopeSignature: false` MUST refuse fail-closed (envelope signature is unconditionally mandatory!)
        XCTAssertThrowsError(
            try MeshProtocolVerifier.parseAndVerifyMeshPollResponse(
                jsonData: fullPollData,
                expectedDesktopPubkeyHex: desktopPk,
                expectedDeviceId: deviceId,
                expectedRequestTimestampMs: pollReqTs,
                requireEnvelopeSignature: false
            )
        )

        // Strip each of the 4 envelope signature fields individually AND all 4 together (LAN MITM downgrade attack)
        let strippedFieldSets: [[String]] = [
            ["desktop_signature_hex"],
            ["approvals_digest_sha256"],
            ["polled_at_unix_ms"],
            ["desktop_public_key_hex", "desktop_fingerprint_hex"],
            ["desktop_signature_hex", "approvals_digest_sha256", "polled_at_unix_ms", "desktop_public_key_hex", "desktop_fingerprint_hex"],
        ]

        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-sr3-poll-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempRoot.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let (_, keychain, vaultKey32) = Self.makeRealKeychainAndVaultKey(tag: "sr3-poll")
        try Self.writeSwmvEncryptedVaultArtifact(
            vaultDir: vaultDir,
            vaultKey32: vaultKey32,
            fileName: "mesh_identity.enc",
            aadDomain: "selfware-mobile:v1:_mesh_identity:ed25519_seed",
            plaintext: try XCTUnwrap(MeshHexCodec.decodeHex(deviceSeedHex))
        )
        let pairV1Sig = try XCTUnwrap((root["pair_ack_v1"] as? [String: Any])?["desktop_signature_hex"] as? String)
        let pairedSessionJson: [String: Any] = [
            "device_id": deviceId,
            "device_public_key_hex": devicePk,
            "desktop_endpoint": "http://192.168.1.42:7777",
            "desktop_public_key_hex": desktopPk,
            "desktop_fingerprint_hex": desktopFp,
            "paired_timestamp_ms": UInt64(1_780_000_100_000),
            "desktop_ack_signature_hex": pairV1Sig,
            "desktop_ack_verified": true,
            "biometric_hardware_attested": true,
        ]
        try Self.writeSwmvEncryptedVaultArtifact(
            vaultDir: vaultDir,
            vaultKey32: vaultKey32,
            fileName: "mesh_paired_session.enc",
            aadDomain: "selfware-mobile:v1:_mesh_session:paired_ack",
            plaintext: try JSONSerialization.data(withJSONObject: pairedSessionJson)
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { client.close() }

        let urlConfig = URLSessionConfiguration.ephemeral
        urlConfig.protocolClasses = [Wave20StubLanUrlProtocol.self]
        let netController = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: urlConfig,
            dnsResolver: { _ in ["192.168.1.42"] },
            nativeClient: client
        )
        defer { Wave20StubLanUrlProtocol.handler = nil }

        let store = ControlPlaneStore(
            arguments: [],
            networkController: netController,
            client: client
        )
        XCTAssertTrue(store.hasVerifiedQrPinnedSession)

        for strippedKeys in strippedFieldSets {
            var mutated = fullPollObj
            for key in strippedKeys {
                mutated.removeValue(forKey: key)
            }
            let strippedData = try JSONSerialization.data(withJSONObject: mutated)
            let strippedJson = try XCTUnwrap(String(data: strippedData, encoding: .utf8))

            // 1. Rejected by `MeshApprovalsPollEnvelope` / `MeshProtocolVerifier.parseAndVerifyMeshPollResponse`
            XCTAssertThrowsError(
                try MeshProtocolVerifier.parseAndVerifyMeshPollResponse(
                    jsonData: strippedData,
                    expectedDesktopPubkeyHex: desktopPk,
                    expectedDeviceId: deviceId,
                    expectedRequestTimestampMs: pollReqTs
                ),
                "Poll response with stripped \(strippedKeys) MUST be rejected by MeshProtocolVerifier"
            )

            // 2. Rejected by real Rust C FFI `client.recordNetworkOutcome`
            let badPollOutcome = NetworkSocketOutcome(
                purpose: "mesh_poll",
                url: "http://192.168.1.42:7777/api/mesh/approvals",
                resolvedIp: "192.168.1.42",
                method: "GET",
                statusCode: 200,
                txBytes: 180,
                estimatedHeaderTxBytes: 180,
                measuredBodyTxBytes: 0,
                rxBytes: UInt64(strippedData.count),
                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                blocked: false,
                hardLocked: false,
                deviceId: deviceId,
                desktopPublicKeyHex: desktopPk,
                desktopFingerprintHex: desktopFp,
                pollResponseJson: strippedJson,
                expectedPollRequestTimestampMs: pollReqTs
            )
            XCTAssertThrowsError(
                try client.recordNetworkOutcome(badPollOutcome),
                "Real Rust C FFI recordNetworkOutcome MUST reject poll response missing \(strippedKeys)"
            )

            // 3. Rejected fail-closed at live `ControlPlaneStore.pollDesktopApprovals()` call site without mutating `pendingApprovals`!
            Wave20StubLanUrlProtocol.handler = { _ in
                (200, [:], strippedData)
            }
            let livePollAttempt = await store.pollDesktopApprovals()
            if case .success = livePollAttempt {
                XCTFail("ControlPlaneStore.pollDesktopApprovals() MUST reject poll response with stripped \(strippedKeys)")
            }
            XCTAssertTrue(store.pendingApprovals.isEmpty, "MITM-stripped poll response must NEVER populate pendingApprovals")
        }
    }
}
