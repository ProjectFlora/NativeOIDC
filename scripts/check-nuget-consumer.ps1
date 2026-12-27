# Validates a NuGet package (NativeOIDC.<version>.nupkg) the way a consumer
# uses it (Issue #469): restores the package from a feed into the NuGet
# consumer fixture, builds it self-contained for one architecture, checks the
# output carries the managed wrapper and the matching native DLL, and runs the
# consumer against the local mock provider so the native library is loaded and
# exercised.
#
# -Architecture selects the consumer RID: win-x64 (the default) or win-arm64;
# the packaged native_oidc.dll and the consumer executable must both carry
# that RID's PE machine. -Version is the package version the consumer
# references, so a restore failure is the check that the feed carries exactly
# this version.
# -Source is the feed to restore from (a local directory or a URL such as
# https://api.nuget.org/v3/index.json): the release-consumer workflow
# validates the published package with it and needs no -Package, because the
# restore resolves the version from the feed itself. Without -Source,
# -Package (the .nupkg) is required and is copied into an isolated local feed
# directory; nuget.org then joins as a second source, because a local-only
# feed cannot supply the self-contained runtime packs, and a package source
# mapping keeps the NativeOIDC ID on the local feed alone so the restore
# exercises the candidate this run staged.
param(
    [string]$Package,
    [ValidateSet("x64", "arm64")]
    [string]$Architecture = "x64",
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [string]$Source
)

$ErrorActionPreference = "Stop"

function Get-PEMachine {
    param([string]$Path)
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    if ($peOffset -lt 0 -or $peOffset + 6 -gt $bytes.Length) {
        throw "$Path is not a PE file"
    }
    return "0x{0:X4}" -f [BitConverter]::ToUInt16($bytes, $peOffset + 4)
}

