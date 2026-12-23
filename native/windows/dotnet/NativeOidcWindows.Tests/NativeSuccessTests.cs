using System;
using System.Text.Json;
using System.Threading.Tasks;
using Xunit;

namespace ProjectFlora.NativeOidc.Tests;

/// <summary>
/// The success branches and the ID Token claims mappings of the public
/// wrapper, driven through the real native library against the in-process
/// <see cref="TestHttpProvider"/> (#472). The request and response shapes
/// mirror the consumer-smoke fixtures, which are proven against the real
/// DLL. The authorize and end-session success branches need the system
/// browser to open, which the C ABI hardcodes; docs/coverage-report.md
/// records them as uncovered. The tests need <c>native_oidc.dll</c>: they
/// skip when it cannot be loaded locally, and the CI job requires them to run
/// (#432, <see cref="NativeLibraryProbe.RequireVariable"/>).
/// </summary>
public class NativeSuccessTests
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
    public async Task RefreshAsyncReturnsUpdatedStateAfterSuccessfulTokenResponse()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        await using var provider = new TestHttpProvider();
        var served = provider.ServeOnceAsync("/token", "application/json",
            """{"access_token":"wrapper-test-access-2","token_type":"Bearer","expires_in":3600,"refresh_token":"wrapper-test-refresh-2"}""");

        // The request shape of the .NET release consumer
        // (native/consumer-smoke/windows/dotnet/Program.cs): explicit
        // endpoints and a stored state whose refresh token the provider
        // rotates.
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
        var refreshed = await NativeOidcWindows
            .RefreshAsync(request, TestContext.Current.CancellationToken)
            .WaitAsync(TestTimeout, TestContext.Current.CancellationToken);
        var recorded = await served.WaitAsync(TestTimeout, TestContext.Current.CancellationToken);

        Assert.NotNull(recorded);
        Assert.Equal("POST", recorded.Method);
        Assert.Equal("/token", recorded.Target);
        Assert.Equal("refresh_token", recorded.Field("grant_type"));
        Assert.Equal("wrapper-test-refresh-1", recorded.Field("refresh_token"));
        Assert.Equal("wrapper-test-client", recorded.Field("client_id"));

        using var state = JsonDocument.Parse(refreshed);
        var tokenResponse = state.RootElement.GetProperty("token_response");
        Assert.Equal("wrapper-test-access-2", tokenResponse.GetProperty("access_token").GetString());
        Assert.Equal("wrapper-test-refresh-2", tokenResponse.GetProperty("refresh_token").GetString());
        Assert.True(
            state.RootElement.TryGetProperty("expires_at", out var expiresAt)
                && expiresAt.ValueKind == JsonValueKind.Number,
            "the refreshed state has no numeric expires_at");
    }

    [Fact]
    public async Task RevokeAsyncCompletesAgainstSuccessfulRevocationResponse()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        await using var provider = new TestHttpProvider();
        var served = provider.ServeOnceAsync("/revoke", "text/plain", "");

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
        await NativeOidcWindows
            .RevokeAsync(request, TestContext.Current.CancellationToken)
            .WaitAsync(TestTimeout, TestContext.Current.CancellationToken);
        var recorded = await served.WaitAsync(TestTimeout, TestContext.Current.CancellationToken);

        Assert.NotNull(recorded);
        Assert.Equal("POST", recorded.Method);
        Assert.Equal("/revoke", recorded.Target);
        Assert.Equal("wrapper-test-refresh-2", recorded.Field("token"));
        Assert.Equal("refresh_token", recorded.Field("token_type_hint"));
        Assert.Equal("wrapper-test-client", recorded.Field("client_id"));
    }

    [Fact]
    public void GetIdTokenClaimsReadsSavedStateIdToken()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        // A fake-signature JWT stands in for one the library validated
        // earlier: state saved without recorded claims takes them from its
        // stored ID Token, whose signature is not checked again (the release
        // consumer uses the same shape). The payload is
        // {"iss":"https://issuer.example","sub":"wrapper-test-user",
        // "aud":"wrapper-test-client","exp":2000,"iat":1000}.
        const string state =
            """{"token_response":{"access_token":"wrapper-test-access","token_type":"Bearer","id_token":"eyJhbGciOiJSUzI1NiJ9.eyJpc3MiOiJodHRwczovL2lzc3Vlci5leGFtcGxlIiwic3ViIjoid3JhcHBlci10ZXN0LXVzZXIiLCJhdWQiOiJ3cmFwcGVyLXRlc3QtY2xpZW50IiwiZXhwIjoyMDAwLCJpYXQiOjEwMDB9.c2ln"},"expires_at":null}""";
        var claims = NativeOidcWindows.GetIdTokenClaims(state);
        Assert.NotNull(claims);
        using var document = JsonDocument.Parse(claims);
        Assert.Equal("https://issuer.example", document.RootElement.GetProperty("iss").GetString());
        Assert.Equal("wrapper-test-user", document.RootElement.GetProperty("sub").GetString());
        Assert.Equal(2000, document.RootElement.GetProperty("exp").GetInt64());
        Assert.Equal(1000, document.RootElement.GetProperty("iat").GetInt64());
    }

    [Fact]
    public void GetIdTokenClaimsReturnsNullWithoutIdToken()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        // The refreshed state of the revocation fixture carries no ID Token,
        // so the native "null" value maps to C# null.
        const string state =
            """{"token_response":{"access_token":"wrapper-test-access","token_type":"Bearer"},"expires_at":null}""";
        Assert.Null(NativeOidcWindows.GetIdTokenClaims(state));
    }
}