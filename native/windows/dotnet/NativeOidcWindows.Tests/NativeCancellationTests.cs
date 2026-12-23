using System;
using System.Threading;
using System.Threading.Tasks;
using Xunit;

namespace ProjectFlora.NativeOidc.Tests;

/// <summary>
/// Cancellation of a running operation, and of end-session before the call,
/// through the real native library (#472). The refresh and revocation tests
/// stall the test provider's response and cancel after the request arrives:
/// the transport polls the cancellation handle while it waits, so the
/// operation ends in the cancelled status and the wrapper throws
/// <see cref="OperationCanceledException"/> without a timing guess (the
/// guide examples prove the same pattern against a stalled provider).
/// The end-session test cancels before the call: its cancellation check runs
/// before any browser or network work, so it is deterministic. Mid-operation
/// cancellation of end-session and of authorize would need the system browser
/// to open first, which the C ABI hardcodes; docs/coverage-report.md records
/// those branches as uncovered. The tests need <c>native_oidc.dll</c>: they
/// skip when it cannot be loaded locally, and the CI job requires them to run
/// (#432, <see cref="NativeLibraryProbe.RequireVariable"/>).
/// </summary>
public class NativeCancellationTests
{
    private const string SkipReason =
        "native_oidc.dll could not be loaded; build the library and place it "
        + "on PATH or next to the test assembly (native/windows/README.md).";

    /// <summary>
    /// Bounds every await so a regression fails the test instead of hanging
    /// the CI job.
    /// </summary>
    private static readonly TimeSpan TestTimeout = TimeSpan.FromSeconds(30);

    [Fact]
    public async Task RefreshCancelledWhileWaitingForTokenResponse()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        await using var provider = new TestHttpProvider();
        using var requestRead = new SemaphoreSlim(0, 1);
        using var cancellation = new CancellationTokenSource();
        var stalled = provider.StallOnceAsync("/token", requestRead);
        var request = $$"""
            {
              "authorization_endpoint": "{{provider.BaseUrl}}/authorize",
              "token_endpoint": "{{provider.BaseUrl}}/token",
              "client_id": "wrapper-test-client",
              "state": {
                "token_response": {
                  "access_token": "wrapper-test-access-1",
                  "token_type": "Bearer",
                  "refresh_token": "wrapper-test-refresh-1"
                }
              }
            }
            """;
        var operation = NativeOidcWindows.RefreshAsync(request, cancellation.Token);
        try
        {
            Assert.True(
                await requestRead.WaitAsync(TestTimeout, TestContext.Current.CancellationToken),
                "the token request never reached the provider");
            cancellation.Cancel();
            await Assert.ThrowsAsync<OperationCanceledException>(
                () => operation.WaitAsync(TestTimeout, TestContext.Current.CancellationToken));
        }
        finally
        {
            // Stop the native operation if an assertion above failed first;
            // the provider's disposal ends the stalled exchange either way.
            cancellation.Cancel();
        }
    }

    [Fact]
    public async Task RevokeCancelledWhileWaitingForRevocationResponse()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        await using var provider = new TestHttpProvider();
        using var requestRead = new SemaphoreSlim(0, 1);
        using var cancellation = new CancellationTokenSource();
        var stalled = provider.StallOnceAsync("/revoke", requestRead);
        var request = $$"""
            {
              "authorization_endpoint": "{{provider.BaseUrl}}/authorize",
              "token_endpoint": "{{provider.BaseUrl}}/token",
              "revocation_endpoint": "{{provider.BaseUrl}}/revoke",
              "client_id": "wrapper-test-client",
              "token": "wrapper-test-refresh-2",
              "token_type_hint": "refresh_token"
            }
            """;
        var operation = NativeOidcWindows.RevokeAsync(request, cancellation.Token);
        try
        {
            Assert.True(
                await requestRead.WaitAsync(TestTimeout, TestContext.Current.CancellationToken),
                "the revocation request never reached the provider");
            cancellation.Cancel();
            await Assert.ThrowsAsync<OperationCanceledException>(
                () => operation.WaitAsync(TestTimeout, TestContext.Current.CancellationToken));
        }
        finally
        {
            cancellation.Cancel();
        }
    }

    [Fact]
    public async Task EndSessionCancelledBeforeCallStarts()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        using var cancellation = new CancellationTokenSource();
        await cancellation.CancelAsync();
        // Valid HTTPS endpoints the call never reaches: the native
        // cancellation check runs before any browser or network work, so a
        // pre-cancelled token deterministically produces the cancelled
        // status. The existing authorize test covers the same point for
        // authorize.
        // The post_logout_redirect_uri below is a regression fixture, not
        // part of the cancelled path: it deserializes as a string but fails
        // the native loopback validation (the URI must be an unported
        // http://127.0.0.1 or http://[::1] address), which runs before the
        // browser launcher. If the native cancellation check were ever
        // removed, this test would fail on the validation error instead of
        // opening a real browser on the runner.
        var request =
            """
            {
              "authorization_endpoint": "https://issuer.example/authorize",
              "token_endpoint": "https://issuer.example/token",
              "end_session_endpoint": "https://issuer.example/logout",
              "client_id": "wrapper-test-client",
              "post_logout_redirect_uri": "https://issuer.example/callback"
            }
            """;
        await Assert.ThrowsAsync<OperationCanceledException>(
            () => NativeOidcWindows
                .EndSessionAsync(request, cancellation.Token)
                .WaitAsync(TestTimeout, TestContext.Current.CancellationToken));
    }
}