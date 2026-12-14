import AppKit
import SwiftUI

/// The sample app. The window's content and settings live in
/// `ContentView` and `SampleModel`; this file only wires the app lifecycle.
/// The executable's entry point is `NativeOidcSampleMain` in
/// `SampleFlowSelfTest.swift`, which starts this app when no self-test flag
/// is passed.
struct NativeOidcSampleApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @StateObject private var model = SampleModel()

    var body: some Scene {
        WindowGroup("NativeOIDC macOS sample") {
            ContentView()
                .environmentObject(model)
        }
    }
}

/// A non-bundled executable (built with `swift build` / `swift run`) needs the
/// activation policy set explicitly so the window appears and activates when
/// the app is launched from a terminal.
final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}