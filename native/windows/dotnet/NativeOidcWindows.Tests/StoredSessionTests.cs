using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Xunit;

namespace ProjectFlora.NativeOidc.Tests;

/// <summary>
/// Sessions with a host-supplied store, through the real native library
/// (#491). The cases follow the tests of the Rust core
/// (src/store/session/tests.rs), which owns the ordering rules. The tests need
/// <c>native_oidc.dll</c>: they skip when it cannot be loaded locally, and the
/// CI job requires them to run
/// (#432, <see cref="NativeLibraryProbe.RequireVariable"/>).
/// </summary>
public class StoredSessionTests
{
    private const string SkipReason =
        "native_oidc.dll could not be loaded; build the library and place it "
        + "on PATH or next to the test assembly (native/windows/README.md).";

    private const string Key = "acçount-あ";

    private const string InitialState =
        """
        {"token_response":{"access_token":"access-0","token_type":"Bearer","refresh_token":"refresh-0","additional_parameters":{"note":"é あ 🔑"}}}
        """;

    /// <summary>
    /// Bounds every await so a regression fails the test instead of hanging
    /// the CI job.
    /// </summary>
    private static readonly TimeSpan TestTimeout = TimeSpan.FromSeconds(30);

    public static TheoryData<Exception, StateStoreError> StoreFailures => new()
    {
        { new StateStoreException(StateStoreError.Unavailable), StateStoreError.Unavailable },
        { new StateStoreException(StateStoreError.AccessDenied), StateStoreError.AccessDenied },
        { new StateStoreException(StateStoreError.ValueTooLarge), StateStoreError.ValueTooLarge },
        { new StateStoreException(StateStoreError.Other), StateStoreError.Other },
        { new StateStoreException((StateStoreError)99), StateStoreError.Other },
        { new UnauthorizedAccessException("secret-token"), StateStoreError.Other },
        { new OperationCanceledException("secret-token"), StateStoreError.Other },
    };

    [Fact]
    public async Task SavesRestoresRefreshesAndSignsOut()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        Assert.Null(await Within(StoredSession.RestoreAsync(store, Key)));

        using (var created = StoredSession.Create(store, Key, InitialState))
        {
            Assert.True(created.HasUnsavedChanges);
            Assert.Empty(store.Entries);
            await Within(created.SaveAsync());
            Assert.False(created.HasUnsavedChanges);
        }

        using var session = await Within(StoredSession.RestoreAsync(store, Key));
        Assert.NotNull(session);
        Assert.Equal(
            "é あ 🔑",
            TokenResponse(session.GetState())
                .GetProperty("additional_parameters").GetProperty("note").GetString());

        await using var provider = new TestHttpProvider();
        var served = ServeRefresh(provider);
        await Within(Refresh(session, RefreshRequest(provider)));
        Assert.Equal("refresh-0", (await Within(served))!.Field("refresh_token"));
        Assert.Equal("refresh-1", RefreshToken(session.GetState()));
        Assert.Equal("refresh-1", RefreshToken(store.Entries[Key]));
        Assert.False(session.HasUnsavedChanges);

