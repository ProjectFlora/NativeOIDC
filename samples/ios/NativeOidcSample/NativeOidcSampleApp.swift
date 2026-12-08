import SwiftUI

/// The sample app entry point. The screen's content and settings live in
/// `ContentView` and `SampleModel`; this file only wires the app lifecycle.
@main
struct NativeOidcSampleApp: App {
    @StateObject private var model = SampleModel()

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environmentObject(model)
        }
    }
}
