#include <cstdint>
#include <cstdio>
#include <exception>
#include <map>
#include <string>
#include <string_view>

#include <winrt/Windows.Data.Json.h>

#include "native_oidc_windows.h"

namespace {

// Parses the refreshed state with the Windows JSON parser and checks the
// rotated tokens under token_response and a numeric top-level expires_at.
bool is_expected_refreshed_state(const char* value) {
    using winrt::Windows::Data::Json::JsonObject;
    using winrt::Windows::Data::Json::JsonValueType;
    try {
        JsonObject state{nullptr};
        if (!JsonObject::TryParse(winrt::to_hstring(std::string_view(value)), state)) {
            return false;
        }
        const JsonObject token_response = state.GetNamedObject(L"token_response");
        return token_response.GetNamedString(L"access_token") == L"new-access" &&
               token_response.GetNamedString(L"refresh_token") == L"new-refresh" &&
               state.GetNamedValue(L"expires_at").ValueType() == JsonValueType::Number;
    } catch (const winrt::hresult_error&) {
        // A missing member or a member of the wrong type.
        return false;
    }
}

// Refreshes and then revokes against the local mock provider at base_url,
// reusing one cancellation handle for both successful operations and
// freeing it afterwards.
bool refresh_and_revoke(const std::string& base_url) {
    NativeOidcWindowsCancellationHandle* cancellation =
        native_oidc_windows_cancellation_new();
    if (cancellation == nullptr) {
        std::fprintf(stderr, "cancellation handle was not created\n");
        return false;
    }

    const std::string endpoints =
        "\"authorization_endpoint\":\"" + base_url + "/authorize\","
        "\"token_endpoint\":\"" + base_url + "/token\","
        "\"client_id\":\"consumer\"";
    const std::string refresh_request =
        "{" + endpoints +
        ",\"state\":{\"token_response\":{\"access_token\":\"old\","
        "\"token_type\":\"Bearer\",\"refresh_token\":\"old-refresh\"}}}";
    const std::string revoke_request =
        "{" + endpoints + ",\"revocation_endpoint\":\"" + base_url +
        "/revoke\",\"token\":\"new-refresh\","
        "\"token_type_hint\":\"refresh_token\"}";

    bool succeeded = true;

    NativeOidcWindowsRefreshResult* refresh =
        native_oidc_windows_refresh(refresh_request.c_str(), cancellation);
    if (refresh == nullptr) {
        std::fprintf(stderr, "refresh returned no result\n");
        succeeded = false;
    } else {
        const char* value = native_oidc_windows_result_value(refresh);
        const bool refreshed =
            native_oidc_windows_result_status(refresh) ==
                NATIVE_OIDC_WINDOWS_STATUS_SUCCESS &&
            value != nullptr && is_expected_refreshed_state(value);
        if (!refreshed) {
            std::fprintf(stderr, "unexpected refresh result: %s\n",
                         value == nullptr ? "(null)" : value);
            succeeded = false;
        }
        native_oidc_windows_result_free(refresh);
    }

    NativeOidcWindowsRevocationResult* revoke =
        native_oidc_windows_revoke(revoke_request.c_str(), cancellation);
    if (revoke == nullptr) {
        std::fprintf(stderr, "revoke returned no result\n");
        succeeded = false;
    } else {
        const char* value = native_oidc_windows_result_value(revoke);
        const bool revoked =
            native_oidc_windows_result_status(revoke) ==
                NATIVE_OIDC_WINDOWS_STATUS_SUCCESS &&
            value != nullptr && value[0] == '\0';
        if (!revoked) {
            std::fprintf(stderr, "unexpected revoke result: %s\n",
                         value == nullptr ? "(null)" : value);
            succeeded = false;
        }
        native_oidc_windows_result_free(revoke);
    }

    native_oidc_windows_cancellation_free(cancellation);
    return succeeded;
}

// Reads the ID Token claims of state saved before the claims were recorded.
// The ID Token payload is {"iss":"https://issuer.example","sub":"user-123",
// "aud":"consumer","exp":2000,"iat":1000}; the signature is not checked again.
bool reads_id_token_claims() {
    using winrt::Windows::Data::Json::JsonObject;

    const char* saved_state =
        "{\"token_response\":{\"access_token\":\"access\",\"token_type\":\"Bearer\","
        "\"id_token\":\"eyJhbGciOiJSUzI1NiJ9.eyJpc3MiOiJodHRwczovL2lzc3Vlci5leGFtcGxlIiwic3ViIjoidXNlci0xMjMiLCJhdWQiOiJjb25zdW1lciIsImV4cCI6MjAwMCwiaWF0IjoxMDAwfQ.c2ln\"},\"expires_at\":null}";
    NativeOidcWindowsIdTokenClaimsResult* claims =
        native_oidc_windows_id_token_claims(saved_state);
    if (claims == nullptr) {
        std::fprintf(stderr, "ID Token claims returned no result\n");
        return false;
    }
    const char* value = native_oidc_windows_result_value(claims);
    bool read = false;
    if (native_oidc_windows_result_status(claims) ==
            NATIVE_OIDC_WINDOWS_STATUS_SUCCESS &&
        value != nullptr) {
        try {
            JsonObject object{nullptr};
            read = JsonObject::TryParse(winrt::to_hstring(std::string_view(value)), object) &&
                   object.GetNamedString(L"iss") == L"https://issuer.example" &&
                   object.GetNamedString(L"sub") == L"user-123";
        } catch (const winrt::hresult_error&) {
            read = false;
        }
    }
    if (!read) {
        std::fprintf(stderr, "unexpected ID Token claims result: %s\n",
                     value == nullptr ? "(null)" : value);
    }
    native_oidc_windows_result_free(claims);
    return read;
}

// A store in process memory, for this check only: a real host uses protected
// storage. No exception may leave a callback.
struct MemoryStore {
    std::map<std::string, std::string> entries;
    bool fail_next_save = false;
    bool fail_next_delete = false;

