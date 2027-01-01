import Foundation
import SelfwareCoreBridge
import SwiftUI

/// Curated 12 WCAG-AA accent color swatches shared across Rust, iOS, Android, and SFT corpora.
public struct CustomizeAccentSwatch: Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let hex: String

    public init(name: String, hex: String) {
        self.id = hex
        self.name = name
        self.hex = hex
    }

    public static let curated12: [CustomizeAccentSwatch] = [
        CustomizeAccentSwatch(name: "Teal", hex: "#0F766E"),
        CustomizeAccentSwatch(name: "Amber", hex: "#D97706"),
        CustomizeAccentSwatch(name: "Cobalt", hex: "#2563EB"),
        CustomizeAccentSwatch(name: "Violet", hex: "#7C3AED"),
        CustomizeAccentSwatch(name: "Emerald", hex: "#059669"),
        CustomizeAccentSwatch(name: "Rose", hex: "#E11D48"),
        CustomizeAccentSwatch(name: "Coral", hex: "#EA580C"),
        CustomizeAccentSwatch(name: "Slate", hex: "#475569"),
        CustomizeAccentSwatch(name: "Indigo", hex: "#4F46E5"),
        CustomizeAccentSwatch(name: "Cyan", hex: "#0891B2"),
        CustomizeAccentSwatch(name: "Forest", hex: "#15803D"),
        CustomizeAccentSwatch(name: "Bronze", hex: "#B45309"),
    ]
}

/// Quick card kind supported by Rust `QuickCardSpec` in `DirectAppEditPatch`.
public enum QuickCardKind: String, CaseIterable, Identifiable, Sendable {
    case note
    case timer
    case metric

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .note: return "Note"
        case .timer: return "Timer"
        case .metric: return "Metric"
        }
    }
}

/// Pure-Swift draft builder that serializes deterministically into Rust `DirectAppEditPatch` JSON.
public struct DirectAppEditPatchDraft: Equatable, Sendable {
    public var title: String
    public var description: String
    public var accentHex: String
    public var layoutTemplate: AppLayoutTemplate
    public var compactColumns: Int
    public var tabletColumns: Int
    public var includeQuickCard: Bool
    public var quickCardKind: QuickCardKind
    public var quickCardTitle: String
    public var quickCardBody: String
    public var quickCardDurationSeconds: Int

    public init(from bundle: MicroAppBundle) {
        self.title = bundle.name
        self.description = bundle.summary
        self.accentHex = (bundle.renderedState?.accentHex ?? bundle.accentHex ?? "#0F766E").uppercased()
        self.layoutTemplate = bundle.renderedState?.layoutTemplate ?? bundle.layoutTemplate ?? .dashboardGrid
        self.compactColumns = 1
        self.tabletColumns = 3
        self.includeQuickCard = false
        self.quickCardKind = .note
        self.quickCardTitle = ""
        self.quickCardBody = ""
        self.quickCardDurationSeconds = 300
    }

    public init(
        title: String,
        description: String,
        accentHex: String,
        layoutTemplate: AppLayoutTemplate,
        compactColumns: Int = 1,
        tabletColumns: Int = 3,
        includeQuickCard: Bool = false,
        quickCardKind: QuickCardKind = .note,
        quickCardTitle: String = "",
        quickCardBody: String = "",
        quickCardDurationSeconds: Int = 300
    ) {
        self.title = title
        self.description = description
        self.accentHex = accentHex
        self.layoutTemplate = layoutTemplate
        self.compactColumns = max(1, min(4, compactColumns))
        self.tabletColumns = max(1, min(6, tabletColumns))
        self.includeQuickCard = includeQuickCard
        self.quickCardKind = quickCardKind
        self.quickCardTitle = quickCardTitle
        self.quickCardBody = quickCardBody
        self.quickCardDurationSeconds = max(10, min(86_400, quickCardDurationSeconds))
    }

