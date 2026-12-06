import CryptoKit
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

/// Resumable, SHA-256 verified GGUF installer that stays completely idle until explicitly triggered by the user.
@MainActor
public final class LocalModelInstaller: NSObject, ObservableObject {
    @Published public private(set) var states: [String: ModelInstallState] = [:]

    /// Invoked on the main actor immediately after a model finishes downloading and passes SHA-256 verification.
    public var onModelInstalled: ((String) -> Void)?

    private let modelsDirectory: URL
    private var resumeDataByModelId: [String: Data] = [:]
    private var activeTasks: [String: URLSessionDownloadTask] = [:]
    private var urlSession: URLSession?

    public init(modelsDirectory: URL) {
        self.modelsDirectory = modelsDirectory
        super.init()
        let config = URLSessionConfiguration.ephemeral
        config.waitsForConnectivity = false
        self.urlSession = URLSession(configuration: config, delegate: self, delegateQueue: nil)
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
                        let matched = item.expectedSha256.isEmpty
                            || digest.caseInsensitiveCompare(item.expectedSha256) == .orderedSame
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

    /// Starts or resumes a user-initiated GGUF download. Blocked if Air-Gap Hard Lock is active.
    public func startOrResumeDownload(item: MobileModelCatalogItem, airGapLocked: Bool) {
        guard !airGapLocked else {
            states[item.id] = .failed(
                reason: "Blocked by Air-Gap Hard Lock. Temporarily disable Air-Gap or sideload the GGUF via Files/AirDrop."
            )
            return
        }
        guard let session = urlSession else { return }

        let task: URLSessionDownloadTask
        if let resumeData = resumeDataByModelId.removeValue(forKey: item.id) {
            task = session.downloadTask(withResumeData: resumeData)
        } else {
            task = session.downloadTask(with: item.downloadURL)
        }
        task.taskDescription = item.id
        activeTasks[item.id] = task
        states[item.id] = .downloading(progress: 0.0, resumable: true)
        task.resume()
    }

    public func pauseDownload(modelId: String) {
        guard let task = activeTasks.removeValue(forKey: modelId) else { return }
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

    /// Streams file bytes in 1 MiB chunks to verify SHA-256 without spiking mobile RAM.
    public nonisolated static func computeSha256Hex(forFileAt url: URL) -> String? {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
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

    private func handleCompletedDownload(modelId: String, tempLocation: URL) {
        guard let item = MobileModelCatalogItem.defaultCohort.first(where: { $0.id == modelId }) else {
            return
        }
        states[modelId] = .verifyingSha256
        let destination = modelsDirectory.appendingPathComponent(item.filename)

        do {
            try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: modelsDirectory)
            guard let digest = Self.computeSha256Hex(forFileAt: tempLocation) else {
                states[modelId] = .failed(reason: "SHA-256 streaming hash failed.")
                return
            }
            if !item.expectedSha256.isEmpty && digest.caseInsensitiveCompare(item.expectedSha256) != .orderedSame {
                try? FileManager.default.removeItem(at: tempLocation)
                states[modelId] = .failed(reason: "SHA-256 mismatch: file rejected and deleted.")
                return
            }
            if FileManager.default.fileExists(atPath: destination.path) {
                try FileManager.default.removeItem(at: destination)
            }
            try FileManager.default.moveItem(at: tempLocation, to: destination)
            var excluded = destination
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try? excluded.setResourceValues(values)
            states[modelId] = .installed(sha256Hex: digest, matchesExpected: true)
            onModelInstalled?(modelId)
        } catch {
            states[modelId] = .failed(reason: "Install error: \(error.localizedDescription)")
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
            self?.states[modelId] = .downloading(progress: min(max(progress, 0.0), 1.0), resumable: true)
        }
    }

    nonisolated public func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didFinishDownloadingTo location: URL
    ) {
        guard let modelId = downloadTask.taskDescription else { return }
        // Copy out of URLSession's ephemeral temp location synchronously before delegate returns.
        let staging = FileManager.default.temporaryDirectory.appendingPathComponent("\(modelId).gguf.part")
        try? FileManager.default.removeItem(at: staging)
        try? FileManager.default.copyItem(at: location, to: staging)
        Task { @MainActor [weak self] in
            self?.activeTasks.removeValue(forKey: modelId)
            self?.handleCompletedDownload(modelId: modelId, tempLocation: staging)
        }
    }

    nonisolated public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didCompleteWithError error: Error?
    ) {
        guard let error, let modelId = task.taskDescription else { return }
        let nsError = error as NSError
        if nsError.code == NSURLErrorCancelled { return }
        Task { @MainActor [weak self] in
            self?.activeTasks.removeValue(forKey: modelId)
            if let resumeData = nsError.userInfo[NSURLSessionDownloadTaskResumeData] as? Data {
                self?.resumeDataByModelId[modelId] = resumeData
            }
            self?.states[modelId] = .failed(reason: error.localizedDescription)
        }
    }
}

