# Roadmap

This roadmap tracks work remaining for the initial scope in
[README.md](README.md). Items marked as open are decisions, not commitments.

## Confirmed decisions

- **OIDC scope:** Include ID Token validation in the initial release, including
  signature verification and validation of required claims such as issuer,
  audience, expiration, and nonce.
- **OIDC algorithms and JWKS:** Accept RS256 and ES256 only; cache JWKS for up
  to 300 seconds, respect stricter server cache directives, and refresh once
  when a cached set does not contain the presented key ID. Serialize retrieval
  across configuration clones and reuse newly cached results after waiting;
  uncached results and failed retrievals may require separate attempts.
- **Authentication state:** The Rust core models serializable authentication
  state; persistence and encryption are the host application's responsibility.
  The library may define an optional store contract and call it to load, save,
  and delete that state, but the host chooses, supplies, and secures the
  implementation. The library ships no persistent storage, and hosts that
  configure no store keep saving the serialized state themselves
  ([#489](https://github.com/ProjectFlora/NativeOIDC/issues/489)).
- **Native API surface:** Expose the Rust core through thin Swift adapters for
  Apple platforms, a thin Kotlin adapter for Android, and a Windows C ABI for
  C++ and .NET hosts; keep browser and redirect lifecycle handling in adapters.
- **Binding mechanism:** Define the native-facing Rust API with UniFFI
  proc-macros, keeping protocol implementation behind that interface. Pin the
  UniFFI runtime and binding generator to 0.33.0; generate bindings
  reproducibly and do not hand-edit generated files. Implement explicit
  cancellation separately from UniFFI. The upgrade evaluation and the
  conditions for re-evaluating the pin are recorded in
  [docs/dependency-maintenance.md](docs/dependency-maintenance.md).
- **Initial binding distribution:** Pin UniFFI generation to a single
  version (0.32.2 in the validated spike, 0.33.0 now), and generate bindings
  reproducibly from the Rust
  interface. Publish versioned Apple XCFramework, Android AAR, and Windows
  DLL/C ABI packages with checksums through GitHub Releases; keep compiled
  binaries out of the source repository. Maven Central, Swift Package
  Manager, and Carthage were subsequently evaluated; the per-platform
  decisions and rationale are recorded in
  [docs/distribution-channels.md](docs/distribution-channels.md).
- **HTTP architecture:** Use an asynchronous transport abstraction, with a
  Rust `reqwest` implementation by default and native transport overrides
  available to mobile adapters.
- **Runtime ownership:** Rust callers provide the Tokio runtime used by the
  default `reqwest` transport; native mobile adapters may use their own HTTP
  clients.
- **Redirect policy:** Prefer verified HTTPS links on iOS/iPadOS and Android,
  with custom URI scheme fallbacks; use loopback redirects on macOS and Windows.
- **Loopback HTTP endpoints:** Decided 2026-11-27
  ([#269](https://github.com/ProjectFlora/NativeOIDC/issues/269)). Explicitly
  configured authorization, token, and revocation endpoints may use loopback
  HTTP (`127.0.0.0/8`, `::1`, `localhost`) as well as HTTPS. The issuer, JWKS,
  end-session, and registration endpoints, and every discovered endpoint,
  require HTTPS. RFC 6749 §3.1 and §3.2 require TLS for the authorization and
  token endpoints, and RFC 7009 §2 says the client MUST verify that the
  revocation URL is HTTPS. Loopback is accepted anyway because loopback
  traffic never leaves the device, and local development and the test mock
  providers need it. Requiring HTTPS, with a test-only path for the mock
  providers, was declined. Hosts must not ship production configurations that
  point at loopback HTTP endpoints.
- **ID Token audience trust:** Decided 2026-11-30
  ([#272](https://github.com/ProjectFlora/NativeOIDC/issues/272)). The `aud`
  claim of a validated ID Token must contain the client ID, and every other
  value must be in a host-configured list of trusted audiences
  (`with_trusted_audiences` on the configuration of every surface); a token
  with any other audience is rejected on code exchange and refresh. The
  list is empty by default, which rejects every additional audience, so the
  default is the strictest option. OpenID Connect Core 1.0 §3.1.3.7 item 3
  requires rejecting a token that contains additional audiences "not
  trusted by the Client" and delegates the trust decision to the client; the
  client ID itself is always trusted and never needs listing.
  Rejecting every additional audience without a configuration option was
  declined: a library with no way to express trust cannot implement that
  rule for hosts whose provider adds audiences to ID Tokens (Core §2: `aud`
  MAY also contain identifiers for other audiences). Both options reject
  all additional audiences by default; the list only adds an explicit
  opt-in.
- **ID Token `azp` check:** Decided 2026-11-30
  ([#272](https://github.com/ProjectFlora/NativeOIDC/issues/272)). A present
  `azp` claim must exactly equal the client ID. The additional rule that a
  multiple-audience token must carry `azp` equal to the client ID is
  dropped: OpenID Connect Core 1.0 §3.1.3.7 items 4–5 condition the `azp`
  checks on the claim being present and never require it just because `aud`
  has several values, so the audience-trust decision above is the only gate
  for additional audiences. Requiring `azp` for multiple audiences would
  defeat the audience trust list for the common provider shape of a
  multi-audience token without `azp`; for hosts that trust no additional
  audiences, multiple-audience tokens are still rejected, by the trust
  check instead of the `azp` rule.
- **Windows scope:** Include Windows desktop browser and redirect integration
  in v1, using the external browser and loopback redirects. Initially target
  `x86_64-pc-windows-msvc`; support Windows client versions currently supported
  by Microsoft and review the supported versions at each release rather than
  pinning a fixed minimum OS version.
- **Authorization callback lifecycle:** Native adapters prepare the callback
  handler or loopback listener before browser launch and stop it after the first
  callback for the registered redirect. Unrelated callbacks are ignored
  (loopback requests to another path receive 404); malformed matching
  callbacks and state mismatches terminate with an invalid-response error, and
  matching OAuth errors remain authorization-server errors. A callback whose
  `iss` does not exactly equal the configured issuer (RFC 9207 §2.4) also
  terminates with an invalid-response error — including for OAuth error
  responses, which must not be assumed to originate from the intended
  server — and a callback without `iss` is rejected when the discovery
  metadata says the authorization server supports the parameter, or when
  the host requires it for explicitly configured endpoints
  (`with_authorization_response_iss_required`, or
  `authorization_response_iss_required` in the Windows authorize request;
  RFC 9207 §2.4 allows a static configuration). Explicit
  cancellation and platform-reported user dismissal return `Cancelled` and
  clean up listeners and active work. There is no implicit timeout for
  waiting on the user; the host owns that timeout policy. (HTTP requests
  through the built-in transports are separately bounded by a 60-second
  per-request deadline, enforced in the transports rather than here.)
- **Cancellation contract:** Expose an explicit, idempotent operation
  cancellation handle and a distinct cancellation result; propagate
  cancellation to active work where supported.
- **Rust support:** Set Rust 1.99.1 as the MSRV to match the version currently
  used by CI and test it there. Support the documented initial-release target
  triples in [README.md](README.md); Linux is for development and CI only
  (see the Linux delivery decision below).
  Keep one Rust core crate and add a workspace only if separate Rust crates
  become necessary.
- **Initial support matrix:** Re-evaluated 2026-11-12. Set iOS/iPadOS minimum
  to 18 and macOS minimum to 15, based on the Apple security-update
  generations current on that date. Set the Android minimum to API 28
  (Android 9): the November 2026 AOSP Security Bulletin still patches 14 and
  later, so a security-based floor would stay at API 34, but the 1.0.0 reach
  target (at least 90% of active devices, 95% preferred) only holds at API
  28 or lower — 97.1% in Google's October 2026 distribution data, versus
  56.4% for API 34. Manufacturer-dependent updates for older devices are
  accepted and documented in the README support policy. For Windows, support
  Microsoft-supported Windows 11 client versions listed in the
  [minimum OS support policy](README.md#minimum-os-support-policy) and review
  the support matrix at each release. A preliminary
  recheck on 2026-12-13 against Apple's security releases, the December 2026
  Android Security Bulletin and device distribution, and the Windows 11
  lifecycle kept every floor, and the Windows list now names the supported
  Windows 11 editions and versions. The final re-evaluation ran against the
  release candidate `c90f5dd` on 2026-12-14 and kept every floor
  ([#78](https://github.com/ProjectFlora/NativeOIDC/issues/78)); the dated
  findings and the Android device-reach evidence gap (secondary reach data
  recorded under a maintainer-approved deviation because no dated Play
  snapshot could be retrieved) are in the
  [minimum OS support policy](README.md#minimum-os-support-policy).
- **Provider-specific behavior:** Do not add provider detection, defaults, or
  protocol branches in the initial release. Keep provider parameters caller
  supplied and expose unrecognized response parameters to callers as raw
  additional values, without interpreting them; future additions require an
  explicit scope decision and interoperability evidence.
- **Live identity-provider interoperability:** Do not operate dedicated IdP,
  Keycloak, or mobile callback-domain infrastructure solely for the initial
  release. Record the resulting unverified provider and real-device coverage
  in [docs/live-idp-interoperability.md](docs/live-idp-interoperability.md);
  ordinary pull-request CI remains limited to local mock providers.
- **Live identity-provider validation after 1.0.0:** Decided 2026-12-16
  ([#67](https://github.com/ProjectFlora/NativeOIDC/issues/67)). Carry out
  live validation after 1.0.0 across the full scope: Keycloak, Microsoft
  Entra ID, and Auth0 on iOS/iPadOS, Android, macOS, and Windows, with a
  dedicated HTTPS callback domain and real devices for the mobile rows, and
  cases LIP-01 through LIP-06. The validation runs manually and adds no CI
  workflow. It is not a 1.0.0 release gate, and providers stay unverified
  until their rows record evidence. The
  [effort, its credential ownership and log-safety rules](docs/live-idp-interoperability.md#post-100-validation-effort),
  and its workstreams are tracked in
  [#436](https://github.com/ProjectFlora/NativeOIDC/issues/436) (callback
  domain), [#437](https://github.com/ProjectFlora/NativeOIDC/issues/437)
  (provider environments),
  [#438](https://github.com/ProjectFlora/NativeOIDC/issues/438) (desktop
  runs), and [#439](https://github.com/ProjectFlora/NativeOIDC/issues/439)
  (mobile runs).
- **Long-term package distribution:** Re-evaluated 2026-11-13
  ([#44](https://github.com/ProjectFlora/NativeOIDC/issues/44)). Adopt
  Maven Central for the Android AAR and Swift Package Manager for the Apple
  package, each running alongside the existing GitHub Release assets. Decline
  Carthage for now: its maintenance has slowed and SPM covers the same
  audience. Windows stays on GitHub Releases. The evaluation, technical
  spike evidence, comparison matrix, and follow-up issues are recorded in
  [docs/distribution-channels.md](docs/distribution-channels.md).
- **Crates.io publication:** Deferred 2026-11-13
  ([#64](https://github.com/ProjectFlora/NativeOIDC/issues/64)). Do not
  publish the Rust core to crates.io for the initial release: the primary
  consumers are the native bindings, publishing requires package metadata,
  docs.rs, and `cargo publish` validation work, and the version policy relative
  to the Maven Central and SPM packages is not yet settled. Re-evaluate after
  1.0.0 or when a concrete pure-Rust consumer need emerges. Until then the
  crate sets `publish = false`.
- **Project name:** Decided 2026-11-18
  ([#145](https://github.com/ProjectFlora/NativeOIDC/issues/145)). Rename
  the project to NativeOIDC in v0.7.0
  ([#146](https://github.com/ProjectFlora/NativeOIDC/issues/146)). The
  former name, AppAuth-Rust, contains the name of the OpenID Foundation's
  AppAuth projects and may be read as an official Rust port; this project is
  not affiliated with them. Do not use "AppAuth" or "OpenID" (a trademark of the OpenID
  Foundation) in the name; use "OIDC" as the common abbreviation of the
  specification. Leave "Rust" out, because consumers use the Swift, Kotlin,
  C++, and .NET APIs and Rust is an implementation detail. Rename before the
  first Maven Central publication succeeds, so that no artifact is published
  under the old coordinates. State the non-affiliation in the README, the
  documentation index, the release-asset READMEs, and the POM.
- **Native API languages:** Decided 2026-11-18
  ([#144](https://github.com/ProjectFlora/NativeOIDC/issues/144)). The public
  API targets Swift on Apple platforms and Kotlin on Android only; the
  library provides no Objective-C or Java API. Objective-C and Java
  applications should place a small Swift or Kotlin wrapper (binding class)
  in the app instead. The central operations are Swift `async` and Kotlin
  `suspend`, with cancellation and error types built around those idioms; a
  usable Objective-C or Java surface would require redesigning the calls,
  cancellation, and errors as a second hand-maintained API rather than a
  thin adapter, and it would double the per-language validation,
  documentation, and language-guide work. Adding Objective-C or Java entry
  points later would not break compatibility, while removing ones shipped at
  1.0.0 would; keep the initial scope narrow and revisit the decision if
  demand appears. The guidance for Objective-C hosts is documented in
  [swift-guide.md](docs/swift-guide.md#objective-c-interoperability).
- **Linux delivery for 1.0.0:** Decided 2026-11-27
  ([#252](https://github.com/ProjectFlora/NativeOIDC/issues/252)). Linux stays
  a development and CI host, and 1.0.0 states this as an explicit constraint.
  The Rust API builds and its tests run on Linux, but there is no Linux
  browser or loopback integration, no Linux package, and no Linux application
  execution evidence, so the Rust API can be used on Linux without a support
  guarantee. Declaring the Rust API a supported Linux surface was declined
  because it would commit to an API that the crates.io deferral (#64) chose
  not to publish; a dedicated Linux integration was declined for 1.0.0
  because it needs a new listener, packaging, and CI. Revisit after 1.0.0
  together with #64, or earlier if a Linux consumer appears. The options are
  recorded in the [OIDC platform evaluation](docs/oidc-platform-evaluation.md#linux-options).
- **Release sequence before 1.0.0:** Decided 2026-11-26 and 2026-11-27
  ([#252](https://github.com/ProjectFlora/NativeOIDC/issues/252)). Publish
  v0.10.0 before the v1.0.0 candidate; further 0.x releases (v0.11.0 or later)
  may follow. The
  [OIDC platform evaluation](docs/oidc-platform-evaluation.md#release-bucket-proposal)
  found changes that alter the saved state JSON, the public API, or which
  responses are accepted, so they ship and are validated in 0.x first:
  refreshed ID Tokens, when present, checked against the original claims
  ([#260](https://github.com/ProjectFlora/NativeOIDC/issues/260)), issuer
  identifiers without a path
  ([#261](https://github.com/ProjectFlora/NativeOIDC/issues/261)), the
  validated identity on every surface
  ([#262](https://github.com/ProjectFlora/NativeOIDC/issues/262)), the
  authorization response `iss` check
  ([#264](https://github.com/ProjectFlora/NativeOIDC/issues/264)), provider
  error text validation
  ([#265](https://github.com/ProjectFlora/NativeOIDC/issues/265)), and the
  loopback HTTP endpoint policy
  ([#269](https://github.com/ProjectFlora/NativeOIDC/issues/269)), and
  rejection of untrusted additional ID Token audiences
  ([#272](https://github.com/ProjectFlora/NativeOIDC/issues/272)). The
  `v0.10.0` milestone lists the full set. `max_age`/`auth_time` support
  ([#263](https://github.com/ProjectFlora/NativeOIDC/issues/263)) ships in
  v0.11.0: `max_age` is a first-class authorization request parameter and
  code exchange checks the ID Token's `auth_time` against it. A requested
  `acr` is exposed as the validated claim but not enforced, because
  `acr_values` is a voluntary request and the value formats are
  provider-specific.

## Open decisions

None.

## Pre-1.0 release policy

- 0.x releases are usable development releases, not a promise that the initial
  feature set or compatibility guarantees are complete. They may be published
  as regular GitHub Releases while known gaps remain; release notes must state
  the status and limitations.
- v0.12.0 is the current implementation snapshot. It bounds every request
  through the supplied HTTP transports with a 60-second overall deadline on
  every platform
  ([#333](https://github.com/ProjectFlora/NativeOIDC/issues/333)), rejects
  duplicate additional parameter names in the Windows authorize request
  ([#331](https://github.com/ProjectFlora/NativeOIDC/issues/331)), and reads
  a registration error body only from a 400 or 401 response
  ([#334](https://github.com/ProjectFlora/NativeOIDC/issues/334)), on top of
  v0.11.0, which adds `max_age` as a
  first-class request parameter with the `auth_time` check
  ([#263](https://github.com/ProjectFlora/NativeOIDC/issues/263)), lets
  explicitly configured endpoints require the authorization response `iss`
  ([#319](https://github.com/ProjectFlora/NativeOIDC/issues/319)), redacts
  secrets in the Swift and Kotlin string forms
  ([#353](https://github.com/ProjectFlora/NativeOIDC/issues/353)), bounds the
  macOS loopback listener's connections
  ([#366](https://github.com/ProjectFlora/NativeOIDC/issues/366)), and builds
  the Swift package in the Swift 6 language mode
  ([#133](https://github.com/ProjectFlora/NativeOIDC/issues/133)), on top of
  v0.10.0, which ships the changes
  that alter the saved state JSON, the public API, or which responses are
  accepted, so they are validated in a published release before the v1.0.0
  candidate: the validated ID Token claims on every surface
  ([#262](https://github.com/ProjectFlora/NativeOIDC/issues/262)), refreshed
  ID Tokens checked against the original claims
  ([#260](https://github.com/ProjectFlora/NativeOIDC/issues/260)), exact
  issuer identifiers
  ([#261](https://github.com/ProjectFlora/NativeOIDC/issues/261)), the
  authorization response `iss` check
  ([#264](https://github.com/ProjectFlora/NativeOIDC/issues/264)), trusted
  ID Token audiences
  ([#272](https://github.com/ProjectFlora/NativeOIDC/issues/272)), stricter
  provider error text
  ([#265](https://github.com/ProjectFlora/NativeOIDC/issues/265)), and the
  public renames from the naming audit
  ([#291](https://github.com/ProjectFlora/NativeOIDC/issues/291)–[#294](https://github.com/ProjectFlora/NativeOIDC/issues/294)),
  on top of v0.9.0, which publishes the
  version-matched documentation set with the Swift, Kotlin, Windows C++,
  and Windows .NET guides
  ([#89](https://github.com/ProjectFlora/NativeOIDC/issues/89)), makes the
  Android adapter fall back from an App Link on API 28–30 instead of failing
  ([#224](https://github.com/ProjectFlora/NativeOIDC/issues/224)), and
  publishes the GitHub Release AAR itself to Maven Central, resumably
  ([#180](https://github.com/ProjectFlora/NativeOIDC/issues/180)), on top of
  v0.8.0, which upgrades `jsonwebtoken` to 12.0.0
  ([#197](https://github.com/ProjectFlora/NativeOIDC/issues/197)), makes
  discovery and client registration honor cancellation
  ([#183](https://github.com/ProjectFlora/NativeOIDC/issues/183)), and adds
  a manual real system-browser verification for macOS and Windows
  ([#65](https://github.com/ProjectFlora/NativeOIDC/issues/65)), on top of
  v0.7.1, which ships the license notices in every release package
  ([#161](https://github.com/ProjectFlora/NativeOIDC/issues/161)), and
  v0.7.0, which renames the project from AppAuth-Rust to NativeOIDC and is
  the first release whose Android AAR is published to Maven Central, on top of the previously published v0.5.0
  assets, which add Swift Package Manager distribution for the Apple package
  and include token refresh and OIDC end-session in the Windows C ABI and .NET
  wrapper. The v0.6.0 Maven Central upload failed signature validation and
  was never published
  ([#131](https://github.com/ProjectFlora/NativeOIDC/issues/131)).
- Do not declare 1.0.0 ready until all of these conditions are met:
  - Re-evaluate the support matrix against the then-current Apple security
    updates, Android Security Bulletin and device distribution, and
    Microsoft-supported Windows client versions immediately before the 1.0.0
    tag (1.0.0 is planned for 2026 Q4 to 2027 H1), and record the settled
    values in the support policy in [README.md](README.md). The final check
    against the release candidate `c90f5dd` was recorded on 2026-12-14 in the
    [minimum OS support policy](README.md#minimum-os-support-policy) (#78) and
    kept every floor; its Android device-reach entry records secondary data
    under a maintainer-approved deviation because no dated Play snapshot could
    be retrieved.
  - Keep live identity-provider and real-device interoperability explicitly
    documented as unverified; do not represent those integrations as validated
    compatibility guarantees.
  - Complete security-focused protocol and platform edge-case coverage, and
    ensure CI is green for all declared targets and packages.
  - Ship the v0.10.0 changes listed under "Release sequence before 1.0.0"
    (and any later 0.x release), and validate them in a published 0.x
    release before the v1.0.0 candidate.
  - Validate installation and use of each release artifact, publish complete
    API/user documentation, and record the final support matrix.
    [Issue #60](https://github.com/ProjectFlora/NativeOIDC/issues/60) tracks
    the [matrix and verification procedure](docs/support-matrix.md).
    Release-candidate asset inspection is tracked in
    [#77](https://github.com/ProjectFlora/NativeOIDC/issues/77), and the
    pre-tag lifecycle recheck and final OS record in
    [#78](https://github.com/ProjectFlora/NativeOIDC/issues/78).
    Both remain 1.0.0 readiness gates after #60 is complete. Record actual
    CI runtimes and explicitly resolve or accept execution gaps in #77.

## Work phases

1. **Finalize the initial feature boundary (complete):** Review the proposed
   initial, later, and out-of-scope features in [FEATURE_MATRIX.md](FEATURE_MATRIX.md)
   and confirm the feature boundary. Remaining 1.0.0 policy decisions are
   tracked above.
2. **Establish the Rust foundation (complete):** Maintain the documented
   single-crate core boundary, select core dependencies, define public types
   and error behavior, implement the pinned UniFFI proc-macro interface and
   reproducible binding generation, and verify the planned Apple, Android, and
   Windows build targets.
3. **Implement the shared authorization core (complete):** Provide endpoint
   configuration and discovery, Authorization Code + PKCE request construction,
   callback validation, code exchange, token response handling, refresh behavior,
   OIDC ID Token signature and claim validation, end-session, and dynamic client
   registration for public clients. Enforce exact redirect and state checks,
   with explicit cancellation for in-flight operations.
4. **Integrate initial native platforms (complete):** Add external-browser
   and redirect integrations for iOS/iPadOS, macOS, and Android while keeping
   UI and OS lifecycle concerns outside the shared protocol core.
5. **Add Windows desktop integration (complete; v1 target):** Provide the
   Windows C ABI, system-browser launch, loopback redirect handling, and
   cancellation for `x86_64-pc-windows-msvc`. At each release, review
   Microsoft's supported Windows client versions and update the documented
   support matrix and validation targets accordingly.
6. **Continue pre-1.0 validation and release preparation (in progress):**
   Publish 0.x development releases as milestones. Close the 1.0.0 readiness
   criteria above before making compatibility and support commitments.

The Rust core provides endpoint configuration and discovery, Authorization
Code + PKCE, callback validation, cancellable HTTP, code exchange and token
parsing, explicit refresh with serializable authentication state, additional
token parameters, RP-Initiated Logout, public-client dynamic registration, and
OIDC ID Token validation. The UniFFI facade and reproducible binding generation
are in place. Initial iOS/iPadOS and macOS authorization adapters are
implemented and covered by SDK type-checking. CI exercises iOS simulator
authorization against a local mock provider and runs a macOS loopback
authorization flow against a local mock provider. The Android authorization
adapter is implemented with App Links/custom-scheme selection, unit-tested
redirect handling, and an API 28 emulator test that exercises authorization
through a Custom Tab, callback activity, and code exchange against a local mock
provider. The Windows C ABI implements system-browser launch, loopback
authorization, and cancellation; unit tests exercise the flow with a simulated
browser callback, and CI builds/tests the Windows target and builds the .NET
wrapper. CI also packages an Apple XCFramework and verifies Rust libraries are
packaged in the Android release AAR. Live identity-provider interoperability
is verified only for the combinations recorded as passed in
[docs/live-idp-interoperability.md](docs/live-idp-interoperability.md#interoperability-matrix).

Security edge-case audit results and scope boundaries are recorded in
[the audit ledger](docs/security-edge-case-audit.md) ([#62](https://github.com/ProjectFlora/NativeOIDC/issues/62), accepted 2026-11-12).

## Initial validation checkpoints

- PKCE verifier/challenge, state, and nonce generation and handling.
- Discovery and authorization-server error handling.
- Redirect URI and authorization response validation.
- Token exchange, refresh, expiration, and refresh failure behavior.
- ID Token signature, issuer, audience, expiration, and nonce validation.
- No embedded WebView flow; no client secret embedded in a native public
  client.
- Cross-platform builds and platform callback behavior at the declared minimum
  OS versions.
