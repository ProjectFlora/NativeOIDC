// NativeOIDC Windows sample (C#): the authorization code + PKCE flow with
// the system browser and a loopback callback, against the published
// native-oidc-windows package.
//
// Usage: NativeOidcSample --client-id <id> [options]
//
//   --issuer <url>                Discover the provider's endpoints (real provider)
//   --authorize-endpoint <url>    Explicit endpoints (the local mock provider);
//   --token-endpoint <url>        both required together
//   --redirect-uri <uri>          Default: http://127.0.0.1/oauth/callback
//   --scopes <list>               Comma- or space-separated; default: openid profile
//   --timeout-seconds <n>         Default: 300; 0 waits without a timeout
//   --help                        Show this help
//
// It is a developer tool, not a reference for a production app: it does not
// persist tokens or authentication state, and it never prints the token
// values themselves. See the Windows .NET user guide
// (../../../docs/windows-dotnet-guide.md) for state persistence, refresh,
// and end-session.

using System;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading;
using System.Threading.Tasks;
using ProjectFlora.NativeOidc;

string? issuer = null;
string? authorizeEndpoint = null;
string? tokenEndpoint = null;
string? clientId = null;
var redirectUri = "http://127.0.0.1/oauth/callback";
var scopes = new[] { "openid", "profile" };
var timeoutSeconds = 300;

void Usage(int exitCode)
{
    const string text =
        "Usage: NativeOidcSample --client-id <id> [options]\n"
        + "\n"
        + "  --issuer <url>                Discover the provider's endpoints (real provider)\n"
        + "  --authorize-endpoint <url>    Explicit endpoints (the local mock provider);\n"
        + "  --token-endpoint <url>        both required together\n"
        + "  --redirect-uri <uri>           Default: http://127.0.0.1/oauth/callback\n"
        + "  --scopes <list>               Comma- or space-separated; default: openid profile\n"
        + "  --timeout-seconds <n>          Default: 300; 0 waits without a timeout\n"
        + "  --help                        Show this help\n";
    if (exitCode == 0)
    {
        Console.Out.Write(text);
    }
    else
    {
        Console.Error.Write(text);
    }
    Environment.Exit(exitCode);
}

// The value of the option whose name is being parsed; advances the index.
string Value(string name, ref int index)
{
    if (index + 1 >= args.Length)
    {
        Console.Error.WriteLine($"{name} requires a value");
        Usage(2);
    }
    return args[++index];
}

