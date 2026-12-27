#ifndef NATIVE_OIDC_WINDOWS_H
#define NATIVE_OIDC_WINDOWS_H

#include <stddef.h>
#include <stdint.h>

#ifdef _WIN32
#define NATIVE_OIDC_WINDOWS_API __declspec(dllimport)
#else
#define NATIVE_OIDC_WINDOWS_API
#endif

#if defined(_MSC_VER)
#ifdef __cplusplus
#define NATIVE_OIDC_WINDOWS_DEPRECATED(message) __declspec(deprecated(message))
#else
#define NATIVE_OIDC_WINDOWS_DEPRECATED(message) __declspec(deprecated)
#endif
#elif defined(__clang__) || defined(__GNUC__)
#define NATIVE_OIDC_WINDOWS_DEPRECATED(message) __attribute__((deprecated(message)))
#else
#define NATIVE_OIDC_WINDOWS_DEPRECATED(message)
#endif

#ifdef __cplusplus
extern "C" {
#endif

typedef struct NativeOidcWindowsCancellationHandle NativeOidcWindowsCancellationHandle;
typedef struct NativeOidcWindowsResult NativeOidcWindowsResult;
typedef NativeOidcWindowsResult NativeOidcWindowsRevocationResult;
typedef NativeOidcWindowsResult NativeOidcWindowsRefreshResult;
typedef NativeOidcWindowsResult NativeOidcWindowsEndSessionResult;
typedef NativeOidcWindowsResult NativeOidcWindowsIdTokenClaimsResult;

enum NativeOidcWindowsStatus {
    NATIVE_OIDC_WINDOWS_STATUS_SUCCESS = 0,
    NATIVE_OIDC_WINDOWS_STATUS_ERROR = 1,
    NATIVE_OIDC_WINDOWS_STATUS_CANCELLED = 2
};

NATIVE_OIDC_WINDOWS_API NativeOidcWindowsCancellationHandle *
native_oidc_windows_cancellation_new(void);

NATIVE_OIDC_WINDOWS_API void
native_oidc_windows_cancellation_cancel(const NativeOidcWindowsCancellationHandle *handle);

NATIVE_OIDC_WINDOWS_API void
native_oidc_windows_cancellation_free(NativeOidcWindowsCancellationHandle *handle);

/*
 * Blocks until authorization completes or is cancelled. Pass a UTF-8 JSON
 * request with either issuer discovery or authorization_endpoint and
 * token_endpoint, plus client_id, redirect_uri, scopes, and optional
 * additional_parameters / additional_token_parameters arrays; names must be
 * unique within each array.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsResult *
native_oidc_windows_authorize(
    const char *request_json_utf8,
    const NativeOidcWindowsCancellationHandle *cancellation);

/*
 * Blocks while refreshing tokens. Pass UTF-8 JSON with either issuer discovery
 * or authorization_endpoint and token_endpoint, plus client_id and the state
 * object from a previous successful result; with explicit endpoints, pair
 * jwks_uri with issuer to validate a refreshed ID token. The optional
 * additional_parameters array uses unique names. The success value is the
 * updated serialized state, which the host must persist.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsRefreshResult *
native_oidc_windows_refresh(
    const char *request_json_utf8,
    const NativeOidcWindowsCancellationHandle *cancellation);

/*
 * Blocks while ending the session. Pass UTF-8 JSON with either issuer
 * discovery or authorization_endpoint, token_endpoint, and
 * end_session_endpoint, plus client_id; id_token_hint, logout_hint, and
 * ui_locales are optional. With
 * post_logout_redirect_uri, an unported http://127.0.0.1 or http://[::1]
 * URI: an available
 * port is chosen, the system browser is opened, and the returned state is
 * validated on a loopback callback. The success value is the validated
 * response, or empty without a post-logout redirect.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsEndSessionResult *
native_oidc_windows_end_session(
    const char *request_json_utf8,
    const NativeOidcWindowsCancellationHandle *cancellation);

/*
 * Blocks while revoking a token. Pass UTF-8 JSON with either issuer discovery
 * or authorization_endpoint, token_endpoint, and revocation_endpoint, plus
 * client_id, token, and optional token_type_hint.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsRevocationResult *
native_oidc_windows_revoke(
    const char *request_json_utf8,
    const NativeOidcWindowsCancellationHandle *cancellation);

/*
 * Reads the validated ID token claims from the state JSON of a successful
 * authorize or refresh result, including state saved by earlier versions.
 * Makes no network request. The success value is a JSON object with iss,
 * sub, aud, exp, iat, and, when present, auth_time, acr, amr, azp, and
 * additional_claims, or null when the state has no readable ID token.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsIdTokenClaimsResult *
native_oidc_windows_id_token_claims(const char *state_json_utf8);

/*
 * The result accessors also accept refresh, end-session, revocation, and
 * ID token claims result handles.
 */
NATIVE_OIDC_WINDOWS_API int32_t
native_oidc_windows_result_status(
    const NativeOidcWindowsResult *result);

/* The returned UTF-8 string is owned by result. */
NATIVE_OIDC_WINDOWS_API const char *
native_oidc_windows_result_value(
    const NativeOidcWindowsResult *result);

NATIVE_OIDC_WINDOWS_API void
native_oidc_windows_result_free(
    NativeOidcWindowsResult *result);

/*
 * Optional: authentication state bound to a store that the host supplies.
 *
 * A stored session saves the new state after every refresh and deletes it on
 * local sign-out. The token requests and the store calls run one at a time, so
 * a refresh that finishes late cannot write the state back after sign-out. The
 * discovery of a refresh with an issuer comes before that and is not ordered
 * between concurrent refreshes. Hosts that save the returned state JSON
 * themselves need none of this. The library has no store of its own.
 */

typedef struct NativeOidcWindowsStoredSession NativeOidcWindowsStoredSession;
typedef struct NativeOidcWindowsLoadedValue NativeOidcWindowsLoadedValue;

/*
 * The stored-session functions return these statuses in addition to
 * NativeOidcWindowsStatus. No other function returns them.
 */
enum NativeOidcWindowsStoredSessionStatus {
    /* The store failed; see native_oidc_windows_result_store_status. */
    NATIVE_OIDC_WINDOWS_STORED_SESSION_STATUS_STORE_FAILED = 3,
    /*
     * The refresh succeeded, but the store failed to save the new state. The
     * session holds the new tokens. Retry with
     * native_oidc_windows_stored_session_save, which does not refresh again.
     */
    NATIVE_OIDC_WINDOWS_STORED_SESSION_STATUS_REFRESHED_BUT_NOT_SAVED = 4,
    /* The stored value is not authentication state. The entry is kept. */
    NATIVE_OIDC_WINDOWS_STORED_SESSION_STATUS_INVALID_STORED_STATE = 5,
    /* The session was signed out before or during the operation. */
    NATIVE_OIDC_WINDOWS_STORED_SESSION_STATUS_SIGNED_OUT = 6
};

/* Returned by the store callbacks. Any other value counts as OTHER. */
enum NativeOidcWindowsStoreStatus {
    NATIVE_OIDC_WINDOWS_STORE_STATUS_SUCCESS = 0,
    /* The storage cannot be used now. A later attempt may succeed. */
    NATIVE_OIDC_WINDOWS_STORE_STATUS_UNAVAILABLE = 1,
    NATIVE_OIDC_WINDOWS_STORE_STATUS_ACCESS_DENIED = 2,
    NATIVE_OIDC_WINDOWS_STORE_STATUS_VALUE_TOO_LARGE = 3,
    NATIVE_OIDC_WINDOWS_STORE_STATUS_OTHER = 4
};

/*
 * The callbacks of a store. The value contains tokens: use protected storage,
 * and never log a value.
 *
 * - Threading: a callback runs on the thread that called the stored-session
 *   function, before that function returns. The calls of one session never
 *   overlap. Sessions that share a context can call it at the same time.
 * - Memory: the strings are UTF-8, belong to the library, and are valid only
 *   during the callback.
 * - Lifetime: the functions copy this structure. The context and the
 *   callbacks must stay valid until native_oidc_windows_stored_session_free
 *   returns.
 * - Errors: return a NativeOidcWindowsStoreStatus. Never let a C++ exception
 *   leave a callback; that ends the process.
 * - Reentrancy: a callback must not call a blocking function of this library,
 *   which returns an error in that case, and must not free the session. It
 *   must also not wait for another thread that uses the same session.
 */
typedef struct NativeOidcWindowsStateStore {
    /* Passed to every callback; may be null. */
    void *context;
    /*
     * Loads the value for a key. When there is an entry, pass its value to
     * native_oidc_windows_loaded_value_set. When there is none, return
     * SUCCESS without setting a value.
     */
    int32_t (*load)(void *context, const char *key_utf8,
                    NativeOidcWindowsLoadedValue *loaded);
    /*
     * Saves the value for a key, replacing any entry. On failure, the
     * existing entry must stay unchanged.
     */
    int32_t (*save)(void *context, const char *key_utf8,
                    const char *state_json_utf8);
    /* Deletes the entry for a key. Succeeds when there is no entry. */
    int32_t (*remove)(void *context, const char *key_utf8);
} NativeOidcWindowsStateStore;

/*
 * Copies the UTF-8 value that a load callback found. Call it only from that
 * callback, with its loaded argument.
 */
NATIVE_OIDC_WINDOWS_API void
native_oidc_windows_loaded_value_set(
    NativeOidcWindowsLoadedValue *loaded,
    const char *value_utf8);

/*
 * Binds new state JSON, for example from a successful authorize result, to a
 * store entry. On success, *session is a handle to free with
 * native_oidc_windows_stored_session_free; otherwise it is null. This does
 * not call the store: call native_oidc_windows_stored_session_save next.
 *
 * Use only one session for a key at a time. After a sign-out, create the next
 * session for the key only when the sign-out has succeeded.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsResult *
native_oidc_windows_stored_session_create(
    const NativeOidcWindowsStateStore *store,
    const char *key_utf8,
    const char *state_json_utf8,
    NativeOidcWindowsStoredSession **session);

/*
 * Loads the state saved for a key, including state JSON that a host saved
 * without a stored session. On success, *session is null when there is no
 * entry. Makes no network request.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsResult *
native_oidc_windows_stored_session_restore(
    const NativeOidcWindowsStateStore *store,
    const char *key_utf8,
    NativeOidcWindowsStoredSession **session);

/*
 * Returns the current state JSON as the success value. It contains tokens.
 * Does not wait for a running operation and does not call the store.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsResult *
native_oidc_windows_stored_session_state(
    const NativeOidcWindowsStoredSession *session);

/* Returns 1 when the session holds state that the store does not have. */
NATIVE_OIDC_WINDOWS_API int32_t
native_oidc_windows_stored_session_has_unsaved_changes(
    const NativeOidcWindowsStoredSession *session);

/* Blocks while saving the current state. Does not refresh it. */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsResult *
native_oidc_windows_stored_session_save(
    const NativeOidcWindowsStoredSession *session);

/*
 * Blocks while refreshing the tokens and saving the new state. Pass the JSON
 * request of native_oidc_windows_refresh without state. The success value is
 * empty; read the tokens with native_oidc_windows_stored_session_state.
 *
 * Cancellation applies until the token response is received. After that, the
 * new state is still validated and saved, because the provider may have
 * invalidated the previous refresh token.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsResult *
native_oidc_windows_stored_session_refresh(
    const NativeOidcWindowsStoredSession *session,
    const char *request_json_utf8,
    const NativeOidcWindowsCancellationHandle *cancellation);

/*
 * Signs out locally: drops the tokens at once, interrupts a running refresh,
 * waits for a save that has started, and deletes the store entry. When
 * deleting fails, the session stays signed out; call this again to retry.
 * Does not contact the provider: to revoke the tokens or end the provider
 * session, read native_oidc_windows_stored_session_state first.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsResult *
native_oidc_windows_stored_session_sign_out(
    const NativeOidcWindowsStoredSession *session);

/*
 * Frees the session after all calls using it have returned. Does not call
 * the store: unsaved state is lost, and a saved entry stays.
 */
NATIVE_OIDC_WINDOWS_API void
native_oidc_windows_stored_session_free(
    NativeOidcWindowsStoredSession *session);

/*
 * Returns the NativeOidcWindowsStoreStatus that made a stored-session
 * function or a conformance check fail, or SUCCESS for any other result.
 */
NATIVE_OIDC_WINDOWS_API int32_t
native_oidc_windows_result_store_status(
    const NativeOidcWindowsResult *result);

/*
 * For the tests of a store: checks its callbacks against the contract above.
 * Writes made-up values to two keys that start with key_prefix_utf8, and
 * deletes them at the end. Use a prefix that no real entry uses. The error
 * value names the check that failed. The checks cannot show that a store
 * persists or protects its entries.
 */
NATIVE_OIDC_WINDOWS_API NativeOidcWindowsResult *
native_oidc_windows_check_state_store_conformance(
    const NativeOidcWindowsStateStore *store,
    const char *key_prefix_utf8);

/*
 * Deprecated in v0.10.0; v1.0.0 keeps the aliases available and defers
 * their removal past this release. Every operation returns the same
 * result, so use NativeOidcWindowsResult, NativeOidcWindowsStatus,
 * NATIVE_OIDC_WINDOWS_STATUS_*, and native_oidc_windows_result_* instead.
 * The old names stay so existing sources and binaries keep working. The
 * old type names are define aliases, so v0.9.0 spellings such as
 * `struct NativeOidcWindowsAuthorizationResult` and
 * `enum NativeOidcWindowsAuthorizationStatus` still name the new types.
 */
#define NativeOidcWindowsAuthorizationResult NativeOidcWindowsResult
#define NativeOidcWindowsAuthorizationStatus NativeOidcWindowsStatus
#define NATIVE_OIDC_WINDOWS_AUTHORIZATION_SUCCESS NATIVE_OIDC_WINDOWS_STATUS_SUCCESS
#define NATIVE_OIDC_WINDOWS_AUTHORIZATION_ERROR NATIVE_OIDC_WINDOWS_STATUS_ERROR
#define NATIVE_OIDC_WINDOWS_AUTHORIZATION_CANCELLED NATIVE_OIDC_WINDOWS_STATUS_CANCELLED

NATIVE_OIDC_WINDOWS_API NATIVE_OIDC_WINDOWS_DEPRECATED(
    "use native_oidc_windows_result_status instead")
int32_t native_oidc_windows_authorization_result_status(
    const NativeOidcWindowsResult *result);

NATIVE_OIDC_WINDOWS_API NATIVE_OIDC_WINDOWS_DEPRECATED(
    "use native_oidc_windows_result_value instead")
const char *native_oidc_windows_authorization_result_value(
    const NativeOidcWindowsResult *result);

NATIVE_OIDC_WINDOWS_API NATIVE_OIDC_WINDOWS_DEPRECATED(
    "use native_oidc_windows_result_free instead")
void native_oidc_windows_authorization_result_free(
    NativeOidcWindowsResult *result);

#ifdef __cplusplus
}
#endif

#endif
