// NativeOIDC Windows sample (C++): the authorization code + PKCE flow with
// the system browser and a loopback callback, against the published
// native-oidc-windows package.
//
// Usage: native_oidc_sample --client-id <id> [options]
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
// values themselves. See the Windows C++ user guide
// (../../../docs/windows-cpp-guide.md) for state persistence, refresh, and
// end-session.

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <charconv>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <exception>
#include <future>
#include <memory>
#include <mutex>
#include <optional>
#include <stdexcept>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

#include <winrt/Windows.Data.Json.h>
#include <winrt/Windows.Foundation.Collections.h>  // JsonObject::HasKey

#include "native_oidc_windows.h"

using winrt::Windows::Data::Json::JsonArray;
using winrt::Windows::Data::Json::JsonObject;
using winrt::Windows::Data::Json::JsonValue;
using winrt::Windows::Data::Json::JsonValueType;

namespace {

struct Config {
    // Discovery: set issuer and leave both endpoints empty. Explicit
    // configuration: set both endpoints. With explicit endpoints, an issuer
    // without jwks_uri is rejected when ID Tokens are validated; the sample
    // leaves issuer empty in explicit mode.
    std::string issuer;
    std::string authorization_endpoint;
    std::string token_endpoint;
    std::string client_id;
    std::string redirect_uri = "http://127.0.0.1/oauth/callback";
    std::vector<std::string> scopes = {"openid", "profile"};
    // The authorize call waits for the browser callback without a timeout of
    // its own, so the host always applies one (0: wait indefinitely).
    std::chrono::seconds timeout = std::chrono::minutes(5);
};

[[noreturn]] void usage(int exit_code) {
    const char* text =
        "Usage: native_oidc_sample --client-id <id> [options]\n"
        "\n"
        "  --issuer <url>                Discover the provider's endpoints (real provider)\n"
        "  --authorize-endpoint <url>    Explicit endpoints (the local mock provider);\n"
        "  --token-endpoint <url>        both required together\n"
        "  --redirect-uri <uri>           Default: http://127.0.0.1/oauth/callback\n"
        "  --scopes <list>               Comma- or space-separated; default: openid profile\n"
        "  --timeout-seconds <n>          Default: 300; 0 waits without a timeout\n"
        "  --help                        Show this help\n";
    if (exit_code == 0) {
        std::fputs(text, stdout);
    } else {
        std::fputs(text, stderr);
    }
    std::exit(exit_code);
}

std::vector<std::string> split_list(std::string_view value) {
    std::vector<std::string> items;
    size_t start = 0;
    while (start <= value.size()) {
        const size_t end = value.find_first_of(", \t", start);
        const size_t stop = end == std::string_view::npos ? value.size() : end;
        if (stop > start) {
            items.emplace_back(value.substr(start, stop - start));
        }
        if (end == std::string_view::npos) {
            break;
        }
        start = end + 1;
    }
    return items;
}

Config parse_arguments(int argc, char** argv) {
    Config config;
    for (int index = 1; index < argc; ++index) {
        const std::string_view argument = argv[index];
        const auto value = [&]() -> std::string_view {
            if (index + 1 >= argc) {
                std::fprintf(stderr, "%.*s requires a value\n", static_cast<int>(argument.size()),
                             argument.data());
                usage(2);
            }
            return argv[++index];
        };
        if (argument == "--help") {
            usage(0);
        } else if (argument == "--client-id") {
            config.client_id = value();
        } else if (argument == "--issuer") {
            config.issuer = value();
        } else if (argument == "--authorize-endpoint") {
            config.authorization_endpoint = value();
        } else if (argument == "--token-endpoint") {
            config.token_endpoint = value();
        } else if (argument == "--redirect-uri") {
            config.redirect_uri = value();
        } else if (argument == "--scopes") {
            config.scopes = split_list(value());
        } else if (argument == "--timeout-seconds") {
            const std::string_view text = value();
            long seconds = 0;
            const auto [parsed, failure] =
                std::from_chars(text.data(), text.data() + text.size(), seconds);
            if (failure != std::errc{} || parsed != text.data() + text.size() || seconds < 0) {
                std::fprintf(stderr, "--timeout-seconds needs a non-negative number\n");
                usage(2);
            }
            config.timeout = std::chrono::seconds(seconds);
        } else {
            std::fprintf(stderr, "unknown argument: %.*s\n", static_cast<int>(argument.size()),
                         argument.data());
            usage(2);
        }
    }
    if (config.client_id.empty()) {
        std::fprintf(stderr, "--client-id is required\n");
        usage(2);
    }
    const bool explicit_endpoints =
        !config.authorization_endpoint.empty() || !config.token_endpoint.empty();
    if (explicit_endpoints &&
        (config.authorization_endpoint.empty() || config.token_endpoint.empty())) {
        std::fprintf(stderr, "--authorize-endpoint and --token-endpoint are required together\n");
        usage(2);
    }
    if (!config.issuer.empty() && explicit_endpoints) {
        std::fprintf(stderr, "use either --issuer (discovery) or explicit endpoints, not both\n");
        usage(2);
    }
    if (config.scopes.empty()) {
        std::fprintf(stderr, "--scopes must not be empty\n");
        usage(2);
    }
    return config;
}

void set_string(JsonObject& object, std::wstring_view name, std::string_view utf8) {
    object.SetNamedValue(name, JsonValue::CreateStringValue(winrt::to_hstring(utf8)));
}

std::string authorization_request(const Config& config) {
    JsonObject request;
    if (!config.issuer.empty()) {
        set_string(request, L"issuer", config.issuer);
    }
    if (!config.authorization_endpoint.empty()) {
        set_string(request, L"authorization_endpoint", config.authorization_endpoint);
        set_string(request, L"token_endpoint", config.token_endpoint);
    }
    set_string(request, L"client_id", config.client_id);
    set_string(request, L"redirect_uri", config.redirect_uri);
    JsonArray scopes;
    for (const std::string& scope : config.scopes) {
        scopes.Append(JsonValue::CreateStringValue(winrt::to_hstring(scope)));
    }
    request.SetNamedValue(L"scopes", scopes);
    request.SetNamedValue(L"additional_parameters", JsonArray());
    request.SetNamedValue(L"additional_token_parameters", JsonArray());
    return winrt::to_string(request.Stringify());
}

// The cancellation handle of the running sign-in, so the console handler can
// cancel it. g_cancellation_mutex guards the pointer: the handler only reads
// it and calls into the DLL while holding the lock, and the handle's deleter
// only frees it after unpublishing under the same lock, so a Ctrl+C that
// races with shutdown can never reach a freed handle. Set before the handler
// is installed; the handler only runs while the process is alive.
std::mutex g_cancellation_mutex;
NativeOidcWindowsCancellationHandle* g_cancellation = nullptr;

struct CancellationDeleter {
    void operator()(NativeOidcWindowsCancellationHandle* handle) const noexcept {
        {
            std::lock_guard<std::mutex> lock(g_cancellation_mutex);
            g_cancellation = nullptr;
        }
        native_oidc_windows_cancellation_free(handle);
    }
};
using CancellationPtr = std::unique_ptr<NativeOidcWindowsCancellationHandle, CancellationDeleter>;

// The sample uses the result API names of the published v0.9.0 package
// (NativeOidcWindowsAuthorizationResult,
// native_oidc_windows_authorization_result_*, NATIVE_OIDC_WINDOWS_AUTHORIZATION_*),
// because that is the documented default package. v0.10.0 renamed them
// (NativeOidcWindowsResult, native_oidc_windows_result_*,
// NATIVE_OIDC_WINDOWS_STATUS_*) and keeps the v0.9.0 names as deprecated
// aliases, so the same source builds against both.
struct ResultDeleter {
    void operator()(NativeOidcWindowsAuthorizationResult* result) const noexcept {
        native_oidc_windows_authorization_result_free(result);
    }
};
using ResultPtr = std::unique_ptr<NativeOidcWindowsAuthorizationResult, ResultDeleter>;

enum class OperationStatus { Success, Error, Cancelled };

struct OperationResult {
    OperationStatus status = OperationStatus::Error;
    // Success: the authentication-state JSON. Error and Cancelled: the
    // diagnostic text, which is untrusted and shown as-is, never acted on.
    std::string value;
};

// Copies the status and value, then frees the result.
OperationResult take_result(NativeOidcWindowsAuthorizationResult* raw) {
    const ResultPtr result(raw);
    if (!result) {
        return {OperationStatus::Error, "the operation returned no result"};
    }
    const char* value = native_oidc_windows_authorization_result_value(result.get());
    std::string copy = value != nullptr ? value : "";
    switch (native_oidc_windows_authorization_result_status(result.get())) {
    case NATIVE_OIDC_WINDOWS_AUTHORIZATION_SUCCESS:
        return {OperationStatus::Success, std::move(copy)};
    case NATIVE_OIDC_WINDOWS_AUTHORIZATION_CANCELLED:
        return {OperationStatus::Cancelled, std::move(copy)};
    default:
        return {OperationStatus::Error, std::move(copy)};
    }
}

// Joins the worker thread on every exit path from the block that uses it:
// future.get() rethrows the exception the worker stored, and destroying a
// joinable std::thread calls std::terminate before the outer error handler
// can run.
struct WorkerJoiner {
    std::thread& worker;

