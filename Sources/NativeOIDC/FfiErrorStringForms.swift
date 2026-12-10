// UniFFI generates `description` and `debugDescription` for `FfiError` from the
// exported Rust `Display` and `Debug` implementations, which leave out the
// provider description. UniFFI adds the matching protocol conformances to
// records but not to errors, so declare them here: `print`, string
// interpolation, `String(reflecting:)`, and the generated `errorDescription`
// (and so `localizedDescription`) then use the redacted forms.
extension FfiError: CustomStringConvertible, CustomDebugStringConvertible {}
