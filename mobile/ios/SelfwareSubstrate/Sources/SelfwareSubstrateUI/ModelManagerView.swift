import CryptoKit
import Darwin
import Foundation
import SelfwareCoreBridge
import SwiftUI
#if canImport(UniformTypeIdentifiers)
import UniformTypeIdentifiers
#endif
#if canImport(UIKit)
import UIKit
#endif

/// Descriptor for a locally installable GGUF model in Selfware's mobile cohort.
public struct MobileModelCatalogItem: Identifiable, Equatable, Sendable {
    public let id: String
    public let displayName: String
    public let filename: String
    public let role: String
    public let quantization: String
    public let approximateBytes: UInt64
    public let expectedSizeBytes: UInt64
    public let minRamGiB: Int
    public let expectedSha256: String
    public let downloadURL: URL

    public init(
        id: String,
        displayName: String,
        filename: String,
        role: String,
        quantization: String,
        approximateBytes: UInt64,
        expectedSizeBytes: UInt64? = nil,
        minRamGiB: Int,
        expectedSha256: String,
        downloadURL: URL
    ) {
        self.id = id
        self.displayName = displayName
        self.filename = filename
        self.role = role
        self.quantization = quantization
        self.approximateBytes = approximateBytes
        self.expectedSizeBytes = expectedSizeBytes ?? approximateBytes
        self.minRamGiB = minRamGiB
        self.expectedSha256 = expectedSha256
        self.downloadURL = downloadURL
    }

    public static let defaultCohort: [MobileModelCatalogItem] = [
        MobileModelCatalogItem(
            id: "functiongemma-270m-it",
            displayName: "FunctionGemma 270M UD-Q6_K_XL",
            filename: "functiongemma-270m-it-UD-Q6_K_XL.gguf",
            role: "Voice Intent Router (Tier 1, 18L 5:1 SWA)",
            quantization: "UD-Q6_K_XL",
            approximateBytes: 286_162_144,
            minRamGiB: 4,
            expectedSha256: "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
            downloadURL: URL(string: "https://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf")!
        ),
        MobileModelCatalogItem(
            id: "lfm3-1.7b-gsq-1gb",
            displayName: "LFM3-1.7B GSQ-RCO IQ4_XS_RCO",
            filename: "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
            role: "Micro-App Builder & Reasoning (Tier 2, 24L Hybrid)",
            quantization: "IQ4_XS_RCO + RotatedQ4_0 KV",
            approximateBytes: 999_984_736,
            minRamGiB: 6,
            expectedSha256: "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
            downloadURL: URL(string: "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf")!
        ),
        MobileModelCatalogItem(
            id: "lfm3-1.7b-gsq-slq",
            displayName: "LFM3-1.7B GSQ+SLQ Q6_K_SLQ",
            filename: "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
            role: "Flagship Micro-App Builder (8 GB+ Pro Cohort)",
            quantization: "Q6_K_SLQ + RotatedQ4_0 KV",
            approximateBytes: 1_587_721_664,
            minRamGiB: 8,
            expectedSha256: "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
            downloadURL: URL(string: "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-Q6_K_SLQ.gguf")!
        ),
    ]

    /// Pinned `unsloth/medgemma-2-E4B-it-GGUF` 8 GB+ clinical cohort + optional `mmproj-F16.gguf` projector.
    public static let medGemmaCohort: [MobileModelCatalogItem] = [
        MobileModelCatalogItem(
            id: "medgemma-2-e4b-it-ud-q4-k-xl",
            displayName: "MedGemma 2 E4B UD-Q4_K_XL",
            filename: "medgemma-2-E4B-it-UD-Q4_K_XL.gguf",
            role: "Primary Clinical Reasoning (8 GB+ SingleResident / 12 GB+ FullResident)",
            quantization: "UD-Q4_K_XL + RotatedQ4_0 KV",
            approximateBytes: 5_126_245_600,
            minRamGiB: 8,
            expectedSha256: "a197e29718b3195847f858c85063a519758ecaf4a1e4ecf549843c05c2b4e551",
            downloadURL: URL(string: "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-Q4_K_XL.gguf")!
        ),
        MobileModelCatalogItem(
            id: "medgemma-2-e4b-it-ud-q3-k-xl",
            displayName: "MedGemma 2 E4B UD-Q3_K_XL",
            filename: "medgemma-2-E4B-it-UD-Q3_K_XL.gguf",
            role: "Tight-Headroom Clinical Quant (8 GB SingleResident)",
            quantization: "UD-Q3_K_XL + RotatedQ4_0 KV",
            approximateBytes: 4_588_408_032,
            minRamGiB: 8,
            expectedSha256: "6d68942c6c9f70d657c05e40471c20b60c5bc9bc5cb5bc3cc4429c995aa9ca08",
            downloadURL: URL(string: "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-Q3_K_XL.gguf")!
        ),
        MobileModelCatalogItem(
            id: "medgemma-2-e4b-it-ud-q2-k-xl",
            displayName: "MedGemma 2 E4B UD-Q2_K_XL",
            filename: "medgemma-2-E4B-it-UD-Q2_K_XL.gguf",
            role: "Compact Clinical Quant (8 GB Jetsam-Constrained)",
            quantization: "UD-Q2_K_XL + RotatedQ4_0 KV",
            approximateBytes: 3_717_111_008,
            minRamGiB: 8,
            expectedSha256: "de7e33e7c20e509c1cde9c300ea04d715e14cbeb60f147b10d1909733801cd9e",
            downloadURL: URL(string: "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-Q2_K_XL.gguf")!
        ),
        MobileModelCatalogItem(
            id: "medgemma-2-e4b-it-ud-iq2-m",
            displayName: "MedGemma 2 E4B UD-IQ2_M",
            filename: "medgemma-2-E4B-it-UD-IQ2_M.gguf",
            role: "Smallest Clinical E4B Quant (8 GB Minimum)",
            quantization: "UD-IQ2_M + RotatedQ4_0 KV",
            approximateBytes: 3_545_079_008,
            minRamGiB: 8,
            expectedSha256: "cde46226c11d6b0b946bfdc8a8d0a730dbbbda3298b379ce838c5a093acefc51",
            downloadURL: URL(string: "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-IQ2_M.gguf")!
        ),
        MobileModelCatalogItem(
            id: "medgemma-2-e4b-mmproj-f16",
            displayName: "MedGemma 2 E4B Multimodal Projector",
            filename: "mmproj-F16.gguf",
            role: "Vision Encoder Co-Resident (12 GB+ FullResident Only)",
            quantization: "F16 Multimodal Projector",
            approximateBytes: 990_372_800,
            minRamGiB: 12,
            expectedSha256: "20a9200140cd7d1d9fd53e050f78ea50b1c50aa8b53752f834e07e95bda0470e",
            downloadURL: URL(string: "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/mmproj-F16.gguf")!
        ),
    ]

    public static let allCatalogItems: [MobileModelCatalogItem] = defaultCohort + medGemmaCohort
}

/// Device Jetsam memory envelope derived from `ProcessInfo.processInfo.physicalMemory`.
public enum DeviceJetsamTier: String, Sendable, Equatable {
    case ram4GB = "4 GB iPhone (Tight Jetsam)"
    case ram6GB = "6 GB iPhone (Standard Mobile)"
    case ram8GBPlus = "8 GB+ iPhone (Pro Full Cohort)"

    public static func detect(physicalMemoryBytes: UInt64 = ProcessInfo.processInfo.physicalMemory) -> DeviceJetsamTier {
        let gib = Double(physicalMemoryBytes) / Double(1024 * 1024 * 1024)
        if gib >= 7.2 {
            return .ram8GBPlus
        } else if gib >= 5.2 {
            return .ram6GB
        } else {
            return .ram4GB
        }
    }

    /// Real-iPad Visual Fix `Finding C`: Idiom-aware device RAM tier label so iPads render
    /// `"8 GB+ iPad (Pro Full Cohort)"` instead of literal `"iPhone"`.
    public func idiomAwareLabel(isTablet: Bool) -> String {
        switch (self, isTablet) {
        case (.ram4GB, true):
            return "4 GB iPad (Tight Jetsam)"
        case (.ram4GB, false):
            return "4 GB iPhone (Tight Jetsam)"
        case (.ram6GB, true):
            return "6 GB iPad (Standard Tablet)"
        case (.ram6GB, false):
            return "6 GB iPhone (Standard Mobile)"
        case (.ram8GBPlus, true):
            return "8 GB+ iPad (Pro Full Cohort)"
        case (.ram8GBPlus, false):
            return "8 GB+ iPhone (Pro Full Cohort)"
        }
    }

    /// Resolves `idiomAwareLabel` from `UIDevice.current.userInterfaceIdiom == .pad` or `.horizontalSizeClass == .regular`.
    public func idiomAwareLabel(
        horizontalSizeClass: UserInterfaceSizeClass?,
        isPadIdiom: Bool = SelfwareSheetPresentationPolicy.currentDeviceIsPad
    ) -> String {
        idiomAwareLabel(isTablet: isPadIdiom || horizontalSizeClass == .regular)
    }

    /// Idiom-aware tier label (`"8 GB+ iPad"` vs `"8 GB+ iPhone"`).
    public func displayTitle(isPad: Bool) -> String {
        idiomAwareLabel(isTablet: isPad)
    }

    @MainActor
    public var idiomAwareTitle: String {
        displayTitle(isPad: SelfwareDeviceIdiom.isPad)
    }

    public var jetsamBudgetSummary: String {
        switch self {
        case .ram4GB:
            return "~1.8 GiB Jetsam ceiling · FunctionGemma 270M always resident; LFM3-1.7B single-resident with TurboQuantK3V2+QJL KV (5.57× F16, 4k ctx)."
        case .ram6GB:
            return "~3.0 GiB Jetsam ceiling · FunctionGemma 270M + LFM3-1.7B GSQ-RCO co-resident with TurboQuantK3V2+QJL KV (5.57× F16, 8k ctx)."
        case .ram8GBPlus:
            return "~3.3–5.5 GiB Jetsam ceiling · Full co-resident cohort with RotatedQ4_0 / TurboQuantK3V2 KV (16k–32k ctx) + Apple Metal 42L GPU acceleration."
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .ram4GB: return .partial
        case .ram6GB: return .info
        case .ram8GBPlus: return .verified
        }
    }
}

public enum ModelInstallState: Equatable, Sendable {
    case notInstalled
    case downloading(progress: Double, resumable: Bool)
    case paused(progress: Double, resumable: Bool)
    case verifyingSha256
    case installed(sha256Hex: String, matchesExpected: Bool)
    case failed(reason: String)
}

/// Actor + per-path lock coordinator serializing concurrent model `.part` staging and atomic GGUF installations (`P0 #3`).
public actor ModelInstallWriteCoordinator {
    public static let shared = ModelInstallWriteCoordinator()

    private var activeKeys: Set<String> = []
    private var waitersByKey: [String: [CheckedContinuation<Void, Never>]] = [:]

    public init() {}

    public func runSerialized<T: Sendable>(
        key: String,
        operation: @Sendable () async throws -> T
    ) async rethrows -> T {
        await acquire(key: key)
        defer { release(key: key) }
        return try await operation()
    }

    private func acquire(key: String) async {
        if !activeKeys.contains(key) {
            activeKeys.insert(key)
            return
        }
        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            waitersByKey[key, default: []].append(cont)
        }
    }

    private func release(key: String) {
        if var queue = waitersByKey[key], !queue.isEmpty {
            let next = queue.removeFirst()
            if queue.isEmpty {
                waitersByKey.removeValue(forKey: key)
            } else {
                waitersByKey[key] = queue
            }
            next.resume(returning: ())
        } else {
            activeKeys.remove(key)
        }
    }
}

private enum ModelWriterLockTable {
    private static let tableLock = NSLock()
    private static var pathLocks: [String: NSLock] = [:]

    static func withExclusivePathLock<T>(for url: URL, _ body: () throws -> T) rethrows -> T {
        let key = url.standardizedFileURL.path
        tableLock.lock()
        let lock: NSLock
        if let existing = pathLocks[key] {
            lock = existing
        } else {
            let created = NSLock()
            pathLocks[key] = created
            lock = created
        }
        tableLock.unlock()

        lock.lock()
        defer { lock.unlock() }
        return try body()
    }
}

