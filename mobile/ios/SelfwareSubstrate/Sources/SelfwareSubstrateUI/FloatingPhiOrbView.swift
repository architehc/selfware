import Foundation
import SelfwareCoreBridge
import SwiftUI

/// Pure-Swift, testable state & geometry controller for the AssistiveTouch-style
/// Translucent Floating Phi Orb and its 6-action Radial Command Ring.
@MainActor
public final class FloatingPhiOrbController: ObservableObject {
    @Published public private(set) var position: OrbPosition
    @Published public private(set) var activityState: OrbActivityState = .active
    @Published public private(set) var viewport: ViewportMetrics
    @Published public private(set) var isDragging: Bool = false
    @Published public private(set) var liveDragCenter: CGPoint?

    public let orbDiameter: Double
    public let radialTargetDiameter: Double
    public let edgeMargin: Double
    public let ringRadius: Double
    public let idleDimDelaySeconds: Double
    public let idleTuckDelaySeconds: Double

    private var idleTimerTask: Task<Void, Never>?
    private let enableAutomaticIdleTimers: Bool

    public init(
        viewport: ViewportMetrics = ViewportMetrics(width: 402.0, height: 874.0, safeArea: .zero),
        initialEdge: OrbEdge = .trailing,
        initialYFraction: Double = 0.86,
        orbDiameter: Double = OrbSnapGeometry.defaultOrbDiameter,
        radialTargetDiameter: Double = 52.0,
        edgeMargin: Double = OrbSnapGeometry.defaultEdgeMargin,
        ringRadius: Double = 116.0,
        idleDimDelaySeconds: Double = 3.2,
        idleTuckDelaySeconds: Double = 6.5,
        enableAutomaticIdleTimers: Bool = true
    ) {
        self.viewport = viewport
        self.orbDiameter = max(orbDiameter, 44.0)
        self.radialTargetDiameter = max(radialTargetDiameter, 44.0)
        self.edgeMargin = max(edgeMargin, 0.0)
        self.ringRadius = max(ringRadius, 88.0)
        self.idleDimDelaySeconds = max(idleDimDelaySeconds, 0.05)
        self.idleTuckDelaySeconds = max(idleTuckDelaySeconds, self.idleDimDelaySeconds + 0.05)
        self.enableAutomaticIdleTimers = enableAutomaticIdleTimers

        let rawX = (initialEdge == .trailing) ? viewport.width : 0.0
        let rawY = viewport.height * min(max(initialYFraction, 0.1), 0.9)
        self.position = OrbSnapGeometry.snapToSafeEdge(
            rawX: rawX,
            rawY: rawY,
            viewport: viewport,
            orbDiameter: self.orbDiameter,
            edgeMargin: self.edgeMargin
        )
        scheduleIdleTimersIfEnabled()
    }

    deinit {
        idleTimerTask?.cancel()
    }

    /// Updates viewport dimensions/safe areas (e.g., rotation or window resize) and keeps the orb snapped cleanly inside safe bounds.
    public func updateViewport(_ newViewport: ViewportMetrics) {
        guard newViewport != viewport else { return }
        viewport = newViewport
        if !isDragging {
            let rawX = (position.edge == .trailing) ? newViewport.width : 0.0
            position = OrbSnapGeometry.snapToSafeEdge(
                rawX: rawX,
                rawY: position.y,
                viewport: newViewport,
                orbDiameter: orbDiameter,
                edgeMargin: edgeMargin
            )
        }
    }

    /// Begins dragging the orb, immediately waking it to `.active`.
    public func beginDrag() {
        cancelIdleTimers()
        isDragging = true
        activityState = activityState.onDragStart()
    }

