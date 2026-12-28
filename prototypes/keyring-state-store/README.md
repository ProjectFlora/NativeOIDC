# keyring-state-store prototype

A prototype of an optional official [`AuthenticationStateStore`] for
NativeOIDC, built on the [keyring-core](https://crates.io/crates/keyring-core)
ecosystem. It exists for the evaluation in
[Issue #493](https://github.com/ProjectFlora/NativeOIDC/issues/493): to answer,
with real platform stores, whether an official default state store is practical.

**This is not a product and not published.** No NativeOIDC package depends on
it, and it adds no dependency to any published package. It is a standalone
crate (not a Cargo workspace member) so the library build, the packaging
checks, and every published artifact are untouched by it.

## What is here

| Item | What it is |
| --- | --- |
| `KeyringStateStore` | The platform OS credential store behind `AuthenticationStateStore`: macOS Keychain, iOS Protected Data, Windows Credential Manager, Android Keystore-backed `SharedPreferences`, selected at compile time. |
| `map_keyring_error` | How keyring-core errors map to `StoreError`, never carrying a stored value. |
| `split::SplitStateStore` | A platform-independent chunking wrapper that stores one value across several entries, a workaround for the Windows Credential Manager per-credential size limit. |
| `windows_dpapi::DpapiFileStore` | A Windows-only store that keeps the value in a DPAPI-protected file, the second workaround the issue asks to compare. |

## Ordering

keyring-core calls are synchronous. `KeyringStateStore` runs each operation on
the Tokio blocking pool while holding one `tokio::sync::Mutex` whose owned
guard moves into the blocking task, so operations take effect in the order they
started, even when the caller abandons a call by dropping its future (the
contract requirement the conformance check exercises). One mutex serializes
every operation; a production adapter could shard the lock per key.

## Running the tests

```sh
cd prototypes/keyring-state-store
cargo test
```

- The mock-store and split-store tests run on every platform.
- The real-store conformance test runs on the platform it targets: macOS
  Keychain here, Windows Credential Manager in CI (the `windows_core` job).
- The size-limit and DPAPI tests (`tests/size_limit.rs`) run only on Windows.

The conformance tests write made-up values under a `prototype.` key prefix and
delete them, also after a failed check. The macOS and Windows runs touch the
real credential store of the account the test runs under.

## Known limits of the prototype

- `SplitStateStore` can leave orphan chunks: a failed or abandoned save leaves
  the chunks of its unfinished generation behind, and a successful replacement
  overwrites the meta entry, orphaning the previous generation's chunks even
  though the save succeeded. No load reads them, and a delete of the same key
  removes only the generation the meta entry names, so reclaiming them needs
  the earlier generations retained plus a cleanup retry path — deferred for
  this prototype, with the maintainer's confirmation of the deferral recorded
  in [Issue #493](https://github.com/ProjectFlora/NativeOIDC/issues/493#issuecomment-8147982963),
  and reclamation with a retry path a requirement before adoption, tracked in
  [Issue #501](https://github.com/ProjectFlora/NativeOIDC/issues/501). The
  host's key must not contain `#`, or it could collide with a generated key.
- `DpapiFileStore` hashes the opaque key into the file name with an unkeyed
  hash, so the file name leaks which keys an app uses (the content stays
  protected). DPAPI protects per-user on one machine; the file does not sync or
  roam.
- `DpapiFileStore` assumes a single writer per directory: its ordering lock is
  per instance and the temp file path is derived from the key alone, so two
  instances over one directory share every temp path — one save's rename or
  failure cleanup can consume or remove the other's in-progress temp file.
  Writer coordination over the directory and per-write unique temp paths are
  requirements before adoption.
- Android needs an initialized Android context (as the Android store crate
  documents) and could not be exercised here; the report marks it not verified.
- iOS could not be exercised here; the report marks it not verified.