    ~WorkerJoiner() {
        if (worker.joinable()) {
            worker.join();
        }
    }
};

BOOL WINAPI console_handler(DWORD event) {
    switch (event) {
    case CTRL_C_EVENT:
    case CTRL_BREAK_EVENT: {
        // Stop the wait for the browser callback. The browser window stays
        // open; cancellation cannot close it. The lock keeps the handle alive
        // for the duration of the call: the deleter unpublishes the pointer
        // under this same lock before freeing the handle.
        std::lock_guard<std::mutex> lock(g_cancellation_mutex);
        if (g_cancellation != nullptr) {
            native_oidc_windows_cancellation_cancel(g_cancellation);
        }
        return TRUE;
    }
    default:
        return FALSE;
    }
}

// The field's text for any JSON type, or nothing when absent. Windows.Data.Json
// stores numbers as double, so an integer is printed without a trailing ".0".
std::optional<std::string> optional_field_text(const JsonObject& object,
                                               std::wstring_view name) {
    if (!object.HasKey(name)) {
        return std::nullopt;
    }
    const auto value = object.GetNamedValue(name);
    switch (value.ValueType()) {
    case JsonValueType::String:
        return winrt::to_string(value.GetString());
    case JsonValueType::Number: {
        const double number = value.GetNumber();
        const long long integer = static_cast<long long>(number);
        if (static_cast<double>(integer) == number) {
            return std::to_string(integer);
        }
        return std::to_string(number);
    }
    case JsonValueType::Boolean:
        return value.GetBoolean() ? std::string("true") : std::string("false");
    case JsonValueType::Null:
        return std::nullopt;  // null when absent
    case JsonValueType::Object:
        return std::string("<object>");
    case JsonValueType::Array:
        return std::string("<array>");
    default:
        return std::nullopt;
    }
}

// Prints the authentication-state JSON's shape: the token response's field
// names, with the token values themselves never printed (the guide's rule:
// do not log tokens or the state JSON). The state is the SDK's format:
// token_response holds the tokens, expires_at is the absolute access-token
// expiry in Unix seconds. See the ABI reference
// (docs/windows-api.md#request-and-response-fields).
void print_state(std::string_view state_json) {
    const JsonObject state = JsonObject::Parse(winrt::to_hstring(state_json));
    std::printf("Signed in.\n");
    if (state.HasKey(L"token_response")) {
        const JsonObject token = state.GetNamedObject(L"token_response");
        for (const wchar_t* name : {L"token_type", L"expires_in", L"scope"}) {
            const std::optional<std::string> value = optional_field_text(token, name);
            std::printf("  %ls: %s\n", name, value.has_value() ? value->c_str() : "(none)");
        }
        for (const wchar_t* name : {L"access_token", L"refresh_token", L"id_token"}) {
            const bool present = token.HasKey(name) &&
                                 token.GetNamedValue(name).ValueType() != JsonValueType::Null;
            std::printf("  %ls: %s\n", name, present ? "(present, not shown)" : "(none)");
        }
    }
    if (state.HasKey(L"expires_at") &&
        state.GetNamedValue(L"expires_at").ValueType() == JsonValueType::Number) {
        // Windows.Data.Json stores numbers as double; Unix seconds fit exactly.
        std::printf("  expires_at: %lld\n",
                    static_cast<long long>(state.GetNamedNumber(L"expires_at")));
    }
    std::printf("The sample keeps no state: run it again to sign in again.\n");
}

}  // namespace

