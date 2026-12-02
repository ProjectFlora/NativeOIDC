/*
 * A v0.9.0-style C consumer, built against the current package.
 *
 * The old type names are define aliases in the v0.10.0 header, so both the
 * bare and the tagged spellings that v0.9.0 sources may use must compile.
 * The three legacy accessors must link against the packaged import library
 * and run, so a dropped legacy export fails the package check.
 *
 * The accessors are exercised with a null result, whose documented contract
 * is the error status and a null value.
 */
#include <native_oidc_windows.h>
#include <stdio.h>

int main(void) {
    NativeOidcWindowsAuthorizationResult *result =
        (NativeOidcWindowsAuthorizationResult *)0;
    struct NativeOidcWindowsAuthorizationResult *tagged = result;
    enum NativeOidcWindowsAuthorizationStatus status;
    const char *value;

    status = (enum NativeOidcWindowsAuthorizationStatus)
        native_oidc_windows_authorization_result_status(tagged);
    value = native_oidc_windows_authorization_result_value(tagged);
    native_oidc_windows_authorization_result_free(result);

    if (status != (enum NativeOidcWindowsAuthorizationStatus)
                        NATIVE_OIDC_WINDOWS_AUTHORIZATION_ERROR ||
        value != 0) {
        printf("legacy v0.9.0 compatibility check failed\n");
        return 1;
    }

    printf("legacy v0.9.0 compatibility check passed\n");
    return 0;
}
