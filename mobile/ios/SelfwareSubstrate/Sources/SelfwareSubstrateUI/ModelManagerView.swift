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

/// Resumable, SHA-256 verified GGUF installer that stays completely idle until explicitly triggered by the user.
@MainActor
public final class LocalModelInstaller: NSObject, ObservableObject {
    /// Strictly holds the 3 `defaultCohort` entries to preserve existing `states.count == 3` invariants.
    @Published public private(set) var states: [String: ModelInstallState] = [:]
    /// Holds install states for extended cohorts (`medGemmaCohort`) without altering `states.count`.
    @Published public private(set) var extendedStates: [String: ModelInstallState] = [:]

    /// Invoked on the main actor immediately after a model finishes downloading and passes SHA-256 verification.
    public var onModelInstalled: ((String) -> Void)?

    private let modelsDirectory: URL
    private var resumeDataByModelId: [String: Data] = [:]
    private var activeTasks: [String: URLSessionDownloadTask] = [:]
    private var urlSession: URLSession?

    public init(modelsDirectory: URL) {
        self.modelsDirectory = modelsDirectory
        super.init()
        scanInstalledModels(catalog: MobileModelCatalogItem.defaultCohort)
    }

    deinit {
        urlSession?.invalidateAndCancel()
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
                        let matched = item.expectedSha256.isEmpty
                            || digest.caseInsensitiveCompare(item.expectedSha256) == .orderedSame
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

    /// Starts or resumes a user-initiated GGUF download. Blocked if Air-Gap Hard Lock is active.
    public func startOrResumeDownload(item: MobileModelCatalogItem, airGapLocked: Bool) {
        guard !airGapLocked else {
            setState(
                .failed(
                    reason: "Blocked by Air-Gap Hard Lock. Temporarily disable Air-Gap or sideload the GGUF via Files/AirDrop."
                ),
                forModelId: item.id
            )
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
        activeTasks[item.id] = task
        setState(.downloading(progress: 0.0, resumable: true), forModelId: item.id)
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
                self.setState(.downloading(progress: 0.0, resumable: resumeData != nil), forModelId: modelId)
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
        guard let item = MobileModelCatalogItem.allCatalogItems.first(where: { $0.id == modelId }) else {
            return
        }
        setState(.verifyingSha256, forModelId: modelId)
        let destination = modelsDirectory.appendingPathComponent(item.filename)

        do {
            try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: modelsDirectory)
            guard let digest = Self.computeSha256Hex(forFileAt: tempLocation) else {
                setState(.failed(reason: "SHA-256 streaming hash failed."), forModelId: modelId)
                return
            }
            if !item.expectedSha256.isEmpty && digest.caseInsensitiveCompare(item.expectedSha256) != .orderedSame {
                try? FileManager.default.removeItem(at: tempLocation)
                setState(.failed(reason: "SHA-256 mismatch: file rejected and deleted."), forModelId: modelId)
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
            setState(.installed(sha256Hex: digest, matchesExpected: true), forModelId: modelId)
            onModelInstalled?(modelId)
        } catch {
            setState(.failed(reason: "Install error: \(error.localizedDescription)"), forModelId: modelId)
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
            self?.setState(.downloading(progress: min(max(progress, 0.0), 1.0), resumable: true), forModelId: modelId)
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
            self?.setState(.failed(reason: error.localizedDescription), forModelId: modelId)
        }
    }
}

/// Native SwiftUI Model Manager displaying real iOS Jetsam tier fit badges, live compatibility checker,
/// and resumable SHA-256 installs across the 4 GB and MedGemma 2 E4B cohorts.
public struct ModelManagerView: View {
    @ObservedObject public var installer: LocalModelInstaller
    public let airGapHardLock: Bool
    public let jetsamTier: DeviceJetsamTier
    public let physicalRamBytes: UInt64
    public let compatibilityReport: ModelCompatibilityReport?
    public let onEvaluateCompatibility: (() -> Void)?
    public let onReloadModels: (() -> Void)?
    public let onClose: (() -> Void)?

    @Environment(\.colorScheme) private var colorScheme

    public init(
        installer: LocalModelInstaller,
        airGapHardLock: Bool,
        jetsamTier: DeviceJetsamTier = .detect(),
        physicalRamBytes: UInt64 = ProcessInfo.processInfo.physicalMemory,
        compatibilityReport: ModelCompatibilityReport? = nil,
        onEvaluateCompatibility: (() -> Void)? = nil,
        onReloadModels: (() -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.installer = installer
        self.airGapHardLock = airGapHardLock
        self.jetsamTier = jetsamTier
        self.physicalRamBytes = physicalRamBytes
        self.compatibilityReport = compatibilityReport
        self.onEvaluateCompatibility = onEvaluateCompatibility
        self.onReloadModels = onReloadModels
        self.onClose = onClose
    }

    public var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Local Models")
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
                        .accessibilityLabel("Close Local Models")
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
            .background(SelfwarePalette.panel)

            Divider().background(SelfwarePalette.hairline)

            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    deviceFitCard
                    compatibilityCheckerCard
                    if let onReloadModels {
                        Button {
                            installer.scanInstalledModels(catalog: MobileModelCatalogItem.allCatalogItems)
                            onEvaluateCompatibility?()
                            onReloadModels()
                        } label: {
                            Label("Scan & Load Local GGUF Weights", systemImage: "arrow.triangle.2.circlepath.circle.fill")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.bordered)
                        .tint(SelfwarePalette.chromeAccentInk)
                    }

                    Text("4 GB SMALL-MODEL SUBSTRATE COHORT")
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    ForEach(MobileModelCatalogItem.defaultCohort) { item in
                        modelCard(item)
                    }

                    Text("8 GB+ MEDGEMMA 2 E4B CLINICAL COHORT (HAI-DEF)")
                        .font(.caption.monospaced().weight(.semibold))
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
                    installer.startOrResumeDownload(item: item, airGapLocked: airGapHardLock)
                } label: {
                    Label(
                        isIncompatible
                            ? "Incompatible on This Device"
                            : (airGapHardLock ? "Air-Gap Locked (Unlock to Download)" : "Download & Verify SHA-256"),
                        systemImage: (airGapHardLock || isIncompatible) ? "lock.fill" : "arrow.down.circle.fill"
                    )
                    .frame(maxWidth: .infinity)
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
                            installer.pauseDownload(modelId: item.id)
                        }
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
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
                        .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    Button("Retry / Resume") {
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
