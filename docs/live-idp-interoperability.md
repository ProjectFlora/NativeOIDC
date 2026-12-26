# Live identity-provider interoperability status

This document records which live identity-provider combinations have been
validated, and defines the live validation effort carried out after 1.0.0.
None were validated for the 1.0.0 release. It complements the local mock-provider checks in
CI; it does not introduce provider-specific behavior into the library.

## Scope and recording policy

The project does not operate dedicated IdP tenants, Keycloak hosting, or
mobile callback-domain infrastructure for the 1.0.0 release. Consequently, no
live provider or real-device result is required for 1.0.0, and each row of the
[matrix](#interoperability-matrix) remains **not verified** until the
[post-1.0.0 validation effort](#post-100-validation-effort) records evidence.

The post-1.0.0 effort validates these providers:

| Provider | Purpose |
| --- | --- |
| Keycloak | Controlled OIDC baseline and reproducible negative cases |
| Microsoft Entra ID | Enterprise SaaS OIDC interoperability |
| Auth0 | SaaS OIDC interoperability with a distinct implementation |

For each applicable provider and platform, a result is acceptable only when an
authorization code flow completes through the real system browser and the
library completes its documented validation. Record the provider tenant or
realm only by a non-sensitive label; never record a token, credential, client
secret, or test user's identifying information.

Each result must include the date, NativeOIDC revision or release
candidate, OS and browser version, redirect type, ID Token signing algorithm,
and a status of **passed**, **limited**, **failed**, or **not verified**. A
limited or failed result must link to an issue that explains the constraint or
fix.

## Post-1.0.0 validation effort

Decided 2026-12-16
([#67](https://github.com/ProjectFlora/NativeOIDC/issues/67)): after 1.0.0,
the project carries out live validation across the full scope. That scope is
every provider above on iOS/iPadOS, Android, macOS, and Windows, with real
devices for the mobile rows, cases LIP-01 through LIP-06, and the redirects in
[Platform redirect coverage](#platform-redirect-coverage). The effort is not a
1.0.0 release gate, and until a row records evidence it stays
**not verified**.

The work is split into these issues:

| Workstream | Issue | Depends on |
| --- | --- | --- |
| HTTPS callback domain and physical-device validation apps | [#436](https://github.com/ProjectFlora/NativeOIDC/issues/436) | None |
| Provider environments: HTTPS Keycloak, Entra ID and Auth0 test tenants, public clients, test users | [#437](https://github.com/ProjectFlora/NativeOIDC/issues/437) | Mobile redirect registration needs #436 |
| LIP-01–06 on macOS and Windows (loopback) | [#438](https://github.com/ProjectFlora/NativeOIDC/issues/438) | #437 |
| LIP-01–06 on iOS/iPadOS and Android real devices (verified links) | [#439](https://github.com/ProjectFlora/NativeOIDC/issues/439) | #436, #437 |

The validation runs manually on maintainer-controlled machines and devices.
It adds no CI workflow (see [CI boundary](#ci-boundary)). A result that would
need provider detection, provider defaults, or a provider-specific protocol
branch is recorded as limited or failed with a linked issue. It still goes
through the provider-specific behavior decision in
[ROADMAP.md](../ROADMAP.md#confirmed-decisions); it is not added as part of
this effort.

### Credential ownership and log safety

- **Ownership:** the project maintainer role owns the callback domain, the
  provider tenants and realms, the clients, and the test users, and is
  responsible for creating, rotating, and removing them.
- **Storage:** test-user credentials and provider administrator credentials
  are kept only in the maintainer's approved secret store. Never put them in
  this repository, GitHub Issues or pull requests, GitHub Actions secrets or
  variables, test output, or screenshots.
- **Administrator accounts:** provider administrator accounts use
  multi-factor authentication and are not used as test users.
- **Rotation:** rotate test-user passwords after each validation campaign, at
  least every 90 days while the tenants exist, and immediately when exposure
  is suspected. At the end of a campaign, revoke the sessions and refresh
  tokens it issued.
- **Log safety:** keep library and HTTP logging at its defaults and do not
  store HTTP traces or proxy captures. Before recording evidence, remove
  authorization codes, tokens, `state`, `nonce`, PKCE verifiers, cookies, and
  user identifiers. Evidence contains only the fields listed in
  [Scope and recording policy](#scope-and-recording-policy).
- **Decommissioning:** delete the test users, clients, and tenants or realms,
  and retire the callback domain's association files, when the effort ends.

### Prerequisites

The following requirements apply to the post-1.0.0 effort:

- Create isolated test tenants or realms and native **public** clients for
  each provider. Do not configure a client secret.
- Create non-production test users. Keep their credentials in the team's
  approved secret store, not in this repository, GitHub Issues, workflow
  variables, or test output.
- Use a publicly trusted HTTPS Keycloak deployment for OIDC validation. The
  Rust `ReqwestTransport` uses the WebPKI root set and does not trust a
  self-signed or locally generated certificate by default.
- Provision a dedicated HTTPS test domain before testing iOS/iPadOS and
  Android verified links. Follow the [HTTPS callback domain
  procedure](https-callback-domain.md); it includes association-file templates
  and required DNS, TLS, and static-hosting ownership records. The domain is
  currently **not yet selected**.
- Register each provider redirect URI according to its native-app registration
  policy. Confirm that its loopback registration permits the adapter's
  dynamically assigned port; a provider that requires a fixed port is a
  compatibility result, not a reason to weaken the loopback implementation.
- Use separate clients when a provider cannot register all required redirect
  URIs on one public client. Record the non-sensitive client label only.

### Local Keycloak baseline

The repository includes a local Keycloak configuration at
`tests/live-idp/keycloak`. It imports the `native-oidc-live` realm and two
public clients, both requiring S256 PKCE and neither having a client secret:

- `native-oidc-desktop` permits loopback redirects on `127.0.0.1`.
- `native-oidc-mobile` permits the sample apps' custom-scheme redirects
  `net.projectflora.nativeoidc.sample:/oauth/callback` (Android) and
  `nativeoidc-smoke://oauth/callback` (iOS/iPadOS). The HTTPS callback is
  added once the callback domain exists (see
  [Provider environments](#provider-environments)).

This service is HTTP-only, listens on `127.0.0.1` only, and is for
client-registration and redirect-configuration development only. It must not
be used to mark discovery, ID Token, or JWKS validation as passed: OIDC
discovery and JWKS endpoints require HTTPS. For live validation, run it over
public HTTPS as described in
[Keycloak over public HTTPS](#keycloak-over-public-https).

1. Copy `tests/live-idp/keycloak/.env.example` to
   `tests/live-idp/keycloak/.env` and replace the administrator password with
   a local-only value. The `.env` file is ignored by Git.
2. Start the service:

   ```sh
   docker compose --env-file tests/live-idp/keycloak/.env \
     -f tests/live-idp/keycloak/docker-compose.yml up -d
   ```

3. Open `http://127.0.0.1:8080`, create a non-production test user in the
   `native-oidc-live` realm, and give it a local-only password.
4. Verify the non-sensitive client and redirect configuration. Run the
   acceptance cases only against a Keycloak deployment with a publicly trusted
   HTTPS endpoint, then record the result in the matrix below.

Stop and remove the local service when finished:

```sh
docker compose --env-file tests/live-idp/keycloak/.env \
  -f tests/live-idp/keycloak/docker-compose.yml down
```

The realm is imported into the container's own storage, so `down` also
removes test users created in it.

## Provider environments

Each provider needs an isolated, non-production environment before LIP-01 to
LIP-06 can run ([#437](https://github.com/ProjectFlora/NativeOIDC/issues/437)).
The maintainer provisions them and records the non-sensitive results below.
A row stays **not provisioned** until its discovery document is reachable
over publicly trusted HTTPS.

### Environment record

| Provider | Tenant or realm label | Client labels | Discovery over trusted HTTPS | Loopback dynamic port | Refresh token for public client | Status |
| --- | --- | --- | --- | --- | --- | --- |
| Keycloak | `keycloak-live` | `native-oidc-desktop` | 2026-12-26 | accepted | issued with `offline_access` | run on demand; HTTPS callback pending [#436](https://github.com/ProjectFlora/NativeOIDC/issues/436) |
| Microsoft Entra ID | `entra-live` | `entra-native` | 2026-12-26 | accepted | issued with `offline_access` | provisioned; HTTPS callback pending [#436](https://github.com/ProjectFlora/NativeOIDC/issues/436) |
| Auth0 | `auth0-live` | `auth0-native` | 2026-12-26 | rejected ([#484](https://github.com/ProjectFlora/NativeOIDC/issues/484)) | not recorded | provisioned; HTTPS callback pending [#436](https://github.com/ProjectFlora/NativeOIDC/issues/436) |

Record values as follows:

- **Tenant or realm label** and **client labels:** a short name you choose,
  such as `keycloak-live` or `entra-desktop`. Never record a tenant ID,
  client ID, domain that identifies a person, or secret.
- **Discovery over trusted HTTPS:** the date on which
  `/.well-known/openid-configuration` returned `200` over HTTPS with a
  certificate that the operating system trusts, without any trust override.
- **Loopback dynamic port:** whether the provider accepted a loopback redirect
  on a port that was not registered, as observed in an authorization request,
  not as stated by the provider's documentation. A provider that requires a
  fixed port is recorded here as a compatibility result; the adapters keep
  their dynamic port.
- **Refresh token for public client:** whether a refresh token was issued to
  the public client, and which scope or setting it needed. This decides
  whether LIP-04 can pass or is recorded as limited.

### Provisioning notes

Observed on 2026-12-26 while provisioning and in the first authorization
requests from desktop. These notes describe the environments. Case results
are in [Recorded results](#recorded-results).

- **Keycloak, deployment:** Keycloak 26.0.7 ran in production mode from its
  ZIP distribution on OpenJDK 21, on a maintainer machine, with the
  repository's realm file and `--cache=local`. It was served as described in
  [Private-network alternative](#private-network-alternative). The Compose
  files, including the public overlay, were not used and remain untested at
  runtime.
- **Keycloak, client:** "Consent required" was turned on for
  `native-oidc-desktop` to test consent denial. The realm file leaves it off.
- **Keycloak, loopback port:** sign-in completed on a dynamically assigned
  port with the realm file's `http://127.0.0.1/*` redirect.
- **Keycloak, refresh tokens:** a refresh token was issued to the public
  client with the `offline_access` scope, and a refresh returned a new one.
- **Microsoft Entra ID, redirects:** the portal accepted
  `http://127.0.0.1/oauth/callback` and `nativeoidc-smoke://oauth/callback`.
  It rejected `net.projectflora.nativeoidc.sample:/oauth/callback`, because
  it requires a custom scheme to be followed by `://`. The client registers
  `net.projectflora.nativeoidc.sample://oauth/callback` instead. Enter that
  exact value as the Android sample's redirect URI when testing against
  Entra ID.
- **Microsoft Entra ID, discovery:** the document lists `RS256` for ID Tokens
  and the `offline_access` scope. It has no
  `code_challenge_methods_supported`, does not list `none` as a token
  endpoint authentication method, and its JWKS keys have no `alg`.
- **Microsoft Entra ID, loopback port:** sign-in completed on a port that was
  not registered; the registration has no port.
- **Microsoft Entra ID, refresh tokens:** a refresh token was issued to the
  public client with the `offline_access` scope, and a refresh returned a new
  one.
- **Auth0, redirects:** the loopback redirect and both custom-scheme
  redirects, including the `:/` form, were saved without an error.
- **Auth0, discovery:** the document lists `S256` for PKCE, `none` as a token
  endpoint authentication method, `RS256` among the ID Token algorithms, and
  the `offline_access` scope.
- **Auth0, loopback port:** a loopback redirect on an unregistered port was
  rejected with "Callback URL mismatch". Only the exact registered URI, with
  no port, reached the login page, so the desktop adapters cannot complete
  sign-in ([#484](https://github.com/ProjectFlora/NativeOIDC/issues/484)).
  Both custom-scheme redirects reached the login page.
- **Auth0, refresh tokens:** refresh token rotation is off. Whether a refresh
  token is issued is not recorded, because no sign-in has completed.

### Common checklist

Apply this to every provider, together with
[Credential ownership and log safety](#credential-ownership-and-log-safety):

1. Create the tenant or realm only for this effort. Do not reuse a tenant
   that holds real users or production applications.
2. Turn on multi-factor authentication for the administrator account, and do
   not use it as a test user.
3. Create native **public** clients with no client secret and S256 PKCE.
   Allow the authorization code grant and, where the provider configures it
   separately, the refresh token grant (needed for LIP-04). Keep the implicit,
   password, and client credentials grants off. Use separate clients when one
   client cannot register every redirect below.
4. Register these redirects:
   - Loopback for macOS and Windows: `http://127.0.0.1` with a dynamically
     assigned port and the path the validation app uses.
   - HTTPS callback for iOS/iPadOS and Android:
     `https://<callback-domain>/oauth/callback`, once
     [#436](https://github.com/ProjectFlora/NativeOIDC/issues/436) has
     selected the domain.
   - Custom-scheme fallback for iOS/iPadOS and Android, using the schemes the
     validation apps register.
5. Create non-production test users with names that identify no one, such as
   `test-user-01`. Keep their passwords only in the approved secret store.
6. Fetch the discovery document over HTTPS and fill in the
   [environment record](#environment-record).

### Keycloak over public HTTPS

The Rust `ReqwestTransport` trusts only publicly trusted certificates, so the
fixture must be reachable through a TLS-terminating reverse proxy or tunnel
with a certificate from a public certificate authority. The choice of proxy
or tunnel belongs to the maintainer; it must:

- serve a dedicated non-production hostname, for example a subdomain of the
  callback domain from #436;
- terminate TLS with a publicly trusted certificate and forward to
  `http://127.0.0.1:${KEYCLOAK_PORT}` on the host;
- discard every `Forwarded` and `X-Forwarded-*` header that arrives from
  clients, and set `X-Forwarded-For`, `X-Forwarded-Proto`,
  `X-Forwarded-Host`, and `X-Forwarded-Port` only from the connection it
  terminated (the overlay sets `KC_PROXY_HEADERS=xforwarded`, so Keycloak
  trusts these headers);
- forward `/realms/native-oidc-live/` and `/resources/` to everyone;
- forward `/admin/` and `/realms/master/` only to the maintainer, through an
  access control at the proxy or tunnel (a source-address allowlist or the
  tunnel provider's access policy), and reject them for everyone else;
- reject every other path.

Then:

1. In `tests/live-idp/keycloak/.env`, set `KEYCLOAK_PUBLIC_URL` to the public
   `https://` origin, without a path, and replace `KEYCLOAK_ADMIN_PASSWORD`
   with a unique, randomly generated value kept in the approved secret store.
   Never start the public overlay with the value from `.env.example`. Do not
   commit the `.env` file.
2. Start Keycloak in production mode with the public overlay:

   ```sh
   docker compose --env-file tests/live-idp/keycloak/.env \
     -f tests/live-idp/keycloak/docker-compose.yml \
     -f tests/live-idp/keycloak/docker-compose.public.yml up -d
   ```

3. Enable the proxy or tunnel with the administrator paths restricted to
   you, as above. Sign in to the administrator console at
   `$KEYCLOAK_PUBLIC_URL/admin/`, turn on multi-factor authentication for
   the administrator, and create the test users in the `native-oidc-live`
   realm. Until multi-factor authentication is on, keep the realm paths
   restricted to you as well.
4. After #436, add `https://<callback-domain>/oauth/callback` to the
   `native-oidc-mobile` client's valid redirect URIs.
5. Confirm discovery and record the result. `--env-file` does not set the
   variable in your shell, so set it there too:

   ```sh
   KEYCLOAK_PUBLIC_URL='https://<public-keycloak-host>'
   curl --fail --silent --show-error \
     "$KEYCLOAK_PUBLIC_URL/realms/native-oidc-live/.well-known/openid-configuration"
   ```

   The `issuer` must equal
   `$KEYCLOAK_PUBLIC_URL/realms/native-oidc-live`.

Run the service and the proxy or tunnel only during a validation campaign,
and stop the service with the same `-f` options and `down` afterwards.

#### Private-network alternative

The library needs a publicly trusted certificate, not a publicly reachable
server. If every validation device is on the maintainer's private network,
such as a VPN that issues publicly trusted certificates for its hostnames,
Keycloak can stay unreachable from the internet:

- Bind Keycloak to `127.0.0.1` and let the private network's HTTPS proxy
  forward to it. Set `KC_HOSTNAME` to the proxy's `https://` origin.
- Only the maintainer's own devices may reach the proxy. The path
  restrictions above are then not needed, because the administrator console
  is not exposed to anyone else. The administrator password and multi-factor
  authentication rules still apply.
- Certificates from a public certificate authority appear in public
  Certificate Transparency logs. Check that the hostname identifies no one
  before requesting one, and never record the hostname here.

### Microsoft Entra ID

1. Create a separate Microsoft Entra tenant for this effort.
2. Register an application for the desktop rows with the "Mobile and desktop
   applications" platform and the loopback redirect. Leave client secrets and
   certificates empty.
3. Register the mobile redirects (custom scheme now, the HTTPS callback after
   #436) on the same application or on a separate one. Use the `scheme://`
   form for custom schemes (see
   [Provisioning notes](#provisioning-notes)). Record whether the
   HTTPS callback can be redeemed by a public client without a secret; if it
   cannot, record the constraint instead of adding a secret.
4. Use the tenant-specific v2.0 issuer
   (`https://login.microsoftonline.com/<tenant>/v2.0`) for discovery. Record
   only the tenant label, not the tenant ID.
5. Request `offline_access` when testing LIP-04, and record whether a refresh
   token was issued.

### Auth0

1. Create a separate Auth0 tenant for this effort. Its default tenant domain
   already serves publicly trusted HTTPS; a custom domain is not required.
2. Create an application of type "Native" with no client authentication
   ("None") and the "Authorization Code" and "Refresh Token" grants. Add the
   redirects to "Allowed Callback URLs".
3. Record whether a loopback redirect on an unregistered port is accepted.
4. Request `offline_access` when testing LIP-04, record which application
   settings were needed for a refresh token, and record whether refresh-token
   rotation was on.

## Live validation cases

| ID | Flow | Expected result |
| --- | --- | --- |
| LIP-01 | Discovery | The issuer discovery document supplies usable authorization, token, issuer, and JWKS endpoints. |
| LIP-02 | Authorization Code + PKCE | A real browser authorization returns a code; S256 PKCE, exact redirect, and state validation succeed. |
| LIP-03 | OIDC ID Token | An `openid` request returns an ID Token whose issuer, audience, nonce, time claims, and JWKS signature validation succeed. Record the issued signing algorithm. |
| LIP-04 | Refresh | Where the provider issues a refresh token to the public client, refresh succeeds and a returned ID Token is validated. Otherwise record the provider policy and mark this case limited. |
| LIP-05 | Cancellation and denial | User cancellation and consent denial are reported as the documented cancellation or authorization-server error; no token state is persisted. |
| LIP-06 | Callback routing | A callback for a different path, redirect URI, or state does not complete the active operation. |

The existing mock-provider tests remain the required coverage for generated
negative cases and algorithms that no selected live provider issues. Live
testing verifies actual discovery metadata, key material, browser behavior,
and callback delivery.

## CI boundary

Ordinary pull-request CI uses local mock providers only. It must not depend on
live IdP availability or access live-tenant credentials.

No live IdP workflow is part of the current release scope, and the
post-1.0.0 effort runs manually without one. Do not add one without an
explicit decision to run live validation in CI; the
[credential ownership and log-safety rules](#credential-ownership-and-log-safety)
above cover manual runs only.

GitHub-hosted simulator and emulator jobs are regression checks; they do not
establish real-device verified-link or App Link interoperability.

## Platform redirect coverage

| Platform | Expected redirect validation in the post-1.0.0 effort |
| --- | --- |
| iOS / iPadOS | Verified HTTPS callback with the associated domain on a real device; custom URI scheme fallback. |
| Android | Verified App Link with the release-signing certificate on a real device; custom URI scheme fallback. |
| macOS | Loopback callback with a dynamically allocated port in the system browser. |
| Windows | Loopback callback with a dynamically allocated port in the system browser. |

Simulator and emulator checks remain useful regression tests but do not
replace the real-device verified-link results above.

## Interoperability matrix

The project claims live-provider interoperability only for rows marked
**passed**, and only for the recorded versions. Do not represent any other
row as passed or as a supported integration.

| Provider | Platform | Redirect | Cases | Status | Evidence / limitation |
| --- | --- | --- | --- | --- | --- |
| Keycloak | iOS / iPadOS | HTTPS verified link | LIP-01–06 | not verified | Pending post-1.0.0 validation ([#439](https://github.com/ProjectFlora/NativeOIDC/issues/439)) |
| Keycloak | Android | App Link | LIP-01–06 | not verified | Pending post-1.0.0 validation ([#439](https://github.com/ProjectFlora/NativeOIDC/issues/439)) |
| Keycloak | macOS | Loopback | LIP-01–06 | **passed** | 2026-12-26, v1.1.0, RS256; see [Keycloak, desktop](#keycloak-desktop) |
| Keycloak | Windows | Loopback | LIP-01–06 | **passed** | 2026-12-26, v1.1.0, RS256; see [Keycloak, desktop](#keycloak-desktop) |
| Microsoft Entra ID | iOS / iPadOS | HTTPS verified link | LIP-01–06 | not verified | Pending post-1.0.0 validation ([#439](https://github.com/ProjectFlora/NativeOIDC/issues/439)) |
| Microsoft Entra ID | Android | App Link | LIP-01–06 | not verified | Pending post-1.0.0 validation ([#439](https://github.com/ProjectFlora/NativeOIDC/issues/439)) |
| Microsoft Entra ID | macOS | Loopback | LIP-01–06 | **passed** | 2026-12-26, v1.1.0, RS256; see [Microsoft Entra ID, desktop](#microsoft-entra-id-desktop) |
| Microsoft Entra ID | Windows | Loopback | LIP-01–06 | **passed** | 2026-12-26, v1.1.0, RS256; see [Microsoft Entra ID, desktop](#microsoft-entra-id-desktop) |
| Auth0 | iOS / iPadOS | HTTPS verified link | LIP-01–06 | not verified | Pending post-1.0.0 validation ([#439](https://github.com/ProjectFlora/NativeOIDC/issues/439)) |
| Auth0 | Android | App Link | LIP-01–06 | not verified | Pending post-1.0.0 validation ([#439](https://github.com/ProjectFlora/NativeOIDC/issues/439)) |
| Auth0 | macOS | Loopback | LIP-01–06 | **failed** | 2026-12-26, v1.1.0; Auth0 rejects dynamic loopback ports ([#484](https://github.com/ProjectFlora/NativeOIDC/issues/484)); see [Auth0, desktop](#auth0-desktop) |
| Auth0 | Windows | Loopback | LIP-01–06 | **failed** | 2026-12-26, v1.1.0; Auth0 rejects dynamic loopback ports ([#484](https://github.com/ProjectFlora/NativeOIDC/issues/484)); see [Auth0, desktop](#auth0-desktop) |

## Recorded results

All runs used the published NativeOIDC v1.1.0 packages, the default system
browser, and the portless redirect template `http://127.0.0.1/oauth/callback`,
for which the adapter chose the port. A small test program called the library
and reported only the values below.

| Platform | Date | OS | Browser | Package |
| --- | --- | --- | --- | --- |
| Windows | 2026-12-26 | Windows 11, 10.0.26300 | Chrome 159.0.8154.113 | Windows x64 ZIP, through its .NET wrapper |
| macOS | 2026-12-26 | macOS 27.3.1 (26C91) | Chrome 159.0.8154.113 | Swift package |

### Keycloak, desktop

Environment `keycloak-live` (Keycloak 26.0.7), client `native-oidc-desktop`.
Windows and macOS gave the same results.

| Case | Result |
| --- | --- |
| LIP-01 | Passed. |
| LIP-02 | Passed. Sign-in completed on a dynamically assigned loopback port. |
| LIP-03 | Passed. The ID Token was signed with RS256, and its issuer and audience matched. |
| LIP-04 | Passed. With `offline_access`, a refresh token was issued. The refresh returned a new access token, a new validated ID Token, and a new refresh token. |
| LIP-05 | Passed. Declining consent was reported as the authorization-server error `access_denied`. Cancelling the wait in the host was reported as a cancellation. Neither returned any token state. |
| LIP-06 | Passed. A request to a different path got `404` and the wait continued. A callback with a wrong `state` was rejected with "state mismatch" and ended the operation without signing in. |

### Microsoft Entra ID, desktop

Environment `entra-live`, client `entra-native`. Windows and macOS gave the
same results.

| Case | Result |
| --- | --- |
| LIP-01 | Passed. Discovery with the tenant-specific v2.0 issuer. |
| LIP-02 | Passed. Sign-in completed on a dynamically assigned loopback port that was not registered. |
| LIP-03 | Passed. The ID Token was signed with RS256, and its issuer and audience matched. |
| LIP-04 | Passed. With `offline_access`, a refresh token was issued. The refresh returned a new access token, a new validated ID Token, and a new refresh token. |
| LIP-05 | Passed. Declining consent was reported as the authorization-server error `consent_required`. Cancelling the wait in the host was reported as a cancellation. Neither returned any token state. |
| LIP-06 | Passed. A request to a different path got `404` and the wait continued. A callback with a wrong `state` was rejected with "state mismatch" and ended the operation without signing in. |

### Auth0, desktop

Environment `auth0-live`, client `auth0-native`. On Windows and macOS, the
authorization request ended on Auth0's "Callback URL mismatch" page.

| Case | Result |
| --- | --- |
| LIP-01 | Discovery succeeded and the browser opened the authorization endpoint. |
| LIP-02 | Failed. Auth0 accepts a loopback redirect only on the exact registered port, and the adapters use a dynamic one ([#484](https://github.com/ProjectFlora/NativeOIDC/issues/484)). |
| LIP-03–06 | Not run, because no sign-in can complete. No ID Token was issued, so there is no signing algorithm to record. |

Run the Auth0 sign-in again in each later validation campaign. If Auth0
accepts a dynamic port, update these rows and the
[provider requirement](loopback-callback.md#provider-requirement-any-port).

## Release status

Live identity-provider interoperability is not a 1.0.0 release gate. Rows
marked **not verified** are a documented limitation, not evidence of
compatibility.
Record the post-1.0.0 effort's evidence and limitations in this document
before representing a provider or platform integration as validated.