/// Resumable, SHA-256 verified GGUF installer managed through both `AirGapNetworkController` (`P0 #3` / `P0 #4`)
/// and `AirGapTransferPolicyController` (`P0 #2`) so engaging Air-Gap Hard Lock cancels all in-flight
/// downloads and invalidates sessions immediately.
@MainActor
public final class LocalModelInstaller: NSObject, ObservableObject {
    /// Strictly holds the 3 `defaultCohort` entries to preserve existing `states.count == 3` invariants.
    @Published public private(set) var states: [String: ModelInstallState] = [:]
    /// Holds install states for extended cohorts (`medGemmaCohort`) without altering `states.count`.
    @Published public private(set) var extendedStates: [String: ModelInstallState] = [:]

    /// Invoked on the main actor immediately after a model finishes downloading and passes SHA-256 verification.
    public var onModelInstalled: ((String) -> Void)?

    public let transferPolicy: AirGapTransferPolicyController
    public let networkController: AirGapNetworkController

    private let modelsDirectory: URL
    private let enforcesTransferPolicyGate: Bool
    private var hardLockObserverId: UUID?
    private var resumeDataByModelId: [String: Data] = [:]
    private var lastProgressByModelId: [String: Double] = [:]
    private var activeTasks: [String: URLSessionTask] = [:]
    private var activeTransferTokens: [String: UUID] = [:]
    private var pausedByUserModelIds: Set<String> = []