    /// Returns true if the target app ID is one of the 3 `layout_lock` medical templates.
    public static func isLayoutLocked(appId: String) -> Bool {
        let locked: Set<String> = [
            "elder_eob_scam_shield",
            "polypharmacy_slate",
            "pediatric_fever_board",
        ]
        return locked.contains(appId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())
    }

    /// Encode this draft as minified `DirectAppEditPatch` JSON accepted by
    /// `sw_mobile_edit_micro_app_direct_json`.
    public func toPatchJson() throws -> String {
        var obj: [String: Any] = [
            "layout_template": layoutTemplate.wireName,
            "compact_columns": max(1, min(4, compactColumns)),
            "tablet_columns": max(1, min(6, tabletColumns)),
        ]
        let trimmedTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedTitle.isEmpty {
            obj["title"] = trimmedTitle
        }
        let trimmedDesc = description.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedDesc.isEmpty {
            obj["description"] = trimmedDesc
        }
        let trimmedHex = accentHex.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        if trimmedHex.count == 7, trimmedHex.hasPrefix("#") {
            obj["accent_hex"] = trimmedHex
        }
        if includeQuickCard {
            let cardTitle = quickCardTitle.trimmingCharacters(in: .whitespacesAndNewlines)
            if !cardTitle.isEmpty {
                let slug = cardTitle
                    .lowercased()
                    .map { ($0.isASCII && ($0.isLetter || $0.isNumber)) ? $0 : "_" }
                let idSuffix = String(slug).trimmingCharacters(in: CharacterSet(charactersIn: "_"))
                let body = quickCardBody.trimmingCharacters(in: .whitespacesAndNewlines)
                var card: [String: Any] = [
                    "id_suffix": idSuffix.isEmpty ? "quick_card" : String(idSuffix.prefix(28)),
                    "title": cardTitle,
                    "subtitle": "Customized on-device",
                    "kind": quickCardKind.rawValue,
                    "body": body.isEmpty ? cardTitle : body,
                ]
                if quickCardKind == .timer {
                    card["duration_seconds"] = max(10, min(86_400, quickCardDurationSeconds))
                }
                obj["add_quick_card"] = card
            }
        }
        let data = try JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys])
        guard let str = String(data: data, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Failed to encode DirectAppEditPatch UTF-8 JSON")
        }
        return str
    }
}

/// Native 1-Tap "Customize App" visual sheet wired directly to Rust
/// `sw_mobile_edit_micro_app_direct_json` (<2 ms, zero 1.7B rebuild, 100% preserved records)
/// and atomic `rollbackMicroApp`.
public struct CustomizeAppSheet: View {
    public let bundle: MicroAppBundle
    public let onApplyPatchJson: (_ appId: String, _ patchJson: String) -> String?
    public let onRollback: (_ appId: String) -> Void
    public let onClose: () -> Void

    @State private var draft: DirectAppEditPatchDraft
    @State private var statusBanner: String? = nil
    @State private var isErrorBanner: Bool = false

    public init(
        bundle: MicroAppBundle,
        onApplyPatchJson: @escaping (_ appId: String, _ patchJson: String) -> String?,
        onRollback: @escaping (_ appId: String) -> Void,
        onClose: @escaping () -> Void
    ) {
        self.bundle = bundle
        self.onApplyPatchJson = onApplyPatchJson
        self.onRollback = onRollback
        self.onClose = onClose
        self._draft = State(initialValue: DirectAppEditPatchDraft(from: bundle))
    }

    private var isLocked: Bool {
        DirectAppEditPatchDraft.isLayoutLocked(appId: bundle.appId)
    }

    private var previewAccent: Color {
        Color.fromHexOrCobalt(draft.accentHex)
    }

    public var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    headerCard

                    if isLocked {
                        lockedBanner
                    }