    NativeOidcWindowsStateStore callbacks() {
        return NativeOidcWindowsStateStore{this, &load, &save, &remove};
    }

    static int32_t load(void* context, const char* key, NativeOidcWindowsLoadedValue* loaded) {
        try {
            const auto& entries = static_cast<MemoryStore*>(context)->entries;
            const auto entry = entries.find(key);
            if (entry != entries.end()) {
                native_oidc_windows_loaded_value_set(loaded, entry->second.c_str());
            }
            return NATIVE_OIDC_WINDOWS_STORE_STATUS_SUCCESS;
        } catch (const std::exception&) {
            return NATIVE_OIDC_WINDOWS_STORE_STATUS_OTHER;
        }
    }

    static int32_t save(void* context, const char* key, const char* state_json) {
        try {
            auto* store = static_cast<MemoryStore*>(context);
            if (store->fail_next_save) {
                store->fail_next_save = false;
                return NATIVE_OIDC_WINDOWS_STORE_STATUS_UNAVAILABLE;
            }
            store->entries[key] = state_json;
            return NATIVE_OIDC_WINDOWS_STORE_STATUS_SUCCESS;
        } catch (const std::exception&) {
            return NATIVE_OIDC_WINDOWS_STORE_STATUS_OTHER;
        }
    }

    static int32_t remove(void* context, const char* key) {
        try {
            auto* store = static_cast<MemoryStore*>(context);
            if (store->fail_next_delete) {
                store->fail_next_delete = false;
                return NATIVE_OIDC_WINDOWS_STORE_STATUS_UNAVAILABLE;
            }
            store->entries.erase(key);
            return NATIVE_OIDC_WINDOWS_STORE_STATUS_SUCCESS;
        } catch (const std::exception&) {
            return NATIVE_OIDC_WINDOWS_STORE_STATUS_OTHER;
        }
    }

