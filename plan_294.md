<!-- agent-workflow:plan flow=end-to-end -->
## Plan for #294

### Goal
Rename `with_oidc_validation_endpoints` to better reflect that it configures ID Token validation (issuer comparison + JWKS URI loading), not "two separate endpoints." This follows the naming audit (#254) where inconsistent naming should be resolved before the v0.10.0 release.

### Acceptance criteria
- Rust, Swift, and Kotlin all use the new name consistently
- All documentation and examples use the new name
- CI passes on the issue branch
- The CHANGELOG.md is updated to record the rename
- The naming audit finding (#254) is marked complete

### Approach
After reviewing the codebase and the issue, I recommend renaming `with_oidc_validation_endpoints` → `with_id_token_validation`. This clearly states that the method configures ID Token validation (issuer comparison + JWKS URI loading), not "two endpoints." The Windows operation JSON uses separate keys (`issuer`, `jwks_uri`) because it's a configuration object with two distinct fields, so the Rust API name change is fine.

Rejected alternatives:
- `with_oidc_validation`: too vague - doesn't specify that this is specifically about ID Token validation
- `configure_id_token_validation`: unnecessary verb prefix; the method name already implies configuration
- `validate_issuer_and_jwks`: describes what happens, not what it configures (the method takes configuration and applies it)

### Changes
| File | Change |
|-------|--------|
| `src/authorization/config.rs` | Rename `with_oidc_validation_endpoints` → `with_id_token_validation`; update all call sites in this file |
| `src/ffi.rs` | Rename `FfiServiceConfiguration.with_oidc_validation_endpoints` → `with_id_token_validation` (add `pub`) |
| `src/windows/ops.rs` | Update the call site to use the new method name |
| `bindings/generated-swift/...` | Regenerate Swift bindings for the FFI change |
| `bindings/generated-kotlin/...` | Regenerate Kotlin bindings for the FFI change |
| `docs/api-coverage.md` | Update the API table entry |
| `README.md` (platform sections) | Update example code snippets |
| `CHANGELOG.md` | Add a release note section for this rename |

### Steps
1. Rename in Rust source files (`config.rs`, `ffi.rs`) and call sites (`ops.rs`)
2. Update the FFI bindings (Swift and Kotlin) - regenerate from the updated Rust types
3. Update all documentation: API coverage doc, README examples, CHANGELOG.md
4. Commit after each step, push to the issue branch

### Tests
- Run `cargo test` on the issue branch after each commit
- Verify that the Swift bindings compile (`swift build -c release`)
- Verify that the Kotlin bindings compile (via Gradle)
- Check that existing tests still pass (no behavior change, just a rename)

### Effort estimate
Medium. One method across two surfaces in Rust, plus binding regenerations and documentation updates for Swift/Kotlin/Rust. The binding regeneration is automated but requires running the build system. The naming audit (#254) shows this was one of the items flagged, so there's precedent.

### Out of scope
- The Windows operation JSON keys (`issuer`, `jwks_uri`) are not renamed because they're a configuration object with two distinct fields - the method name change is only for the Rust API surface
- Other naming inconsistencies mentioned in #254 that have different priorities (e.g., error type names)
