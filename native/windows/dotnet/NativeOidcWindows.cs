#nullable enable
using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

namespace ProjectFlora.NativeOidc;

/// <summary>
/// Runs Windows browser authorization, token refresh, end-session, and token
/// revocation, and reads ID Token claims, through the native Rust library.
/// </summary>
public static class NativeOidcWindows
{
    /// <summary>
    /// Runs authorization on a worker thread and returns serialized authentication state.
    /// The returned JSON contains sensitive tokens and must be stored securely.
    /// </summary>
    public static Task<string> AuthorizeAsync(
        string requestJson,
        CancellationToken cancellationToken = default)
    {
        if (requestJson is null)
        {
            throw new ArgumentNullException(nameof(requestJson));
        }

        return Task.Run(() =>
        {
            var cancellationPointer = NativeMethods.CreateCancellation();
            if (cancellationPointer == IntPtr.Zero)
            {
                throw new InvalidOperationException("The native cancellation handle could not be created.");
            }
            using var cancellation = new NativeMethods.CancellationHandle(cancellationPointer);
            using var registration = cancellationToken.Register(
                () => NativeMethods.Cancel(cancellation));
            var resultPointer = NativeMethods.Authorize(requestJson, cancellation);
            if (resultPointer == IntPtr.Zero)
            {
                throw new InvalidOperationException("The native authorization call returned no result.");
            }
            using var result = new NativeMethods.ResultHandle(resultPointer);

            var valuePointer = NativeMethods.ResultValue(result);
            var value = Marshal.PtrToStringUTF8(valuePointer)
                ?? throw new InvalidOperationException("The native authorization result is empty.");
            return NativeMethods.ResultStatus(result) switch
            {
                0 => value,
                2 => throw new OperationCanceledException(cancellationToken),
                _ => throw new InvalidOperationException(value),
            };
        }, CancellationToken.None);
    }

    /// <summary>
    /// Refreshes tokens on a worker thread and returns the updated
    /// serialized authentication state. The returned JSON contains sensitive
    /// tokens and must be stored securely.
    /// </summary>
    public static Task<string> RefreshAsync(
        string requestJson,
        CancellationToken cancellationToken = default)
    {
        if (requestJson is null)
        {
            throw new ArgumentNullException(nameof(requestJson));
        }

        return Task.Run(() =>
        {
            var cancellationPointer = NativeMethods.CreateCancellation();
            if (cancellationPointer == IntPtr.Zero)
            {
                throw new InvalidOperationException("The native cancellation handle could not be created.");
            }
            using var cancellation = new NativeMethods.CancellationHandle(cancellationPointer);
            using var registration = cancellationToken.Register(
                () => NativeMethods.Cancel(cancellation));
            var resultPointer = NativeMethods.Refresh(requestJson, cancellation);
            if (resultPointer == IntPtr.Zero)
            {
                throw new InvalidOperationException("The native refresh call returned no result.");
            }
            using var result = new NativeMethods.ResultHandle(resultPointer);

            var valuePointer = NativeMethods.ResultValue(result);
            var value = Marshal.PtrToStringUTF8(valuePointer)
                ?? throw new InvalidOperationException("The native refresh result is empty.");
            return NativeMethods.ResultStatus(result) switch
            {
                0 => value,
                2 => throw new OperationCanceledException(cancellationToken),
                _ => throw new InvalidOperationException(value),
            };
        }, CancellationToken.None);
    }

    /// <summary>
    /// Runs OIDC end-session (RP-initiated logout) on a worker thread.
    /// With a post-logout redirect URI, the returned JSON is the validated
    /// logout response; without one, the system browser is opened and the
    /// returned string is empty.
    /// </summary>
    public static Task<string> EndSessionAsync(
        string requestJson,
        CancellationToken cancellationToken = default)
    {
        if (requestJson is null)
        {
            throw new ArgumentNullException(nameof(requestJson));
        }

        return Task.Run(() =>
        {
            var cancellationPointer = NativeMethods.CreateCancellation();
            if (cancellationPointer == IntPtr.Zero)
            {
                throw new InvalidOperationException("The native cancellation handle could not be created.");
            }
            using var cancellation = new NativeMethods.CancellationHandle(cancellationPointer);
            using var registration = cancellationToken.Register(
                () => NativeMethods.Cancel(cancellation));
            var resultPointer = NativeMethods.EndSession(requestJson, cancellation);
            if (resultPointer == IntPtr.Zero)
            {
                throw new InvalidOperationException("The native end-session call returned no result.");
            }
            using var result = new NativeMethods.ResultHandle(resultPointer);

            var valuePointer = NativeMethods.ResultValue(result);
            var value = Marshal.PtrToStringUTF8(valuePointer)
                ?? throw new InvalidOperationException("The native end-session result is empty.");
            return NativeMethods.ResultStatus(result) switch
            {
                0 => value,
                2 => throw new OperationCanceledException(cancellationToken),
                _ => throw new InvalidOperationException(value),
            };
        }, CancellationToken.None);
    }

