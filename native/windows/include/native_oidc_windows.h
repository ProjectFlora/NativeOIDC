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