    /// Updates the orb's transient drag center clamped smoothly inside the viewport edges.
    public func updateDrag(to rawPoint: CGPoint) {
        if !isDragging {
            beginDrag()
        }
        let r = orbDiameter * 0.5
        let sa = viewport.safeArea.sanitized()
        let w = (viewport.width.isFinite && viewport.width > 0.0) ? viewport.width : 0.0
        let h = (viewport.height.isFinite && viewport.height > 0.0) ? viewport.height : 0.0

        let tightMinX = sa.leading + r
        let tightMaxX = w - sa.trailing - r
        let clampedX: Double
        if tightMinX <= tightMaxX {
            let rx = rawPoint.x.isFinite ? Double(rawPoint.x) : (tightMinX + tightMaxX) * 0.5
            clampedX = min(max(rx, tightMinX), tightMaxX)
        } else {
            clampedX = min(max(w * 0.5, 0.0), w)
        }

        let tightMinY = sa.top + r
        let tightMaxY = h - sa.bottom - r
        let clampedY: Double
        if tightMinY <= tightMaxY {
            let ry = rawPoint.y.isFinite ? Double(rawPoint.y) : (tightMinY + tightMaxY) * 0.5
            clampedY = min(max(ry, tightMinY), tightMaxY)
        } else {
            clampedY = min(max(h * 0.5, 0.0), h)
        }
        liveDragCenter = CGPoint(x: clampedX, y: clampedY)
    }

    /// Ends dragging and magnetically snaps to the nearest vertical safe-area edge (`leading` or `trailing`).
    public func endDrag(at rawPoint: CGPoint) {
        isDragging = false
        liveDragCenter = nil
        position = OrbSnapGeometry.snapToSafeEdge(
            rawX: Double(rawPoint.x),
            rawY: Double(rawPoint.y),
            viewport: viewport,
            orbDiameter: orbDiameter,
            edgeMargin: edgeMargin
        )
        activityState = .active
        scheduleIdleTimersIfEnabled()
    }

    /// Wakes the orb from `.autoDimmed` or `.edgeTucked` back to `.active`.
    public func wake() {
        activityState = activityState.onWake()
        if activityState == .active {
            scheduleIdleTimersIfEnabled()
        }
    }

    /// Toggles the 6-action Radial Command Ring open or closed.
    public func toggleRing() {
        activityState = activityState.onToggleRing()
        if activityState == .ringOpen {
            cancelIdleTimers()
        } else {
            scheduleIdleTimersIfEnabled()
        }
    }

    /// Explicitly opens the 6-action Radial Command Ring.
    public func openRing() {
        cancelIdleTimers()
        activityState = .ringOpen
    }

    /// Collapses the Radial Command Ring back to `.active`.
    public func closeRing() {
        if activityState == .ringOpen {
            activityState = .active
            scheduleIdleTimersIfEnabled()
        }
    }

    /// Transitions `.active -> .autoDimmed` after the short idle timeout.
    public func triggerIdleDim() {
        guard !isDragging else { return }
        activityState = activityState.onIdleDim()
    }

    /// Transitions `.active | .autoDimmed -> .edgeTucked` after the extended idle timeout (never collapses `.ringOpen`).
    public func triggerIdleTuck() {
        guard !isDragging else { return }
        activityState = activityState.onIdleTuck()
    }

    /// Handles selection of a Radial Command Ring action and returns the orb to `.active`.
    public func selectAction(_ action: RadialCommandAction) {
        _ = action
        activityState = activityState.onActionSelected()
        scheduleIdleTimersIfEnabled()
    }

    private func effectivePosition(in effectiveViewport: ViewportMetrics?) -> OrbPosition {
        guard let targetViewport = effectiveViewport, targetViewport != viewport else {
            return position
        }
        let rawX = (position.edge == .trailing) ? targetViewport.width : 0.0
        return OrbSnapGeometry.snapToSafeEdge(
            rawX: rawX,
            rawY: position.y,
            viewport: targetViewport,
            orbDiameter: orbDiameter,
            edgeMargin: edgeMargin
        )
    }

    /// Returns the live rendered center point of the orb, accounting for dragging and edge-tucking.
    public func displayedCenter(in effectiveViewport: ViewportMetrics? = nil) -> CGPoint {
        if isDragging, let live = liveDragCenter {
            return live
        }
        let resolvedViewport = effectiveViewport ?? viewport
        let resolvedPosition = effectivePosition(in: effectiveViewport)
        if activityState == .edgeTucked {
            let tuckedX = OrbSnapGeometry.tuckedCenterX(
                pos: resolvedPosition,
                orbDiameter: orbDiameter,
                viewport: resolvedViewport,
                edgeMargin: edgeMargin
            )
            return CGPoint(x: tuckedX, y: resolvedPosition.y)
        }
        return CGPoint(x: resolvedPosition.x, y: resolvedPosition.y)
    }