    /// <summary>
    /// Requests OAuth 2.0 token revocation on a worker thread.
    /// This does not delete local authentication state.
    /// </summary>
    public static Task RevokeAsync(
        string requestJson,
        CancellationToken cancellationToken = default)
    {
        if (requestJson is null)
        {
            throw new ArgumentNullException(nameof(requestJson));
        }

        return Task.Run(() =>
        {
            var cancellationPointer = NativeMethods.CreateCancellation();
            if (cancellationPointer == IntPtr.Zero)
            {
                throw new InvalidOperationException("The native cancellation handle could not be created.");
            }
            using var cancellation = new NativeMethods.CancellationHandle(cancellationPointer);
            using var registration = cancellationToken.Register(
                () => NativeMethods.Cancel(cancellation));
            var resultPointer = NativeMethods.Revoke(requestJson, cancellation);
            if (resultPointer == IntPtr.Zero)
            {
                throw new InvalidOperationException("The native revocation call returned no result.");
            }
            using var result = new NativeMethods.ResultHandle(resultPointer);

            var valuePointer = NativeMethods.ResultValue(result);
            var value = Marshal.PtrToStringUTF8(valuePointer)
                ?? throw new InvalidOperationException("The native revocation result is empty.");
            switch (NativeMethods.ResultStatus(result))
            {
                case 0:
                    return;
                case 2:
                    throw new OperationCanceledException(cancellationToken);
                default:
                    throw new InvalidOperationException(value);
            }
        }, CancellationToken.None);
    }

    /// <summary>
    /// Returns the validated ID Token claims of serialized authentication
    /// state as a JSON object with <c>iss</c>, <c>sub</c>, <c>aud</c>,
    /// <c>exp</c>, <c>iat</c>, and, when present, <c>auth_time</c>,
    /// <c>acr</c>, <c>amr</c>, <c>azp</c>, and <c>additional_claims</c>, or
    /// <c>null</c> when the state has no readable ID Token. Accepts state
    /// returned by <see cref="AuthorizeAsync"/> or <see cref="RefreshAsync"/>
    /// and state saved by earlier versions. Makes no network request.
    /// Bind accounts to <c>iss</c> and <c>sub</c> together.
    /// </summary>
    public static string? GetIdTokenClaims(string stateJson)
    {
        if (stateJson is null)
        {
            throw new ArgumentNullException(nameof(stateJson));
        }

        var resultPointer = NativeMethods.IdTokenClaims(stateJson);
        if (resultPointer == IntPtr.Zero)
        {
            throw new InvalidOperationException("The native ID Token claims call returned no result.");
        }
        using var result = new NativeMethods.ResultHandle(resultPointer);

        var valuePointer = NativeMethods.ResultValue(result);
        var value = Marshal.PtrToStringUTF8(valuePointer)
            ?? throw new InvalidOperationException("The native ID Token claims result is empty.");
        if (NativeMethods.ResultStatus(result) != 0)
        {
            throw new InvalidOperationException(value);
        }
        return value == "null" ? null : value;
    }

    /// <summary>
    /// Checks a store against the contract of
    /// <see cref="IAuthenticationStateStore"/>, for the tests of store
    /// authors. Throws <see cref="InvalidOperationException"/> with the check
    /// that failed. The checks write made-up values to two keys that start
    /// with <paramref name="keyPrefix"/>, and delete both entries at the end.
    /// Use a prefix that no real entry uses. The checks cannot show that a
    /// store persists its entries, protects them, or keeps values out of
    /// logs.
    /// </summary>
    public static Task CheckStateStoreConformanceAsync(
        IAuthenticationStateStore store,
        string keyPrefix)
    {
        if (store is null)
        {
            throw new ArgumentNullException(nameof(store));
        }
        NativeMethods.RequireText(keyPrefix, nameof(keyPrefix));

        return Task.Run(() =>
        {
            var context = GCHandle.Alloc(store);
            try
            {
                var callbacks = StateStoreCallbacks.For(context);
                using var result = NativeMethods.TakeResult(
                    NativeMethods.CheckStateStoreConformance(in callbacks, keyPrefix));
                if (NativeMethods.ResultStatus(result) != 0)
                {
                    throw new InvalidOperationException(NativeMethods.ReadValue(result));
                }
            }
            finally
            {
                context.Free();
            }
        });
    }