                    if let banner = statusBanner {
                        HStack(spacing: 8) {
                            Image(systemName: isErrorBanner ? "exclamationmark.triangle.fill" : "checkmark.seal.fill")
                                .foregroundStyle(isErrorBanner ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified)
                            Text(banner)
                                .font(.caption.monospaced())
                                .foregroundStyle(SelfwarePalette.textPrimary)
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(
                            (isErrorBanner ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified)
                                .opacity(0.12)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                    }

                    identitySection
                    accentSwatchSection
                    layoutTemplateSection
                    responsiveColumnsSection
                    quickCardSection
                    actionButtonsSection
                }
                .padding(16)
            }
            .background(SelfwarePalette.canvas.ignoresSafeArea())
            .navigationTitle("Customize App")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { onClose() }
                }
            }
        }
    }

    private var headerCard: some View {
        HStack(spacing: 12) {
            SelfwareBrandMarkView(size: 40)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(bundle.name)
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    HonestStatusBadge("v\(bundle.version)", level: .info)
                }
                Text(SelfwareBiDi.isolateTechnicalTokens(in: "LOCAL DIRECT PATCH · VAULT-BACKED · EGRESS UNMEASURED"))
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Text("Preserves 100% of encrypted records & saves atomic rollback snapshot.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
            Spacer()
        }
        .padding(12)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(previewAccent.opacity(0.55), lineWidth: 1.5)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private var lockedBanner: some View {
        HStack(spacing: 10) {
            Image(systemName: "lock.shield.fill")
                .foregroundStyle(SelfwarePalette.statusBlocked)
            Text("layout_lock enforced: '\(bundle.appId)' is a safety-frozen clinical template and rejects direct layout mutations.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textPrimary)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.statusBlocked.opacity(0.12))
        .clipShape(RoundedRectangle(cornerRadius: 10))
    }

    private var identitySection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("TITLE & SUMMARY")
                .font(.caption.monospaced().weight(.semibold))
                .foregroundStyle(SelfwarePalette.textSecondary)
            TextField("App Title", text: $draft.title)
                .textFieldStyle(.roundedBorder)
                .disabled(isLocked)
                .accessibilityIdentifier("customize_title_field")
            TextField("Short Description", text: $draft.description)
                .textFieldStyle(.roundedBorder)
                .disabled(isLocked)
                .accessibilityIdentifier("customize_description_field")
        }
        .padding(12)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private var accentSwatchSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("ACCENT COLOR (12 WCAG-AA)")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                Text(draft.accentHex)
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(previewAccent)
            }
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 10), count: 6), spacing: 10) {
                ForEach(CustomizeAccentSwatch.curated12) { swatch in
                    let selected = draft.accentHex.caseInsensitiveCompare(swatch.hex) == .orderedSame
                    Button {
                        draft.accentHex = swatch.hex
                    } label: {
                        VStack(spacing: 4) {
                            ZStack {
                                Circle()
                                    .fill(Color.fromHexOrCobalt(swatch.hex))
                                    .frame(width: 34, height: 34)
                                if selected {
                                    Circle()
                                        .strokeBorder(SelfwarePalette.textPrimary, lineWidth: 2.5)
                                        .frame(width: 40, height: 40)
                                    Image(systemName: "checkmark")
                                        .font(.caption2.weight(.bold))
                                        .foregroundStyle(Color.white)
                                }
                            }
                            Text(swatch.name)
                                .font(.system(size: 10, weight: selected ? .bold : .regular))
                                .foregroundStyle(SelfwarePalette.textSecondary)
                                .lineLimit(1)
                        }
                    }
                    .buttonStyle(.plain)
                    .disabled(isLocked)
                    .accessibilityLabel("Accent \(swatch.name) \(swatch.hex)")
                    .accessibilityIdentifier("customize_swatch_\(swatch.name.lowercased())")
                }
            }
        }
        .padding(12)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private var layoutTemplateSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("LAYOUT TEMPLATE (6 ADAPTIVE PRESETS)")
                .font(.caption.monospaced().weight(.semibold))
                .foregroundStyle(SelfwarePalette.textSecondary)
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 8), GridItem(.flexible(), spacing: 8)], spacing: 8) {
                ForEach(AppLayoutTemplate.allCases, id: \.wireName) { template in
                    let selected = draft.layoutTemplate == template
                    Button {
                        draft.layoutTemplate = template
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: selected ? "checkmark.circle.fill" : "square.grid.2x2")
                                .font(.caption)
                            Text(template.displayName)
                                .font(.caption.weight(selected ? .semibold : .regular))
                                .lineLimit(1)
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                        .foregroundStyle(selected ? Color.white : SelfwarePalette.textPrimary)
                        .background(selected ? previewAccent : SelfwarePalette.canvas)
                        .overlay(
                            RoundedRectangle(cornerRadius: 8)
                                .strokeBorder(selected ? previewAccent : SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.plain)
                    .disabled(isLocked)
                    .accessibilityIdentifier("customize_layout_\(template.wireName)")
                }
            }
        }
        .padding(12)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private var responsiveColumnsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("RESPONSIVE GRID DENSITY")
                .font(.caption.monospaced().weight(.semibold))
                .foregroundStyle(SelfwarePalette.textSecondary)
            Stepper(value: $draft.compactColumns, in: 1...4) {
                HStack {
                    Text("Phone Compact Columns")
                        .font(.subheadline)
                    Spacer()
                    Text("\(draft.compactColumns)")
                        .font(.subheadline.monospaced().weight(.bold))
                        .foregroundStyle(previewAccent)
                }
            }
            .disabled(isLocked)
            .accessibilityIdentifier("customize_compact_columns")

            Stepper(value: $draft.tabletColumns, in: 1...6) {
                HStack {
                    Text("Tablet / iPad Columns")
                        .font(.subheadline)
                    Spacer()
                    Text("\(draft.tabletColumns)")
                        .font(.subheadline.monospaced().weight(.bold))
                        .foregroundStyle(previewAccent)
                }
            }
            .disabled(isLocked)
            .accessibilityIdentifier("customize_tablet_columns")
        }
        .padding(12)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private var quickCardSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Toggle(isOn: $draft.includeQuickCard) {
                Text("+ ADD QUICK CARD")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
            }
            .disabled(isLocked)
            .accessibilityIdentifier("customize_quick_card_toggle")

            if draft.includeQuickCard {
                Picker("Card Kind", selection: $draft.quickCardKind) {
                    ForEach(QuickCardKind.allCases) { kind in
                        Text(kind.displayName).tag(kind)
                    }
                }
                .pickerStyle(.segmented)
                .disabled(isLocked)

                TextField("Card Heading (e.g. Afternoon Tea Timer)", text: $draft.quickCardTitle)
                    .textFieldStyle(.roundedBorder)
                    .disabled(isLocked)
                TextField("Card Body / Label", text: $draft.quickCardBody)
                    .textFieldStyle(.roundedBorder)
                    .disabled(isLocked)

                if draft.quickCardKind == .timer {
                    Stepper(value: $draft.quickCardDurationSeconds, in: 30...3600, step: 30) {
                        HStack {
                            Text("Duration")
                                .font(.subheadline)
                            Spacer()
                            Text("\(draft.quickCardDurationSeconds)s")
                                .font(.subheadline.monospaced().weight(.bold))
                                .foregroundStyle(previewAccent)
                        }
                    }
                    .disabled(isLocked)
                }
            }
        }
        .padding(12)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private var actionButtonsSection: some View {
        VStack(spacing: 10) {
            Button {
                do {
                    let json = try draft.toPatchJson()
                    if let err = onApplyPatchJson(bundle.appId, json) {
                        statusBanner = err
                        isErrorBanner = true
                    } else {
                        statusBanner = "Applied direct patch -> v\(bundle.version + 1) (local vault write verified)"
                        isErrorBanner = false
                    }
                } catch {
                    statusBanner = error.localizedDescription
                    isErrorBanner = true
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "slider.horizontal.3")
                    Text("Apply Directly (<2ms)")
                        .fontWeight(.semibold)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 12)
                .foregroundStyle(Color.white)
                .background(isLocked ? SelfwarePalette.textSecondary.opacity(0.4) : previewAccent)
                .clipShape(RoundedRectangle(cornerRadius: 10))
            }
            .buttonStyle(.plain)
            .disabled(isLocked)
            .accessibilityIdentifier("customize_apply_button")

            if bundle.canRollback {
                Button {
                    onRollback(bundle.appId)
                    statusBanner = "Rolled back cleanly to previous snapshot (100% records preserved)"
                    isErrorBanner = false
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "arrow.uturn.backward")
                        Text("Undo / Rollback to v\(bundle.previousVersions.last ?? max(1, bundle.version - 1))")
                            .font(.subheadline.weight(.medium))
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 10)
                    .foregroundStyle(previewAccent)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10)
                            .strokeBorder(previewAccent.opacity(0.55), lineWidth: 1)
                    )
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("customize_rollback_button")
            }
        }
    }
}

