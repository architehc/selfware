import CryptoKit
import Darwin
import Foundation
import SelfwareCoreBridge
import SwiftUI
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
    case verifyingSha256
    case installed(sha256Hex: String, matchesExpected: Bool)
    case failed(reason: String)
}

private final class WeakSessionDownloadDelegateProxy: NSObject, URLSessionDownloadDelegate {
    weak var owner: LocalModelInstaller?

    init(owner: LocalModelInstaller) {
        self.owner = owner
        super.init()
    }

    func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didWriteData bytesWritten: Int64,
        totalBytesWritten: Int64,
        totalBytesExpectedToWrite: Int64
    ) {
        owner?.urlSession(
            session,
            downloadTask: downloadTask,
            didWriteData: bytesWritten,
            totalBytesWritten: totalBytesWritten,
            totalBytesExpectedToWrite: totalBytesExpectedToWrite
        )
    }

    func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didFinishDownloadingTo location: URL
    ) {
        owner?.urlSession(session, downloadTask: downloadTask, didFinishDownloadingTo: location)
    }

    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didCompleteWithError error: Error?
    ) {
        owner?.urlSession(session, task: task, didCompleteWithError: error)
    }
}

/// Resumable, SHA-256 verified GGUF installer wired through `AirGapTransferPolicyController` (`P0 #2`)
/// so engaging Air-Gap Hard Lock cancels all in-flight downloads and invalidates sessions immediately.
@MainActor
public final class LocalModelInstaller: NSObject, ObservableObject {
    /// Strictly holds the 3 `defaultCohort` entries to preserve existing `states.count == 3` invariants.
    @Published public private(set) var states: [String: ModelInstallState] = [:]
    /// Holds install states for extended cohorts (`medGemmaCohort`) without altering `states.count`.
    @Published public private(set) var extendedStates: [String: ModelInstallState] = [:]

    /// Invoked on the main actor immediately after a model finishes downloading and passes SHA-256 verification.
    public var onModelInstalled: ((String) -> Void)?

    public let transferPolicy: AirGapTransferPolicyController

    private let modelsDirectory: URL
    private let sessionOwnerKey: String
    private var hardLockObserverId: UUID?
    private var resumeDataByModelId: [String: Data] = [:]
    private var activeTasks: [String: URLSessionDownloadTask] = [:]
    private var activeTransferTokens: [String: UUID] = [:]
    private var urlSession: URLSession?

    public init(
        modelsDirectory: URL,
        transferPolicy: AirGapTransferPolicyController = .shared
    ) {
        self.modelsDirectory = modelsDirectory
        self.transferPolicy = transferPolicy
        self.sessionOwnerKey = "LocalModelInstaller.\(UUID().uuidString)"
        super.init()
        self.hardLockObserverId = transferPolicy.addHardLockObserver { [weak self] in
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
        transferPolicy.unregisterSession(ownerKey: sessionOwnerKey)
        urlSession?.invalidateAndCancel()
    }

    /// Synchronously cancels all active downloads and resets the ephemeral `URLSession` when Air-Gap Hard Lock engages.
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
        urlSession?.invalidateAndCancel()
        urlSession = nil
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

    private func ensureURLSession() -> URLSession {
        if let existing = urlSession {
            return existing
        }
        let config = URLSessionConfiguration.ephemeral
        config.waitsForConnectivity = false
        let proxy = WeakSessionDownloadDelegateProxy(owner: self)
        let created = URLSession(configuration: config, delegate: proxy, delegateQueue: nil)
        self.urlSession = created
        transferPolicy.registerSession(created, ownerKey: sessionOwnerKey)
        return created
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
        }
    }