    internal static class NativeMethods
    {
        private const string Library = "native_oidc.dll";

        /// <summary>Wraps the result of a stored-session function.</summary>
        internal static ResultHandle TakeResult(IntPtr result)
        {
            if (result == IntPtr.Zero)
            {
                throw new InvalidOperationException("The native call returned no result.");
            }
            return new ResultHandle(result);
        }

        internal static string ReadValue(ResultHandle result) =>
            Marshal.PtrToStringUTF8(ResultValue(result))
                ?? throw new InvalidOperationException("The native result is empty.");

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_cancellation_new")]
        internal static extern IntPtr CreateCancellation();

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_cancellation_cancel")]
        internal static extern void Cancel(CancellationHandle handle);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_cancellation_free")]
        private static extern void FreeCancellation(IntPtr handle);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_authorize")]
        internal static extern IntPtr Authorize(
            [MarshalAs(UnmanagedType.LPUTF8Str)] string requestJson,
            CancellationHandle cancellation);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_refresh")]
        internal static extern IntPtr Refresh(
            [MarshalAs(UnmanagedType.LPUTF8Str)] string requestJson,
            CancellationHandle cancellation);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_end_session")]
        internal static extern IntPtr EndSession(
            [MarshalAs(UnmanagedType.LPUTF8Str)] string requestJson,
            CancellationHandle cancellation);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_revoke")]
        internal static extern IntPtr Revoke(
            [MarshalAs(UnmanagedType.LPUTF8Str)] string requestJson,
            CancellationHandle cancellation);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_id_token_claims")]
        internal static extern IntPtr IdTokenClaims(
            [MarshalAs(UnmanagedType.LPUTF8Str)] string stateJson);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_result_status")]
        internal static extern int ResultStatus(ResultHandle result);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_result_value")]
        internal static extern IntPtr ResultValue(ResultHandle result);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_result_free")]
        private static extern void FreeResult(IntPtr result);

        private static readonly UTF8Encoding StrictUtf8 = new UTF8Encoding(false, true);