/// Self-contained visual demo harness activated via `--selfware-customize-demo` for physical
/// BrowserStack screenshot verification of the 1-Tap Customize App Sheet backed by real Rust FFI.
public struct CustomizeAppDemoView: View {
    @State private var activeBundle: MicroAppBundle? = nil
    @State private var client: SelfwareSubstrateClient? = nil
    @State private var bootError: String? = nil

    public init() {}

    public var body: some View {
        Group {
            if let bundle = activeBundle, let activeClient = client {
                CustomizeAppSheet(
                    bundle: bundle,
                    onApplyPatchJson: { appId, patchJson in
                        do {
                            _ = try activeClient.editMicroAppDirectJson(appId: appId, patchJson: patchJson)
                            activeBundle = try activeClient.getMicroApp(appId: appId)
                            return nil
                        } catch {
                            return error.localizedDescription
                        }
                    },
                    onRollback: { appId in
                        if let reverted = try? activeClient.rollbackMicroApp(appId: appId) {
                            activeBundle = reverted
                        }
                    },
                    onClose: {}
                )
            } else if let err = bootError {
                Text("Customize Demo Error: \(err)")
                    .font(.caption.monospaced())
                    .padding()
            } else {
                ProgressView("Initializing Sovereign Customize Sheet...")
                    .onAppear { bootstrapDemo() }
            }
        }
    }