    /// Starts or resumes a user-initiated GGUF download.
    /// Enforces `AirGapTransferPolicyController` (`P0 #2`): fails closed immediately if `airGapLocked == true`,
    /// if `transferPolicy.airGapHardLocked == true`, if `!transferPolicy.downloadWindowExplicitlyUnlocked`,
    /// or if the catalog entry has no pinned SHA-256 digest.
    public func startOrResumeDownload(item: MobileModelCatalogItem, airGapLocked: Bool) {
        guard !airGapLocked,
              !transferPolicy.airGapHardLocked,
              transferPolicy.downloadWindowExplicitlyUnlocked
        else {
            setState(
                .failed(
                    reason: "Blocked by Air-Gap Hard Lock. Temporarily unlock the download window in Privacy & Peripherals or sideload via Files/AirDrop."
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
        let session = ensureURLSession()

        let task: URLSessionDownloadTask
        if let resumeData = resumeDataByModelId.removeValue(forKey: item.id) {
            task = session.downloadTask(withResumeData: resumeData)
        } else {
            task = session.downloadTask(with: item.downloadURL)
        }
        task.taskDescription = item.id

        guard let token = transferPolicy.registerTransfer(
            task: task,
            purpose: .verifiedModelDownload,
            url: item.downloadURL,
            session: session,
            ownerKey: sessionOwnerKey,
            expectedSha256Pinned: true
        ) else {
            task.cancel()
            setState(
                .failed(reason: "Blocked by Air-Gap transfer policy controller."),
                forModelId: item.id
            )
            return
        }

        activeTasks[item.id] = task
        activeTransferTokens[item.id] = token
        setState(.downloading(progress: 0.0, resumable: true), forModelId: item.id)
        task.resume()
    }

    public func pauseDownload(modelId: String) {
        if let token = activeTransferTokens.removeValue(forKey: modelId) {
            transferPolicy.completeTransfer(token)
        }
        guard let task = activeTasks.removeValue(forKey: modelId) else { return }
        task.cancel { [weak self] resumeData in
            Task { @MainActor [weak self] in
                guard let self else { return }
                if let resumeData {
                    self.resumeDataByModelId[modelId] = resumeData
                }
                self.setState(.downloading(progress: 0.0, resumable: resumeData != nil), forModelId: modelId)
            }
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
        fsyncStagedFile: (URL) throws -> Void,
        promoteStagedItem: (URL, URL) throws -> Void,
        fsyncModelsDirectory: (URL) throws -> Void
    ) -> ModelInstallState {
        let destURL = modelsDirectory.appendingPathComponent(item.filename)
        let backupURL = destURL.appendingPathExtension("bak")
        let partParentURL = tempLocation.deletingLastPathComponent()
        let stagedURL = destURL
            .deletingLastPathComponent()
            .appendingPathComponent(destURL.lastPathComponent)
            .appendingPathExtension("verified.\(UUID().uuidString)")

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

            var finalStat = Darwin.stat()
            guard !Self.isSymbolicLink(at: destURL),
                  Darwin.lstat(destURL.path, &finalStat) == 0,
                  (finalStat.st_mode & S_IFMT) == S_IFREG,
                  Int64(finalStat.st_size) == verifiedBytes,
                  let installedDigest = Self.computeSha256Hex(forFileAt: destURL),
                  installedDigest.caseInsensitiveCompare(expected) == .orderedSame
            else {
                throw NSError(
                    domain: NSCocoaErrorDomain,
                    code: NSFileWriteUnknownError,
                    userInfo: [NSLocalizedDescriptionKey: "Installed model verification failed for \(item.filename)"]
                )
            }
            try Self.fsyncRegularFile(at: destURL)
            try fsyncModelsDirectory(modelsDirectory)
            if hadDurableBackup {
                Self.deleteRegularFileNoFollow(at: backupURL)
                try? Self.fsyncDirectory(at: modelsDirectory)
                hadDurableBackup = false
            }

            var excluded = destURL
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try? excluded.setResourceValues(values)
            return .installed(sha256Hex: digest, matchesExpected: true)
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
            }
            return .failed(reason: "Install error: \(error.localizedDescription)")
        }
    }

    public nonisolated static func stageIncomingDownload(
        from location: URL,
        to partURL: URL
    ) throws {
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

    private func handleCompletedDownload(modelId: String, tempLocation: URL) {
        if let token = activeTransferTokens.removeValue(forKey: modelId) {
            transferPolicy.completeTransfer(token)
        }
        guard !transferPolicy.airGapHardLocked else {
            Self.deleteRegularFileNoFollow(at: tempLocation)
            setState(.failed(reason: "Cancelled by Air-Gap Hard Lock before commit."), forModelId: modelId)
            return
        }
        guard let item = MobileModelCatalogItem.allCatalogItems.first(where: { $0.id == modelId }) else {
            return
        }
        setState(.verifyingSha256, forModelId: modelId)
        let outcome = verifyAndInstallDownloadedFile(for: item, tempLocation: tempLocation)
        setState(outcome, forModelId: modelId)
        if case .installed(_, true) = outcome {
            onModelInstalled?(modelId)
        }
    }
}

extension LocalModelInstaller: URLSessionDownloadDelegate {
    nonisolated public func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didWriteData bytesWritten: Int64,
        totalBytesWritten: Int64,
        totalBytesExpectedToWrite: Int64
    ) {
        guard let modelId = downloadTask.taskDescription, totalBytesExpectedToWrite > 0 else { return }
        let progress = Double(totalBytesWritten) / Double(totalBytesExpectedToWrite)
        Task { @MainActor [weak self] in
            guard let self, !self.transferPolicy.airGapHardLocked else { return }
            self.setState(.downloading(progress: min(max(progress, 0.0), 1.0), resumable: true), forModelId: modelId)
        }
    }

    nonisolated public func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didFinishDownloadingTo location: URL
    ) {
        guard let modelId = downloadTask.taskDescription else { return }
        let partURL = FileManager.default.temporaryDirectory.appendingPathComponent("\(modelId).gguf.part")
        do {
            try Self.stageIncomingDownload(from: location, to: partURL)
            Task { @MainActor [weak self] in
                self?.activeTasks.removeValue(forKey: modelId)
                self?.handleCompletedDownload(modelId: modelId, tempLocation: partURL)
            }
        } catch {
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.activeTasks.removeValue(forKey: modelId)
                if let token = self.activeTransferTokens.removeValue(forKey: modelId) {
                    self.transferPolicy.completeTransfer(token)
                }
                self.setState(.failed(reason: "Staging download failed: \(error.localizedDescription)"), forModelId: modelId)
            }
        }
    }