    /// Visual opacity reflecting AssistiveTouch idle auto-dimming & edge-tucking.
    public var displayedOpacity: Double {
        if isDragging {
            return 1.0
        }
        switch activityState {
        case .active, .ringOpen:
            return 1.0
        case .autoDimmed:
            return 0.56
        case .edgeTucked:
            return 0.48
        }
    }

    /// Computes safe-area-clamped, non-overlapping coordinates for all 6 canonical radial actions.
    public func radialTargets(in effectiveViewport: ViewportMetrics? = nil) -> [RadialRingTarget] {
        let resolvedViewport = effectiveViewport ?? viewport
        let resolvedPosition = effectivePosition(in: effectiveViewport)
        return OrbSnapGeometry.clampRadialRingPositions(
            orb: resolvedPosition,
            viewport: resolvedViewport,
            ringRadius: ringRadius,
            targetDiameter: radialTargetDiameter,
            edgeMargin: edgeMargin,
            orbDiameter: orbDiameter
        )
    }

    public func cancelIdleTimers() {
        idleTimerTask?.cancel()
        idleTimerTask = nil
    }

    private func scheduleIdleTimersIfEnabled() {
        cancelIdleTimers()
        guard enableAutomaticIdleTimers, activityState == .active, !isDragging else {
            return
        }
        let dimMs = max(50, Int((idleDimDelaySeconds * 1000.0).rounded()))
        let tuckExtraMs = max(50, Int(((idleTuckDelaySeconds - idleDimDelaySeconds) * 1000.0).rounded()))
        idleTimerTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(dimMs))
            guard !Task.isCancelled, let self else { return }
            self.triggerIdleDim()
            try? await Task.sleep(for: .milliseconds(tuckExtraMs))
            guard !Task.isCancelled else { return }
            self.triggerIdleTuck()
        }
    }
}

/// Fullscreen AssistiveTouch-style Floating Phi Orb & 6-Action Radial Command Ring overlay.
///
/// Composes the sibling `PhiMascotView` (untouched) inside a translucent Steel-Cobalt ring
/// and surfaces all 6 canonical controls (`Voice`, `Morph / Type`, `Undo`, `Switch App`,
/// `Privacy & Peripherals`, `Models`) clamped strictly inside OS safe-area bounds.
public struct FloatingPhiOrbView: View {
    @ObservedObject public var controller: FloatingPhiOrbController
    public let phiMood: PhiMood
    public let viseme: PhiViseme
    public let isListening: Bool
    public let isSpeaking: Bool
    public let audioLevel: Double
    public let audioBands: [Double]
    public let streamingTokenCount: Int
    public let thermalThrottled: Bool
    public let canUndo: Bool
    public let viewportOverride: ViewportMetrics?
    public let onSelectAction: (RadialCommandAction) -> Void

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let reduceMotionOverride: Bool?

    public init(
        controller: FloatingPhiOrbController,
        phiMood: PhiMood,
        viseme: PhiViseme,
        isListening: Bool,
        isSpeaking: Bool,
        audioLevel: Double,
        audioBands: [Double],
        streamingTokenCount: Int,
        thermalThrottled: Bool,
        canUndo: Bool,
        reduceMotion: Bool? = nil,
        viewportOverride: ViewportMetrics? = nil,
        onSelectAction: @escaping (RadialCommandAction) -> Void
    ) {
        self.controller = controller
        self.phiMood = phiMood
        self.viseme = viseme
        self.isListening = isListening
        self.isSpeaking = isSpeaking
        self.audioLevel = audioLevel
        self.audioBands = audioBands
        self.streamingTokenCount = streamingTokenCount
        self.thermalThrottled = thermalThrottled
        self.canUndo = canUndo
        self.reduceMotionOverride = reduceMotion
        self.viewportOverride = viewportOverride
        self.onSelectAction = onSelectAction
    }

    private var calmMode: Bool {
        (reduceMotionOverride ?? reduceMotion) || thermalThrottled
    }

