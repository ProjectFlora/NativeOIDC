# Validates a Windows release package (native-oidc-windows-<version>.zip)
# by building and running the C++ and .NET consumers against it.
#
# -Architecture selects the consumer architecture: x64 (the default, what the
# release packages ship) or arm64 (the Issue #68 trial), used for the mock
# provider and consumer runtime identifiers and the CMake platform.
# -RequireAuthenticodeSignature also requires a valid, timestamped
# Authenticode signature on the packaged native_oidc.dll, checked with
# scripts/check-authenticode-signature.ps1 before any consumer is built;
# -ExpectedSigner is passed on to that check. Releases are not signed yet
# (Issue #258), so no workflow passes the switch until signing is enabled.
# -KeepWorkDir keeps the temporary build directory (normally removed) so a
# caller can inspect the built consumers, for example their PE architecture.
param(
    [Parameter(Mandatory = $true)]
    [string]$Package,
    [ValidateSet("x64", "arm64")]
    [string]$Architecture = "x64",
    [switch]$RequireAuthenticodeSignature,
    [string]$ExpectedSigner,
    [switch]$KeepWorkDir
)

$ErrorActionPreference = "Stop"
if ($ExpectedSigner -and -not $RequireAuthenticodeSignature) {
    throw "-ExpectedSigner needs -RequireAuthenticodeSignature."
}

# Runs one consumer against a fresh local mock provider. The provider prints
# its port on the first standard output line, and the consumer receives the
# provider base URL as its only argument. Both must exit with 0: the consumer
# checks the results it received, and the provider checks the requests it
# served. ProviderArguments selects the provider's mode (`guide` for the C++
# guide examples, `dotnet-guide` for the .NET guide examples).
function Invoke-ConsumerWithMockProvider {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        [Parameter(Mandatory = $true)][string]$MockProvider,
        [Parameter(Mandatory = $true)][string]$Consumer,
        [string[]]$ProviderArguments = @()
    )

    $startInfo = [System.Diagnostics.ProcessStartInfo]::new($MockProvider)
    foreach ($argument in $ProviderArguments) { $startInfo.ArgumentList.Add($argument) }
    $startInfo.UseShellExecute = $false
    $startInfo.RedirectStandardOutput = $true
    $provider = [System.Diagnostics.Process]::Start($startInfo)
    try {
        $portLine = $provider.StandardOutput.ReadLine()
        $port = 0
        if (-not [int]::TryParse($portLine, [ref]$port) -or $port -le 0) {
            throw "$Name mock provider did not report a port: '$portLine'"
        }

        & $Consumer "http://127.0.0.1:$port"
        if ($LASTEXITCODE -ne 0) { throw "$Name consumer execution failed: $LASTEXITCODE" }

        if (-not $provider.WaitForExit(30000)) {
            throw "$Name mock provider did not finish after the consumer exited."
        }
        if ($provider.ExitCode -ne 0) {
            throw "$Name mock provider reported unexpected requests: $($provider.ExitCode)"
        }
    } finally {
        if (-not $provider.HasExited) {
            $provider.Kill()
            [void]$provider.WaitForExit(5000)
        }
        $provider.Dispose()
    }
}

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$fixture = Join-Path $repoRoot "native/consumer-smoke/windows"
$workDir = Join-Path ([System.IO.Path]::GetTempPath()) ("native-oidc-release-consumer-" + [guid]::NewGuid())
# The .NET runtime identifier and the CMake platform name for -Architecture.
# The dotnet-guide projects name PlatformTarget and RuntimeIdentifier in their
# csproj files; the command-line properties below override both, and the x64
# values match what the csproj files already say.
$runtimeIdentifier = "win-$Architecture"
$platformTarget = if ($Architecture -eq "arm64") { "ARM64" } else { "x64" }
$cmakePlatform = if ($Architecture -eq "arm64") { "ARM64" } else { "x64" }

