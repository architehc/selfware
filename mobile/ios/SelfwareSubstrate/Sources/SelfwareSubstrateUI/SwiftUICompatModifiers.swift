import SwiftUI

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