        /// <summary>
        /// Rejects text that would change on its way to the C ABI: marshalling
        /// ends it at an embedded NUL and replaces unpaired surrogates, so
        /// that two store keys could become the same one. The messages leave
        /// out the text, because it can contain a token.
        /// </summary>
        internal static void RequireText(string value, string name)
        {
            if (value is null)
            {
                throw new ArgumentNullException(name);
            }
            if (value.IndexOf('\0') >= 0)
            {
                throw new ArgumentException("The text contains a NUL character.", name);
            }
            try
            {
                StrictUtf8.GetByteCount(value);
            }
            catch (EncoderFallbackException)
            {
                throw new ArgumentException("The text contains an unpaired surrogate.", name);
            }
        }

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_result_store_status")]
        internal static extern int ResultStoreStatus(ResultHandle result);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_loaded_value_set")]
        internal static extern void SetLoadedValue(
            IntPtr loaded,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string value);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_check_state_store_conformance")]
        internal static extern IntPtr CheckStateStoreConformance(
            in StateStoreCallbacks store,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string keyPrefix);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_stored_session_create")]
        internal static extern IntPtr CreateStoredSession(
            in StateStoreCallbacks store,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string key,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string stateJson,
            out IntPtr session);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_stored_session_restore")]
        internal static extern IntPtr RestoreStoredSession(
            in StateStoreCallbacks store,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string key,
            out IntPtr session);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_stored_session_state")]
        internal static extern IntPtr StoredSessionState(StoredSessionHandle session);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_stored_session_has_unsaved_changes")]
        internal static extern int StoredSessionHasUnsavedChanges(StoredSessionHandle session);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_stored_session_save")]
        internal static extern IntPtr SaveStoredSession(StoredSessionHandle session);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_stored_session_refresh")]
        internal static extern IntPtr RefreshStoredSession(
            StoredSessionHandle session,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string requestJson,
            CancellationHandle cancellation);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_stored_session_sign_out")]
        internal static extern IntPtr SignOutStoredSession(StoredSessionHandle session);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true,
            EntryPoint = "native_oidc_windows_stored_session_free")]
        private static extern void FreeStoredSession(IntPtr session);

        /// <summary>
        /// Owns a native session and the <see cref="GCHandle"/> that its
        /// callbacks use. The runtime keeps the handle alive during a native
        /// call, so the store stays reachable until the last call returns.
        /// </summary>
        internal sealed class StoredSessionHandle : SafeHandleZeroOrMinusOneIsInvalid
        {
            private GCHandle context;

            internal StoredSessionHandle(IntPtr handle, GCHandle context) : base(ownsHandle: true)
            {
                this.context = context;
                SetHandle(handle);
            }

            protected override bool ReleaseHandle()
            {
                FreeStoredSession(handle);
                context.Free();
                return true;
            }
        }

        internal sealed class CancellationHandle : SafeHandleZeroOrMinusOneIsInvalid
        {
            internal CancellationHandle(IntPtr handle) : base(ownsHandle: true)
            {
                SetHandle(handle);
            }

            protected override bool ReleaseHandle()
            {
                FreeCancellation(handle);
                return true;
            }
        }

        internal sealed class ResultHandle : SafeHandleZeroOrMinusOneIsInvalid
        {
            internal ResultHandle(IntPtr handle) : base(ownsHandle: true)
            {
                SetHandle(handle);
            }

            protected override bool ReleaseHandle()
            {
                FreeResult(handle);
                return true;
            }
        }
    }
}

/// <summary>
/// Storage for serialized authentication state, supplied by the host.
/// </summary>
/// <remarks>
/// <para>The library ships no persistent implementation. The host chooses the
/// store and remains responsible for its security: the value contains tokens,
/// so an implementation must use protected storage, and must never log a value
/// or fall back to unprotected storage silently.</para>
/// <para>The key is an opaque string chosen by the host. It must not contain a
/// NUL character or an unpaired surrogate. The value is the state JSON; a store
/// must return it unchanged and must not interpret it. A loaded value with a
/// NUL character or an unpaired surrogate counts as
/// <see cref="StateStoreError.Other"/>. The calls
/// of one <see cref="StoredSession"/> never overlap: the next one starts after
/// the returned task has completed.</para>
/// <para>Report a failure with <see cref="StateStoreException"/>. Any other
/// exception counts as <see cref="StateStoreError.Other"/>. The session does
/// not pass the exception on, because its message can contain the value: a
/// store that needs more detail for diagnostics must record it on its own,
/// without the value.</para>
/// <para>The methods run on a worker thread that waits for the task. A store
/// must not wait for an operation of the session that called it.</para>
/// </remarks>
public interface IAuthenticationStateStore
{
    /// <summary>
    /// Returns the value saved for <paramref name="key"/>, or <c>null</c> when
    /// there is no entry. A missing entry is a normal result, not an error.
    /// </summary>
    Task<string?> LoadAsync(string key);

    /// <summary>
    /// Saves the value for <paramref name="key"/>, replacing any existing
    /// entry. When this fails, the existing entry must stay unchanged.
    /// </summary>
    Task SaveAsync(string key, string serializedState);

    /// <summary>
    /// Deletes the entry for <paramref name="key"/>. Succeeds when there is no
    /// entry.
    /// </summary>
    Task DeleteAsync(string key);
}

/// <summary>The failure that a store reports.</summary>
public enum StateStoreError
{
    /// <summary>
    /// The storage cannot be used now. A later attempt may succeed.
    /// </summary>
    Unavailable = 1,

    /// <summary>The storage refused access.</summary>
    AccessDenied = 2,

    /// <summary>The value exceeds the size that the storage accepts.</summary>
    ValueTooLarge = 3,

    /// <summary>Any other failure.</summary>
    Other = 4,
}

/// <summary>
/// Thrown by an <see cref="IAuthenticationStateStore"/> to report a failure.
/// </summary>
public sealed class StateStoreException : Exception
{
    /// <summary>Creates an exception for <paramref name="error"/>.</summary>
    public StateStoreException(StateStoreError error)
        : base($"The state store failed: {error}.")
    {
        Error = error;
    }

