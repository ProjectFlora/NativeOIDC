using System;
using System.IO;
using System.Runtime.Versioning;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading.Tasks;
using ProjectFlora.NativeOidc;

// Runs a stored session with the DPAPI example store against the mock
// provider (#491): save, restore, refresh, a failed save after a refresh,
// the retry, a failed sign-out delete and its retry, and local sign-out. The
// NuGet consumer and the release consumer (../dotnet) share it. The two
// refreshes must match the stored-session steps of
// ../mock-provider/Program.cs.
[SupportedOSPlatform("windows")]
internal static class StoredSessionCheck
{
    private const string Key = "https://issuer.example consumer";

    public static async Task RunAsync(string baseUrl)
    {
        var directory = Path.Combine(
            Path.GetTempPath(), "native-oidc-store-" + Guid.NewGuid().ToString("N"));
        try
        {
            await RunAsync(baseUrl, directory);
        }
        finally
        {
            if (Directory.Exists(directory))
            {
                Directory.Delete(directory, recursive: true);
            }
        }
        Console.WriteLine("Stored session with the DPAPI example store: passed");
    }

    private static async Task RunAsync(string baseUrl, string directory)
    {
        var store = new DpapiStateStore(directory);
        await NativeOidcWindows.CheckStateStoreConformanceAsync(store, "consumer-check");
        Require(await StoredSession.RestoreAsync(store, Key) is null, "a missing entry restores as null");

        var signedIn = new JsonObject
        {
            ["token_response"] = new JsonObject
            {
                ["access_token"] = "session-access-1",
                ["token_type"] = "Bearer",
                ["refresh_token"] = "session-refresh-1",
            },
        }.ToJsonString();
        using (var created = StoredSession.Create(store, Key, signedIn))
        {
            await created.SaveAsync();
        }
        var file = store.FileFor(Key);
        Require(
            !Encoding.UTF8.GetString(File.ReadAllBytes(file)).Contains("session-refresh-1"),
            "the file does not contain the token in plain text");

        // A new store instance reads what the previous one saved.
        using var session = await StoredSession.RestoreAsync(new DpapiStateStore(directory), Key)
            ?? throw new InvalidOperationException("The saved state was not restored.");
        var request = new JsonObject
        {
            ["authorization_endpoint"] = $"{baseUrl}/authorize",
            ["token_endpoint"] = $"{baseUrl}/token",
            ["client_id"] = "consumer",
        }.ToJsonString();
        await session.RefreshAsync(request);
        Require(await SavedRefreshTokenAsync(directory) == "session-refresh-2", "a refresh saves the new state");

        // An open handle keeps the file from being replaced.
        using (new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            try
            {
                await session.RefreshAsync(request);
                throw new InvalidOperationException("The refresh reported no failed save.");
            }
            catch (StoredSessionException error)
                when (error.Failure == StoredSessionFailure.RefreshedButNotSaved)
            {
                Require(error.StoreError is not null, "the store error is reported");
            }
        }
        Require(session.HasUnsavedChanges, "the session reports unsaved changes");
        Require(RefreshToken(session.GetState()) == "session-refresh-3", "the session keeps the new tokens");
        Require(await SavedRefreshTokenAsync(directory) == "session-refresh-2", "a failed save keeps the entry");
        await session.SaveAsync();
        Require(await SavedRefreshTokenAsync(directory) == "session-refresh-3", "the save can be retried");

        // A failed delete leaves the entry in place: an open handle keeps
        // the file from being deleted, so the first sign-out fails. The
        // session stays signed out, and the delete can be retried.
        using (new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            try
            {
                await session.SignOutAsync();
                throw new InvalidOperationException("The sign-out reported no failed delete.");
            }
            catch (StoredSessionException error)
                when (error.Failure == StoredSessionFailure.Store)
            {
                Require(error.StoreError is not null, "the store error is reported");
            }
        }
        Require(File.Exists(file), "the failed delete keeps the entry");

        // The retry deletes the entry: the sign-out finished here.
        await session.SignOutAsync();
        Require(!File.Exists(file), "the sign-out retry deletes the entry");
        Require(await StoredSession.RestoreAsync(store, Key) is null, "a signed-out session is not restored");
    }

    private static async Task<string?> SavedRefreshTokenAsync(string directory)
    {
        using var saved = await StoredSession.RestoreAsync(new DpapiStateStore(directory), Key);
        return saved is null ? null : RefreshToken(saved.GetState());
    }

    private static string? RefreshToken(string stateJson)
    {
        using var state = JsonDocument.Parse(stateJson);
        return state.RootElement.GetProperty("token_response").GetProperty("refresh_token").GetString();
    }

    private static void Require(bool condition, string description)
    {
        if (!condition)
        {
            throw new InvalidOperationException($"Stored session check failed: {description}.");
        }
    }
}
