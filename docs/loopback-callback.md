# Loopback callback listener specification

Desktop authorization receives its callback on a loopback HTTP listener
(`http://127.0.0.1:<port>/...` or `http://[::1]:<port>/...`). Two
independent implementations exist:

- Windows: Rust, [`src/windows/loopback.rs`](../src/windows/loopback.rs)
  (`parse_redirect_template`, `wait_for_callback`,
  `handle_callback_connection`, `parse_callback_request`), driven by
  `authorize_with_browser` and `end_session_with_browser` in
  [`src/windows/ops.rs`](../src/windows/ops.rs).
- macOS: Swift, `MacOSAuthorizationAdapter` and `LoopbackHTTPListener` in
  [`Sources/NativeOIDC/MacOSAuthorizationAdapter.swift`](../Sources/NativeOIDC/MacOSAuthorizationAdapter.swift).

This document is the shared specification for both. A change to either
listener must keep it true, or update it together with the other
implementation. The listener only routes the HTTP request: the callback URL
it returns is validated by the Rust core (`parse_redirect` on the
authorization or end-session session: redirect URI match, fragment, state,
query encoding, duplicate parameters, and — on authorization sessions only —
the `iss` check: an `iss` that does not exactly equal the configured issuer
is rejected, as is a callback without `iss` when the discovery metadata
says the authorization server supports the parameter or the host
configuration requires it; RFC 9207 §2.4). That
validation is shared and is not repeated here.

