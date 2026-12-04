import SelfwareSubstrateUI
import SwiftUI

#if SELFWARE_IOS_APP_ENTRY
/// Minimal iOS App entry point for the XcodeGen-generated `SelfwareSubstrate` target.
/// Shares 100% of the 24-widget Voice Morph Canvas UI from `SelfwareSubstrateUI`.
@main
struct SelfwareSubstrateIOSAppEntry: App {
    @StateObject private var coordinator = SubstrateAppCoordinator()

    var body: some Scene {
        WindowGroup {
            SelfwareSubstrateRootView(coordinator: coordinator)
        }
    }
}
#endif