    /// <summary>The kind of failure.</summary>
    public StateStoreError Error { get; }
}

/// <summary>The reason of a <see cref="StoredSessionException"/>.</summary>
public enum StoredSessionFailure
{
    /// <summary>
    /// An input was invalid, or the refresh failed. The state is unchanged.
    /// </summary>
    Auth = 1,

    /// <summary>
    /// The store failed to load, save, or delete the state. See
    /// <see cref="StoredSessionException.StoreError"/>.
    /// </summary>
    Store = 3,

    /// <summary>
    /// The refresh succeeded, but saving the new state failed. The session
    /// holds the new tokens and they can be used. The provider may have
    /// invalidated the refresh token in the store, so retry with
    /// <see cref="StoredSession.SaveAsync"/>, which does not refresh again.
    /// </summary>
    RefreshedButNotSaved = 4,

    /// <summary>
    /// The stored value is not serialized authentication state. The entry is
    /// left in the store; the host decides whether to delete it.
    /// </summary>
    InvalidStoredState = 5,

    /// <summary>
    /// The session was signed out before or during the operation.
    /// </summary>
    SignedOut = 6,
}

/// <summary>A failed operation of a <see cref="StoredSession"/>.</summary>
/// <remarks>
/// The message leaves out text that a provider, a transport, or a store chose,
/// because it can contain a token.
/// </remarks>
public sealed class StoredSessionException : InvalidOperationException
{
    internal StoredSessionException(
        string message,
        StoredSessionFailure failure,
        StateStoreError? storeError) : base(message)
    {
        Failure = failure;
        StoreError = storeError;
    }

    /// <summary>The reason of the failure.</summary>
    public StoredSessionFailure Failure { get; }

    /// <summary>
    /// The error that the store reported, for
    /// <see cref="StoredSessionFailure.Store"/> and
    /// <see cref="StoredSessionFailure.RefreshedButNotSaved"/>; otherwise
    /// <c>null</c>.
    /// </summary>
    public StateStoreError? StoreError { get; }
}

/// <summary>
/// Authentication state bound to an entry in a host-supplied store.
/// </summary>
/// <remarks>
/// <para>The session decides when the store is called:
/// <see cref="RefreshAsync"/> saves the new state after every success, and
/// <see cref="SignOutAsync"/> deletes it. The token requests and the store calls
/// run one at a time, so a refresh that finishes late cannot write the state
/// back after sign-out. The members can be used from
/// several threads at once.</para>
/// <para>Use only one session for a key at a time. Sessions and processes that
/// share a key are not coordinated. After a sign-out, create the next session
/// for the key only when <see cref="SignOutAsync"/> has succeeded.</para>
/// <para>Failures are reported as <see cref="StoredSessionException"/>.
/// Disposing a session releases native memory and does not call the store:
/// unsaved state is lost, and a saved entry stays. An operation that is
/// running then still completes.</para>
/// </remarks>
public sealed class StoredSession : IDisposable
{
    private readonly NativeOidcWindows.NativeMethods.StoredSessionHandle handle;

    private StoredSession(NativeOidcWindows.NativeMethods.StoredSessionHandle handle)
    {
        this.handle = handle;
    }

    /// <summary>
    /// Binds new state, for example the result of
    /// <see cref="NativeOidcWindows.AuthorizeAsync"/>, to a store entry. This
    /// does not call the store: call <see cref="SaveAsync"/> next. If that
    /// fails, the session still holds the tokens and the save can be retried.
    /// </summary>
    public static StoredSession Create(
        IAuthenticationStateStore store,
        string key,
        string stateJson)
    {
        RequireStoreAndKey(store, key);
        NativeOidcWindows.NativeMethods.RequireText(stateJson, nameof(stateJson));

        return Open(store, (in StateStoreCallbacks callbacks, out IntPtr session) =>
            NativeOidcWindows.NativeMethods.CreateStoredSession(
                in callbacks, key, stateJson, out session))
            ?? throw new InvalidOperationException("The native call returned no session.");
    }

