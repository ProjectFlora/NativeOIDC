using System;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using ProjectFlora.NativeOidc;

// The NuGet consumer (#469): restores the NativeOIDC package from the feed
// scripts/check-nuget-consumer.ps1 points at, builds it for the build's
// runtime identifier, and exercises the wrapper so the packaged
// native_oidc.dll is loaded and run. The check script verifies the output's
// managed and native assets and their PE machines; this program proves the
// load works end to end. The flow is the release consumer's core
// (../dotnet/Program.cs), which the mock provider's default mode serves:
// one refresh and one revocation, then a stored session with the DPAPI example
// store (#491).
if (!OperatingSystem.IsWindows())
{
    throw new PlatformNotSupportedException("The NuGet consumer runs on Windows only.");
}
if (RuntimeInformation.ProcessArchitecture is not (Architecture.X64 or Architecture.Arm64))
{
    throw new InvalidOperationException("The NuGet consumer must run as x64 or Arm64.");
}
Console.WriteLine($"NuGet consumer process: {RuntimeInformation.ProcessArchitecture}; OS: {RuntimeInformation.OSArchitecture}");

if (args.Length != 1)
{
    Console.Error.WriteLine("usage: NativeOidcNuGetConsumer <mock provider base URL>");
    return 2;
}
var baseUrl = args[0];

var refreshRequest = new JsonObject
{
    ["authorization_endpoint"] = $"{baseUrl}/authorize",
    ["token_endpoint"] = $"{baseUrl}/token",
    ["client_id"] = "consumer",
    ["state"] = new JsonObject
    {
        ["token_response"] = new JsonObject
        {
            ["access_token"] = "old",
            ["token_type"] = "Bearer",
            ["refresh_token"] = "old-refresh",
        },
    },
}.ToJsonString();
var refreshed = await NativeOidcWindows.RefreshAsync(refreshRequest);
using (var state = JsonDocument.Parse(refreshed))
{
    var tokenResponse = state.RootElement.GetProperty("token_response");
    if (tokenResponse.GetProperty("access_token").GetString() != "new-access"
        || tokenResponse.GetProperty("refresh_token").GetString() != "new-refresh")
    {
        Console.Error.WriteLine($"Unexpected refreshed state: {refreshed}");
        return 1;
    }
}

// The refreshed state has no ID Token, so it has no ID Token claims.
if (NativeOidcWindows.GetIdTokenClaims(refreshed) is not null)
{
    Console.Error.WriteLine($"Unexpected ID Token claims in refreshed state: {refreshed}");
    return 1;
}

var revokeRequest = new JsonObject
{
    ["authorization_endpoint"] = $"{baseUrl}/authorize",
    ["token_endpoint"] = $"{baseUrl}/token",
    ["revocation_endpoint"] = $"{baseUrl}/revoke",
    ["client_id"] = "consumer",
    ["token"] = "new-refresh",
    ["token_type_hint"] = "refresh_token",
}.ToJsonString();
await NativeOidcWindows.RevokeAsync(revokeRequest);
await StoredSessionCheck.RunAsync(baseUrl);

return 0;