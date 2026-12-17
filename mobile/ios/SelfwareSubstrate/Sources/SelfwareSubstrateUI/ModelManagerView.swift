import CryptoKit
import Darwin
import Foundation
import SelfwareCoreBridge
import SwiftUI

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

    /// Idiom-aware tier label (`"8 GB+ iPad"` vs `"8 GB+ iPhone"`).
    public func displayTitle(isPad: Bool) -> String {
        switch self {
        case .ram4GB:
            return isPad ? "4 GB iPad (Tight Jetsam)" : "4 GB iPhone (Tight Jetsam)"
        case .ram6GB:
            return isPad ? "6 GB iPad (Standard Tablet)" : "6 GB iPhone (Standard Mobile)"
        case .ram8GBPlus:
            return isPad ? "8 GB+ iPad (Pro Full Cohort)" : "8 GB+ iPhone (Pro Full Cohort)"
        }
    }

    @MainActor
    public var idiomAwareTitle: String {
        displayTitle(isPad: SelfwareDeviceIdiom.isPad)
    }

    public var jetsamBudgetSummary: String {
        switch self {
        case .ram4GB:
            return "~1.8 GiB app ceiling · FunctionGemma 270M always resident; LFM3-1.7B single-resident with RotatedQ4_0 KV (2k ctx)."
        case .ram6GB:
            return "~3.0 GiB app ceiling · FunctionGemma 270M + LFM3-1.7B GSQ-RCO co-resident with 4-bit RotatedQ4_0 KV (4k ctx)."
        case .ram8GBPlus:
            return "~4.5–5.5 GiB app ceiling · Full co-resident cohort with 4-bit RotatedQ4_0 KV (8k–16k ctx) + Metal prefill headroom."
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

/// Resumable, SHA-256 verified GGUF installer managed through the unified `AirGapNetworkController` (`P0 #4`).
@MainActor
public final class LocalModelInstaller: NSObject, ObservableObject {
    @Published public private(set) var states: [String: ModelInstallState] = [:]

    /// Invoked on the main actor immediately after a model finishes downloading and passes SHA-256 verification.
    public var onModelInstalled: ((String) -> Void)?

    public let networkController: AirGapNetworkController
    private let modelsDirectory: URL
    private var resumeDataByModelId: [String: Data] = [:]
    private var activeTasks: [String: URLSessionDownloadTask] = [:]
    private var pausedByUserModelIds: Set<String> = []

    public init(
        modelsDirectory: URL,
        networkController: AirGapNetworkController? = nil
    ) {
        self.modelsDirectory = modelsDirectory
        self.networkController = networkController ?? AirGapNetworkController(initiallyHardLocked: false)
        super.init()
        scanInstalledModels(catalog: MobileModelCatalogItem.defaultCohort)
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
                        self.states[item.id] = .installed(sha256Hex: digest, matchesExpected: matched)
                    } else {
                        self.states[item.id] = .failed(reason: "Unable to hash installed GGUF file.")
                    }
                }
            } else if states[item.id] == nil {
                states[item.id] = .notInstalled
            }
        }
    }

    /// Starts or resumes a user-initiated GGUF download through `AirGapNetworkController`.
    /// Blocked if Air-Gap Hard Lock is active or if the catalog entry has no pinned SHA-256 digest.
    public func startOrResumeDownload(item: MobileModelCatalogItem, airGapLocked: Bool) {
        guard !airGapLocked && !networkController.isHardLocked else {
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
            states[item.id] = .failed(
                reason: "Blocked by Air-Gap Hard Lock. Temporarily disable Air-Gap or sideload the GGUF via Files/AirDrop."
            )
            return
        }
        guard !item.expectedSha256.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            states[item.id] = .failed(reason: "Missing pinned expected SHA-256.")
            return
        }

        let modelId = item.id
        pausedByUserModelIds.remove(modelId)
        let resumeData = resumeDataByModelId.removeValue(forKey: modelId)

        let callbacks = AirGapNetworkController.DownloadCallbacks(
            onProgress: { [weak self] totalWritten, totalExpected in
                guard totalExpected > 0 else { return }
                let progress = Double(totalWritten) / Double(totalExpected)
                Task { @MainActor [weak self] in
                    self?.states[modelId] = .downloading(progress: min(max(progress, 0.0), 1.0), resumable: true)
                }
            },
            onFinishedFile: { [weak self] location, _ in
                let partURL = FileManager.default.temporaryDirectory.appendingPathComponent("\(modelId).gguf.part")
                do {
                    try Self.stageIncomingDownload(from: location, to: partURL)
                    Task { @MainActor [weak self] in
                        self?.activeTasks.removeValue(forKey: modelId)
                        self?.handleCompletedDownload(modelId: modelId, tempLocation: partURL)
                    }
                } catch {
                    Task { @MainActor [weak self] in
                        self?.activeTasks.removeValue(forKey: modelId)
                        self?.states[modelId] = .failed(reason: "Staging download failed: \(error.localizedDescription)")
                    }
                }
            },
            onCompleteError: { [weak self] error, resumeBytes, cancelledByHardLock in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.activeTasks.removeValue(forKey: modelId)
                    if let resumeBytes {
                        self.resumeDataByModelId[modelId] = resumeBytes
                    }
                    if cancelledByHardLock {
                        self.pausedByUserModelIds.remove(modelId)
                        self.states[modelId] = .failed(reason: AirGapNetworkError.cancelledByHardLock.localizedDescription)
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
                        self.states[modelId] = .failed(reason: error.localizedDescription)
                    }
                }
            }
        )

        do {
            let task = try networkController.startModelDownload(
                modelId: modelId,
                url: item.downloadURL,
                resumeData: resumeData,
                callbacks: callbacks
            )
            activeTasks[modelId] = task
            states[modelId] = .downloading(progress: 0.0, resumable: true)
        } catch {
            states[modelId] = .failed(reason: error.localizedDescription)
        }
    }

    public func pauseDownload(modelId: String) {
        guard let task = activeTasks.removeValue(forKey: modelId) else { return }
        pausedByUserModelIds.insert(modelId)
        task.cancel { [weak self] resumeData in
            Task { @MainActor [weak self] in
                guard let self else { return }
                if let resumeData {
                    self.resumeDataByModelId[modelId] = resumeData
                }
                self.states[modelId] = .downloading(progress: 0.0, resumable: resumeData != nil)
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

    /// Streams file bytes in 1 MiB chunks to verify SHA-256 without spiking mobile RAM.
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

    /// Verifies `tempLocation` against `item.expectedSha256` (failing closed if unpinned),
    /// flushes the staged file to disk (`fsync`), atomically renames into `modelsDirectory`,
    /// and flushes `modelsDirectory` (`fsync`) after commit.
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
        let destURL = modelsDirectory.appendingPathComponent(item.filename)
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

    /// Stages a finished `URLSession` download onto a unique durable sibling before atomically replacing `partURL`,
    /// ensuring a failed copy never destroys a previously staged `.part` file.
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

    private func handleCompletedDownload(modelId: String, tempLocation: URL) {
        guard let item = MobileModelCatalogItem.defaultCohort.first(where: { $0.id == modelId }) else {
            return
        }
        states[modelId] = .verifyingSha256
        let outcome = verifyAndInstallDownloadedFile(for: item, tempLocation: tempLocation)
        states[modelId] = outcome
        if case .installed(_, true) = outcome {
            onModelInstalled?(modelId)
        }
    }
}

/// Tappable zero-key hardware-fit recipe card (`selfware boot --cards` style).
public struct BootRecipeCardSpec: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let subtitle: String
    public let footprint: String
    public let minRamGiB: Int
    public let modelIds: [String]
    public let isLanOffload: Bool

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
            footprint: "0 MiB phone RAM · LAN",
            minRamGiB: 0,
            modelIds: [],
            isLanOffload: true
        ),
    ]
}