    private var ringStrokeColor: Color {
        if isListening {
            return SelfwarePalette.emeraldAccent
        }
        switch controller.activityState {
        case .active, .ringOpen:
            switch phiMood {
            case .error:
                return SelfwarePalette.statusBlocked
            case .greeting, .success, .spark:
                return SelfwarePalette.emeraldAccent
            case .thinking, .curious, .evolve, .flow, .working, .guard:
                return SelfwarePalette.chromeAccent
            case .idle, .sleep:
                return controller.activityState == .ringOpen
                    ? SelfwarePalette.chromeAccent
                    : SelfwarePalette.textMuted
            }
        case .autoDimmed, .edgeTucked:
            return SelfwarePalette.hairline
        }
    }

    public var body: some View {
        let activeViewport = viewportOverride ?? controller.viewport
        let targets = controller.radialTargets(in: activeViewport)
        let orbCenter = controller.displayedCenter(in: activeViewport)
        let isRingOpen = controller.activityState == .ringOpen

        ZStack(alignment: .topLeading) {
            if isRingOpen {
                Color.black
                    .opacity(colorScheme == .dark ? 0.36 : 0.14)
                    .ignoresSafeArea()
                    .contentShape(Rectangle())
                    .onTapGesture {
                        withAnimation(calmMode ? nil : .spring(response: 0.24, dampingFraction: 0.85)) {
                            controller.closeRing()
                        }
                    }
                    .accessibilityLabel("Dismiss Radial Command Ring")
                    .accessibilityAddTraits(.isButton)

                // Subtle architectural Steel-Cobalt radial orbit guide connecting targets
                ForEach(targets) { target in
                    radialTargetButton(target)
                        .position(x: target.x, y: target.y)
                        .transition(
                            calmMode
                                ? .opacity
                                : .scale(scale: 0.65).combined(with: .opacity)
                        )
                }
            }

            orbButton
                .position(x: orbCenter.x, y: orbCenter.y)
        }
        .frame(
            width: max(1, CGFloat(activeViewport.width)),
            height: max(1, CGFloat(activeViewport.height)),
            alignment: .topLeading
        )
        .coordinateSpace(name: "SubstrateOrbOverlaySpace")
    }

    private var orbButton: some View {
        let d = CGFloat(controller.orbDiameter)
        let mascotSize = max(36.0, d - 10.0)

        return ZStack {
            Circle()
                .fill(.ultraThinMaterial)
                .frame(width: d, height: d)

            Circle()
                .fill(SelfwarePalette.panel.opacity(colorScheme == .dark ? 0.52 : 0.68))
                .frame(width: d, height: d)

            PhiMascotView(
                mood: phiMood,
                viseme: viseme,
                isListening: isListening,
                isSpeaking: isSpeaking,
                audioLevel: audioLevel,
                audioBands: audioBands,
                streamingTokenCount: streamingTokenCount,
                reduceMotion: calmMode ? true : nil,
                thermalThrottled: thermalThrottled,
                style: .compact,
                size: mascotSize,
                onTap: nil
            )

            Circle()
                .strokeBorder(
                    ringStrokeColor.opacity(controller.activityState == .ringOpen || isListening ? 0.92 : 0.62),
                    lineWidth: (controller.activityState == .ringOpen || isListening) ? 2.0 : 1.35
                )
                .frame(width: d, height: d)
        }
        .frame(width: d, height: d)
        .contentShape(Circle())
        .opacity(controller.displayedOpacity)
        .shadow(
            color: Color.black.opacity(colorScheme == .dark ? 0.42 : 0.16),
            radius: controller.isDragging ? 14 : 8,
            x: 0,
            y: controller.isDragging ? 6 : 3
        )
        .scaleEffect(controller.isDragging ? 1.07 : (controller.activityState == .ringOpen ? 1.04 : 1.0))
        .animation(calmMode ? nil : .spring(response: 0.28, dampingFraction: 0.82), value: controller.activityState)
        .animation(calmMode ? nil : .spring(response: 0.28, dampingFraction: 0.82), value: controller.position)
        .onTapGesture {
            withAnimation(calmMode ? nil : .spring(response: 0.26, dampingFraction: 0.82)) {
                controller.toggleRing()
            }
        }
        .gesture(
            DragGesture(minimumDistance: 6, coordinateSpace: .named("SubstrateOrbOverlaySpace"))
                .onChanged { value in
                    controller.updateDrag(to: value.location)
                }
                .onEnded { value in
                    withAnimation(calmMode ? nil : .spring(response: 0.30, dampingFraction: 0.80)) {
                        controller.endDrag(at: value.location)
                    }
                }
        )
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("floating_phi_orb")
        .accessibilityLabel("Phi Command Orb")
        .accessibilityValue(orbAccessibilityValue)
        .accessibilityHint("Tap to toggle the 6-action radial command ring, or drag to snap to either screen edge.")
        .accessibilityAction {
            withAnimation(calmMode ? nil : .spring(response: 0.26, dampingFraction: 0.82)) {
                controller.toggleRing()
            }
        }
    }

