import CryptoKit
import Darwin
import Foundation
import SelfwareCoreBridge
import SwiftUI
import UniformTypeIdentifiers
#if canImport(UIKit)
import UIKit
#endif

/// Typed fail-closed errors for Air-Gapped local `.gguf` sideloading and confined model purging (`P1-2`).
public enum ModelSideloadPurgeError: Error, LocalizedError, Equatable, Sendable {
    case invalidFileUrl(String)
    case invalidGgufFilename(String)
    case symlinkRejected(String)
    case invalidModelsDirectory(String)
    case sourceEqualsDestination(String)
    case unreadableSource(String, errno: Int32)
    case nonRegularFile(String)
    case invalidGgufMagic(String)
    case invalidExpectedSha256Format(String)
    case sha256Mismatch(expected: String, actual: String)
    case stagingWriteFailed(String, errno: Int32)
    case backupExclusionFailed(String)
    case pathOutsideModelsDirectory(String)
    case modelFileNotFound(String)
    case unlinkFailed(String, errno: Int32)

    public var errorDescription: String? {
        switch self {
        case .invalidFileUrl(let raw):
            return "Blocked local model operation: expected file URL, got '\(raw)'."
        case .invalidGgufFilename(let name):
            return "Blocked sideload: '\(name)' must be a regular '.gguf' filename without traversal characters."
        case .symlinkRejected(let name):
            return "Blocked local model operation: symbolic links are strictly forbidden ('\(name)')."
        case .invalidModelsDirectory(let path):
            return "Blocked local model operation: invalid models directory '\(path)'."
        case .sourceEqualsDestination(let name):
            return "Blocked sideload: source file '\(name)' already points to the destination path."
        case .unreadableSource(let name, let code):
            return "Blocked sideload: unable to open '\(name)' with O_NOFOLLOW (errno \(code))."
        case .nonRegularFile(let name):
            return "Blocked local model operation: '\(name)' is not a regular file."
        case .invalidGgufMagic(let name):
            return "Blocked sideload: '\(name)' failed 4-byte 'GGUF' magic header verification."
        case .invalidExpectedSha256Format(let raw):
            return "Blocked sideload: expected SHA-256 '\(raw)' is not a valid 64-character hex digest."
        case .sha256Mismatch(let expected, let actual):
            return "Blocked sideload: SHA-256 mismatch (expected \(expected.prefix(16))…, observed \(actual.prefix(16))…)."
        case .stagingWriteFailed(let name, let code):
            return "Sideload staging write failed for '\(name)' (errno \(code))."
        case .backupExclusionFailed(let name):
            return "Sideload failed: measured isExcludedFromBackup returned false for '\(name)'."
        case .pathOutsideModelsDirectory(let path):
            return "Blocked model purge: path '\(path)' escapes confined models directory."
        case .modelFileNotFound(let name):
            return "Model purge failed: '\(name)' does not exist in models directory."
        case .unlinkFailed(let name, let code):
            return "Model purge failed to unlink '\(name)' (errno \(code))."
        }
    }
}

/// Verified receipt returned after sideloading a local `.gguf` weight file with `0 B` network egress (`P1-2`).
public struct SideloadedModelReceipt: Identifiable, Equatable, Sendable {
    public var id: String { filename }
    public let filename: String
    public let destinationURL: URL
    public let sizeBytes: UInt64
    public let sha256Hex: String
    public let matchedCatalogModelId: String?
    public let sha256VerifiedAgainstExpected: Bool
    public let isExcludedFromBackup: Bool
    public let networkEgressBytes: UInt64

    public init(
        filename: String,
        destinationURL: URL,
        sizeBytes: UInt64,
        sha256Hex: String,
        matchedCatalogModelId: String? = nil,
        sha256VerifiedAgainstExpected: Bool,
        isExcludedFromBackup: Bool,
        networkEgressBytes: UInt64 = 0
    ) {
        self.filename = filename
        self.destinationURL = destinationURL
        self.sizeBytes = sizeBytes
        self.sha256Hex = sha256Hex
        self.matchedCatalogModelId = matchedCatalogModelId
        self.sha256VerifiedAgainstExpected = sha256VerifiedAgainstExpected
        self.isExcludedFromBackup = isExcludedFromBackup
        self.networkEgressBytes = networkEgressBytes
    }
}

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
    case paused(progress: Double, savedBytes: UInt64)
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

public typealias ModelDownloadManager = LocalModelInstaller