try {
    Expand-Archive -Path $Package -DestinationPath $workDir
    $packageRoot = Get-Item $workDir
    if (-not (Test-Path (Join-Path $packageRoot.FullName "include/native_oidc_windows.h"))) {
        $packageRoot = Get-ChildItem -Path $workDir -Directory | Select-Object -First 1
    }
    if ($null -eq $packageRoot -or -not (Test-Path (Join-Path $packageRoot.FullName "include/native_oidc_windows.h"))) {
        throw "Windows release archive has no package root with include/native_oidc_windows.h."
    }
    foreach ($file in "LICENSE", "THIRD_PARTY_LICENSES.txt", "RUST_STANDARD_LIBRARY_COPYRIGHT.html") {
        $path = Join-Path $packageRoot.FullName $file
        if (-not (Test-Path $path) -or (Get-Item $path).Length -eq 0) {
            throw "Windows release archive is missing $file."
        }
    }
    if ($RequireAuthenticodeSignature) {
        $signatureArguments = @{ Path = (Join-Path $packageRoot.FullName "native_oidc.dll") }
        if ($ExpectedSigner) { $signatureArguments.ExpectedSigner = $ExpectedSigner }
        & (Join-Path $PSScriptRoot "check-authenticode-signature.ps1") @signatureArguments
    }

    $mockBuild = Join-Path $workDir "mock-provider-build"
    dotnet build (Join-Path $fixture "mock-provider/NativeOidcMockProvider.csproj") `
        --configuration Release `
        --runtime $runtimeIdentifier --self-contained true `
        "--output=$mockBuild"
    if ($LASTEXITCODE -ne 0) { throw "Mock provider build failed: $LASTEXITCODE" }
    $mockProvider = Join-Path $mockBuild "NativeOidcMockProvider.exe"

    $cppBuild = Join-Path $workDir "cpp-build"
    cmake -S (Join-Path $fixture "cpp") -B $cppBuild -A $cmakePlatform "-DNATIVE_OIDC_PACKAGE=$($packageRoot.FullName)"
    if ($LASTEXITCODE -ne 0) { throw "C++ consumer configure failed: $LASTEXITCODE" }
    cmake --build $cppBuild --config Release
    if ($LASTEXITCODE -ne 0) { throw "C++ consumer build failed: $LASTEXITCODE" }
    Invoke-ConsumerWithMockProvider -Name "C++" -MockProvider $mockProvider `
        -Consumer (Join-Path $cppBuild "Release/native_oidc_release_consumer.exe")
    # The C++ guide's examples (docs/windows-cpp-guide.md), built by the same
    # CMake project from the guide's cpp blocks.
    Invoke-ConsumerWithMockProvider -Name "C++ guide examples" -MockProvider $mockProvider `
        -Consumer (Join-Path $cppBuild "Release/native_oidc_guide_examples.exe") `
        -ProviderArguments @("guide")
    # The v0.9.0-style C consumer uses a null result, so it needs no provider.
    # It links the three legacy accessors, so a dropped legacy export fails.
    & (Join-Path $cppBuild "Release/native_oidc_compat_consumer.exe")
    if ($LASTEXITCODE -ne 0) { throw "C compatibility consumer failed: $LASTEXITCODE" }

    $dotnetBuild = Join-Path $workDir "dotnet-build"
    dotnet build (Join-Path $fixture "dotnet/NativeOidcReleaseConsumer.csproj") `
        --configuration Release `
        --runtime $runtimeIdentifier --self-contained true `
        "--property:NativeOidcPackage=$($packageRoot.FullName)" `
        "--output=$dotnetBuild"
    if ($LASTEXITCODE -ne 0) { throw ".NET consumer build failed: $LASTEXITCODE" }
    Invoke-ConsumerWithMockProvider -Name ".NET" -MockProvider $mockProvider `
        -Consumer (Join-Path $dotnetBuild "NativeOidcReleaseConsumer.exe")

    # The .NET guide's examples (docs/windows-dotnet-guide.md): both projects
    # compile the guide's csharp blocks before each build. The minimal
    # application is built but not run, because it opens the system browser.
    $dotnetGuide = Join-Path $fixture "dotnet-guide"
    $dotnetGuideBuild = Join-Path $workDir "dotnet-guide-build"
    dotnet build (Join-Path $dotnetGuide "examples/NativeOidcGuideExamples.csproj") `
        --configuration Release `
        --runtime $runtimeIdentifier --self-contained true `
        "--property:PlatformTarget=$platformTarget" `
        "--property:NativeOidcPackage=$($packageRoot.FullName)" `
        "--output=$dotnetGuideBuild"
    if ($LASTEXITCODE -ne 0) { throw ".NET guide examples build failed: $LASTEXITCODE" }
    Invoke-ConsumerWithMockProvider -Name ".NET guide examples" -MockProvider $mockProvider `
        -Consumer (Join-Path $dotnetGuideBuild "NativeOidcGuideExamples.exe") `
        -ProviderArguments @("dotnet-guide")
    dotnet build (Join-Path $dotnetGuide "app/NativeOidcGuideApp.csproj") `
        --configuration Release `
        --runtime $runtimeIdentifier --self-contained true `
        "--property:PlatformTarget=$platformTarget" `
        "--property:NativeOidcPackage=$($packageRoot.FullName)" `
        "--output=$(Join-Path $workDir "dotnet-guide-app-build")"
    if ($LASTEXITCODE -ne 0) { throw ".NET guide application build failed: $LASTEXITCODE" }
} finally {
    if (-not $KeepWorkDir) {
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $workDir
    }
}