    private nonisolated static func resumeDataFileURL(in modelsDirectory: URL, modelId: String) -> URL {
        let safeId = modelId.replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "..", with: "_")
        return modelsDirectory
            .appendingPathComponent(".resume", isDirectory: true)
            .appendingPathComponent("\(safeId).resumedata", isDirectory: false)
    }

    public func hasPersistedResumeData(forModelId modelId: String) -> Bool {
        if resumeDataByModelId[modelId] != nil {
            return true
        }
        let url = Self.resumeDataFileURL(in: modelsDirectory, modelId: modelId)
        guard !Self.isSymbolicLink(at: url.deletingLastPathComponent()),
              !Self.isSymbolicLink(at: url)
        else {
            return false
        }
        return FileManager.default.fileExists(atPath: url.path)
    }

    public func persistResumeDataForTesting(_ data: Data, forModelId modelId: String) {
        resumeDataByModelId[modelId] = data
        persistResumeDataToDisk(data, forModelId: modelId)
    }

    private func persistResumeDataToDisk(_ data: Data, forModelId modelId: String) {
        let fileURL = Self.resumeDataFileURL(in: modelsDirectory, modelId: modelId)
        let dirURL = fileURL.deletingLastPathComponent()
        guard !Self.isSymbolicLink(at: modelsDirectory),
              !Self.isSymbolicLink(at: dirURL),
              !Self.isSymbolicLink(at: fileURL)
        else {
            return
        }
        try? SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: dirURL)
        guard !Self.isSymbolicLink(at: dirURL) else { return }
        try? data.write(to: fileURL, options: .atomic)
        try? Self.ensureBackupExcludedModelFile(at: fileURL)
    }

    /// Marks an existing regular model file (`.gguf`, `.part`, `.resumedata`) as excluded from iCloud/Finder backup.
    public nonisolated static func ensureBackupExcludedModelFile(at url: URL) throws {
        guard !isSymbolicLink(at: url) else {
            throw NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileWriteInvalidFileNameError,
                userInfo: [NSLocalizedDescriptionKey: "Refusing symbolic link while setting backup exclusion on \(url.lastPathComponent)"]
            )
        }
        var mutableURL = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try mutableURL.setResourceValues(values)
    }

    /// Reads the live on-disk `isExcludedFromBackup` resource flag after clearing cached URL values.
    public nonisolated static func isExcludedFromBackup(at url: URL) -> Bool {
        var probe = url
        probe.removeAllCachedResourceValues()
        guard (try? probe.resourceValues(forKeys: [.isExcludedFromBackupKey]))?.isExcludedFromBackup == true else {
            return false
        }
        #if os(macOS)
        let xattrLen = Darwin.getxattr(
            url.path,
            "com.apple.metadata:com_apple_backup_excludeItem",
            nil,
            0,
            0,
            XATTR_NOFOLLOW
        )
        if xattrLen > 0 { return true }
        if xattrLen < 0 && Darwin.errno == ENOTSUP { return true }
        return false
        #else
        return true
        #endif
    }

    private nonisolated static func excludeExistingModelsDirectoryFromBackup(at directoryURL: URL) {
        var st = Darwin.stat()
        guard !isSymbolicLink(at: directoryURL),
              Darwin.lstat(directoryURL.path, &st) == 0,
              (st.st_mode & S_IFMT) == S_IFDIR
        else {
            return
        }
        try? SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: directoryURL)
    }

    private func loadAndConsumePersistedResumeData(forModelId modelId: String) -> Data? {
        let inMem = resumeDataByModelId.removeValue(forKey: modelId)
        let fileURL = Self.resumeDataFileURL(in: modelsDirectory, modelId: modelId)
        defer { Self.deleteRegularFileNoFollow(at: fileURL) }
        if let inMem {
            return inMem
        }
        guard !Self.isSymbolicLink(at: fileURL.deletingLastPathComponent()),
              !Self.isSymbolicLink(at: fileURL)
        else {
            return nil
        }
        return try? Data(contentsOf: fileURL)
    }

    private func clearPersistedResumeData(forModelId modelId: String) {
        resumeDataByModelId.removeValue(forKey: modelId)
        let fileURL = Self.resumeDataFileURL(in: modelsDirectory, modelId: modelId)
        Self.deleteRegularFileNoFollow(at: fileURL)
    }

    public init(modelsDirectory: URL) {
        self.modelsDirectory = modelsDirectory
        self.transferPolicy = .shared
        self.networkController = AirGapNetworkController(initiallyHardLocked: false)
        self.enforcesTransferPolicyGate = false
        super.init()
        self.hardLockObserverId = transferPolicy.addHardLockObserver { [weak self] in
            Task { @MainActor [weak self] in
                self?.handleAirGapHardLockEngaged()
            }
        }
        Self.excludeExistingModelsDirectoryFromBackup(at: modelsDirectory)
        scanInstalledModels(catalog: MobileModelCatalogItem.defaultCohort)
    }

    public init(
        modelsDirectory: URL,
        transferPolicy: AirGapTransferPolicyController
    ) {
        self.modelsDirectory = modelsDirectory
        self.transferPolicy = transferPolicy
        self.networkController = AirGapNetworkController(initiallyHardLocked: transferPolicy.airGapHardLocked)
        self.enforcesTransferPolicyGate = true
        super.init()
        self.hardLockObserverId = transferPolicy.addHardLockObserver { [weak self] in
            Task { @MainActor [weak self] in
                self?.handleAirGapHardLockEngaged()
            }
        }
        Self.excludeExistingModelsDirectoryFromBackup(at: modelsDirectory)
        scanInstalledModels(catalog: MobileModelCatalogItem.defaultCohort)
    }

    public init(
        modelsDirectory: URL,
        networkController: AirGapNetworkController,
        transferPolicy: AirGapTransferPolicyController? = nil
    ) {
        self.modelsDirectory = modelsDirectory
        self.transferPolicy = transferPolicy ?? .shared
        self.networkController = networkController
        self.enforcesTransferPolicyGate = (transferPolicy != nil)
        super.init()
        if let transferPolicy {
            self.hardLockObserverId = transferPolicy.addHardLockObserver { [weak self] in
                Task { @MainActor [weak self] in
                    self?.handleAirGapHardLockEngaged()
                }
            }
        }
        Self.excludeExistingModelsDirectoryFromBackup(at: modelsDirectory)
        scanInstalledModels(catalog: MobileModelCatalogItem.defaultCohort)
    }

    deinit {
        if let obsId = hardLockObserverId {
            transferPolicy.removeHardLockObserver(obsId)
        }
    }

    /// Synchronously cancels all active downloads when Air-Gap Hard Lock engages.
    public func handleAirGapHardLockEngaged() {
        let tasks = activeTasks
        activeTasks.removeAll()
        let tokens = activeTransferTokens
        activeTransferTokens.removeAll()

        for (_, token) in tokens {
            transferPolicy.completeTransfer(token)
        }
        for (modelId, task) in tasks {
            task.cancel()
            setState(
                .failed(reason: "Cancelled immediately by Air-Gap Hard Lock."),
                forModelId: modelId
            )
        }
        let netController = networkController
        Task {
            await netController.engageHardLock()
        }
    }

    public func state(for item: MobileModelCatalogItem) -> ModelInstallState {
        states[item.id] ?? extendedStates[item.id] ?? .notInstalled
    }

    private func isDefaultCohortModel(_ modelId: String) -> Bool {
        MobileModelCatalogItem.defaultCohort.contains(where: { $0.id == modelId })
    }

    private func currentState(forModelId modelId: String) -> ModelInstallState? {
        isDefaultCohortModel(modelId) ? states[modelId] : extendedStates[modelId]
    }

    private func setState(_ state: ModelInstallState, forModelId modelId: String) {
        if isDefaultCohortModel(modelId) {
            states[modelId] = state
        } else {
            extendedStates[modelId] = state
        }
    }

    public func scanInstalledModels(catalog: [MobileModelCatalogItem]) {
        Self.excludeExistingModelsDirectoryFromBackup(at: modelsDirectory)
        let fm = FileManager.default
        for item in catalog {
            let destination = modelsDirectory.appendingPathComponent(item.filename)
            if fm.fileExists(atPath: destination.path) {
                Task { [weak self] in
                    let digest = await Task.detached(priority: .utility) {
                        try? Self.ensureBackupExcludedModelFile(at: destination)
                        return Self.computeSha256Hex(forFileAt: destination)
                    }.value
                    guard let self else { return }
                    if let digest {
                        let matched = Self.isExpectedSha256Matched(
                            expectedSha256: item.expectedSha256,
                            actualSha256Hex: digest
                        )
                        self.setState(.installed(sha256Hex: digest, matchesExpected: matched), forModelId: item.id)
                    } else {
                        self.setState(.failed(reason: "Unable to hash installed GGUF file."), forModelId: item.id)
                    }
                }
            } else if currentState(forModelId: item.id) == nil {
                setState(.notInstalled, forModelId: item.id)
            }
        }
    }

    /// Starts or resumes a user-initiated GGUF download through `AirGapNetworkController` and
    /// `AirGapTransferPolicyController`. Fails closed if Air-Gap Hard Lock is active or if the
    /// catalog entry has no pinned SHA-256 digest.
    public func startOrResumeDownload(item: MobileModelCatalogItem, airGapLocked: Bool) {
        let policyBlocked = enforcesTransferPolicyGate
            && (transferPolicy.airGapHardLocked || !transferPolicy.downloadWindowExplicitlyUnlocked)
        guard !airGapLocked && !networkController.isHardLocked && !policyBlocked else {
            networkController.emitOutcome(
                NetworkSocketOutcome(
                    purpose: "verified_model_download",
                    url: item.downloadURL.absoluteString,
                    method: "GET",
                    txBytes: 0,
                    rxBytes: 0,
                    blocked: true,
                    blockReason: "air_gap_hard_locked",
                    hardLocked: true
                )
            )
            setState(
                .failed(
                    reason: "Blocked by Air-Gap Hard Lock. Temporarily unlock Air-Gap in Privacy & Peripherals or sideload via Files/AirDrop."
                ),
                forModelId: item.id
            )
            return
        }

        let expected = item.expectedSha256.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !expected.isEmpty else {
            setState(.failed(reason: "Missing pinned expected SHA-256."), forModelId: item.id)
            return
        }

        let modelId = item.id
        if activeTasks[modelId] != nil {
            return
        }
        pausedByUserModelIds.remove(modelId)
        let resumeData = loadAndConsumePersistedResumeData(forModelId: modelId)
        let initialProgress = resumeData != nil ? (lastProgressByModelId[modelId] ?? 0.0) : 0.0
        networkController.setHardLocked(false)
        let streamingPartURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-stream-\(modelId)-\(UUID().uuidString).gguf.part")

        let callbacks = AirGapNetworkController.DownloadCallbacks(
            onProgress: { [weak self] totalWritten, totalExpected in
                guard totalExpected > 0 else { return }
                let progress = Double(totalWritten) / Double(totalExpected)
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    if self.enforcesTransferPolicyGate && self.transferPolicy.airGapHardLocked {
                        return
                    }
                    let clamped = min(max(progress, 0.0), 1.0)
                    self.lastProgressByModelId[modelId] = clamped
                    self.setState(.downloading(progress: clamped, resumable: true), forModelId: modelId)
                }
            },
            onFinishedFile: { [weak self] location, _ in
                Task { [weak self] in
                    let stageResult: Result<URL, Error> = await ModelInstallWriteCoordinator.shared.runSerialized(key: modelId) {
                        await Task.detached(priority: .userInitiated) {
                            let partURL = FileManager.default.temporaryDirectory.appendingPathComponent("\(modelId).gguf.part")
                            do {
                                try Self.stageIncomingDownload(from: location, to: partURL)
                                Self.deleteRegularFileNoFollow(at: location)
                                return .success(partURL)
                            } catch {
                                Self.deleteRegularFileNoFollow(at: location)
                                return .failure(error)
                            }
                        }.value
                    }
                    await MainActor.run { [weak self] in
                        guard let self else { return }
                        self.activeTasks.removeValue(forKey: modelId)
                        switch stageResult {
                        case .success(let partURL):
                            self.handleCompletedDownload(for: item, tempLocation: partURL)
                        case .failure(let error):
                            if let token = self.activeTransferTokens.removeValue(forKey: modelId) {
                                self.transferPolicy.completeTransfer(token)
                            }
                            self.setState(.failed(reason: "Staging download failed: \(error.localizedDescription)"), forModelId: modelId)
                        }
                    }
                }
            },
            onCompleteError: { [weak self] error, resumeBytes, cancelledByHardLock in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.activeTasks.removeValue(forKey: modelId)
                    if let token = self.activeTransferTokens.removeValue(forKey: modelId) {
                        self.transferPolicy.completeTransfer(token)
                    }
                    if let resumeBytes {
                        self.resumeDataByModelId[modelId] = resumeBytes
                        self.persistResumeDataToDisk(resumeBytes, forModelId: modelId)
                    }
                    if cancelledByHardLock {
                        self.pausedByUserModelIds.remove(modelId)
                        self.setState(.failed(reason: AirGapNetworkError.cancelledByHardLock.localizedDescription), forModelId: modelId)
                        return
                    }
                    if self.pausedByUserModelIds.remove(modelId) != nil {
                        return
                    }
                    if let error {
                        let nsError = error as NSError
                        if nsError.domain == NSURLErrorDomain && nsError.code == NSURLErrorCancelled {
                            return
                        }
                        self.setState(.failed(reason: error.localizedDescription), forModelId: modelId)
                    }
                }
            }
        )

        do {
            let task = try networkController.startModelDownload(
                modelId: modelId,
                url: item.downloadURL,
                expectedSizeBytes: item.expectedSizeBytes,
                partFileURL: streamingPartURL,
                resumeData: resumeData,
                callbacks: callbacks
            )
            if enforcesTransferPolicyGate {
                guard let token = transferPolicy.registerTransfer(
                    task: task,
                    purpose: .verifiedModelDownload,
                    url: item.downloadURL,
                    expectedSha256Pinned: true
                ) else {
                    task.cancel()
                    setState(.failed(reason: "Blocked by Air-Gap transfer policy controller."), forModelId: modelId)
                    return
                }
                activeTransferTokens[modelId] = token
            }
            activeTasks[modelId] = task
            setState(.downloading(progress: initialProgress, resumable: true), forModelId: modelId)
        } catch {
            setState(.failed(reason: error.localizedDescription), forModelId: modelId)
        }
    }

    public func pauseDownload(modelId: String) {
        if let token = activeTransferTokens.removeValue(forKey: modelId) {
            transferPolicy.completeTransfer(token)
        }
        guard let task = activeTasks.removeValue(forKey: modelId) else { return }
        pausedByUserModelIds.insert(modelId)
        let savedProgress = lastProgressByModelId[modelId] ?? 0.0
        let controller = networkController
        Task { @MainActor [weak self] in
            let resumeData = await controller.pauseModelDownload(task)
            guard let self else { return }
            if let resumeData {
                self.resumeDataByModelId[modelId] = resumeData
                self.persistResumeDataToDisk(resumeData, forModelId: modelId)
            }
            let resumable = self.hasPersistedResumeData(forModelId: modelId)
            self.setState(.paused(progress: savedProgress, resumable: resumable), forModelId: modelId)
        }
    }

    public func cancelDownload(modelId: String) {
        if let token = activeTransferTokens.removeValue(forKey: modelId) {
            transferPolicy.completeTransfer(token)
        }
        pausedByUserModelIds.remove(modelId)
        lastProgressByModelId.removeValue(forKey: modelId)
        clearPersistedResumeData(forModelId: modelId)
        if let task = activeTasks.removeValue(forKey: modelId) {
            task.cancel()
        }
        setState(.notInstalled, forModelId: modelId)
    }

    /// Validates an on-disk GGUF container header (`O_NOFOLLOW | O_RDONLY`, 4-byte `GGUF` magic `0x47,0x47,0x55,0x46`,
    /// little-endian version `2` or `3`, non-empty regular file).
    public nonisolated static func validateGgufHeader(
        at fileURL: URL,
        expectedSizeBytes: UInt64 = 0
    ) -> Result<UInt32, Error> {
        guard !isSymbolicLink(at: fileURL) else {
            return .failure(NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileReadInvalidFileNameError,
                userInfo: [NSLocalizedDescriptionKey: "Refusing symbolic link for imported GGUF file."]
            ))
        }
        let fd = Darwin.open(fileURL.path, O_RDONLY | O_NOFOLLOW)
        guard fd >= 0 else {
            return .failure(NSError(
                domain: NSPOSIXErrorDomain,
                code: Int(errno),
                userInfo: [NSLocalizedDescriptionKey: "Unable to open GGUF file (errno=\(errno))."]
            ))
        }
        defer { _ = Darwin.close(fd) }

        var st = Darwin.stat()
        guard Darwin.fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG else {
            return .failure(NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileReadCorruptFileError,
                userInfo: [NSLocalizedDescriptionKey: "Imported GGUF path is not a regular file."]
            ))
        }
        let fileBytes = UInt64(max(0, st.st_size))
        guard fileBytes >= 24 else {
            return .failure(NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileReadCorruptFileError,
                userInfo: [NSLocalizedDescriptionKey: "Imported file is too small (\(fileBytes) B) to be a valid GGUF container."]
            ))
        }
        if expectedSizeBytes > 0 && fileBytes != expectedSizeBytes {
            return .failure(NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileReadCorruptFileError,
                userInfo: [NSLocalizedDescriptionKey: "Imported GGUF byte size (\(fileBytes) B) does not match pinned catalog size (\(expectedSizeBytes) B)."]
            ))
        }
        var header = [UInt8](repeating: 0, count: 8)
        let n = header.withUnsafeMutableBytes { rawBuf -> Int in
            guard let base = rawBuf.baseAddress else { return -1 }
            return Darwin.read(fd, base, 8)
        }
        guard n == 8,
              header[0] == 0x47,
              header[1] == 0x47,
              header[2] == 0x55,
              header[3] == 0x46
        else {
            return .failure(NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileReadCorruptFileError,
                userInfo: [NSLocalizedDescriptionKey: "Invalid GGUF magic header (expected 'GGUF')."]
            ))
        }
        let version = UInt32(header[4])
            | (UInt32(header[5]) << 8)
            | (UInt32(header[6]) << 16)
            | (UInt32(header[7]) << 24)
        guard version == 2 || version == 3 else {
            return .failure(NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileReadCorruptFileError,
                userInfo: [NSLocalizedDescriptionKey: "Unsupported GGUF container version \(version) (expected v2 or v3)."]
            ))
        }
        return .success(version)
    }

    /// Imports and verifies a local `.gguf` document (`0 B` network egress) completely off `@MainActor`,
    /// validating `GGUF` container magic/version, byte size, and pinned SHA-256 digest before atomic installation.
    @discardableResult
    public func importLocalGgufDocument(
        from sourceURL: URL,
        for item: MobileModelCatalogItem
    ) async -> ModelInstallState {
        let modelId = item.id
        setState(.verifyingSha256, forModelId: modelId)
        let scoped = sourceURL.startAccessingSecurityScopedResource()
        defer {
            if scoped {
                sourceURL.stopAccessingSecurityScopedResource()
            }
        }

        let stagedResult: Result<URL, Error> = await Task.detached(priority: .userInitiated) {
            guard sourceURL.pathExtension.lowercased() == "gguf" else {
                return .failure(NSError(
                    domain: NSCocoaErrorDomain,
                    code: NSFileReadInvalidFileNameError,
                    userInfo: [NSLocalizedDescriptionKey: "Imported document must have a .gguf extension."]
                ))
            }
            switch Self.validateGgufHeader(at: sourceURL, expectedSizeBytes: item.expectedSizeBytes) {
            case .failure(let err):
                return .failure(err)
            case .success:
                break
            }
            let stagingURL = FileManager.default.temporaryDirectory
                .appendingPathComponent("sw-import-\(modelId)-\(UUID().uuidString).gguf.part")
            do {
                try Self.stageIncomingDownload(from: sourceURL, to: stagingURL, consumeSourceViaAtomicMove: false)
                return .success(stagingURL)
            } catch {
                Self.deleteRegularFileNoFollow(at: stagingURL)
                return .failure(error)
            }
        }.value

        switch stagedResult {
        case .failure(let error):
            let failedState: ModelInstallState = .failed(reason: error.localizedDescription)
            setState(failedState, forModelId: modelId)
            return failedState
        case .success(let stagingURL):
            let outcome = await verifyAndInstallDownloadedFileSerialized(for: item, tempLocation: stagingURL)
            clearPersistedResumeData(forModelId: modelId)
            setState(outcome, forModelId: modelId)
            if case .installed(_, true) = outcome {
                onModelInstalled?(modelId)
                SelfwareVoiceOverAnnouncer.announce("Imported and verified local GGUF model \(item.displayName).")
            }
            return outcome
        }
    }

    /// Checks both `URLResourceValues.isSymbolicLink` and `lstat(2)` so live and dangling symlinks are refused.
    public nonisolated static func isSymbolicLink(at url: URL) -> Bool {
        var probe = url
        probe.removeAllCachedResourceValues()
        if (try? probe.resourceValues(forKeys: [.isSymbolicLinkKey]))?.isSymbolicLink == true {
            return true
        }
        var st = Darwin.stat()
        if Darwin.lstat(url.path, &st) == 0 && (st.st_mode & S_IFMT) == S_IFLNK {
            return true
        }
        return false
    }

    private nonisolated static func deleteRegularFileNoFollow(at url: URL) {
        guard !isSymbolicLink(at: url) else { return }
        var st = Darwin.stat()
        if Darwin.lstat(url.path, &st) == 0 && (st.st_mode & S_IFMT) == S_IFREG {
            _ = Darwin.unlink(url.path)
        }
    }

    /// Flushes a regular file to stable storage via `open(O_RDWR | O_NOFOLLOW)` + `fcntl(F_FULLFSYNC)` + `fsync(2)`.
    public nonisolated static func fsyncRegularFile(at url: URL) throws {
        guard !isSymbolicLink(at: url) else {
            throw NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileReadInvalidFileNameError,
                userInfo: [NSLocalizedDescriptionKey: "Refusing symbolic link at \(url.lastPathComponent)"]
            )
        }
        var st = Darwin.stat()
        guard Darwin.lstat(url.path, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG else {
            throw NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileNoSuchFileError,
                userInfo: [NSLocalizedDescriptionKey: "Expected regular file for fsync at \(url.lastPathComponent)"]
            )
        }
        let origPerms = st.st_mode & 0o7777
        var temporarilyEnabledWrite = false
        var fd = Darwin.open(url.path, O_RDWR | O_NOFOLLOW)
        if fd < 0 && errno == EACCES && (origPerms & S_IWUSR) == 0 {
            if !isSymbolicLink(at: url) && Darwin.chmod(url.path, origPerms | S_IWUSR) == 0 {
                temporarilyEnabledWrite = true
                fd = Darwin.open(url.path, O_RDWR | O_NOFOLLOW)
            }
        }
        if fd < 0 && (errno == EACCES || errno == EROFS) {
            fd = Darwin.open(url.path, O_RDONLY | O_NOFOLLOW)
        }
        guard fd >= 0 else {
            let code = errno
            if temporarilyEnabledWrite {
                _ = Darwin.chmod(url.path, origPerms)
            }
            throw NSError(
                domain: NSPOSIXErrorDomain,
                code: Int(code),
                userInfo: [NSLocalizedDescriptionKey: "open(O_RDWR|O_NOFOLLOW) failed for \(url.lastPathComponent): errno \(code)"]
            )
        }
        defer {
            _ = Darwin.close(fd)
            if temporarilyEnabledWrite {
                _ = Darwin.chmod(url.path, origPerms)
            }
        }
        var fst = Darwin.stat()
        guard Darwin.fstat(fd, &fst) == 0, (fst.st_mode & S_IFMT) == S_IFREG else {
            throw NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileReadInvalidFileNameError,
                userInfo: [NSLocalizedDescriptionKey: "Opened descriptor is not a regular file at \(url.lastPathComponent)"]
            )
        }
        if Darwin.fcntl(fd, F_FULLFSYNC) != 0 {
            let code = errno
            if code != ENOTSUP && code != EINVAL {
                throw NSError(
                    domain: NSPOSIXErrorDomain,
                    code: Int(code),
                    userInfo: [NSLocalizedDescriptionKey: "fcntl(F_FULLFSYNC) failed for \(url.lastPathComponent): errno \(code)"]
                )
            }
        }
        if Darwin.fsync(fd) != 0 {
            let code = errno
            throw NSError(
                domain: NSPOSIXErrorDomain,
                code: Int(code),
                userInfo: [NSLocalizedDescriptionKey: "fsync failed for \(url.lastPathComponent): errno \(code)"]
            )
        }
    }

    /// Flushes a directory entry table to stable storage via `open(O_RDONLY | O_DIRECTORY | O_NOFOLLOW)` + `fcntl(F_FULLFSYNC)` + `fsync(2)`.
    public nonisolated static func fsyncDirectory(at url: URL) throws {
        guard !isSymbolicLink(at: url) else {
            throw NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileReadInvalidFileNameError,
                userInfo: [NSLocalizedDescriptionKey: "Refusing symbolic link directory at \(url.lastPathComponent)"]
            )
        }
        var st = Darwin.stat()
        guard Darwin.lstat(url.path, &st) == 0, (st.st_mode & S_IFMT) == S_IFDIR else {
            throw NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileNoSuchFileError,
                userInfo: [NSLocalizedDescriptionKey: "Expected regular directory for fsync at \(url.lastPathComponent)"]
            )
        }
        let fd = Darwin.open(url.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW)
        guard fd >= 0 else {
            let code = errno
            throw NSError(
                domain: NSPOSIXErrorDomain,
                code: Int(code),
                userInfo: [NSLocalizedDescriptionKey: "open(O_DIRECTORY|O_NOFOLLOW) failed for \(url.lastPathComponent): errno \(code)"]
            )
        }
        defer { _ = Darwin.close(fd) }
        if Darwin.fcntl(fd, F_FULLFSYNC) != 0 {
            let code = errno
            if code != ENOTSUP && code != EINVAL {
                throw NSError(
                    domain: NSPOSIXErrorDomain,
                    code: Int(code),
                    userInfo: [NSLocalizedDescriptionKey: "fcntl(F_FULLFSYNC) directory failed for \(url.lastPathComponent): errno \(code)"]
                )
            }
        }
        if Darwin.fsync(fd) != 0 {
            let code = errno
            throw NSError(
                domain: NSPOSIXErrorDomain,
                code: Int(code),
                userInfo: [NSLocalizedDescriptionKey: "fsync directory failed for \(url.lastPathComponent): errno \(code)"]
            )
        }
    }

    private nonisolated static func stageDurableBackupCopy(
        of existingURL: URL,
        to backupURL: URL,
        in directoryURL: URL
    ) throws -> Bool {
        guard !isSymbolicLink(at: existingURL), !isSymbolicLink(at: backupURL) else {
            throw NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileWriteInvalidFileNameError,
                userInfo: [NSLocalizedDescriptionKey: "Refusing symbolic link while staging durable model backup"]
            )
        }
        var existingStat = Darwin.stat()
        if Darwin.lstat(existingURL.path, &existingStat) != 0 {
            let code = errno
            if code == ENOENT {
                return false
            }
            throw NSError(
                domain: NSPOSIXErrorDomain,
                code: Int(code),
                userInfo: [NSLocalizedDescriptionKey: "lstat failed for existing model \(existingURL.lastPathComponent): errno \(code)"]
            )
        }
        guard (existingStat.st_mode & S_IFMT) == S_IFREG else {
            throw NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileWriteInvalidFileNameError,
                userInfo: [NSLocalizedDescriptionKey: "Existing destination is not a regular file: \(existingURL.lastPathComponent)"]
            )
        }
        var staleBakStat = Darwin.stat()
        if Darwin.lstat(backupURL.path, &staleBakStat) == 0 {
            guard (staleBakStat.st_mode & S_IFMT) == S_IFREG else {
                throw NSError(
                    domain: NSCocoaErrorDomain,
                    code: NSFileWriteInvalidFileNameError,
                    userInfo: [NSLocalizedDescriptionKey: "Refusing non-regular backup path: \(backupURL.lastPathComponent)"]
                )
            }
            deleteRegularFileNoFollow(at: backupURL)
        }
        try FileManager.default.copyItem(at: existingURL, to: backupURL)
        do {
            var bakStat = Darwin.stat()
            guard !isSymbolicLink(at: backupURL),
                  Darwin.lstat(backupURL.path, &bakStat) == 0,
                  (bakStat.st_mode & S_IFMT) == S_IFREG,
                  bakStat.st_ino != existingStat.st_ino,
                  bakStat.st_size == existingStat.st_size
            else {
                throw NSError(
                    domain: NSCocoaErrorDomain,
                    code: NSFileWriteUnknownError,
                    userInfo: [NSLocalizedDescriptionKey: "Backup verification failed for \(backupURL.lastPathComponent)"]
                )
            }
            try fsyncRegularFile(at: backupURL)
            try fsyncDirectory(at: directoryURL)
            return true
        } catch {
            deleteRegularFileNoFollow(at: backupURL)
            throw error
        }
    }

    @discardableResult
    private nonisolated static func restoreDurableBackupCopy(
        from backupURL: URL,
        to destURL: URL,
        in directoryURL: URL
    ) -> Bool {
        guard !isSymbolicLink(at: backupURL), !isSymbolicLink(at: destURL) else {
            return false
        }
        var bakStat = Darwin.stat()
        guard Darwin.lstat(backupURL.path, &bakStat) == 0,
              (bakStat.st_mode & S_IFMT) == S_IFREG
        else {
            return false
        }
        do {
            try atomicRenameRegularFile(from: backupURL, to: destURL)
            try? fsyncRegularFile(at: destURL)
            try? fsyncDirectory(at: directoryURL)
            return true
        } catch {
            return false
        }
    }

    private nonisolated static func atomicRenameRegularFile(from stagedURL: URL, to destination: URL) throws {
        guard !isSymbolicLink(at: stagedURL), !isSymbolicLink(at: destination) else {
            throw NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileWriteInvalidFileNameError,
                userInfo: [NSLocalizedDescriptionKey: "Refusing symbolic link during atomic model rename"]
            )
        }
        var dstStat = Darwin.stat()
        if Darwin.lstat(destination.path, &dstStat) == 0 && (dstStat.st_mode & S_IFMT) != S_IFREG {
            throw NSError(
                domain: NSCocoaErrorDomain,
                code: NSFileWriteInvalidFileNameError,
                userInfo: [NSLocalizedDescriptionKey: "Destination path is not a regular file: \(destination.lastPathComponent)"]
            )
        }
        if Darwin.rename(stagedURL.path, destination.path) == 0 {
            return
        }
        let renameErr = errno
        if renameErr == EXDEV {
            if FileManager.default.fileExists(atPath: destination.path) {
                _ = try FileManager.default.replaceItemAt(destination, withItemAt: stagedURL)
            } else {
                try FileManager.default.moveItem(at: stagedURL, to: destination)
            }
            return
        }
        throw NSError(
            domain: NSPOSIXErrorDomain,
            code: Int(renameErr),
            userInfo: [NSLocalizedDescriptionKey: "Atomic rename failed for \(destination.lastPathComponent): errno \(renameErr)"]
        )
    }

    /// Streams file bytes in 1 MiB chunks via `open(O_RDONLY | O_NOFOLLOW)` to verify SHA-256 without spiking mobile RAM.
    public nonisolated static func computeSha256Hex(forFileAt url: URL) -> String? {
        guard !isSymbolicLink(at: url) else { return nil }
        let fd = Darwin.open(url.path, O_RDONLY | O_NOFOLLOW)
        guard fd >= 0 else { return nil }
        var st = Darwin.stat()
        guard Darwin.fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG else {
            _ = Darwin.close(fd)
            return nil
        }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { try? handle.close() }
        var hasher = SHA256()
        while autoreleasepool(invoking: {
            let chunk = try? handle.read(upToCount: 1024 * 1024)
            guard let chunk, !chunk.isEmpty else { return false }
            hasher.update(data: chunk)
            return true
        }) {}
        let digest = hasher.finalize()
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    public nonisolated static func isExpectedSha256Matched(
        expectedSha256: String,
        actualSha256Hex: String
    ) -> Bool {
        let expected = expectedSha256.trimmingCharacters(in: .whitespacesAndNewlines)
        let actual = actualSha256Hex.trimmingCharacters(in: .whitespacesAndNewlines)
        return !expected.isEmpty
            && !actual.isEmpty
            && actual.caseInsensitiveCompare(expected) == .orderedSame
    }

    public nonisolated static func isInstalledStateVerified(
        expectedSha256: String,
        sha256Hex: String,
        matchesExpected: Bool
    ) -> Bool {
        matchesExpected
            && isExpectedSha256Matched(expectedSha256: expectedSha256, actualSha256Hex: sha256Hex)
    }

    /// Nonisolated atomic GGUF verification & replacement entry point usable from background
    /// validation harnesses without hopping onto `@MainActor` (`P0 #3` / `v0926`).
    public nonisolated static func verifyAndInstallDownloadedFileAtomically(
        modelsDirectory: URL,
        for item: MobileModelCatalogItem,
        tempLocation: URL,
        promoteStagedItem: ((URL, URL) throws -> Void)? = nil
    ) -> ModelInstallState {
        performVerifiedFileInstallation(
            modelsDirectory: modelsDirectory,
            for: item,
            tempLocation: tempLocation,
            fsyncStagedFile: Self.fsyncRegularFile(at:),
            promoteStagedItem: promoteStagedItem ?? Self.atomicRenameRegularFile(from:to:),
            fsyncModelsDirectory: Self.fsyncDirectory(at:)
        )
    }

    /// Verifies `tempLocation` against `item.expectedSha256` (failing closed if unpinned or symlinked),
    /// flushes staged file (`fsync`), atomically renames into `modelsDirectory`, and flushes directory (`fsync`).
    public func verifyAndInstallDownloadedFile(
        for item: MobileModelCatalogItem,
        tempLocation: URL
    ) -> ModelInstallState {
        verifyAndInstallDownloadedFile(
            for: item,
            tempLocation: tempLocation,
            fsyncStagedFile: Self.fsyncRegularFile(at:),
            promoteStagedItem: Self.atomicRenameRegularFile(from:to:),
            fsyncModelsDirectory: Self.fsyncDirectory(at:)
        )
    }

    public func verifyAndInstallDownloadedFile(
        for item: MobileModelCatalogItem,
        tempLocation: URL,
        promoteStagedItem: (URL, URL) throws -> Void
    ) -> ModelInstallState {
        verifyAndInstallDownloadedFile(
            for: item,
            tempLocation: tempLocation,
            fsyncStagedFile: Self.fsyncRegularFile(at:),
            promoteStagedItem: promoteStagedItem,
            fsyncModelsDirectory: Self.fsyncDirectory(at:)
        )
    }

    public func verifyAndInstallDownloadedFile(
        for item: MobileModelCatalogItem,
        tempLocation: URL,
        fsyncStagedFile: (URL) throws -> Void,
        promoteStagedItem: (URL, URL) throws -> Void,
        fsyncModelsDirectory: (URL) throws -> Void
    ) -> ModelInstallState {
        Self.performVerifiedFileInstallation(
            modelsDirectory: modelsDirectory,
            for: item,
            tempLocation: tempLocation,
            fsyncStagedFile: fsyncStagedFile,
            promoteStagedItem: promoteStagedItem,
            fsyncModelsDirectory: fsyncModelsDirectory
        )
    }

    private nonisolated static func performVerifiedFileInstallation(
        modelsDirectory: URL,
        for item: MobileModelCatalogItem,
        tempLocation: URL,
        fsyncStagedFile: (URL) throws -> Void,
        promoteStagedItem: (URL, URL) throws -> Void,
        fsyncModelsDirectory: (URL) throws -> Void
    ) -> ModelInstallState {
        let destURL = modelsDirectory.appendingPathComponent(item.filename)
        return ModelWriterLockTable.withExclusivePathLock(for: destURL) {
            let backupURL = destURL.appendingPathExtension("bak")
            let partParentURL = tempLocation.deletingLastPathComponent()
            let stagedURL = destURL
                .deletingLastPathComponent()
                .appendingPathComponent(destURL.lastPathComponent)
                .appendingPathExtension("verified.\(UUID().uuidString)")

            // Refuse symbolic links on modelsDir, partURL (+ parent), stagedURL, backupURL, and destURL BEFORE reading, unlinking, or moving.
            if Self.isSymbolicLink(at: modelsDirectory)
                || Self.isSymbolicLink(at: partParentURL)
                || Self.isSymbolicLink(at: tempLocation)
                || Self.isSymbolicLink(at: stagedURL)
                || Self.isSymbolicLink(at: backupURL)
                || Self.isSymbolicLink(at: destURL)
            {
                return .failed(reason: "Refusing symbolic link in model install path for \(item.filename).")
            }

            var partStat = Darwin.stat()
            guard Darwin.lstat(tempLocation.path, &partStat) == 0, (partStat.st_mode & S_IFMT) == S_IFREG else {
                return .failed(reason: "Downloaded part file is missing or not a regular file.")
            }
            let verifiedBytes = Int64(partStat.st_size)
            if item.expectedSizeBytes > 0 && UInt64(max(0, verifiedBytes)) != item.expectedSizeBytes {
                Self.deleteRegularFileNoFollow(at: tempLocation)
                return .failed(
                    reason: "Downloaded size mismatch for \(item.filename): expected \(item.expectedSizeBytes) bytes, observed \(verifiedBytes) bytes."
                )
            }

            var existingDestStat = Darwin.stat()
            if Darwin.lstat(destURL.path, &existingDestStat) == 0 && (existingDestStat.st_mode & S_IFMT) != S_IFREG {
                return .failed(reason: "Destination path for \(item.filename) is not a regular file.")
            }

            let expected = item.expectedSha256.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !expected.isEmpty else {
                Self.deleteRegularFileNoFollow(at: tempLocation)
                return .failed(reason: "Missing pinned expected SHA-256.")
            }

            var hadDurableBackup = false
            var promotionAttempted = false

            do {
                try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: modelsDirectory)
                var dirStat = Darwin.stat()
                guard !Self.isSymbolicLink(at: modelsDirectory),
                      Darwin.lstat(modelsDirectory.path, &dirStat) == 0,
                      (dirStat.st_mode & S_IFMT) == S_IFDIR
                else {
                    return .failed(reason: "Models directory is not a regular directory.")
                }

                guard let digest = Self.computeSha256Hex(forFileAt: tempLocation) else {
                    return .failed(reason: "SHA-256 streaming hash failed.")
                }
                if digest.caseInsensitiveCompare(expected) != .orderedSame {
                    Self.deleteRegularFileNoFollow(at: tempLocation)
                    return .failed(reason: "SHA-256 mismatch: file rejected and deleted.")
                }

                var collisionStat = Darwin.stat()
                guard !Self.isSymbolicLink(at: stagedURL),
                      Darwin.lstat(stagedURL.path, &collisionStat) != 0
                else {
                    return .failed(reason: "Staged model path collision for \(stagedURL.lastPathComponent).")
                }

                try FileManager.default.moveItem(at: tempLocation, to: stagedURL)
                try fsyncStagedFile(stagedURL)
                guard !Self.isSymbolicLink(at: destURL), !Self.isSymbolicLink(at: backupURL) else {
                    throw NSError(
                        domain: NSCocoaErrorDomain,
                        code: NSFileWriteInvalidFileNameError,
                        userInfo: [NSLocalizedDescriptionKey: "Refusing symbolic link at destination \(destURL.lastPathComponent)"]
                    )
                }
                hadDurableBackup = try Self.stageDurableBackupCopy(
                    of: destURL,
                    to: backupURL,
                    in: modelsDirectory
                )
                promotionAttempted = true
                try promoteStagedItem(stagedURL, destURL)

                // P0 #3: Re-stat exact size AND re-hash SHA-256 on `destURL` AFTER atomic file relocation!
                var finalStat = Darwin.stat()
                guard !Self.isSymbolicLink(at: destURL),
                      Darwin.lstat(destURL.path, &finalStat) == 0,
                      (finalStat.st_mode & S_IFMT) == S_IFREG,
                      Int64(finalStat.st_size) == verifiedBytes,
                      (item.expectedSizeBytes == 0 || UInt64(max(0, finalStat.st_size)) == item.expectedSizeBytes),
                      let installedDigest = Self.computeSha256Hex(forFileAt: destURL),
                      installedDigest.caseInsensitiveCompare(expected) == .orderedSame
                else {
                    throw NSError(
                        domain: NSCocoaErrorDomain,
                        code: NSFileWriteUnknownError,
                        userInfo: [NSLocalizedDescriptionKey: "Post-relocation SHA-256 or byte-size verification failed for \(item.filename)"]
                    )
                }
                try Self.fsyncRegularFile(at: destURL)
                try fsyncModelsDirectory(modelsDirectory)
                if hadDurableBackup {
                    Self.deleteRegularFileNoFollow(at: backupURL)
                    try? Self.fsyncDirectory(at: modelsDirectory)
                    hadDurableBackup = false
                }

                try Self.ensureBackupExcludedModelFile(at: destURL)
                return .installed(sha256Hex: installedDigest, matchesExpected: true)
            } catch {
                Self.deleteRegularFileNoFollow(at: stagedURL)
                if hadDurableBackup {
                    if promotionAttempted {
                        _ = Self.restoreDurableBackupCopy(
                            from: backupURL,
                            to: destURL,
                            in: modelsDirectory
                        )
                    } else {
                        Self.deleteRegularFileNoFollow(at: backupURL)
                    }
                } else if promotionAttempted {
                    Self.deleteRegularFileNoFollow(at: destURL)
                }
                return .failed(reason: "Install error: \(error.localizedDescription)")
            }
        }
    }

    /// Serialized async wrapper around `verifyAndInstallDownloadedFile` gated through `ModelInstallWriteCoordinator`,
    /// offloading synchronous SHA-256 streaming and `fsync` work completely off `@MainActor`.
    public func verifyAndInstallDownloadedFileSerialized(
        for item: MobileModelCatalogItem,
        tempLocation: URL
    ) async -> ModelInstallState {
        let targetModelsDir = modelsDirectory
        let destKey = targetModelsDir.appendingPathComponent(item.filename).standardizedFileURL.path
        return await ModelInstallWriteCoordinator.shared.runSerialized(key: destKey) {
            await Task.detached(priority: .userInitiated) {
                Self.performVerifiedFileInstallation(
                    modelsDirectory: targetModelsDir,
                    for: item,
                    tempLocation: tempLocation,
                    fsyncStagedFile: Self.fsyncRegularFile(at:),
                    promoteStagedItem: Self.atomicRenameRegularFile(from:to:),
                    fsyncModelsDirectory: Self.fsyncDirectory(at:)
                )
            }.value
        }
    }

    /// Stages a finished `URLSession` download onto a unique durable sibling before atomically replacing `partURL`,
    /// ensuring a failed move/copy never destroys a previously staged `.part` file.
    /// When `consumeSourceViaAtomicMove == true` (the default for OS-managed `URLSessionDownloadTask` temp files),
    /// uses zero-copy same-volume `Darwin.rename(2)` + `fsync` + `isExcludedFromBackup = true` so multi-gigabyte
    /// `.gguf` weights are not double-written against iOS's 1 GiB / 24h `EXC_RESOURCE` disk-writes watchdog.
    public nonisolated static func stageIncomingDownload(
        from location: URL,
        to partURL: URL,
        consumeSourceViaAtomicMove: Bool = true
    ) throws {
        try ModelWriterLockTable.withExclusivePathLock(for: partURL) {
            if location.standardizedFileURL == partURL.standardizedFileURL {
                try fsyncRegularFile(at: partURL)
                try fsyncDirectory(at: partURL.deletingLastPathComponent())
                try? ensureBackupExcludedModelFile(at: partURL)
                return
            }
            let fm = FileManager.default
            let partDir = partURL.deletingLastPathComponent()
            let backupPartURL = partURL.appendingPathExtension("bak")
            let incomingURL = partURL.appendingPathExtension("incoming.\(UUID().uuidString)")
            guard !isSymbolicLink(at: location),
                  !isSymbolicLink(at: partDir),
                  !isSymbolicLink(at: partURL),
                  !isSymbolicLink(at: backupPartURL),
                  !isSymbolicLink(at: incomingURL)
            else {
                throw NSError(
                    domain: NSCocoaErrorDomain,
                    code: NSFileWriteInvalidFileNameError,
                    userInfo: [NSLocalizedDescriptionKey: "Refusing symbolic link while staging incoming download"]
                )
            }
            var srcStat = Darwin.stat()
            guard Darwin.lstat(location.path, &srcStat) == 0, (srcStat.st_mode & S_IFMT) == S_IFREG else {
                throw NSError(
                    domain: NSCocoaErrorDomain,
                    code: NSFileReadNoSuchFileError,
                    userInfo: [NSLocalizedDescriptionKey: "Incoming download file is missing or not a regular file: \(location.lastPathComponent)"]
                )
            }
            var hadBackup = false
            var renameAttempted = false
            do {
                try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: partDir)
                guard !isSymbolicLink(at: partDir) else {
                    throw NSError(
                        domain: NSCocoaErrorDomain,
                        code: NSFileWriteInvalidFileNameError,
                        userInfo: [NSLocalizedDescriptionKey: "Refusing symbolic link staging directory"]
                    )
                }
                if consumeSourceViaAtomicMove {
                    if Darwin.rename(location.path, incomingURL.path) != 0 {
                        let renameErr = errno
                        if renameErr == EXDEV || renameErr == EPERM || renameErr == EACCES {
                            try fm.copyItem(at: location, to: incomingURL)
                        } else {
                            throw NSError(
                                domain: NSPOSIXErrorDomain,
                                code: Int(renameErr),
                                userInfo: [NSLocalizedDescriptionKey: "Atomic move failed while staging incoming download: errno \(renameErr)"]
                            )
                        }
                    }
                } else {
                    try fm.copyItem(at: location, to: incomingURL)
                }
                try fsyncRegularFile(at: incomingURL)
                hadBackup = try stageDurableBackupCopy(of: partURL, to: backupPartURL, in: partDir)
                renameAttempted = true
                try atomicRenameRegularFile(from: incomingURL, to: partURL)
                try fsyncRegularFile(at: partURL)
                try fsyncDirectory(at: partDir)
                try? ensureBackupExcludedModelFile(at: partURL)
                if hadBackup {
                    deleteRegularFileNoFollow(at: backupPartURL)
                    try? fsyncDirectory(at: partDir)
                    hadBackup = false
                }
            } catch {
                deleteRegularFileNoFollow(at: incomingURL)
                if hadBackup {
                    if renameAttempted {
                        _ = restoreDurableBackupCopy(from: backupPartURL, to: partURL, in: partDir)
                    } else {
                        deleteRegularFileNoFollow(at: backupPartURL)
                    }
                }
                throw error
            }
        }
    }

    private func handleCompletedDownload(for item: MobileModelCatalogItem, tempLocation: URL) {
        let modelId = item.id
        if let token = activeTransferTokens.removeValue(forKey: modelId) {
            transferPolicy.completeTransfer(token)
        }
        if networkController.isHardLocked || (enforcesTransferPolicyGate && transferPolicy.airGapHardLocked) {
            Self.deleteRegularFileNoFollow(at: tempLocation)
            setState(.failed(reason: "Cancelled by Air-Gap Hard Lock before commit."), forModelId: modelId)
            return
        }
        setState(.verifyingSha256, forModelId: modelId)
        Task { [weak self] in
            guard let self else { return }
            let outcome = await self.verifyAndInstallDownloadedFileSerialized(for: item, tempLocation: tempLocation)
            self.clearPersistedResumeData(forModelId: modelId)
            self.lastProgressByModelId.removeValue(forKey: modelId)
            self.setState(outcome, forModelId: modelId)
            if case .installed(_, true) = outcome {
                self.onModelInstalled?(modelId)
                SelfwareVoiceOverAnnouncer.announce("Installed and verified GGUF model \(item.displayName).")
            }
        }
    }
}

