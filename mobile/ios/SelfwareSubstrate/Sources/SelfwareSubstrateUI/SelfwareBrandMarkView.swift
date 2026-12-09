import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

/// Renders the official Selfware fox wax-seal emblem (`selfware.design`) cleanly from
/// SwiftPM's `Bundle.module` resource (`selfware_logo.png`) or the host app's `Assets.xcassets`.
public struct SelfwareBrandMarkView: View {
    public let size: CGFloat

    public init(size: CGFloat = 28) {
        self.size = size
    }

    public var body: some View {
        brandImage
            .resizable()
            .scaledToFill()
            .frame(width: size, height: size)
            .clipShape(Circle())
            .overlay(
                Circle()
                    .strokeBorder(Color(red: 0.72, green: 0.50, blue: 0.19).opacity(0.65), lineWidth: 1)
            )
            .accessibilityLabel("Selfware fox wax seal logo")
    }

    private var brandImage: Image {
        if let url = Bundle.module.url(forResource: "selfware_logo", withExtension: "png") {
            #if canImport(UIKit)
            if let uiImage = UIImage(contentsOfFile: url.path) {
                return Image(uiImage: uiImage)
            }
            #elseif canImport(AppKit)
            if let nsImage = NSImage(contentsOf: url) {
                return Image(nsImage: nsImage)
            }
            #endif
        }
        return Image("SelfwareLogo")
    }
}