int main(int argc, char** argv) {
    try {
        const Config config = parse_arguments(argc, argv);
        const std::string request = authorization_request(config);

        // The operations block: run authorize on a worker thread and keep the
        // request and the cancellation handle alive until it returns.
        CancellationPtr cancellation(native_oidc_windows_cancellation_new());
        if (!cancellation) {
            throw std::runtime_error("could not create a cancellation handle");
        }
        {
            std::lock_guard<std::mutex> lock(g_cancellation_mutex);
            g_cancellation = cancellation.get();
        }
        if (!SetConsoleCtrlHandler(console_handler, TRUE)) {
            throw std::runtime_error("SetConsoleCtrlHandler failed");
        }

        std::promise<OperationResult> promise;
        std::future<OperationResult> future = promise.get_future();
        std::thread worker([&promise, &request, cancellation = cancellation.get()] {
            try {
                promise.set_value(take_result(
                    native_oidc_windows_authorize(request.c_str(), cancellation)));
            } catch (...) {
                promise.set_exception(std::current_exception());
            }
        });
        // Declared after the worker: its destructor joins the worker before
        // the promise, the request, and the cancellation handle are destroyed,
        // on every exit path (including the rethrow from future.get()).
        const WorkerJoiner join_worker{worker};

        OperationResult result;
        if (config.timeout.count() > 0) {
            if (future.wait_for(config.timeout) == std::future_status::ready) {
                result = future.get();
            } else {
                // The timeout elapsed: cancel and still wait for the call to
                // return, so the handle is never freed while the DLL uses it.
                native_oidc_windows_cancellation_cancel(cancellation.get());
                result = future.get();
            }
        } else {
            result = future.get();
        }

        switch (result.status) {
        case OperationStatus::Success:
            print_state(result.value);
            return 0;
        case OperationStatus::Cancelled:
            std::fprintf(stderr, "Sign-in was cancelled or timed out: %s\n", result.value.c_str());
            std::fprintf(stderr,
                         "Cancellation stops the wait; it cannot close the browser window.\n");
            return 1;
        default:
            std::fprintf(stderr, "Sign-in failed: %s\n", result.value.c_str());
            std::fprintf(stderr,
                         "Check the provider configuration and the redirect URI registered "
                         "for the client.\n");
            return 1;
        }
    } catch (const std::exception& error) {
        std::fprintf(stderr, "%s\n", error.what());
    } catch (const winrt::hresult_error& error) {
        std::fprintf(stderr, "%s\n", winrt::to_string(error.message()).c_str());
    }
    return 1;
}