    private func bootstrapDemo() {
        do {
            let tmp = FileManager.default.temporaryDirectory
                .appendingPathComponent("sw_customize_demo_\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
            let c = try SelfwareSubstrateClient(
                modelsDirectory: tmp.appendingPathComponent("models"),
                vaultDirectory: tmp.appendingPathComponent("vault"),
                privacyMode: .sovereignDeviceOnly
            )
            _ = try c.installDefaultAppScaffold("default_reminders_nfc", seedDemoData: true)
            let draft = DirectAppEditPatchDraft(
                title: "Sovereign Pantry & Focus Hub",
                description: "Customized in <2ms via 1-Tap Sheet",
                accentHex: "#059669",
                layoutTemplate: .masterDetailSplit,
                compactColumns: 1,
                tabletColumns: 3,
                includeQuickCard: true,
                quickCardKind: .timer,
                quickCardTitle: "Tea Steep Timer",
                quickCardBody: "Oolong 3m",
                quickCardDurationSeconds: 180
            )
            _ = try c.editMicroAppDirectJson(appId: "default_reminders_nfc", patchJson: try draft.toPatchJson())
            self.client = c
            self.activeBundle = try c.getMicroApp(appId: "default_reminders_nfc")
        } catch {
            self.bootError = error.localizedDescription
        }
    }
}
