import Foundation
import SwiftUI

/// Thread-safe VoiceOver announcement coordinator using SwiftUI `AccessibilityNotification.Announcement`
/// across key sovereign substrate transitions (microphone state, cryptographic wipe, desktop approvals, Model Doctor).
public enum SelfwareVoiceOverAnnouncer {
    private static let lock = NSLock()
    private static let maxRetainedAnnouncements = 64
    private static var history: [String] = []

    /// Posts an immediate VoiceOver announcement and records it in a bounded ring buffer for deterministic XCTests.
    public static func announce(_ message: String) {
        let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }

        lock.lock()
        history.append(trimmed)
        if history.count > maxRetainedAnnouncements {
            history.removeFirst(history.count - maxRetainedAnnouncements)
        }
        lock.unlock()

        if #available(iOS 17.0, macOS 14.0, *) {
            if Thread.isMainThread {
                AccessibilityNotification.Announcement(trimmed).post()
            } else {
                Task { @MainActor in
                    AccessibilityNotification.Announcement(trimmed).post()
                }
            }
        }
    }

    public static func recentAnnouncementsSnapshot() -> [String] {
        lock.lock()
        defer { lock.unlock() }
        return history
    }

    public static func clearForTesting() {
        lock.lock()
        history.removeAll()
        lock.unlock()
    }
}

internal extension View {
    /// Cross-version `.onChange(of:)` wrapper supporting iOS 16.0+ and macOS 14.0+
    /// with zero iOS 17 deprecation warnings.
    @ViewBuilder
    func onChangeCompat<V: Equatable>(
        of value: V,
        perform action: @escaping (V) -> Void
    ) -> some View {
        if #available(iOS 17.0, macOS 14.0, *) {
            onChange(of: value) { _, newValue in
                action(newValue)
            }
        } else {
            onChange(of: value, perform: action)
        }
    }
}