    /// <summary>
    /// Loads the state saved for <paramref name="key"/>, or returns
    /// <c>null</c> when there is no entry. Accepts the state JSON that a host
    /// saved without a store. This does not contact the provider.
    /// </summary>
    public static Task<StoredSession?> RestoreAsync(IAuthenticationStateStore store, string key)
    {
        RequireStoreAndKey(store, key);
        return Task.Run(() =>
            Open(store, (in StateStoreCallbacks callbacks, out IntPtr session) =>
                NativeOidcWindows.NativeMethods.RestoreStoredSession(
                    in callbacks, key, out session)));
    }

    /// <summary>
    /// Whether the session holds state that the store does not have.
    /// </summary>
    public bool HasUnsavedChanges =>
        NativeOidcWindows.NativeMethods.StoredSessionHasUnsavedChanges(handle) != 0;

    /// <summary>
    /// Returns the current state as JSON, which contains sensitive tokens.
    /// This does not wait for a running operation. The value is a snapshot
    /// that later refreshes do not change.
    /// </summary>
    public string GetState()
    {
        using var result = NativeOidcWindows.NativeMethods.TakeResult(
            NativeOidcWindows.NativeMethods.StoredSessionState(handle));
        ThrowOnFailure(result, CancellationToken.None);
        return NativeOidcWindows.NativeMethods.ReadValue(result);
    }

    /// <summary>
    /// Saves the current state, without refreshing it. Call this after
    /// <see cref="Create"/>, and to retry after
    /// <see cref="StoredSessionFailure.RefreshedButNotSaved"/>.
    /// </summary>
    public Task SaveAsync() => Task.Run(() =>
    {
        using var result = NativeOidcWindows.NativeMethods.TakeResult(
            NativeOidcWindows.NativeMethods.SaveStoredSession(handle));
        ThrowOnFailure(result, CancellationToken.None);
    });

    /// <summary>
    /// Refreshes the tokens and saves the new state. Read the tokens with
    /// <see cref="GetState"/>. Concurrent calls send their token
    /// requests and save one after another, and each sends its own request.
    /// The discovery of a request with <c>issuer</c> comes before that and is
    /// not ordered between concurrent calls.
    /// </summary>
    /// <param name="requestJson">
    /// The request of <see cref="NativeOidcWindows.RefreshAsync"/> without
    /// <c>state</c>, which the session supplies.
    /// </param>
    /// <param name="cancellationToken">
    /// Applies until the token response is received. After that, the new state
    /// is still validated and saved, because the provider may have invalidated
    /// the previous refresh token.
    /// </param>
    public Task RefreshAsync(string requestJson, CancellationToken cancellationToken = default)
    {
        NativeOidcWindows.NativeMethods.RequireText(requestJson, nameof(requestJson));

        return Task.Run(() =>
        {
            var cancellationPointer = NativeOidcWindows.NativeMethods.CreateCancellation();
            if (cancellationPointer == IntPtr.Zero)
            {
                throw new InvalidOperationException("The native cancellation handle could not be created.");
            }
            using var cancellation =
                new NativeOidcWindows.NativeMethods.CancellationHandle(cancellationPointer);
            using var registration = cancellationToken.Register(
                () => NativeOidcWindows.NativeMethods.Cancel(cancellation));
            using var result = NativeOidcWindows.NativeMethods.TakeResult(
                NativeOidcWindows.NativeMethods.RefreshStoredSession(
                    handle, requestJson, cancellation));
            ThrowOnFailure(result, cancellationToken);
        }, CancellationToken.None);
    }

    /// <summary>
    /// Signs out locally: drops the tokens and deletes the store entry. The
    /// session is signed out at once, and a running refresh is interrupted. A
    /// save that has already started is waited for, so that the delete comes
    /// last. When deleting fails, the session stays signed out and the entry
    /// may still exist: call this again to retry. This does not contact the
    /// provider. To revoke the tokens or end the provider session, read what
    /// those calls need from <see cref="GetState"/> first.
    /// </summary>
    public Task SignOutAsync() => Task.Run(() =>
    {
        using var result = NativeOidcWindows.NativeMethods.TakeResult(
            NativeOidcWindows.NativeMethods.SignOutStoredSession(handle));
        ThrowOnFailure(result, CancellationToken.None);
    });

    /// <summary>Releases the session without calling the store.</summary>
    public void Dispose() => handle.Dispose();

    private delegate IntPtr OpenSession(in StateStoreCallbacks callbacks, out IntPtr session);