/// Tappable zero-key hardware-fit recipe card (`selfware boot --cards`, Pass C).
public struct BootRecipeCardSpec: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let subtitle: String
    public let footprint: String
    public let minRamGiB: Int
    public let modelIds: [String]
    public let isLanOffload: Bool

    public init(
        id: String,
        title: String,
        subtitle: String,
        footprint: String,
        minRamGiB: Int,
        modelIds: [String],
        isLanOffload: Bool
    ) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.footprint = footprint
        self.minRamGiB = minRamGiB
        self.modelIds = modelIds
        self.isLanOffload = isLanOffload
    }

    public static let mobileRecipes: [BootRecipeCardSpec] = [
        BootRecipeCardSpec(
            id: "fast-router",
            title: "Fast Offline Router",
            subtitle: "Voice intent routing & instant local tools",
            footprint: "273 MiB · 4 GB+",
            minRamGiB: 4,
            modelIds: ["functiongemma-270m-it"],
            isLanOffload: false
        ),
        BootRecipeCardSpec(
            id: "balanced-builder",
            title: "Balanced Local Builder",
            subtitle: "Router + LFM3-1.7B GSQ-RCO with 4-bit KV",
            footprint: "1.2 GiB · 6 GB+",
            minRamGiB: 6,
            modelIds: ["functiongemma-270m-it", "lfm3-1.7b-gsq-1gb"],
            isLanOffload: false
        ),
        BootRecipeCardSpec(
            id: "pro-cohort",
            title: "Pro Full Cohort",
            subtitle: "Flagship Q6_K_SLQ builder + Metal prefill",
            footprint: "1.8 GiB · 8 GB+",
            minRamGiB: 8,
            modelIds: ["functiongemma-270m-it", "lfm3-1.7b-gsq-slq"],
            isLanOffload: false
        ),
        BootRecipeCardSpec(
            id: "desktop-lan",
            title: "Desktop LAN Offload",
            subtitle: "Pair Mac/Linux workstation over RFC-1918 LAN",
            footprint: "0 MiB device RAM · LAN",
            minRamGiB: 0,
            modelIds: [],
            isLanOffload: true
        ),
    ]
}