        await Within(session.SignOutAsync());
        await Within(session.SignOutAsync());
        Assert.Empty(store.Entries);
        Assert.Equal(["load", "save", "load", "save", "delete"], store.Calls);
        await AssertSignedOut(session, RefreshRequest(provider));
    }

    [Theory]
    [MemberData(nameof(StoreFailures), DisableDiscoveryEnumeration = true)]
    public async Task StoreExceptionsBecomeStoreErrors(Exception thrown, StateStoreError expected)
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        using var session = StoredSession.Create(store, Key, InitialState);

        store.FailNext(thrown);
        AssertStoreFailure(expected, await Fails(session.SaveAsync()));
        Assert.True(session.HasUnsavedChanges);

        store.FailNext(thrown);
        AssertStoreFailure(expected, await Fails(StoredSession.RestoreAsync(store, Key)));

        // The session stays signed out, and the delete can be retried.
        await Within(session.SaveAsync());
        store.FailNext(thrown);
        AssertStoreFailure(expected, await Fails(session.SignOutAsync()));
        Assert.Single(store.Entries);
        Assert.Equal(
            StoredSessionFailure.SignedOut,
            Assert.Throws<StoredSessionException>(session.GetState).Failure);
        await Within(session.SignOutAsync());
        Assert.Empty(store.Entries);
    }

    [Fact]
    public async Task SynchronousStoreExceptionBecomesStoreError()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore { ThrowSynchronously = true };
        store.FailNext(new InvalidOperationException("secret-token"));
        AssertStoreFailure(
            StateStoreError.Other, await Fails(StoredSession.RestoreAsync(store, Key)));
    }

    [Fact]
    public async Task SaveFailureAfterRefreshKeepsTheTokensAndCanBeRetried()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        using var session = StoredSession.Create(store, Key, InitialState);
        await Within(session.SaveAsync());

        await using var provider = new TestHttpProvider();
        var served = ServeRefresh(provider);
        store.FailNext(new StateStoreException(StateStoreError.ValueTooLarge));
        var error = await Fails(Refresh(session, RefreshRequest(provider)));
        await Within(served);
        Assert.Equal(StoredSessionFailure.RefreshedButNotSaved, error.Failure);
        Assert.Equal(StateStoreError.ValueTooLarge, error.StoreError);
        Assert.True(session.HasUnsavedChanges);
        Assert.Equal("refresh-1", RefreshToken(session.GetState()));
        Assert.Equal("refresh-0", RefreshToken(store.Entries[Key]));

        // No second token request: the provider serves only one.
        await Within(session.SaveAsync());
        Assert.False(session.HasUnsavedChanges);
        Assert.Equal("refresh-1", RefreshToken(store.Entries[Key]));
    }

    [Fact]
    public async Task RejectedRefreshChangesNothing()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        using var session = StoredSession.Create(store, Key, InitialState);
        await using var provider = new TestHttpProvider();

        // The provider answers another path with 400.
        var served = provider.ServeOnceAsync("/other", "application/json", "{}");
        var error = await Fails(Refresh(session, RefreshRequest(provider)));
        await Within(served);
        Assert.Equal(StoredSessionFailure.Auth, error.Failure);
        Assert.Null(error.StoreError);
        Assert.Equal("refresh-0", RefreshToken(session.GetState()));
        Assert.Empty(store.Calls);

        foreach (var request in new[] { "not json", """{"client_id":"c","state":{}}""" })
        {
            Assert.Equal(
                StoredSessionFailure.Auth, (await Fails(Refresh(session, request))).Failure);
        }
    }

    [Fact]
    public async Task CancelledRefreshKeepsTheState()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        using var session = StoredSession.Create(store, Key, InitialState);
        await using var provider = new TestHttpProvider();
        using var requestRead = new SemaphoreSlim(0, 1);
        using var cancellation = new CancellationTokenSource();
        var stalled = provider.StallOnceAsync("/token", requestRead);
        var refresh = session.RefreshAsync(RefreshRequest(provider), cancellation.Token);
        Assert.True(await requestRead.WaitAsync(TestTimeout, TestContext.Current.CancellationToken));
        cancellation.Cancel();
        await Assert.ThrowsAsync<OperationCanceledException>(() => Within(refresh));
        await Within(stalled);
        Assert.Equal("refresh-0", RefreshToken(session.GetState()));
        Assert.Empty(store.Calls);
    }

    [Fact]
    public async Task CancellingDuringTheSaveStillSavesTheRotatedTokens()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        using var session = StoredSession.Create(store, Key, InitialState);
        await using var provider = new TestHttpProvider();
        using var cancellation = new CancellationTokenSource();
        var served = ServeRefresh(provider);
        var saving = store.HoldNextSave();
        var refresh = session.RefreshAsync(RefreshRequest(provider), cancellation.Token);
        await Within(saving.Started.Task);
        cancellation.Cancel();
        saving.Release.SetResult();
        await Within(refresh);
        await Within(served);
        Assert.Equal("refresh-1", RefreshToken(store.Entries[Key]));
    }

    [Fact]
    public async Task SignOutInterruptsARefresh()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        using var session = StoredSession.Create(store, Key, InitialState);
        await Within(session.SaveAsync());
        await using var provider = new TestHttpProvider();
        using var requestRead = new SemaphoreSlim(0, 1);
        var stalled = provider.StallOnceAsync("/token", requestRead);
        var refresh = Refresh(session, RefreshRequest(provider));
        Assert.True(await requestRead.WaitAsync(TestTimeout, TestContext.Current.CancellationToken));
        await Within(session.SignOutAsync());
        Assert.Equal(StoredSessionFailure.SignedOut, (await Fails(refresh)).Failure);
        await Within(stalled);
        Assert.Empty(store.Entries);
    }

    [Fact]
    public async Task SignOutDeletesAfterASaveThatHasStarted()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        using var session = StoredSession.Create(store, Key, InitialState);
        var saving = store.HoldNextSave();
        var save = session.SaveAsync();
        await Within(saving.Started.Task);
        var signOut = session.SignOutAsync();
        // The session is signed out at once, while the save is still held.
        Assert.True(SpinWait.SpinUntil(() => !session.HasUnsavedChanges, TestTimeout));
        Assert.Throws<StoredSessionException>(session.GetState);
        Assert.False(signOut.IsCompleted);
        saving.Release.SetResult();
        await Within(signOut);
        Assert.Equal(StoredSessionFailure.SignedOut, (await Fails(save)).Failure);
        Assert.Equal(["save", "delete"], store.Calls);
        Assert.Empty(store.Entries);
    }

    [Fact]
    public async Task InvalidStoredStateIsReportedAndKept()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        store.Entries[Key] = "secret-token";
        var error = await Fails(StoredSession.RestoreAsync(store, Key));
        Assert.Equal(StoredSessionFailure.InvalidStoredState, error.Failure);
        Assert.DoesNotContain("secret-token", error.ToString());
        Assert.Single(store.Entries);
    }

    [Fact]
    public void CreateRejectsInvalidInput()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        var state = Assert.Throws<StoredSessionException>(
            () => StoredSession.Create(store, Key, "secret-token"));
        Assert.Equal(StoredSessionFailure.Auth, state.Failure);
        Assert.DoesNotContain("secret-token", state.ToString());
        Assert.Equal(
            StoredSessionFailure.Auth,
            Assert.Throws<StoredSessionException>(
                () => StoredSession.Create(store, "", InitialState)).Failure);
    }

    [Fact]
    public async Task DisposedSessionRejectsOperations()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        var session = StoredSession.Create(store, Key, InitialState);
        // A save that is running when the session is disposed completes.
        var saving = store.HoldNextSave();
        var save = session.SaveAsync();
        await Within(saving.Started.Task);
        session.Dispose();
        saving.Release.SetResult();
        await Within(save);
        Assert.Single(store.Entries);

        session.Dispose();
        Assert.Throws<ObjectDisposedException>(session.GetState);
        await Assert.ThrowsAsync<ObjectDisposedException>(() => Within(session.SaveAsync()));
    }

    [Fact]
    public async Task CallbacksSurviveGarbageCollection()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        using var session = StoredSession.Create(new TestStore(), Key, InitialState);
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();
        await Within(session.SaveAsync());
        Assert.False(session.HasUnsavedChanges);
    }

    [Fact]
    public async Task ConformanceChecksAcceptAGoodStoreAndNameAFailedCheck()
    {
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        await Within(NativeOidcWindows.CheckStateStoreConformanceAsync(store, "test"));
        Assert.Empty(store.Entries);

        store.FailNext(new StateStoreException(StateStoreError.AccessDenied));
        var failed = await Assert.ThrowsAsync<InvalidOperationException>(
            () => Within(NativeOidcWindows.CheckStateStoreConformanceAsync(store, "test")));
        Assert.Contains("deleting a missing entry succeeds", failed.Message);
        Assert.Contains("denied", failed.Message);

        var broken = new TestStore { IgnoresDelete = true };
        await Assert.ThrowsAsync<InvalidOperationException>(
            () => Within(NativeOidcWindows.CheckStateStoreConformanceAsync(broken, "test")));
    }

    /// <summary>These checks run before any native call.</summary>
    [Fact]
    public async Task NullArgumentsAreRejected()
    {
        var store = new TestStore();
        Assert.Throws<ArgumentNullException>(
            "store", () => StoredSession.Create(null!, Key, InitialState));
        Assert.Throws<ArgumentNullException>(
            "key", () => StoredSession.Create(store, null!, InitialState));
        Assert.Throws<ArgumentNullException>(
            "stateJson", () => StoredSession.Create(store, Key, null!));
        await Assert.ThrowsAsync<ArgumentNullException>(
            "store", () => StoredSession.RestoreAsync(null!, Key));
        await Assert.ThrowsAsync<ArgumentNullException>(
            "key", () => StoredSession.RestoreAsync(store, null!));
        await Assert.ThrowsAsync<ArgumentNullException>(
            "store", () => NativeOidcWindows.CheckStateStoreConformanceAsync(null!, "test"));
        await Assert.ThrowsAsync<ArgumentNullException>(
            "keyPrefix", () => NativeOidcWindows.CheckStateStoreConformanceAsync(store, null!));

        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        using var session = StoredSession.Create(store, Key, InitialState);
        await Assert.ThrowsAsync<ArgumentNullException>(
            "requestJson", () => Refresh(session, null!));
    }

    /// <summary>
    /// A C string ends at a NUL, and marshalling replaces unpaired surrogates,
    /// so such text would reach the store as another key.
    /// </summary>
    [Theory]
    [InlineData(0x0000)]
    [InlineData(0xD800)]
    public async Task TextThatACStringCannotCarryIsRejected(int code)
    {
        // A number, because an attribute cannot hold an unpaired surrogate.
        var invalid = ((char)code).ToString();
        var store = new TestStore();
        foreach (var key in new[] { Key + invalid, Key + invalid + "other", invalid })
        {
            Assert.Throws<ArgumentException>(
                "key", () => StoredSession.Create(store, key, InitialState));
            await Assert.ThrowsAsync<ArgumentException>(
                "key", () => StoredSession.RestoreAsync(store, key));
            await Assert.ThrowsAsync<ArgumentException>(
                "keyPrefix", () => NativeOidcWindows.CheckStateStoreConformanceAsync(store, key));
        }
        var state = Assert.Throws<ArgumentException>(
            "stateJson",
            () => StoredSession.Create(store, Key, InitialState + invalid + "secret-token"));
        Assert.DoesNotContain("secret-token", state.ToString());
        Assert.Empty(store.Calls);

        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        using var session = StoredSession.Create(store, Key, InitialState);
        await Assert.ThrowsAsync<ArgumentException>(
            "requestJson", () => Refresh(session, "{}" + invalid));
    }

    /// <summary>
    /// The part before the invalid text is valid state, which must not be
    /// restored.
    /// </summary>
    [Theory]
    [InlineData(0x0000)]
    [InlineData(0xD800)]
    public async Task LoadedValueThatACStringCannotCarryIsAStoreError(int code)
    {
        var invalid = ((char)code).ToString();
        NativeLibraryProbe.SkipUnlessAvailable(SkipReason);
        var store = new TestStore();
        var stored = InitialState + invalid + "secret-token";
        store.Entries[Key] = stored;
        AssertStoreFailure(
            StateStoreError.Other, await Fails(StoredSession.RestoreAsync(store, Key)));
        Assert.Equal(stored, store.Entries[Key]);
    }

    private static async Task AssertSignedOut(StoredSession session, string request)
    {
        Assert.Equal(StoredSessionFailure.SignedOut, (await Fails(session.SaveAsync())).Failure);
        Assert.Equal(
            StoredSessionFailure.SignedOut, (await Fails(Refresh(session, request))).Failure);
        Assert.False(session.HasUnsavedChanges);
    }

    private static void AssertStoreFailure(StateStoreError expected, StoredSessionException error)
    {
        Assert.Equal(StoredSessionFailure.Store, error.Failure);
        Assert.Equal(expected, error.StoreError);
        // Neither the message of the store's exception nor the exception.
        Assert.DoesNotContain("secret-token", error.ToString());
        Assert.Null(error.InnerException);
    }

    private static Task<StoredSessionException> Fails(Task operation) =>
        Assert.ThrowsAsync<StoredSessionException>(() => Within(operation));

    private static Task Refresh(StoredSession session, string request) =>
        session.RefreshAsync(request, TestContext.Current.CancellationToken);

    private static Task Within(Task task) =>
        task.WaitAsync(TestTimeout, TestContext.Current.CancellationToken);

    private static Task<T> Within<T>(Task<T> task) =>
        task.WaitAsync(TestTimeout, TestContext.Current.CancellationToken);

    private static Task<TestHttpProvider.RecordedRequest?> ServeRefresh(TestHttpProvider provider) =>
        provider.ServeOnceAsync(
            "/token",
            "application/json",
            """{"access_token":"access-1","token_type":"Bearer","refresh_token":"refresh-1"}""");

    private static string RefreshRequest(TestHttpProvider provider) =>
        $$"""
        {
          "authorization_endpoint": "{{provider.BaseUrl}}/authorize",
          "token_endpoint": "{{provider.BaseUrl}}/token",
          "client_id": "wrapper-test-client"
        }
        """;

    private static JsonElement TokenResponse(string stateJson)
    {
        using var state = JsonDocument.Parse(stateJson);
        return state.RootElement.GetProperty("token_response").Clone();
    }

    private static string? RefreshToken(string stateJson) =>
        TokenResponse(stateJson).GetProperty("refresh_token").GetString();

    private sealed record HeldSave(TaskCompletionSource Started, TaskCompletionSource Release);

    /// <summary>
    /// Keeps entries in memory, records the calls, and fails or holds a call
    /// on request. Every method completes asynchronously.
    /// </summary>
    private sealed class TestStore : IAuthenticationStateStore
    {
        private readonly ConcurrentQueue<string> _calls = new();
        private Exception? _nextFailure;
        private HeldSave? _heldSave;

        public ConcurrentDictionary<string, string> Entries { get; } = new();

        public IEnumerable<string> Calls => _calls;

        public bool ThrowSynchronously { get; init; }

        public bool IgnoresDelete { get; init; }

        public void FailNext(Exception error) => _nextFailure = error;

        public HeldSave HoldNextSave() => _heldSave = new HeldSave(
            new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously),
            new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously));

        public Task<string?> LoadAsync(string key)
        {
            if (ThrowSynchronously)
            {
                throw _nextFailure!;
            }
            return Load();

            async Task<string?> Load()
            {
                await StartAsync("load");
                return Entries.TryGetValue(key, out var value) ? value : null;
            }
        }

        public async Task SaveAsync(string key, string serializedState)
        {
            await StartAsync("save");
            if (Interlocked.Exchange(ref _heldSave, null) is { } held)
            {
                held.Started.SetResult();
                await held.Release.Task;
            }
            Entries[key] = serializedState;
        }

        public async Task DeleteAsync(string key)
        {
            await StartAsync("delete");
            if (!IgnoresDelete)
            {
                Entries.TryRemove(key, out _);
            }
        }

        private async Task StartAsync(string call)
        {
            await Task.Yield();
            if (Interlocked.Exchange(ref _nextFailure, null) is { } error)
            {
                throw error;
            }
            _calls.Enqueue(call);
        }
    }
}