/// Explicit user-consent preflight receipt shown before any recipe or model download starts (`P1`).
/// Separates recipe/model selection from network download execution, surfacing exact byte size,
/// network isolation posture, measured free disk space reserve, and `.bak` preservation guarantees.
public struct DownloadApprovalPreflight: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let items: [MobileModelCatalogItem]
    public let exactModelBytes: UInt64
    public let requiredDiskReserveBytes: UInt64
    public let measuredFreeDiskBytes: UInt64?
    public let resumableSavedBytes: UInt64
    public let networkPostureLabel: String
    public let airGapLocked: Bool
    public let preservesLastVerifiedBackupOnFailureOrCancel: Bool
    public let existingVerifiedBackupCandidates: [String]

    public var hasSufficientDiskSpace: Bool {
        guard let free = measuredFreeDiskBytes else { return true }
        let remainingNeeded = exactModelBytes > resumableSavedBytes
            ? (exactModelBytes - resumableSavedBytes)
            : 0
        let requiredWithSafetyMargin = remainingNeeded &+ (64 * 1024 * 1024)
        return free >= requiredWithSafetyMargin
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
    /// Holds receipts for custom sideloaded `.gguf` weights outside the pinned catalog without altering `states.count`.
    @Published public private(set) var customSideloadedModels: [SideloadedModelReceipt] = []
    @Published public var lastSideloadReceipt: SideloadedModelReceipt? = nil
    @Published public var lastPurgedBytesReceipt: String? = nil
    @Published public var lastSideloadOrPurgeError: String? = nil
    /// Measured `.part` bytes persisted across pause/cancel and app recreation (`P1`).
    @Published public private(set) var resumablePartBytesByModelId: [String: UInt64] = [:]

    /// Invoked on the main actor immediately after a model finishes downloading and passes SHA-256 verification.
    public var onModelInstalled: ((String) -> Void)?

    public let transferPolicy: AirGapTransferPolicyController
    public let networkController: AirGapNetworkController
    public var modelsDirectoryURL: URL { modelsDirectory }

    private let modelsDirectory: URL
    private let enforcesTransferPolicyGate: Bool
    private var hardLockObserverId: UUID?
    private var resumeDataByModelId: [String: Data] = [:]
    private var activeTasks: [String: URLSessionTask] = [:]
    private var activeTransferTokens: [String: UUID] = [:]
    private var pausedByUserModelIds: Set<String> = []

    public init(modelsDirectory: URL) {
        self.modelsDirectory = modelsDirectory
        self.transferPolicy = .shared
        self.networkController = .shared
        self.enforcesTransferPolicyGate = true
        super.init()
        self.hardLockObserverId = transferPolicy.addHardLockObserver { [weak self] in
            Task { @MainActor [weak self] in
                self?.handleAirGapHardLockEngaged()
            }
        }
        scanInstalledModels(catalog: MobileModelCatalogItem.defaultCohort)
    }

    public init(
        modelsDirectory: URL,
        transferPolicy: AirGapTransferPolicyController
    ) {
        self.modelsDirectory = modelsDirectory
        self.transferPolicy = transferPolicy
        self.networkController = (transferPolicy === AirGapTransferPolicyController.shared)
            ? .shared
            : AirGapNetworkController(initiallyHardLocked: transferPolicy.airGapHardLocked)
        self.enforcesTransferPolicyGate = true
        super.init()
        self.hardLockObserverId = transferPolicy.addHardLockObserver { [weak self] in
            Task { @MainActor [weak self] in
                self?.handleAirGapHardLockEngaged()
            }
        }
        scanInstalledModels(catalog: MobileModelCatalogItem.defaultCohort)
    }

    public init(
        modelsDirectory: URL,
        networkController: AirGapNetworkController,
        transferPolicy: AirGapTransferPolicyController? = nil
    ) {
        let resolvedPolicy = transferPolicy ?? .shared
        self.modelsDirectory = modelsDirectory
        self.transferPolicy = resolvedPolicy
        self.networkController = networkController
        self.enforcesTransferPolicyGate = true
        super.init()
        self.hardLockObserverId = resolvedPolicy.addHardLockObserver { [weak self] in
            Task { @MainActor [weak self] in
                self?.handleAirGapHardLockEngaged()
            }
        }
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
        let fm = FileManager.default
        for item in catalog {
            let destination = modelsDirectory.appendingPathComponent(item.filename)
            if fm.fileExists(atPath: destination.path) {
                Task { [weak self] in
                    let digest = await Task.detached(priority: .utility) {
                        Self.computeSha256Hex(forFileAt: destination)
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
            let savedPart = existingPartBytes(forModelId: item.id)
            if savedPart > 0 {
                resumablePartBytesByModelId[item.id] = savedPart
            } else {
                resumablePartBytesByModelId.removeValue(forKey: item.id)
            }
        }
    }

    public func scanInstalledModels() {
        scanInstalledModels(catalog: MobileModelCatalogItem.allCatalogItems)
    }

    /// Reads any persisted `<model>.part.meta.json` sidecar for `modelId` (`P1`).
    public nonisolated func persistedPartMetadata(
        forModelId modelId: String
    ) -> AirGapNetworkController.ResumablePartMetadata? {
        let partURL = deterministicPartFileURL(forModelId: modelId)
        let metaURL = AirGapNetworkController.partMetadataFileURL(for: partURL)
        guard !Self.isSymbolicLink(at: metaURL),
              let raw = try? Data(contentsOf: metaURL)
        else {
            return nil
        }
        return try? JSONDecoder().decode(AirGapNetworkController.ResumablePartMetadata.self, from: raw)
    }

    /// Builds a measured `DownloadApprovalPreflight` without initiating any network socket (`P1`).
    public func buildDownloadApprovalPreflight(
        title: String? = nil,
        items: [MobileModelCatalogItem],
        airGapLocked: Bool
    ) -> DownloadApprovalPreflight {
        let exactBytes = items.reduce(UInt64(0)) { acc, item in
            let itemBytes = item.expectedSizeBytes > 0 ? item.expectedSizeBytes : UInt64(max(0, item.approximateBytes))
            return acc &+ itemBytes
        }
        let savedBytes = items.reduce(UInt64(0)) { acc, item in
            acc &+ existingPartBytes(forModelId: item.id)
        }
        let reserveBytes = exactBytes &+ (64 * 1024 * 1024)
        let measuredFree = Self.measureAvailableDiskBytes(in: modelsDirectory)
        let isHardLocked = airGapLocked || networkController.isHardLocked || transferPolicy.airGapHardLocked
        let posture: String
        if isHardLocked {
            posture = "Air-Gap Hard Locked (Unlock Verified Download Window First)"
        } else if transferPolicy.downloadWindowExplicitlyUnlocked && transferPolicy.lanControlExplicitlyUnlocked {
            posture = "LAN + Pinned HTTPS Download Window (SHA-256 Enforced)"
        } else if transferPolicy.downloadWindowExplicitlyUnlocked {
            posture = "Verified Pinned HTTPS Download Window (SHA-256 Enforced)"
        } else {
            posture = "Download Window Locked (Consent Required)"
        }
        var existingInstalled: [String] = []
        let fm = FileManager.default
        for item in items {
            let dest = modelsDirectory.appendingPathComponent(item.filename)
            if fm.fileExists(atPath: dest.path) {
                existingInstalled.append(item.filename)
            }
        }
        let resolvedTitle = title ?? (items.count == 1 ? items[0].displayName : "\(items.count) Models Selected")
        let id = items.map(\.id).joined(separator: "+")
        return DownloadApprovalPreflight(
            id: id.isEmpty ? UUID().uuidString : id,
            title: resolvedTitle,
            items: items,
            exactModelBytes: exactBytes,
            requiredDiskReserveBytes: reserveBytes,
            measuredFreeDiskBytes: measuredFree,
            resumableSavedBytes: savedBytes,
            networkPostureLabel: posture,
            airGapLocked: isHardLocked,
            preservesLastVerifiedBackupOnFailureOrCancel: true,
            existingVerifiedBackupCandidates: existingInstalled
        )
    }

    public nonisolated static func measureAvailableDiskBytes(in directory: URL) -> UInt64? {
        let fm = FileManager.default
        var probeURL = directory
        if !fm.fileExists(atPath: probeURL.path) {
            probeURL = directory.deletingLastPathComponent()
        }
        if !fm.fileExists(atPath: probeURL.path) {
            probeURL = fm.temporaryDirectory
        }
        if let vals = try? probeURL.resourceValues(forKeys: [
            .volumeAvailableCapacityForImportantUsageKey,
            .volumeAvailableCapacityKey,
        ]) {
            if let important = vals.volumeAvailableCapacityForImportantUsage, important > 0 {
                return UInt64(important)
            }
            if let std = vals.volumeAvailableCapacity, std > 0 {
                return UInt64(std)
            }
        }
        if let attrs = try? fm.attributesOfFileSystem(forPath: probeURL.path),
           let freeNum = attrs[.systemFreeSize] as? NSNumber,
           freeNum.int64Value >= 0
        {
            return freeNum.uint64Value
        }
        return nil
    }

    /// Deterministic `.part` file path (`sw-stream-\(sanitizedModelId).gguf.part`) inside `modelsDirectory` (`P1 #9e`).
    /// Preserved across pause, cancel, Air-Gap Hard Lock, and transient network errors so byte-range `Range: bytes=<N>-`
    /// downloads resume without losing already downloaded bytes.
    public nonisolated func deterministicPartFileURL(forModelId modelId: String) -> URL {
        let sanitized = modelId.filter { ch in
            ch.isASCII && (ch.isLetter || ch.isNumber || ch == "-" || ch == "_" || ch == ".")
        }
        let safeId = sanitized.isEmpty ? "model" : sanitized
        return modelsDirectory.appendingPathComponent("sw-stream-\(safeId).gguf.part", isDirectory: false)
    }

    /// Returns measured regular-file byte length of any preserved `.part` file for `modelId` (`0` if absent or symlink).
    public nonisolated func existingPartBytes(forModelId modelId: String) -> UInt64 {
        let partURL = deterministicPartFileURL(forModelId: modelId)
        guard !Self.isSymbolicLink(at: partURL) else { return 0 }
        var st = Darwin.stat()
        guard Darwin.lstat(partURL.path, &st) == 0,
              (st.st_mode & S_IFMT) == S_IFREG,
              st.st_size > 0
        else {
            return 0
        }
        return UInt64(st.st_size)
    }

    /// Starts or resumes a user-initiated GGUF download through `AirGapNetworkController` and
    /// `AirGapTransferPolicyController`. Fails closed if Air-Gap Hard Lock is active or if the
    /// catalog entry has no pinned SHA-256 digest.
    public func startOrResumeDownload(item: MobileModelCatalogItem, airGapLocked: Bool) {
        let expected = item.expectedSha256.trimmingCharacters(in: .whitespacesAndNewlines)
        let policyBlocked = enforcesTransferPolicyGate
            && !transferPolicy.canAuthorize(
                purpose: .verifiedModelDownload,
                url: item.downloadURL,
                expectedSha256Pinned: !expected.isEmpty
            )
        guard !airGapLocked && !networkController.isHardLocked && !policyBlocked else {
            let isHard = airGapLocked
                || networkController.isHardLocked
                || (enforcesTransferPolicyGate && transferPolicy.airGapHardLocked)
            let reasonCode = isHard ? "air_gap_hard_locked" : "transfer_window_locked"
            networkController.emitOutcome(
                NetworkSocketOutcome(
                    purpose: "verified_model_download",
                    url: item.downloadURL.absoluteString,
                    method: "GET",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    blocked: true,
                    blockReason: reasonCode,
                    hardLocked: isHard
                )
            )
            setState(
                .failed(
                    reason: isHard
                        ? "Blocked by Air-Gap Hard Lock. Temporarily unlock Air-Gap in Privacy & Peripherals or sideload via Files/AirDrop."
                        : "Blocked by Air-Gap Transfer Policy (\(reasonCode)). Unlock the Verified Download window before starting downloads."
                ),
                forModelId: item.id
            )
            return
        }

        guard !expected.isEmpty else {
            setState(.failed(reason: "Missing pinned expected SHA-256."), forModelId: item.id)
            return
        }

        let modelId = item.id
        if activeTasks[modelId] != nil {
            return
        }
        do {
            let modelsExcluded = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: modelsDirectory)
            guard modelsExcluded else {
                setState(.failed(reason: "Models directory failed measured backup-exclusion verification."), forModelId: modelId)
                return
            }
        } catch {
            setState(.failed(reason: "Backup exclusion failed: \(error.localizedDescription)"), forModelId: modelId)
            return
        }
        pausedByUserModelIds.remove(modelId)
        let resumeData = resumeDataByModelId.removeValue(forKey: modelId)
        let streamingPartURL = deterministicPartFileURL(forModelId: modelId)
        let priorBytes = existingPartBytes(forModelId: modelId)
        if persistedPartMetadata(forModelId: modelId) == nil {
            try? AirGapNetworkController.persistPartMetadata(
                AirGapNetworkController.ResumablePartMetadata(
                    url: item.downloadURL.absoluteString,
                    expectedTotalBytes: item.expectedSizeBytes > 0 ? item.expectedSizeBytes : nil
                ),
                for: streamingPartURL
            )
        }
        let initialProgress: Double = (item.expectedSizeBytes > 0 && priorBytes > 0)
            ? min(max(Double(priorBytes) / Double(item.expectedSizeBytes), 0.0), 1.0)
            : 0.0

        let callbacks = AirGapNetworkController.DownloadCallbacks(
            onProgress: { [weak self] totalWritten, totalExpected in
                guard totalExpected > 0 else { return }
                let progress = Double(totalWritten) / Double(totalExpected)
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    if self.enforcesTransferPolicyGate && self.transferPolicy.airGapHardLocked {
                        return
                    }
                    self.setState(.downloading(progress: min(max(progress, 0.0), 1.0), resumable: true), forModelId: modelId)
                }
            },
            onFinishedFile: { [weak self] location, _ in
                Task { @MainActor [weak self] in
                    let stageResult: Result<URL, Error> = await ModelInstallWriteCoordinator.shared.runSerialized(key: modelId) {
                        do {
                            try Self.stageIncomingDownload(from: location, to: streamingPartURL)
                            if location.standardizedFileURL != streamingPartURL.standardizedFileURL {
                                Self.deleteRegularFileNoFollow(at: location)
                            }
                            return .success(streamingPartURL)
                        } catch {
                            if location.standardizedFileURL != streamingPartURL.standardizedFileURL {
                                Self.deleteRegularFileNoFollow(at: location)
                            }
                            return .failure(error)
                        }
                    }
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
            var registeredTokenBeforeResume: UUID?
            let task = try networkController.startModelDownload(
                modelId: modelId,
                url: item.downloadURL,
                expectedSizeBytes: item.expectedSizeBytes,
                expectedSha256: expected,
                partFileURL: streamingPartURL,
                resumeData: resumeData,
                beforeResume: { [weak self] createdTask in
                    guard let self else { return false }
                    guard self.enforcesTransferPolicyGate else { return true }
                    guard self.transferPolicy.canAuthorize(
                        purpose: .verifiedModelDownload,
                        url: item.downloadURL,
                        expectedSha256Pinned: true
                    ),
                    let token = self.transferPolicy.registerTransfer(
                        task: createdTask,
                        purpose: .verifiedModelDownload,
                        url: item.downloadURL,
                        expectedSha256Pinned: true
                    ) else {
                        return false
                    }
                    registeredTokenBeforeResume = token
                    return true
                },
                callbacks: callbacks
            )
            if let token = registeredTokenBeforeResume {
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
        let catalogItem = MobileModelCatalogItem.allCatalogItems.first(where: { $0.id == modelId })
        if let dlTask = task as? URLSessionDownloadTask {
            dlTask.cancel { [weak self] resumeData in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    if let resumeData {
                        self.resumeDataByModelId[modelId] = resumeData
                    }
                    let savedBytes = self.existingPartBytes(forModelId: modelId)
                    if savedBytes > 0 {
                        self.resumablePartBytesByModelId[modelId] = savedBytes
                    }
                    let totalBytes = catalogItem?.expectedSizeBytes ?? 0
                    let progress = (totalBytes > 0 && savedBytes > 0)
                        ? min(max(Double(savedBytes) / Double(totalBytes), 0.0), 1.0)
                        : 0.0
                    self.setState(
                        .paused(progress: progress, savedBytes: savedBytes),
                        forModelId: modelId
                    )
                }
            }
        } else {
            task.cancel()
            let savedBytes = existingPartBytes(forModelId: modelId)
            if savedBytes > 0 {
                resumablePartBytesByModelId[modelId] = savedBytes
            }
            let totalBytes = catalogItem?.expectedSizeBytes ?? 0
            let progress = (totalBytes > 0 && savedBytes > 0)
                ? min(max(Double(savedBytes) / Double(totalBytes), 0.0), 1.0)
                : 0.0
            setState(.paused(progress: progress, savedBytes: savedBytes), forModelId: modelId)
        }
    }

    /// Cancels an active download while preserving any deterministic `.part` file on disk (`P1 #9e`)
    /// so a subsequent `startOrResumeDownload` resumes via `Range: bytes=<existingBytes>-`.
    public func cancelDownload(modelId: String) {
        if let token = activeTransferTokens.removeValue(forKey: modelId) {
            transferPolicy.completeTransfer(token)
        }
        pausedByUserModelIds.insert(modelId)
        if let task = activeTasks.removeValue(forKey: modelId) {
            task.cancel()
        }
        let savedBytes = existingPartBytes(forModelId: modelId)
        if savedBytes > 0 {
            resumablePartBytesByModelId[modelId] = savedBytes
        }
        setState(.notInstalled, forModelId: modelId)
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

    public nonisolated static func atomicRenameRegularFile(from stagedURL: URL, to destination: URL) throws {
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
        fsyncModelsDirectory: (URL) throws -> Void,
        applyBackupExclusion: (URL) throws -> Bool = SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at:)
    ) -> ModelInstallState {
        Self.verifyAndInstallDownloadedFileOffMain(
            modelsDirectory: modelsDirectory,
            for: item,
            tempLocation: tempLocation,
            fsyncStagedFile: fsyncStagedFile,
            promoteStagedItem: promoteStagedItem,
            fsyncModelsDirectory: fsyncModelsDirectory,
            applyBackupExclusion: applyBackupExclusion
        )
    }

    /// Off-`@MainActor` streaming SHA-256 verification + durable `.bak` backup + atomic promotion (`P1`).
    public nonisolated static func verifyAndInstallDownloadedFileOffMain(
        modelsDirectory: URL,
        for item: MobileModelCatalogItem,
        tempLocation: URL,
        fsyncStagedFile: (URL) throws -> Void = LocalModelInstaller.fsyncRegularFile(at:),
        promoteStagedItem: (URL, URL) throws -> Void = LocalModelInstaller.atomicRenameRegularFile(from:to:),
        fsyncModelsDirectory: (URL) throws -> Void = LocalModelInstaller.fsyncDirectory(at:),
        applyBackupExclusion: (URL) throws -> Bool = SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at:)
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
                AirGapNetworkController.unlinkPartMetadata(for: tempLocation)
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
                AirGapNetworkController.unlinkPartMetadata(for: tempLocation)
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
                    AirGapNetworkController.unlinkPartMetadata(for: tempLocation)
                    return .failed(reason: "SHA-256 mismatch: file rejected and deleted.")
                }

                var collisionStat = Darwin.stat()
                guard !Self.isSymbolicLink(at: stagedURL),
                      Darwin.lstat(stagedURL.path, &collisionStat) != 0
                else {
                    return .failed(reason: "Staged model path collision for \(stagedURL.lastPathComponent).")
                }

                try FileManager.default.moveItem(at: tempLocation, to: stagedURL)
                AirGapNetworkController.unlinkPartMetadata(for: tempLocation)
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

                let measuredExcluded = try applyBackupExclusion(destURL)
                guard measuredExcluded else {
                    throw SelfwareCoreError.keyProvisioningLockFailed(
                        "Measured isExcludedFromBackup returned false on '\(destURL.lastPathComponent)'."
                    )
                }
                if hadDurableBackup {
                    Self.deleteRegularFileNoFollow(at: backupURL)
                    try? Self.fsyncDirectory(at: modelsDirectory)
                    hadDurableBackup = false
                }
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

    /// Serialized async wrapper around `verifyAndInstallDownloadedFileOffMain` gated through `ModelInstallWriteCoordinator`,
    /// running streaming SHA-256 hashing and file promotion strictly off `@MainActor` (`P1`).
    public func verifyAndInstallDownloadedFileSerialized(
        for item: MobileModelCatalogItem,
        tempLocation: URL
    ) async -> ModelInstallState {
        let targetModelsDir = modelsDirectory
        let destKey = targetModelsDir.appendingPathComponent(item.filename).standardizedFileURL.path
        return await ModelInstallWriteCoordinator.shared.runSerialized(key: destKey) {
            await Task.detached(priority: .userInitiated) {
                Self.verifyAndInstallDownloadedFileOffMain(
                    modelsDirectory: targetModelsDir,
                    for: item,
                    tempLocation: tempLocation
                )
            }.value
        }
    }

    /// Stages a finished `URLSession` download onto a unique durable sibling before atomically replacing `partURL`,
    /// ensuring a failed copy never destroys a previously staged `.part` file.
    public nonisolated static func stageIncomingDownload(
        from location: URL,
        to partURL: URL
    ) throws {
        try ModelWriterLockTable.withExclusivePathLock(for: partURL) {
            if location.standardizedFileURL == partURL.standardizedFileURL {
                try fsyncRegularFile(at: partURL)
                try fsyncDirectory(at: partURL.deletingLastPathComponent())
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
            var hadBackup = false
            var renameAttempted = false
            do {
                try fm.createDirectory(at: partDir, withIntermediateDirectories: true)
                guard !isSymbolicLink(at: partDir) else {
                    throw NSError(
                        domain: NSCocoaErrorDomain,
                        code: NSFileWriteInvalidFileNameError,
                        userInfo: [NSLocalizedDescriptionKey: "Refusing symbolic link staging directory"]
                    )
                }
                try fm.copyItem(at: location, to: incomingURL)
                try fsyncRegularFile(at: incomingURL)
                hadBackup = try stageDurableBackupCopy(of: partURL, to: backupPartURL, in: partDir)
                renameAttempted = true
                try atomicRenameRegularFile(from: incomingURL, to: partURL)
                try fsyncRegularFile(at: partURL)
                try fsyncDirectory(at: partDir)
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
            // P1 #9e: Preserve `.part` on Hard Lock cancellation — only unlink on explicit purge or SHA-256 mismatch!
            let saved = existingPartBytes(forModelId: modelId)
            if saved > 0 {
                resumablePartBytesByModelId[modelId] = saved
            }
            setState(.failed(reason: "Cancelled by Air-Gap Hard Lock before commit."), forModelId: modelId)
            return
        }
        setState(.verifyingSha256, forModelId: modelId)
        let targetModelsDir = modelsDirectory
        let destKey = targetModelsDir.appendingPathComponent(item.filename).standardizedFileURL.path
        Task.detached(priority: .userInitiated) { [weak self] in
            let outcome = await ModelInstallWriteCoordinator.shared.runSerialized(key: destKey) {
                Self.verifyAndInstallDownloadedFileOffMain(
                    modelsDirectory: targetModelsDir,
                    for: item,
                    tempLocation: tempLocation
                )
            }
            await MainActor.run { [weak self] in
                guard let self else { return }
                self.resumablePartBytesByModelId.removeValue(forKey: modelId)
                self.setState(outcome, forModelId: modelId)
                if case .installed(_, true) = outcome {
                    self.onModelInstalled?(modelId)
                }
            }
        }
    }

    // MARK: - P1-2: Air-Gapped Local `.gguf` Sideloading (`0 B` Egress) & Confined Model Purging

    private nonisolated static func normalizeCanonicalPosixPath(_ raw: String) -> String {
        var out = raw
        while out.count > 1 && out.hasSuffix("/") {
            out.removeLast()
        }
        return out
    }

    private nonisolated static func resolveRealPathString(at path: String) -> String? {
        guard let cPtr = Darwin.realpath(path, nil) else {
            return nil
        }
        defer { Darwin.free(cPtr) }
        return normalizeCanonicalPosixPath(String(cString: cPtr))
    }

    private nonisolated static func isValidHexDigest64(_ raw: String) -> Bool {
        guard raw.count == 64 else { return false }
        return raw.allSatisfy { ch in
            ch.isASCII && (ch.isNumber || ("a"..."f").contains(ch) || ("A"..."F").contains(ch))
        }
    }

    private nonisolated static func writeAllBytes(
        fd: Int32,
        buffer: UnsafeRawBufferPointer,
        filename: String
    ) throws {
        guard let base = buffer.baseAddress, buffer.count > 0 else { return }
        var offset = 0
        while offset < buffer.count {
            let written = Darwin.write(fd, base.advanced(by: offset), buffer.count - offset)
            if written > 0 {
                offset += written
            } else if written < 0 && errno == EINTR {
                continue
            } else {
                throw ModelSideloadPurgeError.stagingWriteFailed(filename, errno: errno)
            }
        }
    }

    public nonisolated static func formatByteCount(_ bytes: UInt64) -> String {
        if bytes >= 1024 * 1024 * 1024 {
            return String(format: "%.2f GiB (%llu B)", Double(bytes) / Double(1024 * 1024 * 1024), bytes)
        } else if bytes >= 1024 * 1024 {
            return String(format: "%.1f MiB (%llu B)", Double(bytes) / Double(1024 * 1024), bytes)
        } else if bytes >= 1024 {
            return String(format: "%.1f KiB (%llu B)", Double(bytes) / 1024.0, bytes)
        }
        return "\(bytes) B"
    }

    /// Sideloads a local `.gguf` weight file into `modelsDirectory` with `0 B` network egress (permitted even under Air-Gap Hard Lock).
    /// - Verifies 4-byte `"GGUF"` magic header (`0x47, 0x47, 0x55, 0x46`)
    /// - Rejects live & dangling symlinks via `URLResourceValues.isSymbolicLink`, `lstat(2)`, and `open(O_NOFOLLOW)`
    /// - Computes single-pass streaming SHA-256 over the opened descriptor (eliminating source TOCTOU)
    /// - Atomically stages, `fsync`s, and renames into `modelsDirectory`
    /// - Sets and measures `isExcludedFromBackup = true`
    public nonisolated static func sideloadLocalGgufFile(
        from sourceURL: URL,
        into modelsDirectory: URL,
        expectedSha256Hex: String? = nil
    ) throws -> SideloadedModelReceipt {
        guard sourceURL.isFileURL else {
            throw ModelSideloadPurgeError.invalidFileUrl(sourceURL.absoluteString)
        }
        guard modelsDirectory.isFileURL else {
            throw ModelSideloadPurgeError.invalidFileUrl(modelsDirectory.absoluteString)
        }

        let rawFilename = sourceURL.lastPathComponent.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !rawFilename.isEmpty,
              rawFilename != ".",
              rawFilename != "..",
              !rawFilename.hasPrefix("."),
              !rawFilename.contains("/"),
              !rawFilename.contains("\\"),
              !rawFilename.contains("\0"),
              rawFilename.count > 5,
              rawFilename.lowercased().hasSuffix(".gguf")
        else {
            throw ModelSideloadPurgeError.invalidGgufFilename(rawFilename)
        }

        let normalizedExpectedSha: String?
        if let rawExpected = expectedSha256Hex?.trimmingCharacters(in: .whitespacesAndNewlines),
           !rawExpected.isEmpty
        {
            guard isValidHexDigest64(rawExpected) else {
                throw ModelSideloadPurgeError.invalidExpectedSha256Format(rawExpected)
            }
            normalizedExpectedSha = rawExpected.lowercased()
        } else {
            normalizedExpectedSha = nil
        }

        guard !isSymbolicLink(at: sourceURL) else {
            throw ModelSideloadPurgeError.symlinkRejected(sourceURL.lastPathComponent)
        }
        guard !isSymbolicLink(at: modelsDirectory) else {
            throw ModelSideloadPurgeError.symlinkRejected(modelsDirectory.lastPathComponent)
        }

        _ = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: modelsDirectory)
        var dirStat = Darwin.stat()
        guard !isSymbolicLink(at: modelsDirectory),
              Darwin.lstat(modelsDirectory.path, &dirStat) == 0,
              (dirStat.st_mode & S_IFMT) == S_IFDIR
        else {
            throw ModelSideloadPurgeError.invalidModelsDirectory(modelsDirectory.path)
        }

        let destURL = modelsDirectory.appendingPathComponent(rawFilename, isDirectory: false)
        guard destURL.deletingLastPathComponent().standardizedFileURL.path == modelsDirectory.standardizedFileURL.path else {
            throw ModelSideloadPurgeError.invalidGgufFilename(rawFilename)
        }

        return try ModelWriterLockTable.withExclusivePathLock(for: destURL) {
            guard !isSymbolicLink(at: sourceURL) else {
                throw ModelSideloadPurgeError.symlinkRejected(sourceURL.lastPathComponent)
            }
            guard !isSymbolicLink(at: destURL) else {
                throw ModelSideloadPurgeError.symlinkRejected(destURL.lastPathComponent)
            }

            let srcFd = Darwin.open(sourceURL.path, O_RDONLY | O_NOFOLLOW)
            if srcFd < 0 {
                let code = errno
                if code == ELOOP {
                    throw ModelSideloadPurgeError.symlinkRejected(sourceURL.lastPathComponent)
                }
                throw ModelSideloadPurgeError.unreadableSource(sourceURL.lastPathComponent, errno: code)
            }
            defer { _ = Darwin.close(srcFd) }

            var srcStat = Darwin.stat()
            guard Darwin.fstat(srcFd, &srcStat) == 0 else {
                throw ModelSideloadPurgeError.unreadableSource(sourceURL.lastPathComponent, errno: errno)
            }
            guard (srcStat.st_mode & S_IFMT) == S_IFREG else {
                throw ModelSideloadPurgeError.nonRegularFile(sourceURL.lastPathComponent)
            }
            guard srcStat.st_size >= 4 else {
                throw ModelSideloadPurgeError.invalidGgufMagic(sourceURL.lastPathComponent)
            }

            var existingDestStat = Darwin.stat()
            if Darwin.lstat(destURL.path, &existingDestStat) == 0 {
                if (existingDestStat.st_mode & S_IFMT) == S_IFLNK {
                    throw ModelSideloadPurgeError.symlinkRejected(destURL.lastPathComponent)
                }
                guard (existingDestStat.st_mode & S_IFMT) == S_IFREG else {
                    throw ModelSideloadPurgeError.nonRegularFile(destURL.lastPathComponent)
                }
                if existingDestStat.st_dev == srcStat.st_dev && existingDestStat.st_ino == srcStat.st_ino {
                    throw ModelSideloadPurgeError.sourceEqualsDestination(destURL.lastPathComponent)
                }
            }

            let stagedURL = modelsDirectory.appendingPathComponent(
                ".\(rawFilename).sideload.\(UUID().uuidString).part",
                isDirectory: false
            )
            let backupURL = destURL.appendingPathExtension("bak")
            guard !isSymbolicLink(at: stagedURL), !isSymbolicLink(at: backupURL) else {
                throw ModelSideloadPurgeError.symlinkRejected(rawFilename)
            }

            let stagedFd = Darwin.open(stagedURL.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
            guard stagedFd >= 0 else {
                let code = errno
                if code == ELOOP {
                    throw ModelSideloadPurgeError.symlinkRejected(stagedURL.lastPathComponent)
                }
                throw ModelSideloadPurgeError.stagingWriteFailed(rawFilename, errno: code)
            }

            var stagedClosed = false
            var hadDurableBackup = false
            var promotionAttempted = false

            do {
                let chunkCapacity = 1024 * 1024
                var buffer = [UInt8](repeating: 0, count: chunkCapacity)
                var headerBytes: [UInt8] = []
                headerBytes.reserveCapacity(4)
                var hasher = SHA256()
                var totalBytes: UInt64 = 0

                while true {
                    let readCount: Int = buffer.withUnsafeMutableBytes { rawBuf in
                        guard let ptr = rawBuf.baseAddress else { return 0 }
                        return Darwin.read(srcFd, ptr, chunkCapacity)
                    }
                    if readCount > 0 {
                        if headerBytes.count < 4 {
                            let needed = min(4 - headerBytes.count, readCount)
                            headerBytes.append(contentsOf: buffer[0..<needed])
                            if headerBytes.count == 4 && headerBytes != [0x47, 0x47, 0x55, 0x46] {
                                throw ModelSideloadPurgeError.invalidGgufMagic(rawFilename)
                            }
                        }
                        try buffer.withUnsafeBytes { rawBuf in
                            let slice = UnsafeRawBufferPointer(rebasing: rawBuf[0..<readCount])
                            hasher.update(bufferPointer: slice)
                            try writeAllBytes(fd: stagedFd, buffer: slice, filename: rawFilename)
                        }
                        totalBytes += UInt64(readCount)
                    } else if readCount == 0 {
                        break
                    } else if errno == EINTR {
                        continue
                    } else {
                        throw ModelSideloadPurgeError.unreadableSource(rawFilename, errno: errno)
                    }
                }

                guard headerBytes == [0x47, 0x47, 0x55, 0x46], totalBytes >= 4 else {
                    throw ModelSideloadPurgeError.invalidGgufMagic(rawFilename)
                }
                guard totalBytes == UInt64(max(0, srcStat.st_size)) else {
                    throw ModelSideloadPurgeError.stagingWriteFailed(rawFilename, errno: EIO)
                }

                if Darwin.fcntl(stagedFd, F_FULLFSYNC) != 0 {
                    let code = errno
                    if code != ENOTSUP && code != EINVAL {
                        throw ModelSideloadPurgeError.stagingWriteFailed(rawFilename, errno: code)
                    }
                }
                if Darwin.fsync(stagedFd) != 0 {
                    throw ModelSideloadPurgeError.stagingWriteFailed(rawFilename, errno: errno)
                }
                _ = Darwin.close(stagedFd)
                stagedClosed = true

                let computedSha256 = hasher.finalize().map { String(format: "%02x", $0) }.joined()
                let catalogMatch = MobileModelCatalogItem.allCatalogItems.first(where: { $0.filename == rawFilename })
                let catalogExpectedSha: String? = {
                    guard let raw = catalogMatch?.expectedSha256.trimmingCharacters(in: .whitespacesAndNewlines),
                          !raw.isEmpty
                    else {
                        return nil
                    }
                    return raw
                }()
                // §4.2.2b: Verify `catalogMatch.expectedSha256` BEFORE overwriting any pinned catalog destination file!
                let effectiveExpectedSha = normalizedExpectedSha ?? catalogExpectedSha
                if let expected = effectiveExpectedSha,
                   computedSha256.caseInsensitiveCompare(expected) != .orderedSame
                {
                    deleteRegularFileNoFollow(at: stagedURL)
                    throw ModelSideloadPurgeError.sha256Mismatch(expected: expected, actual: computedSha256)
                }

                hadDurableBackup = try stageDurableBackupCopy(
                    of: destURL,
                    to: backupURL,
                    in: modelsDirectory
                )
                promotionAttempted = true
                try atomicRenameRegularFile(from: stagedURL, to: destURL)

                var finalStat = Darwin.stat()
                guard !isSymbolicLink(at: destURL),
                      Darwin.lstat(destURL.path, &finalStat) == 0,
                      (finalStat.st_mode & S_IFMT) == S_IFREG,
                      UInt64(max(0, finalStat.st_size)) == totalBytes,
                      let installedDigest = computeSha256Hex(forFileAt: destURL),
                      installedDigest.caseInsensitiveCompare(computedSha256) == .orderedSame
                else {
                    throw ModelSideloadPurgeError.stagingWriteFailed(rawFilename, errno: EIO)
                }

                try fsyncRegularFile(at: destURL)
                try fsyncDirectory(at: modelsDirectory)

                let measuredExcluded = try SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at: destURL)
                guard measuredExcluded else {
                    throw ModelSideloadPurgeError.backupExclusionFailed(rawFilename)
                }
                if hadDurableBackup {
                    deleteRegularFileNoFollow(at: backupURL)
                    try? fsyncDirectory(at: modelsDirectory)
                    hadDurableBackup = false
                }

                let verifiedAgainstExpected = (effectiveExpectedSha != nil)

                return SideloadedModelReceipt(
                    filename: rawFilename,
                    destinationURL: destURL,
                    sizeBytes: totalBytes,
                    sha256Hex: computedSha256,
                    matchedCatalogModelId: catalogMatch?.id,
                    sha256VerifiedAgainstExpected: verifiedAgainstExpected,
                    isExcludedFromBackup: measuredExcluded,
                    networkEgressBytes: 0
                )
            } catch {
                if !stagedClosed {
                    _ = Darwin.close(stagedFd)
                }
                deleteRegularFileNoFollow(at: stagedURL)
                if hadDurableBackup {
                    if promotionAttempted {
                        _ = restoreDurableBackupCopy(
                            from: backupURL,
                            to: destURL,
                            in: modelsDirectory
                        )
                    } else {
                        deleteRegularFileNoFollow(at: backupURL)
                    }
                } else if promotionAttempted {
                    deleteRegularFileNoFollow(at: destURL)
                }
                throw error
            }
        }
    }

    /// Safely purges an installed model weight file strictly confined inside `modelsDirectory` (`P1-2`).
    /// Refuses parent traversal (`..`), sibling prefix escapes, symlinks (leaf or intermediate), and non-regular files,
    /// unlinks the weight file, `fsync`s the directory, and returns exact reclaimed bytes.
    @discardableResult
    public nonisolated static func purgeInstalledModel(
        at modelURL: URL,
        within modelsDirectory: URL
    ) throws -> UInt64 {
        guard modelURL.isFileURL else {
            throw ModelSideloadPurgeError.invalidFileUrl(modelURL.absoluteString)
        }
        guard modelsDirectory.isFileURL else {
            throw ModelSideloadPurgeError.invalidFileUrl(modelsDirectory.absoluteString)
        }

        let rawComponents = modelURL.pathComponents
        if rawComponents.contains("..") {
            throw ModelSideloadPurgeError.pathOutsideModelsDirectory(modelURL.path)
        }
        let leafName = modelURL.lastPathComponent.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !leafName.isEmpty, leafName != ".", leafName != ".." else {
            throw ModelSideloadPurgeError.pathOutsideModelsDirectory(modelURL.path)
        }

        guard !isSymbolicLink(at: modelsDirectory) else {
            throw ModelSideloadPurgeError.symlinkRejected(modelsDirectory.lastPathComponent)
        }

        var dirStat = Darwin.stat()
        guard Darwin.lstat(modelsDirectory.path, &dirStat) == 0,
              (dirStat.st_mode & S_IFMT) == S_IFDIR,
              let canonicalModelsDir = resolveRealPathString(at: modelsDirectory.path)
        else {
            throw ModelSideloadPurgeError.invalidModelsDirectory(modelsDirectory.path)
        }

        // Check symlink on the un-canonicalized target BEFORE resolving parent realpath!
        if isSymbolicLink(at: modelURL) {
            throw ModelSideloadPurgeError.symlinkRejected(leafName)
        }

        let parentURL = modelURL.deletingLastPathComponent()
        if isSymbolicLink(at: parentURL) {
            throw ModelSideloadPurgeError.symlinkRejected(parentURL.lastPathComponent)
        }

        // Verify lexical parent before realpath so `modelsDir/sub/../../outside` or symlinked intermediate dirs cannot slip past.
        guard let canonicalParent = resolveRealPathString(at: parentURL.path) else {
            // Distinguish nonexistent parent outside `modelsDirectory` vs missing file inside `modelsDirectory`
            let standardizedParent = normalizeCanonicalPosixPath(parentURL.standardizedFileURL.path)
            let standardizedModels = normalizeCanonicalPosixPath(modelsDirectory.standardizedFileURL.path)
            if standardizedParent != standardizedModels && !standardizedParent.hasPrefix(standardizedModels + "/") {
                throw ModelSideloadPurgeError.pathOutsideModelsDirectory(modelURL.path)
            }
            throw ModelSideloadPurgeError.modelFileNotFound(leafName)
        }

        let isInsideModelsDir = (canonicalParent == canonicalModelsDir)
            || canonicalParent.hasPrefix(canonicalModelsDir + "/")
        guard isInsideModelsDir else {
            throw ModelSideloadPurgeError.pathOutsideModelsDirectory(modelURL.path)
        }

        // Walk any nested subdirectories under `canonicalModelsDir` to ensure zero intermediate symlinks.
        if canonicalParent != canonicalModelsDir {
            let relSuffix = String(canonicalParent.dropFirst(canonicalModelsDir.count + 1))
            var walkPath = canonicalModelsDir
            for segment in relSuffix.split(separator: "/") {
                walkPath += "/\(segment)"
                if isSymbolicLink(at: URL(fileURLWithPath: walkPath)) {
                    throw ModelSideloadPurgeError.symlinkRejected(String(segment))
                }
            }
        }

        let canonicalTargetPath = "\(canonicalParent)/\(leafName)"
        guard canonicalTargetPath != canonicalModelsDir else {
            throw ModelSideloadPurgeError.pathOutsideModelsDirectory(modelURL.path)
        }

        let canonicalTargetURL = URL(fileURLWithPath: canonicalTargetPath, isDirectory: false)
        return try ModelWriterLockTable.withExclusivePathLock(for: canonicalTargetURL) {
            guard !isSymbolicLink(at: canonicalTargetURL) else {
                throw ModelSideloadPurgeError.symlinkRejected(leafName)
            }

            var targetStat = Darwin.stat()
            guard Darwin.lstat(canonicalTargetPath, &targetStat) == 0 else {
                let code = errno
                if code == ENOENT {
                    throw ModelSideloadPurgeError.modelFileNotFound(leafName)
                }
                throw ModelSideloadPurgeError.unlinkFailed(leafName, errno: code)
            }
            if (targetStat.st_mode & S_IFMT) == S_IFLNK {
                throw ModelSideloadPurgeError.symlinkRejected(leafName)
            }
            guard (targetStat.st_mode & S_IFMT) == S_IFREG else {
                throw ModelSideloadPurgeError.nonRegularFile(leafName)
            }

            let probeFd = Darwin.open(canonicalTargetPath, O_RDONLY | O_NOFOLLOW)
            if probeFd < 0 {
                let code = errno
                if code == ELOOP {
                    throw ModelSideloadPurgeError.symlinkRejected(leafName)
                }
            } else {
                var fdStat = Darwin.stat()
                let fstatOk = (Darwin.fstat(probeFd, &fdStat) == 0)
                _ = Darwin.close(probeFd)
                guard fstatOk,
                      (fdStat.st_mode & S_IFMT) == S_IFREG,
                      fdStat.st_dev == targetStat.st_dev,
                      fdStat.st_ino == targetStat.st_ino
                else {
                    throw ModelSideloadPurgeError.nonRegularFile(leafName)
                }
            }

            let reclaimedBytes = UInt64(max(0, targetStat.st_size))
            guard Darwin.unlink(canonicalTargetPath) == 0 else {
                throw ModelSideloadPurgeError.unlinkFailed(leafName, errno: errno)
            }
            try? fsyncDirectory(at: URL(fileURLWithPath: canonicalParent, isDirectory: true))
            return reclaimedBytes
        }
    }

    /// Applies a completed `SideloadedModelReceipt` to observable catalog or custom-sideloaded install states.
    public func applySideloadedReceipt(_ receipt: SideloadedModelReceipt) {
        if let catalogItem = MobileModelCatalogItem.allCatalogItems.first(where: { $0.filename == receipt.filename }) {
            setState(
                .installed(
                    sha256Hex: receipt.sha256Hex,
                    matchesExpected: receipt.sha256VerifiedAgainstExpected
                ),
                forModelId: catalogItem.id
            )
            if receipt.sha256VerifiedAgainstExpected {
                onModelInstalled?(catalogItem.id)
            }
        } else {
            customSideloadedModels.removeAll { $0.filename == receipt.filename }
            customSideloadedModels.insert(receipt, at: 0)
        }
        lastSideloadReceipt = receipt
        lastSideloadOrPurgeError = nil
    }

    /// Sideloads a local `.gguf` file into `self.modelsDirectory` (`0 B` network egress, permitted under Air-Gap Hard Lock)
    /// and updates observable install states or `customSideloadedModels`.
    @discardableResult
    public func sideloadModel(
        from sourceURL: URL,
        expectedSha256Hex: String? = nil
    ) throws -> SideloadedModelReceipt {
        do {
            let receipt = try Self.sideloadLocalGgufFile(
                from: sourceURL,
                into: modelsDirectory,
                expectedSha256Hex: expectedSha256Hex
            )
            applySideloadedReceipt(receipt)
            return receipt
        } catch {
            lastSideloadOrPurgeError = error.localizedDescription
            throw error
        }
    }

    /// Purges an installed catalog model weight file (and any preserved resumable `.part` file) inside `self.modelsDirectory`,
    /// resetting its state to `.notInstalled` and recording exact reclaimed bytes.
    @discardableResult
    public func purgeModel(for item: MobileModelCatalogItem) throws -> UInt64 {
        do {
            cancelDownload(modelId: item.id)
            resumeDataByModelId.removeValue(forKey: item.id)
            var reclaimedTotal: UInt64 = 0
            let partURL = deterministicPartFileURL(forModelId: item.id)
            let partMetaURL = AirGapNetworkController.partMetadataFileURL(for: partURL)
            if FileManager.default.fileExists(atPath: partMetaURL.path) || Self.isSymbolicLink(at: partMetaURL) {
                reclaimedTotal += try Self.purgeInstalledModel(at: partMetaURL, within: modelsDirectory)
            }
            if FileManager.default.fileExists(atPath: partURL.path) || Self.isSymbolicLink(at: partURL) {
                reclaimedTotal += try Self.purgeInstalledModel(at: partURL, within: modelsDirectory)
            }
            let modelURL = modelsDirectory.appendingPathComponent(item.filename, isDirectory: false)
            if FileManager.default.fileExists(atPath: modelURL.path) || Self.isSymbolicLink(at: modelURL) || reclaimedTotal == 0 {
                reclaimedTotal += try Self.purgeInstalledModel(at: modelURL, within: modelsDirectory)
            }
            setState(.notInstalled, forModelId: item.id)
            lastPurgedBytesReceipt = "Purged \(item.filename) · Reclaimed \(Self.formatByteCount(reclaimedTotal))"
            lastSideloadOrPurgeError = nil
            return reclaimedTotal
        } catch {
            lastSideloadOrPurgeError = error.localizedDescription
            throw error
        }
    }

    /// Purges a custom sideloaded `.gguf` weight file inside `self.modelsDirectory` and records reclaimed bytes.
    @discardableResult
    public func purgeCustomSideloadedModel(filename: String) throws -> UInt64 {
        do {
            let modelURL = modelsDirectory.appendingPathComponent(filename, isDirectory: false)
            let reclaimed = try Self.purgeInstalledModel(at: modelURL, within: modelsDirectory)
            customSideloadedModels.removeAll { $0.filename == filename }
            if lastSideloadReceipt?.filename == filename {
                lastSideloadReceipt = nil
            }
            lastPurgedBytesReceipt = "Purged \(filename) · Reclaimed \(Self.formatByteCount(reclaimed))"
            lastSideloadOrPurgeError = nil
            return reclaimed
        } catch {
            lastSideloadOrPurgeError = error.localizedDescription
            throw error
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
    public let compatibilityReport: ModelCompatibilityReport?
    public let onEvaluateCompatibility: (() -> Void)?
    public let onReloadModels: (() -> Void)?
    public let onPairDesktopUri: ((String) -> Result<String, Error>)?
    public let onPairDesktopUriAsync: ((String) async -> Result<String, Error>)?
    public let onClose: (() -> Void)?

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass

    private enum PendingPurgeTarget: Identifiable, Equatable {
        case catalog(MobileModelCatalogItem)
        case custom(SideloadedModelReceipt)

        var id: String {
            switch self {
            case .catalog(let item):
                return "catalog:\(item.id)"
            case .custom(let receipt):
                return "custom:\(receipt.filename)"
            }
        }

        var displayTitle: String {
            switch self {
            case .catalog(let item):
                return item.displayName
            case .custom(let receipt):
                return receipt.filename
            }
        }

        var filename: String {
            switch self {
            case .catalog(let item):
                return item.filename
            case .custom(let receipt):
                return receipt.filename
            }
        }
    }

    public nonisolated static var sideloadAllowedContentTypes: [UTType] {
        var types: [UTType] = []
        if let ggufType = UTType(filenameExtension: "gguf") {
            types.append(ggufType)
        }
        types.append(.data)
        types.append(.item)
        return types
    }

    /// Programmatic Air-Gapped `.gguf` sideload helper forwarding to `LocalModelInstaller.sideloadLocalGgufFile` (`P1-2`).
    public nonisolated static func sideloadLocalGgufFile(
        from sourceURL: URL,
        into modelsDirectory: URL,
        expectedSha256Hex: String? = nil
    ) throws -> SideloadedModelReceipt {
        try LocalModelInstaller.sideloadLocalGgufFile(
            from: sourceURL,
            into: modelsDirectory,
            expectedSha256Hex: expectedSha256Hex
        )
    }

    /// Programmatic confined model purge helper forwarding to `LocalModelInstaller.purgeInstalledModel` (`P1-2`).
    @discardableResult
    public nonisolated static func purgeInstalledModel(
        at modelURL: URL,
        within modelsDirectory: URL
    ) throws -> UInt64 {
        try LocalModelInstaller.purgeInstalledModel(
            at: modelURL,
            within: modelsDirectory
        )
    }

    @State private var selectedRecipeId: String = "balanced-builder"
    @State private var showLanPairingSheet: Bool = false
    @State private var pairingUriInput: String = ""
    @State private var pairingStatusMessage: String? = nil
    @State private var pairingVerifiedSuccess: Bool = false
    @State private var isPairingInFlight: Bool = false
    @State private var showGgufFileImporter: Bool = false
    @State private var isSideloadInFlight: Bool = false
    @State private var pendingPurgeTarget: PendingPurgeTarget? = nil
    @State private var pendingDownloadPreflight: DownloadApprovalPreflight? = nil

    public init(
        installer: LocalModelInstaller,
        airGapHardLock: Bool,
        jetsamTier: DeviceJetsamTier = .detect(),
        physicalRamBytes: UInt64 = ProcessInfo.processInfo.physicalMemory,
        activeBackendLabel: String = "OFFLINE DETERMINISTIC",
        measuredTokensPerSec: Double? = nil,
        pairedEndpoint: String? = nil,
        compatibilityReport: ModelCompatibilityReport? = nil,
        onEvaluateCompatibility: (() -> Void)? = nil,
        onReloadModels: (() -> Void)? = nil,
        onPairDesktopUri: ((String) -> Result<String, Error>)? = nil,
        onPairDesktopUriAsync: ((String) async -> Result<String, Error>)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.installer = installer
        self.airGapHardLock = airGapHardLock
        self.jetsamTier = jetsamTier
        self.physicalRamBytes = physicalRamBytes
        self.activeBackendLabel = activeBackendLabel
        self.measuredTokensPerSec = measuredTokensPerSec
        self.pairedEndpoint = pairedEndpoint
        self.compatibilityReport = compatibilityReport
        self.onEvaluateCompatibility = onEvaluateCompatibility
        self.onReloadModels = onReloadModels
        self.onPairDesktopUri = onPairDesktopUri
        self.onPairDesktopUriAsync = onPairDesktopUriAsync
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
        }
        .sheet(isPresented: $showLanPairingSheet) {
            lanPairingSheet
                .selfwareResponsiveSheetPresentation(horizontalSizeClass: horizontalSizeClass)
        }
        .sheet(item: $pendingDownloadPreflight) { preflight in
            downloadApprovalPreflightSheet(preflight)
                .selfwareResponsiveSheetPresentation(horizontalSizeClass: horizontalSizeClass)
        }
        .fileImporter(
            isPresented: $showGgufFileImporter,
            allowedContentTypes: Self.sideloadAllowedContentTypes,
            allowsMultipleSelection: false
        ) { result in
            handleSideloadImporterResult(result)
        }
        .confirmationDialog(
            pendingPurgeTarget.map { "Delete \($0.displayTitle)?" } ?? "Delete Installed Model?",
            isPresented: Binding(
                get: { pendingPurgeTarget != nil },
                set: { if !$0 { pendingPurgeTarget = nil } }
            ),
            titleVisibility: .visible
        ) {
            if let target = pendingPurgeTarget {
                Button("Delete / Purge \(target.filename)", role: .destructive) {
                    confirmPurge(target)
                }
            }
            Button("Cancel", role: .cancel) {
                pendingPurgeTarget = nil
            }
        } message: {
            if let target = pendingPurgeTarget {
                Text("Removes '\(target.filename)' from confined on-device model storage and reclaims local flash capacity.")
            }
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
                airGappedSideloadCard
                if let onReloadModels {
                    Button {
                        SelfwareHaptics.tap()
                        installer.scanInstalledModels(catalog: MobileModelCatalogItem.allCatalogItems)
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

                if !installer.customSideloadedModels.isEmpty {
                    Text("SIDELOADED LOCAL .GGUF WEIGHTS (0 B EGRESS)")
                        .font(SelfwareTypography.sectionLabel)
                        .foregroundStyle(SelfwarePalette.textMuted)
                    ForEach(installer.customSideloadedModels) { receipt in
                        customSideloadedModelCard(receipt)
                    }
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

    // MARK: - P1-2: Air-Gapped Local `.gguf` Sideload Card & Handlers

    private var airGappedSideloadCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text("AIR-GAPPED LOCAL SIDELOAD")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer(minLength: 4)
                HonestStatusBadge("0 B EGRESS · OFFLINE", level: .info)
            }

            Text("Import pre-verified .gguf weights from Files, USB-C drive, or AirDrop with 0 B network egress — permitted even while Air-Gap Hard Lock is active.")
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)

            Button {
                SelfwareHaptics.tap()
                showGgufFileImporter = true
            } label: {
                if isSideloadInFlight {
                    HStack(spacing: 8) {
                        ProgressView()
                        Text("Verifying GGUF Magic & SHA-256…")
                    }
                    .font(SelfwareTypography.body.weight(.semibold))
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                } else {
                    Label("Sideload Local .gguf", systemImage: "square.and.arrow.down.on.square.fill")
                        .font(SelfwareTypography.body.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
            }
            .buttonStyle(.bordered)
            .tint(SelfwarePalette.chromeAccentInk)
            .disabled(isSideloadInFlight)
            .accessibilityHint("Imports a local .gguf model file with GGUF magic and streaming SHA-256 verification using 0 network bytes.")
            .accessibilityIdentifier("sw.models.sideloadGgufButton")

            if let receipt = installer.lastSideloadReceipt {
                Text(
                    "Sideloaded \(receipt.filename) · \(LocalModelInstaller.formatByteCount(receipt.sizeBytes)) · sha256 \(receipt.sha256Hex.prefix(16))… · 0 B egress"
                )
                .font(SelfwareTypography.monoCode)
                .foregroundStyle(
                    receipt.sha256VerifiedAgainstExpected
                        ? SelfwarePalette.statusVerifiedInk
                        : SelfwarePalette.textSecondary
                )
                .accessibilityIdentifier("sw.models.sideloadReceiptBanner")
            }

            if let purgeNote = installer.lastPurgedBytesReceipt {
                Text(purgeNote)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .accessibilityIdentifier("sw.models.purgeReceiptBanner")
            }

            if let errText = installer.lastSideloadOrPurgeError {
                Text(errText)
                    .font(SelfwareTypography.monoCode.weight(.medium))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .accessibilityIdentifier("sw.models.sideloadErrorBanner")
            }
        }
        .selfwareCard()
        .accessibilityIdentifier("sw.models.sideloadCard")
    }

    private func customSideloadedModelCard(_ receipt: SideloadedModelReceipt) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 8) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(receipt.filename)
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("\(LocalModelInstaller.formatByteCount(receipt.sizeBytes)) · Backup Excluded · 0 B Egress")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                Spacer(minLength: 4)
                HonestStatusBadge(
                    receipt.sha256VerifiedAgainstExpected ? "SIDELOADED · PINNED SHA-256" : "SIDELOADED · LOCAL HASHED",
                    level: receipt.sha256VerifiedAgainstExpected ? .verified : .info
                )
            }

            Text("sha256: \(receipt.sha256Hex.prefix(32))…")
                .font(SelfwareTypography.monoCode)
                .foregroundStyle(SelfwarePalette.textMuted)

            Button(role: .destructive) {
                SelfwareHaptics.selection()
                pendingPurgeTarget = .custom(receipt)
            } label: {
                Label("Delete / Purge Model", systemImage: "trash.fill")
                    .font(SelfwareTypography.bodySecondary.weight(.semibold))
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
            }
            .buttonStyle(.bordered)
            .tint(SelfwarePalette.stateGuardrail)
            .accessibilityIdentifier("sw.models.purgeCustomButton.\(receipt.filename)")
        }
        .selfwareCard()
    }

    private func handleSideloadImporterResult(_ result: Result<[URL], Error>) {
        switch result {
        case .failure(let error):
            SelfwareHaptics.milestoneGuardrail()
            installer.lastSideloadOrPurgeError = "Sideload picker error: \(error.localizedDescription)"
        case .success(let urls):
            guard let pickedURL = urls.first else { return }
            isSideloadInFlight = true
            let destDir = installer.modelsDirectoryURL
            Task { @MainActor in
                defer { isSideloadInFlight = false }
                let outcome: Result<SideloadedModelReceipt, Error> = await Task.detached(priority: .userInitiated) {
                    let scoped = pickedURL.startAccessingSecurityScopedResource()
                    defer {
                        if scoped {
                            pickedURL.stopAccessingSecurityScopedResource()
                        }
                    }
                    do {
                        let receipt = try LocalModelInstaller.sideloadLocalGgufFile(
                            from: pickedURL,
                            into: destDir
                        )
                        return .success(receipt)
                    } catch {
                        return .failure(error)
                    }
                }.value

                switch outcome {
                case .success(let receipt):
                    installer.applySideloadedReceipt(receipt)
                    SelfwareHaptics.milestoneVerified()
                    onEvaluateCompatibility?()
                    onReloadModels?()
                case .failure(let error):
                    installer.lastSideloadOrPurgeError = error.localizedDescription
                    SelfwareHaptics.milestoneGuardrail()
                }
            }
        }
    }

    private func confirmPurge(_ target: PendingPurgeTarget) {
        pendingPurgeTarget = nil
        do {
            switch target {
            case .catalog(let item):
                _ = try installer.purgeModel(for: item)
            case .custom(let receipt):
                _ = try installer.purgeCustomSideloadedModel(filename: receipt.filename)
            }
            SelfwareHaptics.milestoneVerified()
            onEvaluateCompatibility?()
            onReloadModels?()
        } catch {
            SelfwareHaptics.milestoneGuardrail()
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
                    (pairedEndpoint != nil && !airGapHardLock) ? "LAN PAIRED" : (airGapHardLock ? "AIR-GAP LOCAL" : "LOCAL READY"),
                    level: (pairedEndpoint != nil && !airGapHardLock) ? .verified : (airGapHardLock ? .info : .partial)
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
                Text("Desktop LAN · \(endpoint)")
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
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
                    } else {
                        // P1: Separate recipe selection from download execution via explicit Download Approval Preflight!
                        let pendingItems = recipe.modelIds.compactMap { modelId in
                            MobileModelCatalogItem.defaultCohort.first(where: { $0.id == modelId })
                        }.filter { item in
                            if case .notInstalled = installer.state(for: item) { return true }
                            if case .paused = installer.state(for: item) { return true }
                            if case .failed = installer.state(for: item) { return true }
                            return false
                        }
                        if !pendingItems.isEmpty {
                            pendingDownloadPreflight = installer.buildDownloadApprovalPreflight(
                                title: recipe.title,
                                items: pendingItems,
                                airGapLocked: airGapHardLock
                            )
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

    private func downloadApprovalPreflightSheet(_ preflight: DownloadApprovalPreflight) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("DOWNLOAD APPROVAL PREFLIGHT")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                Button("Cancel") {
                    pendingDownloadPreflight = nil
                }
                .font(.callout.weight(.semibold))
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                .higTouchTarget()
                .accessibilityIdentifier("sw.models.preflightCancelButton")
            }

            Text(preflight.title)
                .font(SelfwareTypography.cardTitle)
                .foregroundStyle(SelfwarePalette.textPrimary)

            VStack(alignment: .leading, spacing: 8) {
                compatibilityRow(
                    "Exact Download Size",
                    value: LocalModelInstaller.formatByteCount(preflight.exactModelBytes)
                )
                if preflight.resumableSavedBytes > 0 {
                    compatibilityRow(
                        "Preserved .part Resume",
                        value: LocalModelInstaller.formatByteCount(preflight.resumableSavedBytes)
                    )
                }
                compatibilityRow(
                    "Required Disk Reserve",
                    value: LocalModelInstaller.formatByteCount(preflight.requiredDiskReserveBytes)
                )
                compatibilityRow(
                    "Measured Free Storage",
                    value: preflight.measuredFreeDiskBytes.map { LocalModelInstaller.formatByteCount($0) } ?? "Unmeasured"
                )
                compatibilityRow(
                    "Network Posture",
                    value: preflight.networkPostureLabel
                )
            }
            .padding(12)
            .background(SelfwarePalette.panelAlt)
            .clipShape(RoundedRectangle(cornerRadius: 12))

            HStack(alignment: .top, spacing: 8) {
                Image(systemName: "checkmark.shield.fill")
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                Text("Rollback protection (.bak): Any previously verified model file is staged to a durable .bak copy and automatically restored if download, cancel, or off-main SHA-256 verification fails.")
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityIdentifier("sw.models.preflightBakNotice")

            if !preflight.hasSufficientDiskSpace {
                Text("Insufficient free storage for safe staged download and .bak reserve.")
                    .font(SelfwareTypography.monoCode.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
            }

            Spacer()

            Button {
                SelfwareHaptics.tap()
                let approvedItems = preflight.items
                pendingDownloadPreflight = nil
                if !airGapHardLock {
                    installer.transferPolicy.unlockDownloadWindow(
                        preserveExistingLanWindow: installer.transferPolicy.lanControlExplicitlyUnlocked
                    )
                }
                for item in approvedItems {
                    installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                }
            } label: {
                Text(
                    preflight.airGapLocked
                        ? "Air-Gap Hard Locked (Unlock in Privacy First)"
                        : "Approve & Start SHA-256 Pinned Download"
                )
                .font(SelfwareTypography.body.weight(.semibold))
                .foregroundStyle(downloadButtonForeground)
                .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
            }
            .selfwareProminentButton(tint: downloadButtonTint)
            .disabled(preflight.airGapLocked || !preflight.hasSufficientDiskSpace)
            .accessibilityIdentifier("sw.models.preflightApproveButton")
        }
        .padding(SelfwareMetrics.screenPadding)
        .background(SelfwarePalette.panel.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sw.models.downloadPreflightSheet")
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

            Text("Paste a selfware://mesh/pair?... URI from your desktop Selfware server (RFC-1918 / loopback / Tailscale LAN only, zero redirects). Enrolls Secure Enclave P-256 hardware attestation and verifies desktop Ed25519 ack over HTTP.")
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)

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
                if let onPairDesktopUriAsync {
                    let uri = pairingUriInput
                    isPairingInFlight = true
                    pairingVerifiedSuccess = false
                    pairingStatusMessage = "Enrolling Secure Enclave P-256 & verifying desktop HTTP handshake…"
                    Task { @MainActor in
                        let outcome = await onPairDesktopUriAsync(uri)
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
                    guard Self.extractAndValidatePairingEndpoint(from: pairingUriInput) != nil else {
                        SelfwareHaptics.milestoneGuardrail()
                        pairingVerifiedSuccess = false
                        pairingStatusMessage = "Blocked: pairing URI is malformed or resolves outside private RFC-1918 / loopback / Tailscale LAN."
                        return
                    }
                    if let onPairDesktopUri {
                        switch onPairDesktopUri(pairingUriInput) {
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

    /// Parses a `selfware://mesh/pair?...` URI and verifies its `endpoint=` target through
    /// `SovereignLanPinningValidator` (every resolved DNS address must be strictly private LAN/loopback/Tailscale).
    public static func extractAndValidatePairingEndpoint(from rawUri: String) -> URL? {
        let trimmed = rawUri.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let outer = URLComponents(string: trimmed),
              outer.scheme?.lowercased() == "selfware",
              outer.host?.lowercased() == "mesh",
              outer.path == "/pair",
              let endpointRaw = outer.queryItems?.first(where: { $0.name == "endpoint" })?.value,
              let endpointUrl = URL(string: endpointRaw)
        else {
            return nil
        }
        guard case .success = SovereignLanPinningValidator.validateAndResolve(url: endpointUrl) else {
            return nil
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
        let storage = ApplePeripheralBridge.probeLocalStorageCapacityMb()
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
                compatibilityRow("Free Storage", value: "\(storage.availableMb) MiB / \(storage.totalMb) MiB")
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
                if let savedPart = installer.resumablePartBytesByModelId[item.id], savedPart > 0 {
                    Text("Resumable .part preserved: \(LocalModelInstaller.formatByteCount(savedPart))")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                }
                Button {
                    SelfwareHaptics.tap()
                    pendingDownloadPreflight = installer.buildDownloadApprovalPreflight(
                        title: item.displayName,
                        items: [item],
                        airGapLocked: airGapHardLock
                    )
                } label: {
                    Label(
                        isIncompatible
                            ? "Incompatible on This Device"
                            : (airGapHardLock ? "Air-Gap Locked (Unlock to Download)" : "Download & Verify SHA-256"),
                        systemImage: (airGapHardLock || isIncompatible) ? "lock.fill" : "arrow.down.circle.fill"
                    )
                    .font(SelfwareTypography.body.weight(.semibold))
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget - 4)
                    .foregroundStyle(resolvedFg)
                }
                .selfwareProminentButton(tint: resolvedTint)
                .disabled(buttonDisabled)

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
                    }
                }

            case .paused(let progress, let savedBytes):
                VStack(alignment: .leading, spacing: 8) {
                    ProgressView(value: progress)
                        .tint(SelfwarePalette.textMuted)
                    HStack {
                        let savedNote = savedBytes > 0
                            ? " · \(LocalModelInstaller.formatByteCount(savedBytes)) saved"
                            : ""
                        Text(String(format: "Paused %.0f%%%@", progress * 100, savedNote))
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
                        .disabled(buttonDisabled || airGapHardLock)
                        .accessibilityIdentifier("sw.models.resumeButton.\(item.id)")

                        Button(role: .destructive) {
                            SelfwareHaptics.tap()
                            installer.cancelDownload(modelId: item.id)
                        } label: {
                            Text("Cancel")
                                .font(SelfwareTypography.monoBadge)
                                .padding(.horizontal, 12)
                                .higTouchTarget()
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(SelfwarePalette.stateGuardrail)
                        .accessibilityIdentifier("sw.models.cancelPausedButton.\(item.id)")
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
                VStack(alignment: .leading, spacing: 8) {
                    HonestStatusBadge(
                        isVerified ? "INSTALLED · SHA-256 VERIFIED" : "SHA-256 CHECK REQUIRED",
                        level: isVerified ? .verified : .partial
                    )
                    Text("sha256: \(sha256Hex.prefix(32))…")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Button(role: .destructive) {
                        SelfwareHaptics.selection()
                        pendingPurgeTarget = .catalog(item)
                    } label: {
                        Label("Delete / Purge Model", systemImage: "trash.fill")
                            .font(SelfwareTypography.bodySecondary.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                    }
                    .buttonStyle(.bordered)
                    .tint(SelfwarePalette.stateGuardrail)
                    .accessibilityHint("Deletes \(item.filename) from local model storage and reclaims disk space.")
                    .accessibilityIdentifier("sw.models.purgeButton.\(item.id)")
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