/// Native SwiftUI Model Manager & Nodes view uniting Pass C's Endpoint Pill, 4 Zero-Key Recipe Cards,
/// `Pair Desktop LAN Node` responsive sheet (`Finding B`), idiom-aware iPad/iPhone RAM labels (`Finding C`),
/// live 10-model compatibility checker, and resumable SHA-256 installs across the 4 GB & MedGemma 2 E4B cohorts.
public struct ModelManagerView: View {
    @ObservedObject public var installer: LocalModelInstaller
    public let airGapHardLock: Bool
    public let jetsamTier: DeviceJetsamTier
    public let physicalRamBytes: UInt64
    public let activeBackendLabel: String
    public let measuredTokensPerSec: Double?
    public let pairedEndpoint: String?
    public let allowTailnet: Bool
    public let compatibilityReport: ModelCompatibilityReport?
    public let onEvaluateCompatibility: (() -> Void)?
    public let onReloadModels: (() -> Void)?
    public let onPairDesktopUri: ((String) -> Result<String, Error>)?
    public let onPairDesktopUriAsync: ((String) async -> Result<String, Error>)?
    public let onUnpairDesktopMesh: (() -> Void)?
    public let onClose: (() -> Void)?

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass

    @State private var selectedRecipeId: String = "balanced-builder"
    @State private var showLanPairingSheet: Bool = false
    @State private var showMeshQrScannerSheet: Bool = false
    @State private var pairingUriInput: String = ""
    @State private var pairingStatusMessage: String? = nil
    @State private var pairingVerifiedSuccess: Bool = false
    @State private var isPairingInFlight: Bool = false
    @State private var cachedStorageCapacity: (availableMb: UInt64, totalMb: UInt64)? = nil
    @State private var pendingImportCatalogItem: MobileModelCatalogItem? = nil
    @State private var isShowingGgufFileImporter: Bool = false