/// Native SwiftUI Model Manager displaying real iOS Jetsam tier fit badges and resumable SHA-256 installs.
public struct ModelManagerView: View {
    @ObservedObject public var installer: LocalModelInstaller
    public let airGapHardLock: Bool
    public let jetsamTier: DeviceJetsamTier
    public let physicalRamBytes: UInt64
    public let onReloadModels: (() -> Void)?

    public init(
        installer: LocalModelInstaller,
        airGapHardLock: Bool,
        jetsamTier: DeviceJetsamTier = .detect(),
        physicalRamBytes: UInt64 = ProcessInfo.processInfo.physicalMemory,
        onReloadModels: (() -> Void)? = nil
    ) {
        self.installer = installer
        self.airGapHardLock = airGapHardLock
        self.jetsamTier = jetsamTier
        self.physicalRamBytes = physicalRamBytes
        self.onReloadModels = onReloadModels
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                deviceFitCard
                if let onReloadModels {
                    Button {
                        installer.scanInstalledModels(catalog: MobileModelCatalogItem.defaultCohort)
                        onReloadModels()
                    } label: {
                        Label("Scan & Load Local GGUF Weights", systemImage: "arrow.triangle.2.circlepath.circle.fill")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.bordered)
                    .tint(SelfwarePalette.phiAmber)
                }
                ForEach(MobileModelCatalogItem.defaultCohort) { item in
                    modelCard(item)
                }
            }
            .padding(16)
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .navigationTitle("Local Models")
    }

    private var deviceFitCard: some View {
        let ramGiB = Double(physicalRamBytes) / Double(1024 * 1024 * 1024)
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("DEVICE JETSAM FIT PROFILE")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(jetsamTier.rawValue, level: jetsamTier.badgeLevel)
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

    private func modelCard(_ item: MobileModelCatalogItem) -> some View {
        let state = installer.states[item.id] ?? .notInstalled
        let ramGiB = Double(physicalRamBytes) / Double(1024 * 1024 * 1024)
        let fitsDevice = ramGiB >= Double(item.minRamGiB) - 0.8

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
                HonestStatusBadge(
                    fitsDevice ? "FITS \(item.minRamGiB)GB+" : "TIGHT RAM",
                    level: fitsDevice ? .verified : .partial
                )
            }

            Text("\(item.filename) · \(item.quantization) · ~\(item.approximateBytes / (1024 * 1024)) MiB")
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.textMuted)

            switch state {
            case .notInstalled:
                Button {
                    installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                } label: {
                    Label(
                        airGapHardLock ? "Air-Gap Locked (Unlock to Download)" : "Download & Verify SHA-256",
                        systemImage: airGapHardLock ? "lock.fill" : "arrow.down.circle.fill"
                    )
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
                .tint(airGapHardLock ? SelfwarePalette.textMuted : SelfwarePalette.phiAmber)

            case .downloading(let progress, _):
                VStack(alignment: .leading, spacing: 6) {
                    ProgressView(value: progress)
                        .tint(SelfwarePalette.phiAmber)
                    HStack {
                        Text(String(format: "Downloading %.0f%% (Resumable)", progress * 100))
                            .font(.caption.monospaced())
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        Spacer()
                        Button("Pause") {
                            installer.pauseDownload(modelId: item.id)
                        }
                        .font(.caption.weight(.semibold))
                    }
                }

            case .verifyingSha256:
                HStack(spacing: 8) {
                    ProgressView()
                    Text("Streaming SHA-256 Verification...")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.phiAmber)
                }

            case .installed(let sha256Hex, let matches):
                VStack(alignment: .leading, spacing: 4) {
                    HonestStatusBadge(
                        matches ? "INSTALLED · SHA-256 VERIFIED" : "SHA-256 CHECK REQUIRED",
                        level: matches ? .verified : .partial
                    )
                    Text("sha256: \(sha256Hex.prefix(32))...")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }

            case .failed(let reason):
                VStack(alignment: .leading, spacing: 6) {
                    Text(reason)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.statusBlocked)
                    Button("Retry / Resume") {
                        installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                    }
                    .buttonStyle(.bordered)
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
