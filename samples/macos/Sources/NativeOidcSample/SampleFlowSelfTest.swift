import Dispatch
import Foundation
import NativeOIDC

/// The executable's entry point. `--run-flow` runs the headless self-test
/// (see `SelfTest` below; `scripts/check-macos-sample-flow.sh` runs it in
/// CI) and exits with its result; any other invocation starts the SwiftUI
/// app as before.
@main
enum NativeOidcSampleMain {
    static func main() {
        if let request = SelfTestRequest.parse(CommandLine.arguments) {
            runSelfTestAndExit(request)
            return
        }
        // The entry point runs on the main thread before anything else
        // starts, so the main-actor assertion holds.
        MainActor.assumeIsolated {
            NativeOidcSampleApp.main()
        }
    }

    /// Runs the self-test on the main actor and exits with its result.
    /// `dispatchMain()` keeps the main queue running so the model's tasks
    /// make progress; `exit()` ends the process.
    private static func runSelfTestAndExit(_ request: SelfTestRequest) {
        Task { @MainActor in
            let passed = await SelfTest.runSelfTest(request)
            exit(passed ? 0 : 1)
        }
        dispatchMain()
    }
}

/// What the `--run-flow` invocation needs from the command line.
struct SelfTestRequest {
    /// The mock provider's base URL.
    var mockBaseURL: String
    /// The client ID the flow uses; the mock provider validates it.
    var clientID: String

    /// Returns nil when `--run-flow` is not among the arguments, and exits
    /// with status 2 when it is but the base URL is missing.
    static func parse(_ arguments: [String]) -> SelfTestRequest? {
        guard arguments.contains("--run-flow") else { return nil }
        guard let base = value(after: "--mock-base-url", in: arguments),
            !base.trimmingCharacters(in: .whitespaces).isEmpty
        else {
            FileHandle.standardError.write(
                Data("--run-flow requires --mock-base-url URL\n".utf8))
            exit(2)
        }
        return SelfTestRequest(
            mockBaseURL: base,
            clientID:
                value(after: "--client-id", in: arguments) ?? SampleSettings.defaultClientID
        )
    }

    private static func value(after name: String, in arguments: [String]) -> String? {
        guard let index = arguments.firstIndex(of: name), index + 1 < arguments.count else {
            return nil
        }
        return arguments[index + 1]
    }
}

/// The `--run-flow` self-test: runs the sample's flow code end to end
/// against the local mock provider, with a simulated browser opener instead
/// of the system browser — the same public seam
/// (`MacOSAuthorizationAdapter.init(openAuthorizationURL:)`) that the SDK's
/// own CI flow checks use (`native/apple/MacOSAuthorizationFlowSmoke.swift`):
///
/// 1. the success flow: the opener fetches the authorization URL, the
///    provider redirects to the loopback callback, and the flow must sign
///    in (callback received, code exchanged);
/// 2. the cancellation flow: the opener opens nothing (the browser loaded no
///    page, like a user who never signs in), and the run cancels; the flow
///    must end as cancelled.
///
/// The success flow runs first: the provider serves exactly one
/// authorization, and the cancellation flow never reaches it.
@MainActor
enum SelfTest {
    /// The host timeout the sample applies to the flow, in seconds.
    static let flowTimeoutSeconds = 60
    /// The self-test's own watchdog per flow, in seconds: each flow must
    /// end well inside the provider's lifetime.
    static let watchdogSeconds: Double = 90

    static func runSelfTest(_ request: SelfTestRequest) async -> Bool {
        let signedIn = await runSuccessFlow(request)
        let cancelled = await runCancellationFlow(request)
        print(
            signedIn && cancelled
                ? "Self-test passed: signed in, then cancelled."
                : "Self-test failed: signedIn=\(signedIn), cancelled=\(cancelled)"
        )
        return signedIn && cancelled
    }

    private static func runSuccessFlow(_ request: SelfTestRequest) async -> Bool {
        print("== success flow ==")
        let model = SampleModel(
            adapter: MacOSAuthorizationAdapter { url in
                // The simulated browser: fetch the authorization URL so the
                // provider's redirect reaches the loopback listener.
                let (_, response) = try await URLSession.shared.data(from: url)
                guard (response as? HTTPURLResponse)?.statusCode == 200 else {
                    throw URLError(.badServerResponse)
                }
            })
        return await runFlow(model, request, expect: .signedIn)
    }

    private static func runCancellationFlow(_ request: SelfTestRequest) async -> Bool {
        print("== cancellation flow ==")
        let opened = OpenedSignal()
        let model = SampleModel(
            adapter: MacOSAuthorizationAdapter { _ in
                await opened.markOpened()
            })
        model.signIn(with: makeSettings(request))
        guard await opened.waitOpened(within: watchdogSeconds) else {
            print("the flow never reached the point where it opens the URL")
            return false
        }
        // The opener signal means the adapter is at the callback wait, so
        // cancelling now ends the flow as cancelled, not before it starts.
        model.cancel()
        return await waitForOutcome(model, expect: .cancelled)
    }

    private static func runFlow(
        _ model: SampleModel, _ request: SelfTestRequest, expect: FlowOutcome
    ) async -> Bool {
        model.signIn(with: makeSettings(request))
        return await waitForOutcome(model, expect: expect)
    }

    private static func makeSettings(_ request: SelfTestRequest) -> SampleSettings {
        SampleSettings(
            useMockProvider: true,
            mockBaseURL: request.mockBaseURL,
            issuer: SampleSettings.defaultIssuer,
            clientID: request.clientID,
            redirectURI: SampleSettings.defaultRedirectURI,
            scopes: SampleSettings.defaultScopes,
            timeoutSeconds: flowTimeoutSeconds
        )
    }

    /// Waits for the flow to end and checks its outcome. `signIn` sets
    /// `isWaiting` before returning, and `isWaiting` goes false only after
    /// `lastOutcome` is set, so the first poll that sees it false can read
    /// the outcome; the watchdog fails the run if the flow never ends.
    private static func waitForOutcome(_ model: SampleModel, expect: FlowOutcome) async -> Bool {
        let deadline = Date().addingTimeInterval(watchdogSeconds)
        while model.isWaiting {
            if Date() > deadline {
                print("timed out after \(Int(watchdogSeconds))s waiting for the flow")
                return false
            }
            try? await Task.sleep(nanoseconds: 100_000_000)
        }
        print("status: \(model.statusText)")
        let outcome = model.lastOutcome
        if outcome == expect {
            print("outcome: \(describe(outcome)) — as expected")
            return true
        }
        print("outcome: \(describe(outcome)) — expected \(describe(expect))")
        return false
    }

    private static func describe(_ outcome: FlowOutcome?) -> String {
        switch outcome {
        case .some(.signedIn): return "signedIn"
        case .some(.cancelled): return "cancelled"
        case .some(.failed): return "failed"
        case .none: return "none"
        }
    }
}

/// Records that the cancellation flow's opener ran, so the run cancels only
/// after the adapter reached the point where it waits for the callback.
private actor OpenedSignal {
    private var opened = false

    func markOpened() {
        opened = true
    }

    /// Returns false when the opener never ran within the deadline.
    func waitOpened(within seconds: Double) async -> Bool {
        let deadline = Date().addingTimeInterval(seconds)
        while !opened {
            if Date() > deadline { return false }
            try? await Task.sleep(nanoseconds: 50_000_000)
        }
        return true
    }
}