Where the two implementations currently disagree, the specification below
states the common behavior, and the difference is listed under
[Known differences](#known-differences).

## Specification

### Address, port, and redirect URI template

- The caller supplies a redirect URI template of the form
  `http://127.0.0.1/<path>[?<query>]` or `http://[::1]/<path>[?<query>]`
  (RFC 8252 §7.3 defines the IPv6 loopback form). The template must use the
  `http` scheme and the host `127.0.0.1` or `[::1]`, and must not contain a
  port, user information, or a fragment. `localhost`, other addresses, and
  `https` are rejected before the listener is created. An empty path becomes
  `/`. The portable form spells the host exactly `127.0.0.1` or `[::1]` and
  has no port at all: Windows also accepts the explicit default port `:80`
  (D11) and other spellings of the same address, such as `127.1` or
  `[0:0:0:0:0:0:0:1]` (D12).
- The listener binds TCP on the template's loopback address — `127.0.0.1`
  (IPv4 only) or `::1` (IPv6 only) — with a port chosen by the operating
  system, so each operation gets its own unused port.
- The bound port is substituted into the template, and that URI is sent as
  `redirect_uri` (or `post_logout_redirect_uri`). The listener is ready before
  the browser is opened, so the callback cannot arrive before it is listening.
- Each operation has its own listener. Two concurrent operations never share
  a port, a callback, or a cancellation.

### Provider requirement: any port

Because the port changes with each operation, the provider must accept any
port in a loopback redirect URI. [RFC 8252 section 7.3](https://www.rfc-editor.org/rfc/rfc8252#section-7.3)
requires this of authorization servers, but not every provider does it. The
adapters have no fixed-port option, so desktop authorization cannot complete
with a provider that compares the port with the registered URI.

Such a provider usually shows a redirect URI error in the browser and does not
return to the app. The app receives no error, and its wait continues until the
host cancels it.

Known result: Auth0 rejected every port that was not registered, with
"Callback URL mismatch", when it was checked on 2026-12-26
([#484](https://github.com/ProjectFlora/NativeOIDC/issues/484)). Keycloak and
Microsoft Entra ID accepted a dynamic port. See the
[recorded results](live-idp-interoperability.md#recorded-results). iOS/iPadOS
and Android do not use loopback redirects, so this does not affect them.

### Routing a request

- The listener reads until the received bytes contain `\r\n\r\n`, and only
  the bytes before the first `\r\n\r\n` (the request line and headers) are
  parsed. 16 KiB (16384 bytes) is a read threshold, not an exact size limit:
  after each read, the listener first looks for the terminator in
  everything received so far, and only reads again while the total is below
  16 KiB. A final read can therefore take the total past 16 KiB and still be
  parsed, and bytes after the terminator that arrived in the same read (such
  as a body) are ignored.
  - Windows reads at most 1 KiB at a time, so it receives at most
    17407 bytes (`MAX_REQUEST_SIZE` + 1023) before it gives up.
  - macOS reads up to 16 KiB at a time (`maximumRequestSize`), so it can
    receive up to 32767 bytes before it gives up.
  - When the threshold is reached without a terminator, the request is
    answered with `400 Bad Request` and the wait continues.
- The request target's path (the part before `?`) is compared with the
  template's path. The comparison is exact and case-sensitive on the
  percent-encoded form; the query is not part of routing.
- A request whose path does not match is **unrelated**: the listener answers
  it with an error (`404 Not Found`, or `400 Bad Request` when the request
  could not be read as a request at all) and keeps waiting. Browsers commonly
  send such requests, such as `/favicon.ico`.

### Malformed requests

A request is handled according to whether its path matches.

| Request | Response | Effect on the operation |
| --- | --- | --- |
| No `\r\n\r\n` once the read threshold is reached, or the peer closes or fails before sending complete headers | `400 Bad Request` (if the peer is still connected) | None; keep waiting |
| Unreadable request line (see differences for what each implementation rejects here) | `400 Bad Request` | None; keep waiting |
| Path does not match | `404 Not Found` | None; keep waiting |
| Path matches, but the method is not `GET` or the version is not `HTTP/1.0` / `HTTP/1.1` | `400 Bad Request` | **Terminal**: the operation fails with a malformed-callback error |
| Path matches, but there is not exactly one `Host` header equal to the bound authority (`127.0.0.1:<port>` or `[::1]:<port>`) | `400 Bad Request` | **Terminal** |
| Path matches, but the callback URL cannot be built from the target | `400 Bad Request` | **Terminal** |
| Path matches and the request is well formed | `200 OK`, body `Authorization complete. You may close this window.` | The callback URL is returned for core validation |

A matching request is terminal even when it is malformed, so that a broken
callback fails the operation instead of leaving it waiting until it is
cancelled. The decision depends only on parsing; whether the browser reads
the error page does not change it. Every response is `text/plain;
charset=utf-8` with `Connection: close`, and the connection is closed after
the response.

### Slow and duplicate connections

- Connections are handled concurrently. A connection that sends nothing, or
  only part of its headers, does not block a later matching callback.
- Each handled connection has its own header timeout: a connection that
  has not sent complete headers 5 seconds after the listener started
  handling it is closed without a response, and the wait continues (Windows `CALLBACK_REQUEST_TIMEOUT`, macOS
  `defaultHeaderTimeout`).
  - Windows applies the timeout to the whole handling of the connection,
    including writing the response; macOS stops it once the headers are
    complete or a `400` for incomplete headers has been decided. The
    response is a few hundred bytes, so this does not change the result for
    a client that sends complete headers.
- At most 32 connections are handled at a time (Windows
  `MAX_CALLBACK_CONNECTIONS`, macOS `defaultMaximumConnections`). Further
  connections are not refused: they wait in the accept queue until a
  handled connection finishes (its response is sent, the peer is gone, or
  the header timeout closes it). The timeout is per connection, not a bound
  on the callback: a callback queued behind more incomplete connections
  than there are slots can wait for more than one timeout, because the
  connections ahead of it take the freed slots first.
  - macOS keeps them waiting with `NWListener.newConnectionLimit`, which the
    listener sets from its own count of handled and waiting connections
    whenever a connection finishes, rather than incrementing it, so that a
    delivery racing with that write cannot leave extra credits behind. A
    connection delivered while 32 are already handled waits, unstarted, for
    the next free slot; at most 32 wait this way, and any further one is
    closed without a response.
- Exactly one matching request completes the wait. Other connections that
  are still open at that point are closed, and no later connection is
  accepted. Which request wins when matching requests overlap differs (D8):
  - Windows: each connection writes its response before it reports its
    result, and `wait_for_callback` takes the first result it collects from
    its `JoinSet`. Overlapping matching requests can each have received a
    response by then, and the winner is the connection whose handling
    finished first, not necessarily the one parsed first.
  - macOS: the listener actor handles parsed requests one at a time. The
    first matching request parsed wins: the listener stops, the other
    connections are closed without a response, and only the winner gets a
    response.
- The port is released once the winning request has been handled, before
  the callback is validated and before the code exchange. A second
  identical callback, for example from a browser retry, cannot connect.

### Cancellation

- Cancelling the operation while it is waiting for a matching request stops
  the wait immediately with the cancelled error, closes every open
  connection, and releases the port.
- On macOS, once a matching request has been parsed, the listener has
  already stopped and is sending that request's response; cancelling at
  that point does not interrupt the send, and the result is delivered when
  the send completes. After a successful callback result, the adapter
  checks cancellation and returns the cancelled error if it was requested
  (see the next items). A malformed matching callback still fails with its
  listener error (`malformedLoopbackRequest`), even if cancellation arrived
  during the send. On Windows,
  cancellation is observed while a response is being written, because the
  wait selects on it first.
- Cancellation before the wait starts ends the operation with the cancelled
  error without accepting a callback.
- After the listener has returned a well-formed callback URL, the result
  depends on the platform:
  - macOS checks cancellation right after the callback, before core
    validation (`parseRedirect`), so cancellation at that point returns the
    cancelled error.
  - Windows authorization validates the callback (`parse_redirect`) before
    the cancellation-aware code exchange. If the callback fails core
    validation (for example a state mismatch), that error is returned even
    if cancellation arrived in between. Otherwise the code exchange observes
    the cancellation and returns the cancelled error.
  - The Windows end-session operation has no step after the callback
    validation, so cancellation at that point does not change its result.
- Cancelling one operation does not affect another operation's listener.

## Implementation and test map

Rust tests are in the `tests` modules of `src/windows/loopback.rs` and
`src/windows/ops.rs`, run by `cargo test --lib` on the
`x86_64-pc-windows-msvc` CI job. Swift checks are XCTest cases in
[`SwiftTests/NativeOIDCTests/MacOSAuthorizationAdapterTests.swift`](../SwiftTests/NativeOIDCTests/MacOSAuthorizationAdapterTests.swift),
run by `swift test` in [`scripts/check-spm-package.sh`](../scripts/check-spm-package.sh),
and the full flow in
[`native/apple/MacOSAuthorizationFlowSmoke.swift`](../native/apple/MacOSAuthorizationFlowSmoke.swift),
run by [`scripts/check-apple-adapters.sh`](../scripts/check-apple-adapters.sh).
Both run on the macOS CI job.

| Item | Rust implementation | Rust test | Swift implementation | Swift check |
| --- | --- | --- | --- | --- |
| Template validation | `parse_redirect_template` | `redirect_template_accepts_ipv4_loopback_and_rejects_other_hosts_or_ports` (accepted form, `localhost`, a non-default port, `https`), `redirect_template_follows_the_specification_cases` (empty path, query, other addresses, user information, a fragment; D11 and D12 accepted), `redirect_template_accepts_ipv6_loopback` (`[::1]` accepted form and empty path, IPv6 D11 and D12, an IPv6 port, `[::2]`, user information, a fragment rejected) | `MacOSAuthorizationAdapter.loopbackRedirectComponents` | `testRedirectTemplateAcceptsIPv4LoopbackWithoutPort` (accepted form, empty path, query), `testRedirectTemplateAcceptsIPv6LoopbackWithoutPort` (the `[::1]` accepted form, empty path, query), `testRedirectTemplateRejectsFormsTheSpecificationRejects` (`localhost`, other addresses, `https`, a port, user information, a fragment; D11 and D12 rejected, including the IPv6 port and `[0:0:0:0:0:0:0:1]` forms) |
| Bind the template's loopback address with an OS-chosen port | `bind_loopback_listener`, `authorize_with_browser`, `end_session_with_browser` (`TcpListener::bind`) | `bind_loopback_listener_selects_the_address_family_of_the_template`, `independent_loopback_operations_keep_callbacks_and_cancellation_separate` | `LoopbackHTTPListener.init` (`bindIPv6`, `requiredLocalEndpoint`, `acceptLocalOnly`), `start` | `testIndependentListenersBindDifferentPortsAndCancelSeparately`, `testIPv6ListenerDeliversCallbackWithBracketedHost` |
| Port substituted into the redirect URI, listener ready before the browser opens | `authorize_with_browser`, `end_session_with_browser` | `authorization_opens_external_url_and_exchanges_validated_callback`, `authorization_completes_over_an_ipv6_loopback_listener`, `end_session_with_redirect_validates_callback` | `MacOSAuthorizationAdapter.authorize` | `main` (full flow against `MacOSMockOAuthProvider`) |
| Header read and read threshold | `read_request_headers` (`read_decision`, `MAX_REQUEST_SIZE`) | `read_threshold_rejects_unterminated_request_and_the_wait_continues` (socket: `400` at exactly 16 KiB, then the wait delivers a later callback), `read_decision_decides_threshold_and_final_read_from_controlled_chunks` (controlled chunks: the threshold reached, a terminator in the read that takes the total past 16 KiB, a terminator split across reads, the Windows maximum read and received sizes) | `LoopbackHTTPListener.receive`, `received` (`readDecision`, `maximumRequestSize`) | `testReadThresholdRejectsUnterminatedRequestAndTheWaitContinues` (socket), `testReadDecisionDecidesThresholdAndFinalReadFromControlledChunks` (controlled chunks, including the macOS maximum delivery and received sizes) |
| Unrelated path: `404`, keep waiting | `parse_callback_request` (`Unrelated`), `handle_callback_connection` | `ignores_unrelated_paths_then_accepts_matching_callback` | `LoopbackHTTPListener.received` (`respond(status: 404, ...)`) | `testListenerDeliversCallbackDespiteStalledConnectionAndWrongPath` (`/favicon.ico`) |
| Matching but malformed: terminal | `parse_callback_request` (`Malformed { matches_path: true }`), `handle_callback_connection` | `matching_callback_with_invalid_host_is_terminal`, `ipv6_listener_with_a_wrong_host_header_is_terminal` | `LoopbackHTTPListener.received` (`completeCallback(.failure(...))`) | `testMatchingCallbackWithInvalidHostFailsTheWait`, `testIPv6ListenerWithIPv4HostHeaderFailsTheWait` |
| Matching callback: `200`, URL returned | `parse_callback_request` (`Matching`) | `ignores_unrelated_paths_then_accepts_matching_callback`, `ipv6_listener_delivers_callback_with_bracketed_host` (the bracketed `[::1]:<port>` callback URL) | `LoopbackHTTPListener.received`, `completeCallback`, `resolveCallback` | `testListenerDeliversCallbackDespiteStalledConnectionAndWrongPath`, `testIPv6ListenerDeliversCallbackWithBracketedHost` |
| Core validation of the returned URL | `authorize_with_browser` (`parse_redirect`) | `authorization_opens_external_url_and_exchanges_validated_callback`, `integrated_authorize_rejects_a_callback_with_a_mismatched_iss` | `MacOSAuthorizationAdapter.authorize` (`parseRedirect`) | `testStateMismatchIsRejectedAndAdapterCanBeReused` |
| Slow connection does not block | `wait_for_callback` (`JoinSet`, `CALLBACK_REQUEST_TIMEOUT`) | `stalled_connection_does_not_block_matching_callback` | Independent `NWConnection` per request | `testListenerDeliversCallbackDespiteStalledConnectionAndWrongPath` (stalled socket) |
| Header timeout: closed without a response, keep waiting | `wait_for_callback` (`CALLBACK_REQUEST_TIMEOUT`) | Not covered | `LoopbackHTTPListener.handle`, `headerTimeoutElapsed` (`defaultHeaderTimeout`) | `testStalledConnectionIsClosedAfterHeaderTimeoutAndCallbackStillSucceeds`, `testListenerUsesTheSpecifiedHeaderTimeoutAndConnectionLimit` |
| At most 32 connections handled; further connections wait | `wait_for_callback` (`MAX_CALLBACK_CONNECTIONS`) | Not covered | `LoopbackHTTPListener.init` (`newConnectionLimit`), `accept`, `remove` (`defaultMaximumConnections`) | `testConnectionsPastTheLimitDoNotPreventTheCallback` (slots fill to 32; the callback is handled only after a header timeout), `testListenerUsesTheSpecifiedHeaderTimeoutAndConnectionLimit` |
| Duplicate connections: one callback, port released | `wait_for_callback` (`abort_all`, listener dropped on return) | `duplicate_connections_return_one_callback_and_release_the_port`, `stalled_connection_does_not_block_matching_callback` | `LoopbackHTTPListener.completeCallback` | `testCompletedListenerRefusesAnotherCallback` (a second request after the callback fails to connect; overlapping matching requests are not covered) |
| Cancellation | `wait_for_callback`, `read_request_headers` (`cancellation.cancelled()`) | `cancellation_stops_the_loopback_callback_wait`, `independent_loopback_operations_keep_callbacks_and_cancellation_separate` | `LoopbackHTTPListener.cancel`, `MacOSAuthorizationAdapter.cancel`, `authorize` (`onCancel`, `isCancelled()` check) | `testCancelledListenerRefusesToStart`, `testCancellingListenerFailsPendingCallbackWait` |
| Cancellation isolated per operation | Separate `CancellationHandle` per call | `independent_loopback_operations_keep_callbacks_and_cancellation_separate` | One listener per `authorize` call; one active call per adapter | `testIndependentListenersBindDifferentPortsAndCancelSeparately` (the other listener's pending wait still delivers its callback) |

These checks drive the listener with a simulated browser (a closure or a
direct HTTP client). They do not open the real system browser.

## Known differences

The two implementations currently differ in the following cases. None of
them changes the result of a normal browser callback; they matter for
unusual or hostile local clients and for future changes. Each is a candidate
for a follow-up issue that aligns the implementations. Aligning a difference
that changes the URI acceptance contract, such as the D9 path normalization,
must be done in a pull request that can verify compatibility and both
operating systems' behavior.

| # | Case | Windows (Rust) | macOS (Swift) |
| --- | --- | --- | --- |
| D3 | Matching path with a header line that has no `:` | Terminal (`400`) | The line is ignored; the request can succeed |
| D4 | Request line with more than three tokens, such as `GET /callback HTTP/1.1 extra` | Rejected before routing: `400`, keep waiting | Routed by path: terminal `400` when the path matches |
| D5 | Request-line separators | Any whitespace (`split_whitespace`) | Space only |
| D6 | Target that does not start with `/` (for example the absolute form `http://127.0.0.1:<port>/callback`), or that contains `#` | `400`, keep waiting | Not starting with `/`: treated as an unrelated path (`404`). Matching path with `#`: returned as the callback, which the core rejects because of the fragment, so the operation fails |
| D7 | Header encoding | Must be UTF-8, otherwise `400`, keep waiting | Decoded as ASCII, otherwise `400`, keep waiting |
| D8 | Winner among overlapping matching requests, and when the listener stops accepting | The connection whose handling (including writing its response) finished first wins; overlapping matching requests can all have received a response. The listener stops after the winner's response is written | The first matching request parsed wins and only it gets a response. The listener stops as soon as that request is parsed, before its response is written; cancellation during that send waits for it to complete |
| D9 | Path comparison against the template | The template path as normalized by the `url` crate (dot segments removed, characters percent-encoded) | `URLComponents.percentEncodedPath` as written in the template, without normalization. A template path with `.` or `..` segments can therefore never match on macOS, because browsers remove dot segments before sending the request |
| D10 | Loopback post-logout redirect | Supported: `end_session_with_browser` uses the same listener | Not provided by `MacOSAuthorizationAdapter` |
| D11 | Template with the explicit default port, such as `http://127.0.0.1:80/callback` | Accepted: `Url::parse` drops the default port, so `redirect.port()` is `None`, and the OS-chosen port replaces it. The tests reject only a non-default port (`:8080`) | Rejected: `URLComponents.port` is `80` |
| D12 | Template host spelled differently from `127.0.0.1` or `[::1]`, such as `127.1`, `0x7f.0.0.1`, or `[0:0:0:0:0:0:0:1]` | Accepted: `Url::parse` canonicalizes the address before `parse_redirect_template` compares `host_str()`, and the redirect URI sent uses the canonical spelling | Rejected: `URLComponents.host` is compared as written |

D1 (header timeout) and D2 (connection limit) were aligned in
[#366](https://github.com/ProjectFlora/NativeOIDC/issues/366) and are now
part of the specification; their numbers are not reused.

Until they are aligned, use redirect URI templates with the host spelled
`127.0.0.1` or `[::1]` and without a port, whose path has no `.` or `..` segments and no characters that need
percent-encoding.

Both implementations test the template cases and the read threshold from
this specification. The ordering — a request that reaches 16 KiB without
`\r\n\r\n` gets `400` and the wait continues, and a request whose terminator
arrives in the read that takes the total past 16 KiB is still parsed — is
tested through the separated accumulation decision (`read_decision` on
Windows, `readDecision` on macOS) with controlled read chunks, so it does
not depend on timing or TCP read boundaries; the socket tests cover the part
they can decide deterministically: exactly 16 KiB without a terminator gets
`400`, and the wait still delivers a later matching callback. The template
tests assert each implementation's side of D11 and D12. Test coverage still
differs where the map above says so, such as overlapping matching requests
on macOS.

## Mobile redirect matching

iOS/iPadOS and Android do not use a loopback listener. The operating system
delivers the callback to the application, and the adapter only decides
whether a delivered URL belongs to the pending operation. As on desktop,
the delivered URL is then validated by the Rust core's `parse_redirect`.

### iOS/iPadOS

`IOSAuthorizationAdapter.callback(for:)` in
[`Sources/NativeOIDC/IOSAuthorizationAdapter.swift`](../Sources/NativeOIDC/IOSAuthorizationAdapter.swift)
turns the redirect URI into an `ASWebAuthenticationSession.Callback`:

- `https`: requires a host, port 443 or none, no user information, and no
  fragment, and matches on host and path (an empty path becomes `/`). The
  application must have the associated domain; see the
  [HTTPS callback domain](https-callback-domain.md).
- Any other scheme except `http`: matches on the custom scheme. `http` is
  rejected.

`ASWebAuthenticationSession` routes the callback to the session, so the
adapter receives at most one URL per operation.

### Android

[`AndroidRedirectSelector.kt`](../native/android/src/main/kotlin/net/projectflora/nativeoidc/AndroidRedirectSelector.kt)
selects the redirect URI, and `PendingRedirect` / `RedirectTarget` in
[`AndroidAuthorizationAdapter.kt`](../native/android/src/main/kotlin/net/projectflora/nativeoidc/AndroidAuthorizationAdapter.kt)
match delivered callbacks:

- Selection: a verified App Link (`https`, a host, port 443 or none) whose
  callback activity is registered is preferred; otherwise a registered
  hierarchical custom-scheme URI (not `http` or `https`) is used. Both must
  be absolute and have no user information or fragment.
- Matching: a delivered URL belongs to the operation when its scheme and host
  (IDN-normalized, case-insensitive), port (default 443 for `https`, 80 for
  `http`), and path (an empty path becomes `/`) equal the selected URI. The
  query and fragment are ignored for matching, so a malformed response on the
  matching route reaches the core and fails the operation, while URLs for
  other routes are ignored.
- Only the first matching delivery completes the operation; later deliveries
  are ignored.

Tests: [`AndroidRedirectSelectorTest.kt`](../native/android/src/test/kotlin/net/projectflora/nativeoidc/AndroidRedirectSelectorTest.kt)
(`redirectTargetIgnoresResponseQueryButRequiresExactRoute`,
`callbackRegistryIgnoresOtherRoutesAndDeliversTheMatchingCallback`,
`registryRejectsConcurrentRegistrationAndIgnoresDuplicateDelivery`,
`matchingMalformedCallbacksReachCoreValidation`,
`concurrentDeliveriesCompleteOnlyOnce`, and the selection tests).
