using System;
using System.Threading.Tasks;
using Xunit;

namespace ProjectFlora.NativeOidc.Tests;

/// <summary>
/// Argument validation of the public wrapper surface. Every method here
/// throws before any native call, so these tests run without
/// <c>native_oidc.dll</c> on any operating system (#432).
/// </summary>
public class WrapperArgumentTests
{
    [Fact]
    public async Task AuthorizeAsyncRejectsNullRequest()
    {
        var error = await Assert.ThrowsAsync<ArgumentNullException>(
            () => NativeOidcWindows.AuthorizeAsync(null!, TestContext.Current.CancellationToken));
        Assert.Equal("requestJson", error.ParamName);
    }

    [Fact]
    public async Task RefreshAsyncRejectsNullRequest()
    {
        var error = await Assert.ThrowsAsync<ArgumentNullException>(
            () => NativeOidcWindows.RefreshAsync(null!, TestContext.Current.CancellationToken));
        Assert.Equal("requestJson", error.ParamName);
    }

    [Fact]
    public async Task EndSessionAsyncRejectsNullRequest()
    {
        var error = await Assert.ThrowsAsync<ArgumentNullException>(
            () => NativeOidcWindows.EndSessionAsync(null!, TestContext.Current.CancellationToken));
        Assert.Equal("requestJson", error.ParamName);
    }

    [Fact]
    public async Task RevokeAsyncRejectsNullRequest()
    {
        var error = await Assert.ThrowsAsync<ArgumentNullException>(
            () => NativeOidcWindows.RevokeAsync(null!, TestContext.Current.CancellationToken));
        Assert.Equal("requestJson", error.ParamName);
    }

    [Fact]
    public void GetIdTokenClaimsRejectsNullState()
    {
        var error = Assert.Throws<ArgumentNullException>(
            () => NativeOidcWindows.GetIdTokenClaims(null!));
        Assert.Equal("stateJson", error.ParamName);
    }
}