    private static StoredSession? Open(IAuthenticationStateStore store, OpenSession open)
    {
        var context = GCHandle.Alloc(store);
        var owned = false;
        try
        {
            var callbacks = StateStoreCallbacks.For(context);
            using var result = NativeOidcWindows.NativeMethods.TakeResult(
                open(in callbacks, out var session));
            ThrowOnFailure(result, CancellationToken.None);
            if (session == IntPtr.Zero)
            {
                return null;
            }
            var handle = new NativeOidcWindows.NativeMethods.StoredSessionHandle(session, context);
            owned = true;
            return new StoredSession(handle);
        }
        finally
        {
            if (!owned)
            {
                context.Free();
            }
        }
    }

    private static void RequireStoreAndKey(IAuthenticationStateStore store, string key)
    {
        if (store is null)
        {
            throw new ArgumentNullException(nameof(store));
        }
        NativeOidcWindows.NativeMethods.RequireText(key, nameof(key));
    }

    private static void ThrowOnFailure(
        NativeOidcWindows.NativeMethods.ResultHandle result,
        CancellationToken cancellationToken)
    {
        var status = NativeOidcWindows.NativeMethods.ResultStatus(result);
        if (status == 0)
        {
            return;
        }
        if (status == 2)
        {
            throw new OperationCanceledException(cancellationToken);
        }
        var storeStatus = NativeOidcWindows.NativeMethods.ResultStoreStatus(result);
        throw new StoredSessionException(
            NativeOidcWindows.NativeMethods.ReadValue(result),
            (StoredSessionFailure)status,
            storeStatus == 0 ? (StateStoreError?)null : (StateStoreError)storeStatus);
    }
}

/// <summary>
/// The native callback structure for an <see cref="IAuthenticationStateStore"/>
/// in a <see cref="GCHandle"/>.
/// </summary>
[StructLayout(LayoutKind.Sequential)]
internal struct StateStoreCallbacks
{
    private IntPtr context;
    private IntPtr load;
    private IntPtr save;
    private IntPtr remove;

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate int LoadCallback(IntPtr context, IntPtr key, IntPtr loaded);

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate int SaveCallback(IntPtr context, IntPtr key, IntPtr stateJson);

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate int RemoveCallback(IntPtr context, IntPtr key);

    // Static, so that the native function pointers stay valid.
    private static readonly LoadCallback OnLoad = Load;
    private static readonly SaveCallback OnSave = Save;
    private static readonly RemoveCallback OnRemove = Remove;

    internal static StateStoreCallbacks For(GCHandle store) => new StateStoreCallbacks
    {
        context = GCHandle.ToIntPtr(store),
        load = Marshal.GetFunctionPointerForDelegate(OnLoad),
        save = Marshal.GetFunctionPointerForDelegate(OnSave),
        remove = Marshal.GetFunctionPointerForDelegate(OnRemove),
    };

    private static int Load(IntPtr context, IntPtr key, IntPtr loaded) =>
        Run(context, key, (store, name) =>
        {
            var value = store.LoadAsync(name).GetAwaiter().GetResult();
            if (value != null)
            {
                // Run() reports the exception as a store failure.
                NativeOidcWindows.NativeMethods.RequireText(value, nameof(value));
                NativeOidcWindows.NativeMethods.SetLoadedValue(loaded, value);
            }
        });

    private static int Save(IntPtr context, IntPtr key, IntPtr stateJson) =>
        Run(context, key, (store, name) =>
            store.SaveAsync(name, Marshal.PtrToStringUTF8(stateJson)!).GetAwaiter().GetResult());

    private static int Remove(IntPtr context, IntPtr key) =>
        Run(context, key, (store, name) => store.DeleteAsync(name).GetAwaiter().GetResult());

    /// <summary>
    /// Runs a store operation and returns its native status. No exception may
    /// reach the native caller, and its message is dropped.
    /// </summary>
    private static int Run(
        IntPtr context,
        IntPtr key,
        Action<IAuthenticationStateStore, string> operation)
    {
        try
        {
            var store = (IAuthenticationStateStore)GCHandle.FromIntPtr(context).Target!;
            operation(store, Marshal.PtrToStringUTF8(key)!);
            return 0;
        }
        catch (StateStoreException error)
        {
            return error.Error switch
            {
                StateStoreError.Unavailable => 1,
                StateStoreError.AccessDenied => 2,
                StateStoreError.ValueTooLarge => 3,
                _ => 4,
            };
        }
        catch (Exception)
        {
            return 4;
        }
    }
}