/// Native SwiftUI Inference & Nodes view with Endpoint Pill, Zero-Key Recipe Cards, and resumable SHA-256 installs.
public struct ModelManagerView: View {
    @ObservedObject public var installer: LocalModelInstaller
    public let airGapHardLock: Bool
    public let jetsamTier: DeviceJetsamTier
    public let physicalRamBytes: UInt64
    public let activeBackendLabel: String
    public let measuredTokensPerSec: Double?
    public let pairedEndpoint: String?
    public let onReloadModels: (() -> Void)?
    public let onPairDesktopUri: ((String) -> Result<String, Error>)?
    public let onPairDesktopUriAsync: ((String) async -> Result<String, Error>)?

    @State private var selectedRecipeId: String = "balanced-builder"
    @State private var showLanPairingSheet: Bool = false
    @State private var pairingUriInput: String = ""
    @State private var pairingStatusMessage: String? = nil
    @State private var pairingFailedGuardrail: Bool = false
    @State private var isPairingInFlight: Bool = false

    public init(
        installer: LocalModelInstaller,
        airGapHardLock: Bool,
        jetsamTier: DeviceJetsamTier = .detect(),
        physicalRamBytes: UInt64 = ProcessInfo.processInfo.physicalMemory,
        activeBackendLabel: String = "OFFLINE DETERMINISTIC",
        measuredTokensPerSec: Double? = nil,
        pairedEndpoint: String? = nil,
        onReloadModels: (() -> Void)? = nil,
        onPairDesktopUri: ((String) -> Result<String, Error>)? = nil,
        onPairDesktopUriAsync: ((String) async -> Result<String, Error>)? = nil
    ) {
        self.installer = installer
        self.airGapHardLock = airGapHardLock
        self.jetsamTier = jetsamTier
        self.physicalRamBytes = physicalRamBytes
        self.activeBackendLabel = activeBackendLabel
        self.measuredTokensPerSec = measuredTokensPerSec
        self.pairedEndpoint = pairedEndpoint
        self.onReloadModels = onReloadModels
        self.onPairDesktopUri = onPairDesktopUri
        self.onPairDesktopUriAsync = onPairDesktopUriAsync
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: SelfwareMetrics.sectionSpacing) {
                endpointAndHardwarePillCard
                zeroKeyRecipesSection
                if let onReloadModels {
                    Button {
                        SelfwareHaptics.tap()
                        installer.scanInstalledModels(catalog: MobileModelCatalogItem.defaultCohort)
                        onReloadModels()
                    } label: {
                        Label("Scan & Load Local GGUF Weights", systemImage: "arrow.triangle.2.circlepath.circle.fill")
                            .font(SelfwareTypography.body.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                    }
                    .buttonStyle(.bordered)
                    .tint(SelfwarePalette.phiAmber)
                }

                Text("VERIFIED GGUF COHORT")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)

                ForEach(MobileModelCatalogItem.defaultCohort) { item in
                    modelCard(item)
                }
            }
            .selfwareCenteredColumn(maxWidth: SelfwareMetrics.wideContentMaxWidth)
            .padding(SelfwareMetrics.screenPadding)
            .padding(.bottom, 20)
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .navigationTitle("Models & Nodes")
        .sheet(isPresented: $showLanPairingSheet) {
            lanPairingSheet
                .selfwareAdaptiveSheetPresentation()
        }
    }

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

            Text(String(format: "Physical RAM · %.2f GiB · %@", ramGiB, jetsamTier.idiomAwareTitle))
                .font(SelfwareTypography.monoCode)
                .monospacedDigit()
                .foregroundStyle(SelfwarePalette.textSecondary)

            if let endpoint = pairedEndpoint {
                Text("Desktop LAN · \(endpoint)")
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.stateRunning)
            }
        }
        .selfwareCard()
        .accessibilityIdentifier("sw.models.endpointPill")
    }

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
                        showLanPairingSheet = true
                    } else if !airGapHardLock {
                        for modelId in recipe.modelIds {
                            if let item = MobileModelCatalogItem.defaultCohort.first(where: { $0.id == modelId }),
                               case .notInstalled = (installer.states[item.id] ?? .notInstalled)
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
                                        .fill(SelfwarePalette.phiAmber)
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
                        borderColor: isSelected ? SelfwarePalette.phiAmber : SelfwarePalette.hairline,
                        lineWidth: isSelected ? 1.4 : 1
                    )
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("sw.models.recipe.\(recipe.id)")
            }
        }
    }

    private var lanPairingSheet: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("PAIR DESKTOP LAN NODE")
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)
            Text("Paste a selfware://mesh/pair?... URI from your desktop Selfware server (RFC-1918 / Tailscale LAN only). Enrolls Secure Enclave P-256 hardware attestation and verifies desktop Ed25519 ack over HTTP.")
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
                    .foregroundStyle(pairingFailedGuardrail ? SelfwarePalette.stateGuardrail : SelfwarePalette.statusPartial)
                    .accessibilityIdentifier("sw.models.lanPairStatus")
            }

            Spacer()

            Button {
                SelfwareHaptics.tap()
                if let onPairDesktopUriAsync {
                    let uri = pairingUriInput
                    isPairingInFlight = true
                    pairingFailedGuardrail = false
                    pairingStatusMessage = "Enrolling Secure Enclave P-256 & verifying desktop HTTP handshake…"
                    Task { @MainActor in
                        let outcome = await onPairDesktopUriAsync(uri)
                        isPairingInFlight = false
                        switch outcome {
                        case .success(let summary):
                            SelfwareHaptics.milestoneVerified()
                            pairingFailedGuardrail = false
                            pairingStatusMessage = summary
                            showLanPairingSheet = false
                        case .failure(let err):
                            SelfwareHaptics.milestoneGuardrail()
                            pairingFailedGuardrail = true
                            pairingStatusMessage = err.localizedDescription
                        }
                    }
                } else if let onPairDesktopUri {
                    switch onPairDesktopUri(pairingUriInput) {
                    case .success(let summary):
                        SelfwareHaptics.milestoneVerified()
                        pairingFailedGuardrail = false
                        pairingStatusMessage = summary
                        showLanPairingSheet = false
                    case .failure(let err):
                        SelfwareHaptics.milestoneGuardrail()
                        pairingFailedGuardrail = true
                        pairingStatusMessage = err.localizedDescription
                    }
                } else {
                    pairingFailedGuardrail = true
                    pairingStatusMessage = "Pairing handler unavailable."
                }
            } label: {
                if isPairingInFlight {
                    HStack(spacing: 8) {
                        ProgressView()
                        Text("Verifying Desktop Handshake…")
                    }
                    .font(SelfwareTypography.body.weight(.semibold))
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                } else {
                    Text("Verify & Sign LAN Handshake")
                        .font(SelfwareTypography.body.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
            }
            .buttonStyle(.borderedProminent)
            .tint(SelfwarePalette.phiAmber)
            .disabled(isPairingInFlight || pairingUriInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .accessibilityIdentifier("sw.models.lanPairSubmit")
        }
        .padding(SelfwareMetrics.screenPadding)
        .background(SelfwarePalette.panel.ignoresSafeArea())
        .preferredColorScheme(.dark)
    }

    private func modelCard(_ item: MobileModelCatalogItem) -> some View {
        let state = installer.states[item.id] ?? .notInstalled
        let ramGiB = Double(physicalRamBytes) / Double(1024 * 1024 * 1024)
        let fitsDevice = ramGiB >= Double(item.minRamGiB) - 0.8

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
                HonestStatusBadge(
                    fitsDevice ? "FITS \(item.minRamGiB)GB+" : "TIGHT RAM",
                    level: fitsDevice ? .verified : .partial
                )
            }

            Text("\(item.quantization) · ~\(item.approximateBytes / (1024 * 1024)) MiB")
                .font(SelfwareTypography.monoCode)
                .monospacedDigit()
                .foregroundStyle(SelfwarePalette.textMuted)

            switch state {
            case .notInstalled:
                Button {
                    SelfwareHaptics.tap()
                    installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                } label: {
                    Label(
                        airGapHardLock ? "Air-Gap Locked (Unlock to Download)" : "Download & Verify SHA-256",
                        systemImage: airGapHardLock ? "lock.fill" : "arrow.down.circle.fill"
                    )
                    .font(SelfwareTypography.body.weight(.semibold))
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.borderedProminent)
                .tint(airGapHardLock ? SelfwarePalette.panelAlt : SelfwarePalette.phiAmber)

            case .downloading(let progress, _):
                VStack(alignment: .leading, spacing: 8) {
                    ProgressView(value: progress)
                        .tint(SelfwarePalette.phiAmber)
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
                        .foregroundStyle(SelfwarePalette.phiAmber)
                    }
                }

            case .verifyingSha256:
                HStack(spacing: 10) {
                    ProgressView()
                    Text("Verifying SHA-256…")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.phiAmber)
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
                        .foregroundStyle(SelfwarePalette.statusBlocked)
                    Button {
                        SelfwareHaptics.tap()
                        installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                    } label: {
                        Text("Retry / Resume")
                            .font(SelfwareTypography.body.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                    }
                    .buttonStyle(.bordered)
                }
            }
        }
        .selfwareCard()
    }
}
