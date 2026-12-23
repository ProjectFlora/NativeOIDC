# NativeOIDC

NativeOIDC is an independent OAuth 2.0 / OpenID Connect client library for
native apps. This package is its Windows .NET channel: the async .NET wrapper
(`ProjectFlora.NativeOidc.NativeOidcWindows`) and the native Rust library it
calls through P/Invoke, for Windows on x64 and ARM64.

```xml
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net8.0-windows</TargetFramework>
    <!-- Pick the architecture your app runs on: win-x64 or win-arm64. -->
    <RuntimeIdentifier>win-x64</RuntimeIdentifier>
  </PropertyGroup>
  <ItemGroup>
    <!-- Use the version this page shows as the latest. -->
    <PackageReference Include="NativeOIDC" Version="X.Y.Z" />
  </ItemGroup>
</Project>
```

Build or publish for the RID your app runs on
(`dotnet build --runtime win-x64`, `dotnet publish -r win-arm64`, or
`RuntimeIdentifier` in the project as above): NuGet copies the matching
`native_oidc.dll` into the output next to the app.

The wrapper targets .NET Standard 2.1, so any .NET Core 3.0 or later, or
.NET 5 or later, Windows app can use it. .NET Framework does not implement
.NET Standard 2.1 and is not supported.

- [Windows .NET user guide](https://github.com/ProjectFlora/NativeOIDC/blob/main/docs/windows-dotnet-guide.md): setup, the authorization flow, refresh, end-session, revocation, and error handling
- [Repository, issues, and releases](https://github.com/ProjectFlora/NativeOIDC)
- C and C++ consumers use the ZIP assets of the
  [GitHub Releases](https://github.com/ProjectFlora/NativeOIDC/releases), which stay the distribution channel for the C ABI

Licensed under the Apache License, Version 2.0. The package carries the
`LICENSE`, `THIRD_PARTY_LICENSES.txt`, and
`RUST_STANDARD_LIBRARY_COPYRIGHT.html` notices of the build.