# Runs the consumer against a fresh local mock provider, as
# check-windows-release-consumer.ps1 does: the provider prints its port on the
# first standard output line, the consumer receives the provider base URL as
# its only argument. Both must exit with 0.
function Invoke-NuGetConsumerWithMockProvider {
    param(
        [Parameter(Mandatory = $true)][string]$Consumer,
        [Parameter(Mandatory = $true)][string]$MockProvider
    )
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new($MockProvider)
    $startInfo.UseShellExecute = $false
    $startInfo.RedirectStandardOutput = $true
    $provider = [System.Diagnostics.Process]::Start($startInfo)
    try {
        $portLine = $provider.StandardOutput.ReadLine()
        $port = 0
        if (-not [int]::TryParse($portLine, [ref]$port) -or $port -le 0) {
            throw "NuGet consumer mock provider did not report a port: '$portLine'"
        }

        & $Consumer "http://127.0.0.1:$port"
        if ($LASTEXITCODE -ne 0) { throw "NuGet consumer execution failed: $LASTEXITCODE" }

        if (-not $provider.WaitForExit(30000)) {
            throw "NuGet consumer mock provider did not finish after the consumer exited."
        }
        if ($provider.ExitCode -ne 0) {
            throw "NuGet consumer mock provider reported unexpected requests: $($provider.ExitCode)"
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
if (-not $Source -and -not $Package) {
    throw "-Package is required without -Source: the isolated feed copies the package into it."
}
if ($Package) {
    if (-not (Test-Path $Package)) { throw "NuGet package not found: $Package" }
    $Package = (Resolve-Path $Package).Path
}
$fixture = Join-Path $repoRoot "native/consumer-smoke/windows/nuget"
$mockFixture = Join-Path $repoRoot "native/consumer-smoke/windows/mock-provider"
$workDir = Join-Path ([System.IO.Path]::GetTempPath()) ("native-oidc-nuget-consumer-" + [guid]::NewGuid())
$runtimeIdentifier = "win-$Architecture"
$expectedMachine = if ($Architecture -eq "arm64") { "0xAA64" } else { "0x8664" }

try {
    New-Item -ItemType Directory -Force $workDir | Out-Null

    # The consumer project is copied next to the nuget.config so the restore
    # resolves through this check's feeds only: <clear/> drops every inherited
    # source. A URL -Source (the published-package validation) stands alone; a
    # local feed cannot supply the self-contained runtime packs, so nuget.org
    # joins as the second source then. With two feeds a package source mapping
    # routes the NativeOIDC ID to the local feed alone (the exact-ID pattern
    # outranks the "*" default), so a rerun after publication — where nuget.org
    # already carries the same version — cannot serve the published copy
    # instead of the candidate staged here; every other package, the runtime
    # packs included, comes from nuget.org.
    $consumerDir = Join-Path $workDir "consumer"
    Copy-Item -Recurse $fixture $consumerDir
    $sources = @()
    if ($Source) {
        $sources += $Source
    } else {
        $feedDir = Join-Path $workDir "feed"
        New-Item -ItemType Directory -Force $feedDir | Out-Null
        Copy-Item $Package $feedDir
        $sources += $feedDir
        $sources += "https://api.nuget.org/v3/index.json"
    }
    $sourceXml = for ($index = 0; $index -lt $sources.Count; $index++) {
        "    <add key=`"source$index`" value=`"$($sources[$index].Replace('\', '/'))`" />"
    }
    # In -Package mode source0 is the local feed and source1 nuget.org, as
    # above. Once packageSourceMapping exists every package must match a
    # pattern, so nuget.org carries the "*" default for everything else.
    $mappingXml = if ($Source) {
        @()
    } else {
        @(
            '  <packageSourceMapping>'
            '    <packageSource key="source0">'
            '      <package pattern="NativeOIDC" />'
            '    </packageSource>'
            '    <packageSource key="source1">'
            '      <package pattern="*" />'
            '    </packageSource>'
            '  </packageSourceMapping>'
        )
    }
    @(
        '<?xml version="1.0" encoding="utf-8"?>'
        '<configuration>'
        '  <packageSources>'
        '    <clear />'
        $sourceXml
        '  </packageSources>'
        $mappingXml
        '</configuration>'
    ) -join "`n" | Set-Content -Path (Join-Path $consumerDir "nuget.config") -Encoding utf8

    # One build does the restore and the build, so the RID and the
    # self-contained setting reach the runtime pack resolution. The build
    # fails when the feed lacks NativeOIDC at -Version. The packages folder
    # is isolated per run: the global cache would serve an already-extracted
    # NativeOIDC of the same ID and version without consulting any feed, and
    # this check must verify the package the feed carries.
    $env:NUGET_PACKAGES = Join-Path $workDir "packages"
    $buildDir = Join-Path $workDir "build"
    dotnet build (Join-Path $consumerDir "NativeOidcNuGetConsumer.csproj") `
        --configuration Release `
        --runtime $runtimeIdentifier --self-contained true `
        "-p:NativeOidcVersion=$Version" `
        "--output=$buildDir"
    $buildExit = $LASTEXITCODE
    Remove-Item Env:NUGET_PACKAGES -ErrorAction SilentlyContinue
    if ($buildExit -ne 0) { throw "NuGet consumer build failed: $buildExit" }

    # The output must carry the package's managed runtime asset and the RID's
    # native asset, both at the RID's PE machine.
    $managed = Join-Path $buildDir "NativeOidcWindows.dll"
    if (-not (Test-Path $managed)) {
        throw "The build output has no NativeOidcWindows.dll: the package's lib/ runtime asset was not copied."
    }
    $native = Join-Path $buildDir "native_oidc.dll"
    if (-not (Test-Path $native)) {
        throw "The build output has no native_oidc.dll: NuGet did not select the $runtimeIdentifier native asset."
    }
    $nativeMachine = Get-PEMachine $native
    if ($nativeMachine -ne $expectedMachine) {
        throw "native_oidc.dll PE machine is $nativeMachine, expected $expectedMachine ($runtimeIdentifier)."
    }
    $consumer = Join-Path $buildDir "NativeOidcNuGetConsumer.exe"
    if (-not (Test-Path $consumer)) { throw "The build output has no NativeOidcNuGetConsumer.exe." }
    $consumerMachine = Get-PEMachine $consumer
    if ($consumerMachine -ne $expectedMachine) {
        throw "NuGet consumer executable PE machine is $consumerMachine, expected $expectedMachine ($runtimeIdentifier)."
    }

    $mockBuild = Join-Path $workDir "mock-provider-build"
    dotnet build (Join-Path $mockFixture "NativeOidcMockProvider.csproj") `
        --configuration Release `
        --runtime $runtimeIdentifier --self-contained true `
        "--output=$mockBuild"
    if ($LASTEXITCODE -ne 0) { throw "Mock provider build failed: $LASTEXITCODE" }
    Invoke-NuGetConsumerWithMockProvider -Consumer $consumer `
        -MockProvider (Join-Path $mockBuild "NativeOidcMockProvider.exe")

    $lines = @(
        "### NuGet consumer ($runtimeIdentifier)",
        "",
        "| Item | Value |",
        "| --- | --- |",
        "| Package | $(if ($Package) { [System.IO.Path]::GetFileName($Package) } else { "NativeOIDC $Version, restored from the feed" }) |",
        "| Version | $Version |",
        "| Feed | $(if ($Source) { $Source } else { 'isolated local directory, plus nuget.org for the runtime packs' }) |",
        "| native_oidc.dll PE machine | $nativeMachine |",
        "| NuGet consumer executable PE machine | $consumerMachine |",
        "| Mock provider flow | refresh, revocation, and stored session served and checked |"
    )
    $text = $lines -join "`n"
    Write-Output $text
    if ($env:GITHUB_STEP_SUMMARY) {
        $text | Out-File -FilePath $env:GITHUB_STEP_SUMMARY -Append
    }
} finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $workDir
}