    private func radialTargetButton(_ target: RadialRingTarget) -> some View {
        let d = CGFloat(target.diameter)
        let isUndoDisabled = (target.action == .undo && !canUndo)
        let isActiveVoice = (target.action == .voice && isListening)
        let accent: Color = isActiveVoice
            ? SelfwarePalette.statusVerifiedInk
            : (isUndoDisabled ? SelfwarePalette.textMuted : SelfwarePalette.chromeAccentInk)

        return Button {
            controller.selectAction(target.action)
            onSelectAction(target.action)
        } label: {
            VStack(spacing: 2) {
                Image(systemName: isActiveVoice ? "waveform.circle.fill" : target.action.systemImage)
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(isUndoDisabled ? SelfwarePalette.textMuted : accent)
                Text(compactLabel(for: target.action))
                    .font(.system(size: 8.5, weight: .semibold, design: .rounded))
                    .foregroundStyle(isUndoDisabled ? SelfwarePalette.textMuted : SelfwarePalette.textPrimary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.75)
            }
            .frame(width: d, height: d)
            .background(.ultraThinMaterial, in: Circle())
            .background(
                Circle()
                    .fill(SelfwarePalette.panel.opacity(colorScheme == .dark ? 0.78 : 0.88))
            )
            .overlay(
                Circle()
                    .strokeBorder(
                        isActiveVoice
                            ? SelfwarePalette.statusVerified
                            : (isUndoDisabled ? SelfwarePalette.hairline : SelfwarePalette.chromeAccent.opacity(0.65)),
                        lineWidth: isActiveVoice ? 2.0 : 1.25
                    )
            )
            .shadow(
                color: Color.black.opacity(colorScheme == .dark ? 0.36 : 0.12),
                radius: 6,
                x: 0,
                y: 2
            )
        }
        .buttonStyle(.plain)
        .disabled(isUndoDisabled)
        .accessibilityIdentifier("radial_action_\(target.action.wireId)")
        .accessibilityLabel(target.action.label)
        .accessibilityHint(accessibilityHint(for: target.action, isUndoDisabled: isUndoDisabled))
    }

    private func compactLabel(for action: RadialCommandAction) -> String {
        switch action {
        case .voice: return "Voice"
        case .morphType: return "Morph"
        case .undo: return "Undo"
        case .switchApp: return "Apps"
        case .privacyPeripherals: return "Privacy"
        case .models: return "Models"
        }
    }

    private func accessibilityHint(for action: RadialCommandAction, isUndoDisabled: Bool) -> String {
        switch action {
        case .voice:
            return isListening ? "Stop local voice capture." : "Start strictly on-device voice capture."
        case .morphType:
            return "Open the local Morph and Type prompt sheet."
        case .undo:
            return isUndoDisabled ? "No previous snapshot available to undo." : "Roll back the active micro-app to its previous encrypted snapshot."
        case .switchApp:
            return "Open the vaulted micro-app switcher."
        case .privacyPeripherals:
            return "Open the Privacy Ledger and hardware peripheral audit sheet."
        case .models:
            return "Open the on-device local models manager sheet."
        }
    }

    private var orbAccessibilityValue: String {
        switch controller.activityState {
        case .active: return "Active, snapped to \(controller.position.edge.rawValue) edge"
        case .autoDimmed: return "Dimmed, snapped to \(controller.position.edge.rawValue) edge"
        case .edgeTucked: return "Edge-tucked on \(controller.position.edge.rawValue) edge"
        case .ringOpen: return "Radial Command Ring open"
        }
    }
}
