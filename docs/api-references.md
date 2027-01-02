# API reference site

The API references of every language are published at
[projectflora.github.io/NativeOIDC](https://projectflora.github.io/NativeOIDC/)
([#507](https://github.com/ProjectFlora/NativeOIDC/issues/507)).

| Reference | Covers | Generator |
| --- | --- | --- |
| [Rust](https://projectflora.github.io/NativeOIDC/rust/) | The shared core, the UniFFI types (`ffi`), and the Windows module (`windows`) | rustdoc, on Windows |
| [Swift](https://projectflora.github.io/NativeOIDC/swift/) | The iOS, iPadOS, and macOS package | DocC |
| [Kotlin](https://projectflora.github.io/NativeOIDC/kotlin/) | The Android library | Dokka |
| [.NET](https://projectflora.github.io/NativeOIDC/dotnet/) | The Windows .NET wrapper | DocFX |

The Windows C ABI has no generated reference. The header uses plain comments
that a generator such as Doxygen would only repeat, so the site links the
[Windows ABI and .NET reference](windows-api.md) and the
[C header](../native/windows/include/native_oidc_windows.h) instead.

## Which version the site shows

The site follows `main`: a push that changes one of its sources rebuilds and
deploys it. The landing page states the version in `Cargo.toml` and the full
commit it was built from. `main` can contain changes that are not released
yet, and the site keeps no older versions. For the documentation of one
release, use that release's `NativeOIDC-Docs-<version>.zip`
([API reference](README.md#api-reference)).

## How it is built

The workflow is `.github/workflows/docs.yml`. Each reference has its own job,
and **Assemble the site** runs
[`scripts/build-docs-site.py`](../scripts/build-docs-site.py), which checks the
references and writes the landing page. Pull requests that touch a source of
the site run the same jobs without deploying, and their `docs-site` artifact
holds the assembled site. The `paths` filters in the workflow list the sources.
The Docs jobs are not required checks: GitHub would leave a required check
pending on every pull request that the filters skip.

- **Rust:** `cargo doc --locked --no-deps` on Windows. No part of the crate is
  excluded from a Windows build, so this is the Linux reference plus the
  Windows module.
- **Swift:** [`scripts/build-swift-docs.sh`](../scripts/build-swift-docs.sh)
  compiles the module for iOS and macOS against the generated FFI header and
  gives both symbol graphs to DocC. It does not build `Package.swift`, which
  points at an older release binary on `main`.
- **Kotlin:** `./native/android/gradlew -p native/android -PapiReference
  dokkaGeneratePublicationHtml`. The Dokka plugin is applied only with
  `-PapiReference`, so that it cannot change the javadoc JAR published to
  Maven Central.
- **.NET:** DocFX, configured in `native/windows/dotnet/docfx/`. Its version is
  `DOCFX_VERSION` in the workflow.

A generator can succeed and still leave out part of the API. Dokka, for
example, hides the generated UniFFI package by default. `REFERENCES` in
`scripts/build-docs-site.py` therefore names pages that each reference must
contain, and a missing page fails the build. Update it when one of those pages
is renamed.

## Maintainer setup

GitHub Pages must be enabled once, with **GitHub Actions** as the source
(Settings > Pages > Build and deployment). Until then, the **Deploy the site**
job fails on `main`. After enabling it, run the **Docs** workflow on `main`
from the Actions tab to deploy without waiting for the next push.
