using System;
using System.Threading;
using System.Threading.Tasks;
using Xunit;

namespace ProjectFlora.NativeOidc.Tests;

/// <summary>
/// Error mapping, cancellation, and UTF-8 marshalling through the real
/// native library. Every request here fails before any browser, network, or
/// listener work, so the tests need no live broker: invalid JSON fails
/// parsing in the C ABI layer, the cancelled token is checked before the
/// browser opens, and the duplicate-parameter check precedes transport
/// creation. The tests need <c>native_oidc.dll</c>: they skip when it cannot
/// be loaded locally, and the CI job requires them to run
/// (#432, <see cref="NativeLibraryProbe.RequireVariable"/>).
/// </summary>
public class NativeErrorTests
{
    private const string SkipReason =
        "native_oidc.dll could not be loaded; build the library and place it "
        + "on PATH or next to the test assembly (native/windows/README.md).";

    private const string NotJson = "this is not JSON";

    /// <summary>
    /// The smallest request that parses: <c>client_id</c>,
    /// <c>redirect_uri</c>, and <c>scopes</c> are the only required fields.
    /// </summary>
    private const string ValidAuthorizationRequest =
        """
        {"client_id":"test-client","redirect_uri":"http://127.0.0.1/callback","scopes":["openid"]}
        """;

    /// <summary>
    /// Valid JSON with non-ASCII values and duplicate <c>additional_parameters</c>
    /// names, so validation fails on the duplicates before any transport work.
    /// </summary>
    private const string DuplicateNonAsciiParameterRequest =
        """
        {"client_id":"cliënt","redirect_uri":"http://127.0.0.1/callback","scopes":["openid"],"additional_parameters":[{"name":"pässé","value":"1"},{"name":"pässé","value":"2"}]}
        """;

    /// <summary>
    /// Valid JSON with non-ASCII values and two <c>additional_parameters</c>
    /// names that differ only in their final character (<c>pässé</c> vs
    /// <c>pässè</c>), so a lossy conversion that maps the non-ASCII
    /// characters onto the same replacement text collides the names.
    /// </summary>
    private const string DistinctNonAsciiParameterRequest =
        """
        {"client_id":"cliënt","redirect_uri":"http://127.0.0.1/callback","scopes":["openid"],"additional_parameters":[{"name":"pässé","value":"1"},{"name":"pässè","value":"2"}]}
        """;

    [Fact]
    public async Task AuthorizeMapsInvalidJsonToOperationFailure()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var error = await Assert.ThrowsAsync<InvalidOperationException>(
            () => NativeOidcWindows.AuthorizeAsync(NotJson, TestContext.Current.CancellationToken));
        Assert.False(string.IsNullOrWhiteSpace(error.Message));
    }

    [Fact]
    public async Task RefreshMapsInvalidJsonToOperationFailure()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var error = await Assert.ThrowsAsync<InvalidOperationException>(
            () => NativeOidcWindows.RefreshAsync(NotJson, TestContext.Current.CancellationToken));
        Assert.False(string.IsNullOrWhiteSpace(error.Message));
    }

    [Fact]
    public async Task EndSessionMapsInvalidJsonToOperationFailure()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var error = await Assert.ThrowsAsync<InvalidOperationException>(
            () => NativeOidcWindows.EndSessionAsync(NotJson, TestContext.Current.CancellationToken));
        Assert.False(string.IsNullOrWhiteSpace(error.Message));
    }

    [Fact]
    public async Task RevokeMapsInvalidJsonToOperationFailure()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var error = await Assert.ThrowsAsync<InvalidOperationException>(
            () => NativeOidcWindows.RevokeAsync(NotJson, TestContext.Current.CancellationToken));
        Assert.False(string.IsNullOrWhiteSpace(error.Message));
    }

    [Fact]
    public void IdTokenClaimsMapsInvalidStateToOperationFailure()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var error = Assert.Throws<InvalidOperationException>(
            () => NativeOidcWindows.GetIdTokenClaims(NotJson));
        Assert.False(string.IsNullOrWhiteSpace(error.Message));
    }

    [Fact]
    public async Task AuthorizeMapsCancelledTokenToOperationCanceled()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        using var cancellation = new CancellationTokenSource();
        await cancellation.CancelAsync();
        await Assert.ThrowsAsync<OperationCanceledException>(
            () => NativeOidcWindows.AuthorizeAsync(ValidAuthorizationRequest, cancellation.Token));
    }

    [Fact]
    public async Task AuthorizeMarshalsNonAsciiArgumentsBeforeFailingValidation()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        // The duplicate-parameter check runs before any transport or browser
        // work. Receiving its message — instead of the native
        // "input string must be valid UTF-8" error or a JSON parse failure —
        // proves the non-ASCII arguments survived the UTF-8 marshalling.
        var error = await Assert.ThrowsAsync<InvalidOperationException>(
            () => NativeOidcWindows.AuthorizeAsync(DuplicateNonAsciiParameterRequest, TestContext.Current.CancellationToken));
        Assert.Contains("parameter names must be unique", error.Message);
    }

    [Fact]
    public async Task AuthorizeKeepsNonAsciiParameterNamesDistinct()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        // The two names differ only in their final non-ASCII character, so a
        // lossy conversion that maps both onto the same replacement text
        // collides them and produces the duplicate-name error. With correct
        // marshalling the names stay distinct, the duplicate check passes,
        // and the request fails later at the missing issuer — deterministic,
        // and before any network, listener, or browser work.
        var error = await Assert.ThrowsAsync<InvalidOperationException>(
            () => NativeOidcWindows.AuthorizeAsync(DistinctNonAsciiParameterRequest, TestContext.Current.CancellationToken));
        Assert.Contains("issuer URL is invalid", error.Message);
    }
}