    bool saved(const char* text) const {
        const auto entry = entries.find("account");
        return entry != entries.end() && entry->second.find(text) != std::string::npos;
    }
};

// Checks the status and the store status of a result, and frees it.
bool returns(NativeOidcWindowsResult* result, int32_t status, int32_t store_status,
             const char* operation) {
    const bool expected = native_oidc_windows_result_status(result) == status &&
                          native_oidc_windows_result_store_status(result) == store_status;
    if (!expected) {
        const char* value = native_oidc_windows_result_value(result);
        std::fprintf(stderr, "unexpected %s result: %s\n", operation,
                     value == nullptr ? "(null)" : value);
    }
    native_oidc_windows_result_free(result);
    return expected;
}

bool succeeds(NativeOidcWindowsResult* result, const char* operation) {
    return returns(result, NATIVE_OIDC_WINDOWS_STATUS_SUCCESS,
                   NATIVE_OIDC_WINDOWS_STORE_STATUS_SUCCESS, operation);
}

// Runs a session with a host-supplied store: save, restore, refresh, a failed
// save after a refresh, the retry, a failed sign-out delete and its retry,
// and local sign-out. The refreshes must match the stored-session steps of
// ../mock-provider/Program.cs.
bool runs_a_stored_session(const std::string& base_url) {
    MemoryStore store;
    const NativeOidcWindowsStateStore callbacks = store.callbacks();
    if (!succeeds(native_oidc_windows_check_state_store_conformance(&callbacks, "check"),
                  "store conformance")) {
        return false;
    }

    NativeOidcWindowsStoredSession* session = nullptr;
    bool passed =
        succeeds(native_oidc_windows_stored_session_restore(&callbacks, "account", &session),
                 "restore of a missing entry") &&
        session == nullptr &&
        succeeds(native_oidc_windows_stored_session_create(
                     &callbacks, "account",
                     "{\"token_response\":{\"access_token\":\"session-access-1\","
                     "\"token_type\":\"Bearer\",\"refresh_token\":\"session-refresh-1\"}}",
                     &session),
                 "create") &&
        native_oidc_windows_stored_session_has_unsaved_changes(session) == 1 &&
        succeeds(native_oidc_windows_stored_session_save(session), "save") &&
        store.saved("session-refresh-1");
    native_oidc_windows_stored_session_free(session);
    session = nullptr;
    if (!passed) {
        std::fprintf(stderr, "the stored session was not created and saved\n");
        return false;
    }

    const std::string request =
        "{\"authorization_endpoint\":\"" + base_url + "/authorize\","
        "\"token_endpoint\":\"" + base_url + "/token\","
        "\"client_id\":\"consumer\"}";
    NativeOidcWindowsCancellationHandle* cancellation =
        native_oidc_windows_cancellation_new();
    passed = succeeds(native_oidc_windows_stored_session_restore(&callbacks, "account", &session),
                      "restore") &&
             session != nullptr &&
             succeeds(native_oidc_windows_stored_session_refresh(session, request.c_str(),
                                                                 cancellation),
                      "stored-session refresh") &&
             store.saved("session-refresh-2");
    if (passed) {
        store.fail_next_save = true;
        passed = returns(native_oidc_windows_stored_session_refresh(session, request.c_str(),
                                                                    cancellation),
                         NATIVE_OIDC_WINDOWS_STORED_SESSION_STATUS_REFRESHED_BUT_NOT_SAVED,
                         NATIVE_OIDC_WINDOWS_STORE_STATUS_UNAVAILABLE,
                         "stored-session refresh with a failing save") &&
                 store.saved("session-refresh-2") &&
                 succeeds(native_oidc_windows_stored_session_save(session), "save retry") &&
                 store.saved("session-refresh-3") &&
                 // The first delete fails: the session is signed out, but the
                 // entry remains, and the delete can be retried.
                 ((store.fail_next_delete = true),
                  returns(native_oidc_windows_stored_session_sign_out(session),
                          NATIVE_OIDC_WINDOWS_STORED_SESSION_STATUS_STORE_FAILED,
                          NATIVE_OIDC_WINDOWS_STORE_STATUS_UNAVAILABLE,
                          "sign-out with a failing delete")) &&
                 !store.entries.empty() &&
                 succeeds(native_oidc_windows_stored_session_sign_out(session), "sign-out retry") &&
                 store.entries.empty() &&
                 returns(native_oidc_windows_stored_session_state(session),
                         NATIVE_OIDC_WINDOWS_STORED_SESSION_STATUS_SIGNED_OUT,
                         NATIVE_OIDC_WINDOWS_STORE_STATUS_SUCCESS, "state after sign-out");
    }
    if (!passed) {
        std::fprintf(stderr, "the stored-session flow failed\n");
    }
    native_oidc_windows_stored_session_free(session);
    native_oidc_windows_cancellation_free(cancellation);
    return passed;
}

}  // namespace

int main(int argc, char** argv) {
    if (argc != 2) {
        std::fprintf(stderr, "usage: native_oidc_release_consumer <mock provider base URL>\n");
        return 2;
    }
    if (!refresh_and_revoke(argv[1])) {
        return 1;
    }
    if (!runs_a_stored_session(argv[1])) {
        return 1;
    }
    if (!reads_id_token_claims()) {
        return 1;
    }

    NativeOidcWindowsCancellationHandle* cancellation =
        native_oidc_windows_cancellation_new();
    if (cancellation == nullptr) {
        return 1;
    }

    native_oidc_windows_cancellation_cancel(cancellation);

    // Invalid JSON must produce an error result for every operation,
    // regardless of the cancellation state.
    const char* invalid_request = "{\"client_id\":\"consumer\",}";

    NativeOidcWindowsRefreshResult* refresh =
        native_oidc_windows_refresh(invalid_request, cancellation);
    if (refresh == nullptr ||
        native_oidc_windows_result_status(refresh) !=
            NATIVE_OIDC_WINDOWS_STATUS_ERROR) {
        return 1;
    }
    native_oidc_windows_result_free(refresh);

    NativeOidcWindowsEndSessionResult* end_session =
        native_oidc_windows_end_session(invalid_request, cancellation);
    if (end_session == nullptr ||
        native_oidc_windows_result_status(end_session) !=
            NATIVE_OIDC_WINDOWS_STATUS_ERROR) {
        return 1;
    }
    native_oidc_windows_result_free(end_session);

    native_oidc_windows_cancellation_free(cancellation);
    return 0;
}