    public init(
        installer: LocalModelInstaller,
        airGapHardLock: Bool,
        jetsamTier: DeviceJetsamTier = .detect(),
        physicalRamBytes: UInt64 = ProcessInfo.processInfo.physicalMemory,
        activeBackendLabel: String = "OFFLINE DETERMINISTIC",
        measuredTokensPerSec: Double? = nil,
        pairedEndpoint: String? = nil,
        allowTailnet: Bool = false,
        compatibilityReport: ModelCompatibilityReport? = nil,
        onEvaluateCompatibility: (() -> Void)? = nil,
        onReloadModels: (() -> Void)? = nil,
        onPairDesktopUri: ((String) -> Result<String, Error>)? = nil,
        onPairDesktopUriAsync: ((String) async -> Result<String, Error>)? = nil,
        onUnpairDesktopMesh: (() -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.installer = installer
        self.airGapHardLock = airGapHardLock
        self.jetsamTier = jetsamTier
        self.physicalRamBytes = physicalRamBytes
        self.activeBackendLabel = activeBackendLabel
        self.measuredTokensPerSec = measuredTokensPerSec
        self.pairedEndpoint = pairedEndpoint
        self.allowTailnet = allowTailnet
        self.compatibilityReport = compatibilityReport
        self.onEvaluateCompatibility = onEvaluateCompatibility
        self.onReloadModels = onReloadModels
        self.onPairDesktopUri = onPairDesktopUri
        self.onPairDesktopUriAsync = onPairDesktopUriAsync
        self.onUnpairDesktopMesh = onUnpairDesktopMesh
        self.onClose = onClose
    }

    private var idiomAwareTierLabel: String {
        jetsamTier.idiomAwareLabel(horizontalSizeClass: horizontalSizeClass)
    }

    public var body: some View {
        Group {
            if onClose != nil {
                VStack(spacing: 0) {
                    sheetHeader
                    Divider().background(SelfwarePalette.hairline)
                    scrollContent
                }
                .background(SelfwarePalette.canvas.ignoresSafeArea())
            } else {
                scrollContent
                    .background(SelfwarePalette.canvas.ignoresSafeArea())
                    .navigationTitle("Models & Nodes")
            }
        }
        .onAppear {
            onEvaluateCompatibility?()
            Task.detached(priority: .utility) {
                let probed = ApplePeripheralBridge.probeLocalStorageCapacityMb()
                await MainActor.run {
                    cachedStorageCapacity = probed
                }
            }
        }
        #if canImport(UniformTypeIdentifiers)
        .fileImporter(
            isPresented: $isShowingGgufFileImporter,
            allowedContentTypes: [.data, .item],
            allowsMultipleSelection: false
        ) { result in
            guard let targetItem = pendingImportCatalogItem else { return }
            pendingImportCatalogItem = nil
            switch result {
            case .success(let urls):
                guard let selectedURL = urls.first else { return }
                Task {
                    _ = await installer.importLocalGgufDocument(from: selectedURL, for: targetItem)
                }
            case .failure(let error):
                SelfwareVoiceOverAnnouncer.announce("Local GGUF import cancelled or failed: \(error.localizedDescription)")
            }
        }
        #endif
        .sheet(isPresented: $showLanPairingSheet) {
            lanPairingSheet
                .selfwareResponsiveSheetPresentation(horizontalSizeClass: horizontalSizeClass)
        }
    }

    private var sheetHeader: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Models & Nodes")
                    .font(.headline.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Text("On-Device GGUF Cohort · SHA-256 Verified")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            Spacer()
            if let onClose {
                Button("Done", action: onClose)
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .higTouchTarget()
                    .accessibilityLabel("Close Local Models")
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(SelfwarePalette.panel)
    }

    private var scrollContent: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                endpointAndHardwarePillCard
                zeroKeyRecipesSection
                deviceFitCard
                compatibilityCheckerCard
                if let onReloadModels {
                    Button {
                        SelfwareHaptics.tap()
                        installer.scanInstalledModels(catalog: MobileModelCatalogItem.defaultCohort)
                        onEvaluateCompatibility?()
                        onReloadModels()
                    } label: {
                        Label("Scan & Load Local GGUF Weights", systemImage: "arrow.triangle.2.circlepath.circle.fill")
                            .font(SelfwareTypography.body.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget - 8)
                    }
                    .buttonStyle(.bordered)
                    .tint(SelfwarePalette.chromeAccentInk)
                }

                Text("4 GB SMALL-MODEL SUBSTRATE COHORT")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                ForEach(MobileModelCatalogItem.defaultCohort) { item in
                    modelCard(item)
                }

                Text("8 GB+ MEDGEMMA 2 E4B CLINICAL COHORT (HAI-DEF)")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                ForEach(MobileModelCatalogItem.medGemmaCohort) { item in
                    modelCard(item)
                }
            }
            .selfwareCenteredColumn(maxWidth: SelfwareMetrics.wideContentMaxWidth)
            .padding(16)
        }
    }

    // MARK: - Pass C Endpoint & Hardware Pill (Real-iPad Visual Fix Finding C)

    private var endpointAndHardwarePillCard: some View {
        let ramGiB = Double(physicalRamBytes) / Double(1024 * 1024 * 1024)
        let tokLabel = measuredTokensPerSec.map { String(format: "%.1f tok/s", $0) } ?? "tok/s idle"
        return VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text("ENDPOINT & HARDWARE")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer(minLength: 4)
                HonestStatusBadge(
                    pairedEndpoint != nil ? "LAN PAIRED" : (airGapHardLock ? "AIR-GAP LOCAL" : "LOCAL READY"),
                    level: pairedEndpoint != nil ? .verified : (airGapHardLock ? .info : .partial)
                )
            }

            HStack(spacing: 8) {
                HonestStatusBadge(
                    activeBackendLabel,
                    level: activeBackendLabel.contains("NEURAL") ? .verified : .partial
                )
                Text(tokLabel)
                    .font(SelfwareTypography.monoBadge)
                    .monospacedDigit()
                    .foregroundStyle(SelfwarePalette.textPrimary)
            }

            Text(String(format: "Physical RAM · %.2f GiB · %@", ramGiB, idiomAwareTierLabel))
                .font(SelfwareTypography.monoCode)
                .monospacedDigit()
                .foregroundStyle(SelfwarePalette.textSecondary)

            if let endpoint = pairedEndpoint {
                HStack(spacing: 8) {
                    Text("Desktop LAN · \(endpoint)")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    Spacer(minLength: 4)
                    if let onUnpairDesktopMesh {
                        Button {
                            SelfwareHaptics.tap()
                            pairingStatusMessage = nil
                            pairingVerifiedSuccess = false
                            onUnpairDesktopMesh()
                        } label: {
                            Text("Unpair")
                                .font(SelfwareTypography.bodySecondary.weight(.semibold))
                        }
                        .buttonStyle(.bordered)
                        .tint(SelfwarePalette.stateGuardrail)
                        .frame(minHeight: SelfwareMetrics.minTouchTarget)
                        .accessibilityIdentifier("sw.models.unpairDesktopButton")
                    }
                }
            }
        }
        .selfwareCard()
        .accessibilityIdentifier("sw.models.endpointPill")
    }

    // MARK: - Pass C 4 Zero-Key Boot Recipe Cards

    private var zeroKeyRecipesSection: some View {
        let ramGiB = Double(physicalRamBytes) / Double(1024 * 1024 * 1024)
        return VStack(alignment: .leading, spacing: SelfwareMetrics.elementSpacing) {
            Text("ZERO-KEY RECIPES (BOOT --CARDS)")
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)

            ForEach(BootRecipeCardSpec.mobileRecipes) { recipe in
                let isSelected = selectedRecipeId == recipe.id
                let fits = recipe.isLanOffload || ramGiB >= Double(recipe.minRamGiB) - 0.8
                Button {
                    SelfwareHaptics.selection()
                    selectedRecipeId = recipe.id
                    if recipe.isLanOffload {
                        pairingStatusMessage = nil
                        pairingVerifiedSuccess = false
                        showLanPairingSheet = true
                    } else if !airGapHardLock {
                        for modelId in recipe.modelIds {
                            if let item = MobileModelCatalogItem.defaultCohort.first(where: { $0.id == modelId }),
                               case .notInstalled = installer.state(for: item)
                            {
                                installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                            }
                        }
                    }
                } label: {
                    HStack(alignment: .center, spacing: 12) {
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 8) {
                                Text(recipe.title)
                                    .font(SelfwareTypography.cardTitle)
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                if isSelected {
                                    Circle()
                                        .fill(SelfwarePalette.chromeAccent)
                                        .frame(width: 8, height: 8)
                                }
                            }
                            Text(recipe.subtitle)
                                .font(SelfwareTypography.bodySecondary)
                                .foregroundStyle(SelfwarePalette.textSecondary)
                                .multilineTextAlignment(.leading)
                            Text(recipe.footprint)
                                .font(SelfwareTypography.monoCode)
                                .foregroundStyle(SelfwarePalette.textMuted)
                        }
                        Spacer(minLength: 8)
                        HonestStatusBadge(
                            recipe.isLanOffload ? (pairedEndpoint != nil ? "PAIRED" : "PAIR") : (fits ? "FIT" : "TIGHT"),
                            level: recipe.isLanOffload
                                ? (pairedEndpoint != nil ? .verified : .info)
                                : (fits ? .verified : .partial)
                        )
                    }
                    .frame(minHeight: 60)
                    .selfwareCard(
                        background: isSelected ? SelfwarePalette.panelAlt : SelfwarePalette.panel,
                        borderColor: isSelected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline,
                        lineWidth: isSelected ? 1.4 : 1
                    )
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("sw.models.recipe.\(recipe.id)")
            }
        }
    }

    // MARK: - Pair Desktop LAN Node Sheet (Real-iPad Visual Fix Finding B + P0 #4 / DeviceMeshHub Handshake)

    private var lanPairingSheet: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("PAIR DESKTOP LAN NODE")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                Button("Close") {
                    showLanPairingSheet = false
                }
                .font(.callout.weight(.semibold))
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                .higTouchTarget()
            }

            Text("Scan the desktop QR code or paste a selfware://mesh/pair?... URI from your desktop Selfware server (RFC-1918 / loopback / Tailscale LAN only, pinned TLS, zero redirects). Enrolls Secure Enclave P-256 hardware attestation and verifies desktop Ed25519 ack.")
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)

            HStack(spacing: 8) {
                TextField("selfware://mesh/pair?v=1&endpoint=…", text: $pairingUriInput)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .padding(.horizontal, 14)
                    .frame(minHeight: SelfwareMetrics.minTouchTarget)
                    .background(SelfwarePalette.panelAlt)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10)
                            .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                    .disabled(isPairingInFlight)
                    .accessibilityIdentifier("sw.models.lanPairField")

                Button {
                    SelfwareHaptics.tap()
                    showMeshQrScannerSheet = true
                } label: {
                    Label("Scan Pair QR", systemImage: "qrcode.viewfinder")
                        .font(SelfwareTypography.bodySecondary.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .padding(.horizontal, 12)
                        .frame(minHeight: SelfwareMetrics.minTouchTarget)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10)
                                .strokeBorder(SelfwarePalette.chromeAccent, lineWidth: 1.2)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                }
                .buttonStyle(.plain)
                .disabled(isPairingInFlight)
                .accessibilityIdentifier("sw.models.scanPairQrButton")
            }
            .sheet(isPresented: $showMeshQrScannerSheet) {
                MeshQrScannerSheet(
                    allowTailnet: allowTailnet,
                    onScannedValidatedUri: { validatedUri in
                        pairingUriInput = validatedUri
                        pairingVerifiedSuccess = false
                        pairingStatusMessage = "QR validated locally — tap Verify & Authenticate LAN Handshake to complete pairing."
                    },
                    onDismiss: {
                        showMeshQrScannerSheet = false
                    }
                )
            }

            if let pairingStatusMessage {
                Text(pairingStatusMessage)
                    .font(SelfwareTypography.monoCode.weight(.medium))
                    .foregroundStyle(
                        pairingVerifiedSuccess ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.statusBlockedInk
                    )
                    .accessibilityIdentifier("sw.models.lanPairStatus")
            }

            Spacer()

            Button {
                SelfwareHaptics.tap()
                guard !airGapHardLock else {
                    SelfwareHaptics.milestoneGuardrail()
                    pairingVerifiedSuccess = false
                    pairingStatusMessage = "Blocked: Air-Gap Hard Lock is active. Enable Sovereign LAN Pairing in Privacy & Peripherals first."
                    return
                }
                let uriSnapshot = pairingUriInput
                let tailnetOptIn = allowTailnet
                if !tailnetOptIn,
                   let outer = URLComponents(string: uriSnapshot.trimmingCharacters(in: .whitespacesAndNewlines)),
                   let epRaw = outer.queryItems?.first(where: {
                       let k = $0.name.lowercased()
                       return k == "ep" || k == "endpoint"
                   })?.value?.trimmingCharacters(in: .whitespacesAndNewlines),
                   MeshQrPairingPayloadValidator.isTailscaleEndpointUrl(epRaw)
                {
                    SelfwareHaptics.milestoneGuardrail()
                    pairingVerifiedSuccess = false
                    pairingStatusMessage = MeshQrScanError.tailnetOptInRequired.localizedDescription
                    return
                }
                isPairingInFlight = true
                pairingVerifiedSuccess = false
                Task {
                    let resolvedEndpoint = await Task.detached(priority: .userInitiated) {
                        Self.extractAndValidatePairingEndpoint(from: uriSnapshot, allowTailnet: tailnetOptIn)
                    }.value
                    guard resolvedEndpoint != nil else {
                        await MainActor.run {
                            isPairingInFlight = false
                            SelfwareHaptics.milestoneGuardrail()
                            pairingVerifiedSuccess = false
                            pairingStatusMessage = "Blocked: pairing URI is malformed or resolves outside private RFC-1918 / loopback / Tailscale LAN."
                        }
                        return
                    }
                    if let onPairDesktopUriAsync {
                        await MainActor.run {
                            pairingStatusMessage = "Enrolling Secure Enclave P-256 & verifying desktop HTTP handshake…"
                        }
                        let outcome = await onPairDesktopUriAsync(uriSnapshot)
                        await MainActor.run {
                            isPairingInFlight = false
                            switch outcome {
                            case .success(let summary):
                                SelfwareHaptics.milestoneVerified()
                                pairingVerifiedSuccess = true
                                pairingStatusMessage = summary
                                showLanPairingSheet = false
                            case .failure(let err):
                                SelfwareHaptics.milestoneGuardrail()
                                pairingVerifiedSuccess = false
                                pairingStatusMessage = err.localizedDescription
                            }
                        }
                    } else {
                        await MainActor.run {
                            isPairingInFlight = false
                            if let onPairDesktopUri {
                                switch onPairDesktopUri(uriSnapshot) {
                                case .success(let summary):
                                    SelfwareHaptics.milestoneVerified()
                                    pairingVerifiedSuccess = true
                                    pairingStatusMessage = summary
                                    showLanPairingSheet = false
                                case .failure(let err):
                                    SelfwareHaptics.milestoneGuardrail()
                                    pairingVerifiedSuccess = false
                                    pairingStatusMessage = err.localizedDescription
                                }
                            } else {
                                SelfwareHaptics.milestoneGuardrail()
                                pairingVerifiedSuccess = false
                                pairingStatusMessage = "Authenticated LAN pairing transport not connected — local URI construction alone never marks pairing complete."
                            }
                        }
                    }
                }
            } label: {
                if isPairingInFlight {
                    HStack(spacing: 8) {
                        ProgressView()
                        Text("Verifying Desktop Handshake…")
                    }
                    .font(SelfwareTypography.body.weight(.semibold))
                    .foregroundStyle(downloadButtonForeground)
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                } else {
                    Text("Verify & Authenticate LAN Handshake")
                        .font(SelfwareTypography.body.weight(.semibold))
                        .foregroundStyle(downloadButtonForeground)
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
            }
            .selfwareProminentButton(tint: downloadButtonTint)
            .disabled(isPairingInFlight || pairingUriInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .accessibilityIdentifier("sw.models.verifyPairButton")
        }
        .padding(SelfwareMetrics.screenPadding)
        .background(SelfwarePalette.panel.ignoresSafeArea())
    }

    /// Parses a `selfware://mesh/pair?...` URI and verifies its `ep=` / `endpoint=` target through
    /// `SovereignLanPinningValidator` (every resolved DNS address must be strictly private LAN/loopback,
    /// Tailscale `100.64.0.0/10` / `*.ts.net` requires `allowTailnet == true` which defaults to `false`,
    /// non-loopback LAN endpoints require `https://`, and duplicate `ep`/`endpoint` or duplicate/malformed `tls_fp` fail closed).
    public nonisolated static func extractAndValidatePairingEndpoint(
        from rawUri: String,
        allowTailnet: Bool = false,
        resolver: SovereignLanPinningValidator.HostAddressResolver? = nil
    ) -> URL? {
        let trimmed = rawUri.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let outer = URLComponents(string: trimmed),
              outer.scheme?.lowercased() == "selfware",
              outer.host?.lowercased() == "mesh",
              outer.path == "/pair",
              let items = outer.queryItems
        else {
            return nil
        }
        let endpointItems = items.filter {
            let key = $0.name.lowercased()
            return key == "ep" || key == "endpoint"
        }
        guard endpointItems.count == 1,
              let endpointRaw = endpointItems[0].value?.trimmingCharacters(in: .whitespacesAndNewlines),
              !endpointRaw.isEmpty,
              let endpointUrl = URL(string: endpointRaw)
        else {
            return nil
        }
        let rawHost = (endpointUrl.host ?? "")
            .trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
            .lowercased()
        if rawHost.hasSuffix(".ts.net") && !MeshQrPairingPayloadValidator.isCanonicalTailscaleMagicDnsHost(rawHost) {
            return nil
        }
        if !allowTailnet && MeshQrPairingPayloadValidator.isTailscaleEndpointUrl(endpointUrl.absoluteString) {
            return nil
        }
        let tlsPinItems = items.filter {
            let key = $0.name.lowercased()
            return key == "tls_fp" || key == "tls_cert_sha256" || key == "pinned_tls_cert_sha256_hex"
        }
        if tlsPinItems.count > 1 {
            return nil
        }
        if let tlsItem = tlsPinItems.first {
            guard let normalizedPin = MeshParsedPairingUri.normalizeTlsFingerprintHex(tlsItem.value),
                  MeshHexCodec.isValidLowerOrUpperHex(normalizedPin, byteCount: 32)
            else {
                return nil
            }
        }
        guard case .success(let plan) = SovereignLanPinningValidator.validateAndResolve(url: endpointUrl, resolver: resolver) else {
            return nil
        }
        if !allowTailnet && plan.allVerifiedIps.contains(where: { AirGapNetworkController.isTailscaleCgnatIp($0) }) {
            return nil
        }
        if endpointUrl.scheme?.lowercased() == "http" {
            let cleanHost = (endpointUrl.host ?? "")
                .trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
                .lowercased()
            let isLoopback = (cleanHost == "127.0.0.1" || cleanHost == "::1" || cleanHost == "localhost")
                && plan.allVerifiedIps.allSatisfy { ip in
                    let norm = ip.trimmingCharacters(in: CharacterSet(charactersIn: "[]")).lowercased()
                    return norm == "127.0.0.1" || norm == "::1" || norm == "::ffff:127.0.0.1"
                }
            if !isLoopback {
                return nil
            }
        }
        return endpointUrl
    }

    private var downloadButtonTint: Color {
        airGapHardLock ? SelfwarePalette.textMuted : SelfwarePalette.chromeAccentInk
    }

    private var downloadButtonForeground: Color {
        let accentHex = airGapHardLock
            ? (colorScheme == .dark ? SelfwarePalette.darkTextMutedHex.hex : SelfwarePalette.lightTextMutedHex.hex)
            : (colorScheme == .dark ? SelfwarePalette.darkChromeAccentHex.hex : SelfwarePalette.lightChromeAccentInkHex.hex)
        return Color.contrastingForeground(forAccentHex: accentHex, colorScheme: colorScheme)
    }

    private var deviceFitCard: some View {
        let ramGiB = Double(physicalRamBytes) / Double(1024 * 1024 * 1024)
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("DEVICE JETSAM FIT PROFILE")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(idiomAwareTierLabel, level: jetsamTier.badgeLevel)
            }
            Text(String(format: "Measured Physical RAM: %.2f GiB", ramGiB))
                .font(.headline.monospaced())
                .foregroundStyle(SelfwarePalette.textPrimary)
            Text(jetsamTier.jetsamBudgetSummary)
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)

            HStack(spacing: 8) {
                HonestStatusBadge("4 GB", level: jetsamTier == .ram4GB ? .partial : .info)
                HonestStatusBadge("6 GB", level: jetsamTier == .ram6GB ? .verified : .info)
                HonestStatusBadge("8 GB+", level: jetsamTier == .ram8GBPlus ? .verified : .info)
            }
        }
        .selfwareCard()
    }

    private var compatibilityCheckerCard: some View {
        let storage = cachedStorageCapacity
        let thermal = ApplePeripheralBridge.currentThermalStateLabel()
        let metrics = compatibilityReport?.deviceMetrics
        let isSim = metrics?.platform == "ios_simulator"

        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Live Device Model-Compatibility Checker")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                if let metrics {
                    HonestStatusBadge(
                        metrics.platform.uppercased(),
                        level: isSim ? .blocked : .verified
                    )
                }
            }

            if isSim {
                HStack(spacing: 8) {
                    HonestStatusBadge("SIMULATOR FAIL-CLOSED", level: .blocked)
                    Text("iOS Simulator reports host macOS RAM and lacks real Jetsam ceilings; all models fail closed.")
                        .font(.caption2)
                        .foregroundStyle(SelfwarePalette.statusBlockedInk)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(8)
                .background(SelfwarePalette.statusBlocked.opacity(0.10))
                .clipShape(RoundedRectangle(cornerRadius: 8))
            }

            if let metrics {
                compatibilityRow("Total Physical RAM", value: "\(metrics.totalRamMb) MiB")
                compatibilityRow(
                    "Jetsam / Available RAM",
                    value: metrics.jetsamCeilingMb.map { "\($0) MiB (Jetsam)" }
                        ?? metrics.availableRamMb.map { "\($0) MiB" }
                        ?? "Unavailable (Simulator)"
                )
                compatibilityRow("Free Storage", value: "\(metrics.freeStorageMb) MiB")
                compatibilityRow("Thermal State", value: metrics.thermalState)
                compatibilityRow(
                    "Accelerators",
                    value: metrics.accelerators.isEmpty ? "none" : metrics.accelerators.joined(separator: ", ")
                )
                compatibilityRow("MedGemma Residency", value: metrics.medgemmaResidencyTier)
            } else {
                compatibilityRow(
                    "Free Storage",
                    value: storage.map { "\($0.availableMb) MiB / \($0.totalMb) MiB" } ?? "Measuring…"
                )
                compatibilityRow("Thermal State", value: thermal)
                Text("Tap Re-evaluate Compatibility to probe all 10 pinned 4 GB & MedGemma 2 E4B models.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }

            if let onEvaluateCompatibility {
                Button("Re-evaluate Compatibility", action: onEvaluateCompatibility)
                    .font(.caption.weight(.semibold))
                    .buttonStyle(.bordered)
                    .tint(SelfwarePalette.chromeAccentInk)
                    .accessibilityIdentifier("reevaluate_compatibility_button")
            }
        }
        .selfwareCard()
    }

    private func compatibilityRow(_ key: String, value: String) -> some View {
        HStack {
            Text(key)
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
            Spacer()
            Text(value)
                .font(.caption.monospaced().weight(.medium))
                .foregroundStyle(SelfwarePalette.textPrimary)
        }
    }

    private func compatibilityEntry(for item: MobileModelCatalogItem) -> ModelCompatibilityEntry? {
        compatibilityReport?.models.first(where: { $0.modelId == item.id || $0.filename == item.filename })
    }

    private func modelCard(_ item: MobileModelCatalogItem) -> some View {
        let state = installer.state(for: item)
        let compat = compatibilityEntry(for: item)
        let ramGiB = Double(physicalRamBytes) / Double(1024 * 1024 * 1024)
        let fitsDevice = ramGiB >= Double(item.minRamGiB) - 0.8

        let badgeLabel: String
        let badgeLevel: HonestStatusBadge.Level
        if let compat {
            switch compat.status {
            case .compatible:
                badgeLabel = "COMPATIBLE"
                badgeLevel = .verified
            case .tight:
                badgeLabel = "TIGHT"
                badgeLevel = .partial
            case .incompatible:
                badgeLabel = "INCOMPATIBLE"
                badgeLevel = .blocked
            }
        } else {
            badgeLabel = fitsDevice ? "FITS \(item.minRamGiB)GB+" : "TIGHT RAM"
            badgeLevel = fitsDevice ? .verified : .partial
        }
        let isIncompatible = (compat?.status == .incompatible)
        let buttonDisabled = isIncompatible
        let resolvedTint = buttonDisabled ? SelfwarePalette.textMuted : downloadButtonTint
        let resolvedFg: Color = buttonDisabled
            ? Color.contrastingForeground(
                forAccentHex: colorScheme == .dark ? SelfwarePalette.darkTextMutedHex.hex : SelfwarePalette.lightTextMutedHex.hex,
                colorScheme: colorScheme
            )
            : downloadButtonForeground

        return VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 10) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(item.displayName)
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text(item.role)
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                Spacer(minLength: 4)
                HonestStatusBadge(badgeLabel, level: badgeLevel)
            }

            Text("\(item.quantization) · ~\(item.approximateBytes / (1024 * 1024)) MiB")
                .font(SelfwareTypography.monoCode)
                .monospacedDigit()
                .foregroundStyle(SelfwarePalette.textMuted)

            if let compat {
                Text("Est. RAM: \(compat.estimatedRamMb) MiB · Storage Req: \(compat.storageRequiredMb) MiB · Cached: \(compat.cachedOnDisk ? "yes" : "no")\(compat.sha256Verified ? " (SHA-256 ok)" : "")")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)

                ForEach(compat.reasons, id: \.self) { reason in
                    Text("• \(reason)")
                        .font(.caption2)
                        .foregroundStyle(compat.status == .incompatible ? SelfwarePalette.statusBlockedInk : SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            switch state {
            case .notInstalled:
                VStack(alignment: .leading, spacing: 8) {
                    Button {
                        SelfwareHaptics.tap()
                        installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                    } label: {
                        Label(
                            isIncompatible
                                ? "Incompatible on This Device"
                                : (airGapHardLock
                                    ? "Air-Gap Locked (Unlock to Download)"
                                    : (installer.hasPersistedResumeData(forModelId: item.id)
                                        ? "Resume Download & Verify SHA-256"
                                        : "Download & Verify SHA-256")),
                            systemImage: (airGapHardLock || isIncompatible) ? "lock.fill" : "arrow.down.circle.fill"
                        )
                        .font(SelfwareTypography.body.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget - 4)
                        .foregroundStyle(resolvedFg)
                    }
                    .selfwareProminentButton(tint: resolvedTint)
                    .disabled(buttonDisabled)

                    #if canImport(UniformTypeIdentifiers)
                    Button {
                        SelfwareHaptics.tap()
                        pendingImportCatalogItem = item
                        isShowingGgufFileImporter = true
                    } label: {
                        Label("Import Local .gguf File (0 B Cloud)…", systemImage: "folder.badge.plus")
                            .font(SelfwareTypography.bodySecondary.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget - 6)
                    }
                    .buttonStyle(.bordered)
                    .tint(SelfwarePalette.chromeAccentInk)
                    .disabled(buttonDisabled)
                    .accessibilityLabel("Import local GGUF file for \(item.displayName)")
                    #endif
                }

            case .downloading(let progress, _):
                VStack(alignment: .leading, spacing: 8) {
                    ProgressView(value: progress)
                        .tint(SelfwarePalette.chromeAccent)
                    HStack {
                        Text(String(format: "Downloading %.0f%%", progress * 100))
                            .font(SelfwareTypography.monoCode)
                            .monospacedDigit()
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        Spacer()
                        Button {
                            SelfwareHaptics.tap()
                            installer.pauseDownload(modelId: item.id)
                        } label: {
                            Text("Pause")
                                .font(SelfwareTypography.monoBadge)
                                .padding(.horizontal, 12)
                                .higTouchTarget()
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)

                        Button {
                            SelfwareHaptics.tap()
                            installer.cancelDownload(modelId: item.id)
                        } label: {
                            Text("Cancel")
                                .font(SelfwareTypography.monoBadge)
                                .padding(.horizontal, 10)
                                .higTouchTarget()
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    }
                }

            case .paused(let progress, let resumable):
                VStack(alignment: .leading, spacing: 8) {
                    ProgressView(value: progress)
                        .tint(SelfwarePalette.statusPartial)
                    HStack {
                        Text(String(format: "Paused %.0f%%%@", progress * 100, resumable ? " (Resume Saved)" : ""))
                            .font(SelfwareTypography.monoCode)
                            .monospacedDigit()
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        Spacer()
                        Button {
                            SelfwareHaptics.tap()
                            installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                        } label: {
                            Text("Resume")
                                .font(SelfwareTypography.monoBadge)
                                .padding(.horizontal, 12)
                                .higTouchTarget()
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .disabled(buttonDisabled)

                        Button {
                            SelfwareHaptics.tap()
                            installer.cancelDownload(modelId: item.id)
                        } label: {
                            Text("Cancel")
                                .font(SelfwareTypography.monoBadge)
                                .padding(.horizontal, 10)
                                .higTouchTarget()
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    }
                }

            case .verifyingSha256:
                HStack(spacing: 10) {
                    ProgressView()
                    Text("Streaming SHA-256 Verification…")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                }

            case .installed(let sha256Hex, let matches):
                let isVerified = LocalModelInstaller.isInstalledStateVerified(
                    expectedSha256: item.expectedSha256,
                    sha256Hex: sha256Hex,
                    matchesExpected: matches
                )
                VStack(alignment: .leading, spacing: 6) {
                    HonestStatusBadge(
                        isVerified ? "INSTALLED · SHA-256 VERIFIED" : "SHA-256 CHECK REQUIRED",
                        level: isVerified ? .verified : .partial
                    )
                    Text("sha256: \(sha256Hex.prefix(32))…")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textMuted)
                }

            case .failed(let reason):
                VStack(alignment: .leading, spacing: 8) {
                    Text(reason)
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    Button {
                        SelfwareHaptics.tap()
                        installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                    } label: {
                        Text("Retry / Resume")
                            .font(SelfwareTypography.body.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                    }
                    .buttonStyle(.bordered)
                    .tint(SelfwarePalette.chromeAccentInk)
                    .disabled(buttonDisabled)
                    #if canImport(UniformTypeIdentifiers)
                    Button {
                        SelfwareHaptics.tap()
                        pendingImportCatalogItem = item
                        isShowingGgufFileImporter = true
                    } label: {
                        Label("Import Local .gguf File (0 B Cloud)…", systemImage: "folder.badge.plus")
                            .font(SelfwareTypography.bodySecondary.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget - 6)
                    }
                    .buttonStyle(.bordered)
                    .tint(SelfwarePalette.chromeAccentInk)
                    .disabled(buttonDisabled)
                    #endif
                }
            }
        }
        .selfwareCard()
    }
}

internal extension AirGapTransferPolicyController {
    var airGapHardLockBlockedForLan: Bool {
        airGapHardLocked || !lanControlExplicitlyUnlocked
    }
}