for (var index = 0; index < args.Length; index++)
{
    switch (args[index])
    {
        case "--help":
            Usage(0);
            break;
        case "--client-id":
            clientId = Value("--client-id", ref index);
            break;
        case "--issuer":
            issuer = Value("--issuer", ref index);
            break;
        case "--authorize-endpoint":
            authorizeEndpoint = Value("--authorize-endpoint", ref index);
            break;
        case "--token-endpoint":
            tokenEndpoint = Value("--token-endpoint", ref index);
            break;
        case "--redirect-uri":
            redirectUri = Value("--redirect-uri", ref index);
            break;
        case "--scopes":
            scopes = Value("--scopes", ref index)
                .Split(new[] { ',', ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
            break;
        case "--timeout-seconds":
            // CancellationTokenSource.CancelAfter accepts a delay of up to
            // uint.MaxValue milliseconds (4294967 seconds); beyond that it
            // throws ArgumentOutOfRangeException before authorization starts.
            // Reject the overflow here, with the other usage errors.
            if (!int.TryParse(Value("--timeout-seconds", ref index), out var seconds) ||
                seconds < 0 ||
                seconds > uint.MaxValue / 1000)
            {
                Console.Error.WriteLine($"--timeout-seconds needs a number from 0 to {uint.MaxValue / 1000}");
                Usage(2);
            }
            timeoutSeconds = seconds;
            break;
        default:
            Console.Error.WriteLine($"unknown argument: {args[index]}");
            Usage(2);
            break;
    }
}

if (string.IsNullOrEmpty(clientId))
{
    Console.Error.WriteLine("--client-id is required");
    Usage(2);
}
var hasIssuer = !string.IsNullOrEmpty(issuer);
var hasEndpoints =
    !string.IsNullOrEmpty(authorizeEndpoint) || !string.IsNullOrEmpty(tokenEndpoint);
if (hasEndpoints && (string.IsNullOrEmpty(authorizeEndpoint) || string.IsNullOrEmpty(tokenEndpoint)))
{
    Console.Error.WriteLine("--authorize-endpoint and --token-endpoint are required together");
    Usage(2);
}
if (hasIssuer && hasEndpoints)
{
    Console.Error.WriteLine("use either --issuer (discovery) or explicit endpoints, not both");
    Usage(2);
}
if (scopes.Length == 0)
{
    Console.Error.WriteLine("--scopes must not be empty");
    Usage(2);
}

// The authorize request: discovery from the issuer, or explicit endpoints.
// With explicit endpoints, an issuer without jwks_uri is rejected when ID
// Tokens are validated; the sample leaves the issuer empty in explicit mode.
var request = new JsonObject();
if (hasIssuer)
{
    request["issuer"] = issuer;
}
if (hasEndpoints)
{
    request["authorization_endpoint"] = authorizeEndpoint;
    request["token_endpoint"] = tokenEndpoint;
}
request["client_id"] = clientId;
request["redirect_uri"] = redirectUri;
var scopesArray = new JsonArray();
foreach (var scope in scopes)
{
    scopesArray.Add(JsonValue.Create(scope));
}
request["scopes"] = scopesArray;
request["additional_parameters"] = new JsonArray();
request["additional_token_parameters"] = new JsonArray();

// The authorize call waits for the browser callback without a timeout of its
// own, so the host always applies one: a timeout and Ctrl+C both cancel it.
using var cancellation = new CancellationTokenSource();
Console.CancelKeyPress += (_, eventArgs) =>
{
    // Stop the wait for the browser callback. The browser window stays open;
    // cancellation cannot close it.
    eventArgs.Cancel = true;
    cancellation.Cancel();
};
if (timeoutSeconds > 0)
{
    cancellation.CancelAfter(TimeSpan.FromSeconds(timeoutSeconds));
}

try
{
    var stateJson = await NativeOidcWindows.AuthorizeAsync(
        request.ToJsonString(), cancellation.Token);
    PrintState(stateJson);
    return 0;
}
catch (OperationCanceledException)
{
    Console.Error.WriteLine("Sign-in was cancelled or timed out.");
    Console.Error.WriteLine("Cancellation stops the wait; it cannot close the browser window.");
    return 1;
}
catch (InvalidOperationException error)
{
    Console.Error.WriteLine($"Sign-in failed: {error.Message}");
    Console.Error.WriteLine(
        "Check the provider configuration and the redirect URI registered for the client.");
    return 1;
}

// Prints the authentication-state JSON's shape: the token response's field
// names, with the token values themselves never printed. The state is the
// SDK's format: token_response holds the tokens, expires_at is the absolute
// access-token expiry in Unix seconds. See the ABI reference
// (docs/windows-api.md#request-and-response-fields).
void PrintState(string stateJson)
{
    // Covers the deepest state and claims JSON the library returns, as the
    // .NET user guide's "Requests for each operation" section describes.
    var state =
        JsonNode.Parse(stateJson, documentOptions: new JsonDocumentOptions { MaxDepth = 128 })!;
    Console.WriteLine("Signed in.");
    if (state["token_response"] is JsonObject token)
    {
        foreach (var name in new[] { "token_type", "expires_in", "scope" })
        {
            Console.WriteLine($"  {name}: {token[name]?.ToString() ?? "(none)"}");
        }
        foreach (var name in new[] { "access_token", "refresh_token", "id_token" })
        {
            Console.WriteLine($"  {name}: {(token[name] is null ? "(none)" : "(present, not shown)")}");
        }
    }
    if (state["expires_at"] is { } expiresAt)
    {
        Console.WriteLine($"  expires_at: {expiresAt}");
    }
    Console.WriteLine("The sample keeps no state: run it again to sign in again.");
}