    nonisolated public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didCompleteWithError error: Error?
    ) {
        guard let error, let modelId = task.taskDescription else { return }
        let nsError = error as NSError
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.activeTasks.removeValue(forKey: modelId)
            if let token = self.activeTransferTokens.removeValue(forKey: modelId) {
                self.transferPolicy.completeTransfer(token)
            }
            if nsError.code == NSURLErrorCancelled {
                return
            }
            if let resumeData = nsError.userInfo[NSURLSessionDownloadTaskResumeData] as? Data {
                self.resumeDataByModelId[modelId] = resumeData
            }
            self.setState(.failed(reason: error.localizedDescription), forModelId: modelId)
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
    public let onClose: (() -> Void)?

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass

    @State private var selectedRecipeId: String = "balanced-builder"
    @State private var showLanPairingSheet: Bool = false
    @State private var pairingUriInput: String = ""
    @State private var pairingStatusMessage: String? = nil
    @State private var pairingVerifiedSuccess: Bool = false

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
        self.onClose = onClose
    }

    private var idiomAwareTierLabel: String {
        jetsamTier.idiomAwareLabel(horizontalSizeClass: horizontalSizeClass)
    }

    public var body: some View {
        VStack(spacing: 0) {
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

            Divider().background(SelfwarePalette.hairline)

            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    endpointAndHardwarePillCard
                    zeroKeyRecipesSection
                    deviceFitCard
                    compatibilityCheckerCard
                    if let onReloadModels {
                        Button {
                            SelfwareHaptics.tap()
                            installer.scanInstalledModels(catalog: MobileModelCatalogItem.allCatalogItems)
                            onEvaluateCompatibility?()
                            onReloadModels()
                        } label: {
                            Label("Scan & Load Local GGUF Weights", systemImage: "arrow.triangle.2.circlepath.circle.fill")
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
                .padding(16)
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .onAppear {
            onEvaluateCompatibility?()
        }
        .sheet(isPresented: $showLanPairingSheet) {
            lanPairingSheet
                .selfwareResponsiveSheetPresentation(horizontalSizeClass: horizontalSizeClass)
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

    // MARK: - Pair Desktop LAN Node Sheet (Real-iPad Visual Fix Finding B + P0 #4 Validation)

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

            Text("Paste a selfware://mesh/pair?... URI from your desktop Selfware server (RFC-1918 / loopback / Tailscale LAN only, zero redirects, authenticated receipt required).")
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
                .accessibilityIdentifier("sw.models.lanPairField")

            if let pairingStatusMessage {
                Text(pairingStatusMessage)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(
                        pairingVerifiedSuccess ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.statusBlockedInk
                    )
            }

            Spacer()

            Button {
                SelfwareHaptics.tap()
                guard !airGapHardLock && !installer.transferPolicy.airGapHardLockBlockedForLan else {
                    SelfwareHaptics.milestoneGuardrail()
                    pairingVerifiedSuccess = false
                    pairingStatusMessage = "Blocked: Air-Gap Hard Lock is active. Enable Sovereign LAN Pairing in Privacy & Peripherals first."
                    return
                }
                guard let endpointUrl = Self.extractAndValidatePairingEndpoint(from: pairingUriInput) else {
                    SelfwareHaptics.milestoneGuardrail()
                    pairingVerifiedSuccess = false
                    pairingStatusMessage = "Blocked: pairing URI is malformed or resolves outside private RFC-1918 / loopback / Tailscale LAN."
                    return
                }
                _ = endpointUrl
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
            } label: {
                Text("Verify & Authenticate LAN Handshake")
                    .font(SelfwareTypography.body.weight(.semibold))
                    .foregroundStyle(downloadButtonForeground)
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
            }
            .buttonStyle(.borderedProminent)
            .tint(downloadButtonTint)
            .disabled(pairingUriInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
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
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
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
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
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
            badgeLabel = "PROBING RAM…"
            badgeLevel = .partial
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

        return VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.displayName)
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text(item.role)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                Spacer()
                HonestStatusBadge(badgeLabel, level: badgeLevel)
            }

            Text("\(item.filename) · \(item.quantization) · ~\(item.approximateBytes / (1024 * 1024)) MiB")
                .font(.caption.monospaced())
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
                Button {
                    SelfwareHaptics.tap()
                    installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                } label: {
                    Label(
                        isIncompatible
                            ? "Incompatible on This Device"
                            : (airGapHardLock ? "Air-Gap Locked (Unlock to Download)" : "Download & Verify SHA-256"),
                        systemImage: (airGapHardLock || isIncompatible) ? "lock.fill" : "arrow.down.circle.fill"
                    )
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget - 8)
                    .foregroundStyle(resolvedFg)
                }
                .buttonStyle(.borderedProminent)
                .tint(resolvedTint)
                .disabled(buttonDisabled)

            case .downloading(let progress, _):
                VStack(alignment: .leading, spacing: 6) {
                    ProgressView(value: progress)
                        .tint(SelfwarePalette.chromeAccent)
                    HStack {
                        Text(String(format: "Downloading %.0f%% (Resumable)", progress * 100))
                            .font(.caption.monospaced())
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        Spacer()
                        Button("Pause") {
                            SelfwareHaptics.tap()
                            installer.pauseDownload(modelId: item.id)
                        }
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .higTouchTarget()
                    }
                }

            case .verifyingSha256:
                HStack(spacing: 8) {
                    ProgressView()
                    Text("Streaming SHA-256 Verification...")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                }

            case .installed(let sha256Hex, let matches):
                let isVerified = LocalModelInstaller.isInstalledStateVerified(
                    expectedSha256: item.expectedSha256,
                    sha256Hex: sha256Hex,
                    matchesExpected: matches
                )
                VStack(alignment: .leading, spacing: 4) {
                    HonestStatusBadge(
                        isVerified ? "INSTALLED · SHA-256 VERIFIED" : "SHA-256 CHECK REQUIRED",
                        level: isVerified ? .verified : .partial
                    )
                    Text("sha256: \(sha256Hex.prefix(32))...")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }

            case .failed(let reason):
                VStack(alignment: .leading, spacing: 6) {
                    Text(reason)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    Button("Retry / Resume") {
                        SelfwareHaptics.tap()
                        installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                    }
                    .buttonStyle(.bordered)
                    .tint(SelfwarePalette.chromeAccentInk)
                    .disabled(buttonDisabled)
                }
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }
}

internal extension AirGapTransferPolicyController {
    var airGapHardLockBlockedForLan: Bool {
        airGapHardLocked || (!lanControlExplicitlyUnlocked && !downloadWindowExplicitlyUnlocked)
    }
}
