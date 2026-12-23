# Builds the NuGet package (NativeOIDC-<version>.nupkg) from the two Windows
# release ZIPs and validates it (Issue #469; docs/releasing.md). The release
# workflow runs scripts/package-windows.ps1 for both architectures first:
# the package takes its DLLs and its license notices from the ZIPs, so the
# nupkg ships the release's own bytes, and the wrapper is packed from the x64
# ZIP's own dotnet/NativeOidcWindows.csproj, so it carries the ZIP's wrapper
# source compiled.
#
# -X64Package and -Arm64Package are native-oidc-windows-<version>.zip and
# native-oidc-windows-arm64-<version>.zip. -Version is the release version,
# checked against both DLLs' version resources and written into the package.
# -OutputDirectory receives the validated nupkg (default: dist).
#
# Without -SkipConsumer, scripts/check-nuget-consumer.ps1 then restores the
# package on the host architecture and runs the consumer against it; the
# release workflow adds the ARM64 consumer lane on its own runner.
param(
    [Parameter(Mandatory = $true)]
    [string]$X64Package,
    [Parameter(Mandatory = $true)]
    [string]$Arm64Package,
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [string]$OutputDirectory = "dist",
    [switch]$SkipConsumer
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

# The ZIP has no top-level directory (scripts/package-windows.ps1 zips the
# package directory's contents), but an archive with one is still accepted,
# as in check-windows-release-consumer.ps1.
function Get-ZIPPackageRoot {
    param([string]$Root)
    if (Test-Path (Join-Path $Root "include/native_oidc_windows.h")) { return $Root }
    $child = Get-ChildItem -Path $Root -Directory | Select-Object -First 1
    if ($null -ne $child -and (Test-Path (Join-Path $child.FullName "include/native_oidc_windows.h"))) {
        return $child.FullName
    }
    throw "Windows release archive has no package root with include/native_oidc_windows.h."
}

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
# Relative inputs resolve against the repository root, whatever the caller's
# working directory is (package-windows.ps1 pushes there instead).
foreach ($name in "X64Package", "Arm64Package", "OutputDirectory") {
    $value = Get-Variable -Name $name -ValueOnly
    if ($value -and -not [System.IO.Path]::IsPathRooted($value)) {
        Set-Variable -Name $name -Value (Join-Path $repoRoot $value)
    }
}
foreach ($pair in @(@("x64", $X64Package), @("arm64", $Arm64Package))) {
    if (-not (Test-Path $pair[1])) { throw "$($pair[0]) release archive not found: $($pair[1])" }
}
$noticeFiles = "LICENSE", "THIRD_PARTY_LICENSES.txt", "RUST_STANDARD_LIBRARY_COPYRIGHT.html"

$workDir = Join-Path ([System.IO.Path]::GetTempPath()) ("native-oidc-nuget-package-" + [guid]::NewGuid())
try {
    New-Item -ItemType Directory -Force $workDir | Out-Null

    # Extract both ZIPs and locate each package root.
    $roots = @{}
    foreach ($pair in @(@("x64", $X64Package), @("arm64", $Arm64Package))) {
        $extract = Join-Path $workDir $pair[0]
        New-Item -ItemType Directory -Force $extract | Out-Null
        Expand-Archive -Path $pair[1] -DestinationPath $extract
        $roots[$pair[0]] = Get-ZIPPackageRoot -Root $extract
    }

    # Every architecture's evidence: the DLL's PE machine and its version
    # resource, as package-windows.ps1 checks at build time, re-verified here
    # on the bytes that go into the package.
    $evidence = @{}
    foreach ($pair in @(@("x64", "0x8664"), @("arm64", "0xAA64"))) {
        $arch = $pair[0]
        $dll = Join-Path $roots[$arch] "native_oidc.dll"
        if (-not (Test-Path $dll)) { throw "$arch release archive has no native_oidc.dll." }
        $machine = Get-PEMachine $dll
        if ($machine -ne $pair[1]) {
            throw "$dll PE machine is $machine, expected $($pair[1]) ($arch)."
        }
        $versionInfo = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($dll)
        foreach ($field in "ProductName", "ProductVersion", "FileVersion") {
            $expected = if ($field -eq "ProductName") { "NativeOIDC" } else { $Version }
            if ($versionInfo.$field -ne $expected) {
                throw "native_oidc.dll version resource has $field '$($versionInfo.$field)', expected '$expected'."
            }
        }
        $evidence[$arch] = @{
            DLL     = $dll
            Machine = $machine
            Hash    = (Get-FileHash $dll -Algorithm SHA256).Hash
        }
    }

    # The notices and the wrapper source: present at both ZIP roots, and the
    # two ZIPs carry the same bytes (one release, one commit).
    $requiredFiles = $noticeFiles + @("dotnet/NativeOidcWindows.cs", "dotnet/NativeOidcWindows.csproj")
    foreach ($file in $requiredFiles) {
        $x64File = Join-Path $roots["x64"] $file
        $arm64File = Join-Path $roots["arm64"] $file
        if (-not (Test-Path $x64File) -or -not (Test-Path $arm64File)) {
            throw "Release archives do not both carry $file."
        }
        if ((Get-FileHash $x64File -Algorithm SHA256).Hash -ne (Get-FileHash $arm64File -Algorithm SHA256).Hash) {
            throw "The two release archives carry different bytes for $file."
        }
        if ((Get-Item $x64File).Length -eq 0) { throw "Release archive file is empty: $file." }
    }

    # Stage the DLLs where the wrapper csproj packs them as RID assets.
    $stage = Join-Path $workDir "stage"
    New-Item -ItemType Directory -Force (Join-Path $stage "runtimes/win-x64/native") | Out-Null
    New-Item -ItemType Directory -Force (Join-Path $stage "runtimes/win-arm64/native") | Out-Null
    Copy-Item $evidence["x64"].DLL (Join-Path $stage "runtimes/win-x64/native/native_oidc.dll")
    Copy-Item $evidence["arm64"].DLL (Join-Path $stage "runtimes/win-arm64/native/native_oidc.dll")

    # Pack from the ZIP's own csproj, with the notices taken from the ZIPs
    # and the package README from this checkout (the ZIP does not carry it).
    $packOutput = Join-Path $workDir "pack"
    New-Item -ItemType Directory -Force $packOutput | Out-Null
    dotnet pack (Join-Path $roots["x64"] "dotnet/NativeOidcWindows.csproj") `
        --configuration Release `
        "-p:PackageVersion=$Version" `
        "-p:NativeOidcX64Native=$(Join-Path $stage 'runtimes/win-x64/native/native_oidc.dll')" `
        "-p:NativeOidcArm64Native=$(Join-Path $stage 'runtimes/win-arm64/native/native_oidc.dll')" `
        "-p:NativeOidcPackageReadme=$(Join-Path $repoRoot 'native/windows/dotnet/package-readme.md')" `
        "-p:NativeOidcLicenseFile=$(Join-Path $roots['x64'] 'LICENSE')" `
        "-p:NativeOidcThirdPartyLicenses=$(Join-Path $roots['x64'] 'THIRD_PARTY_LICENSES.txt')" `
        "-p:NativeOidcRustCopyright=$(Join-Path $roots['x64'] 'RUST_STANDARD_LIBRARY_COPYRIGHT.html')" `
        --output $packOutput
    if ($LASTEXITCODE -ne 0) { throw "dotnet pack failed: $LASTEXITCODE" }

    $nupkg = Join-Path $packOutput "NativeOIDC.$Version.nupkg"
    if (-not (Test-Path $nupkg)) { throw "dotnet pack produced no NativeOIDC.$Version.nupkg." }

    # Verify the package: the entry list, the packed bytes against the ZIPs'
    # own, and the nuspec's identity.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::OpenRead($nupkg)
    try {
        $entries = @{}
        foreach ($entry in $zip.Entries) { $entries[$entry.FullName] = $entry }
        $expectedEntries = @(
            "lib/netstandard2.1/NativeOidcWindows.dll",
            "runtimes/win-x64/native/native_oidc.dll",
            "runtimes/win-arm64/native/native_oidc.dll",
            "LICENSE",
            "THIRD_PARTY_LICENSES.txt",
            "RUST_STANDARD_LIBRARY_COPYRIGHT.html",
            "README.md",
            "NativeOIDC.nuspec"
        )
        foreach ($expected in $expectedEntries) {
            if (-not $entries.ContainsKey($expected)) {
                throw "The package has no $expected entry."
            }
        }
        $comparePairs = @(
            @("runtimes/win-x64/native/native_oidc.dll", $evidence["x64"].DLL),
            @("runtimes/win-arm64/native/native_oidc.dll", $evidence["arm64"].DLL),
            @("LICENSE", (Join-Path $roots["x64"] "LICENSE")),
            @("THIRD_PARTY_LICENSES.txt", (Join-Path $roots["x64"] "THIRD_PARTY_LICENSES.txt")),
            @("RUST_STANDARD_LIBRARY_COPYRIGHT.html", (Join-Path $roots["x64"] "RUST_STANDARD_LIBRARY_COPYRIGHT.html"))
        )
        foreach ($pair in $comparePairs) {
            $packed = Join-Path $workDir ("packed-" + ($pair[0] -replace "[/\\]", "-"))
            $stream = $entries[$pair[0]].Open()
            try {
                $fileStream = [System.IO.File]::Create($packed)
                try { $stream.CopyTo($fileStream) } finally { $fileStream.Dispose() }
            } finally { $stream.Dispose() }
            if ((Get-FileHash $packed -Algorithm SHA256).Hash -ne (Get-FileHash $pair[1] -Algorithm SHA256).Hash) {
                throw "The package's $($pair[0]) does not match the release archive's bytes."
            }
        }
        $nuspecEntry = $entries["NativeOIDC.nuspec"].Open()
        $reader = [System.IO.StreamReader]::new($nuspecEntry)
        try { $nuspecText = $reader.ReadToEnd() } finally { $reader.Dispose(); $nuspecEntry.Dispose() }
        $nuspec = [xml]$nuspecText
        if ($nuspec.package.metadata.id -ne "NativeOIDC") {
            throw "The nuspec id is '$($nuspec.package.metadata.id)', expected 'NativeOIDC'."
        }
        if ($nuspec.package.metadata.version -ne $Version) {
            throw "The nuspec version is '$($nuspec.package.metadata.version)', expected '$Version'."
        }
        if ($nuspec.package.metadata.license.type -ne "expression" -or $nuspec.package.metadata.license.InnerText -ne "Apache-2.0") {
            throw "The nuspec license is not the Apache-2.0 expression."
        }
    } finally {
        $zip.Dispose()
    }

    # Hand the validated package to its output directory.
    New-Item -ItemType Directory -Force $OutputDirectory | Out-Null
    $finalNupkg = Join-Path $OutputDirectory "NativeOIDC.$Version.nupkg"
    Copy-Item $nupkg $finalNupkg -Force
    $nupkgHash = (Get-FileHash $finalNupkg -Algorithm SHA256).Hash

    # The host-architecture consumer check; the release workflow adds the
    # ARM64 lane on its own runner.
    if ($SkipConsumer) {
        Write-Output "Skipped the NuGet consumer check (-SkipConsumer)."
    } else {
        $consumerArchitecture = switch ($env:PROCESSOR_ARCHITECTURE) {
            "AMD64" { "x64" }
            "ARM64" { "arm64" }
            default { throw "Unsupported host architecture: $($env:PROCESSOR_ARCHITECTURE)" }
        }
        & (Join-Path $PSScriptRoot "check-nuget-consumer.ps1") -Package $finalNupkg -Architecture $consumerArchitecture -Version $Version
        if ($LASTEXITCODE -ne 0) { throw "The NuGet consumer check failed on $consumerArchitecture." }
    }

    $lines = @(
        "### NuGet package",
        "",
        "| Item | Value |",
        "| --- | --- |",
        "| Package | $([System.IO.Path]::GetFileName($finalNupkg)) |",
        "| Version | $Version |",
        "| SHA-256 | $nupkgHash |",
        "| native_oidc.dll (win-x64) PE machine | $($evidence['x64'].Machine) |",
        "| native_oidc.dll (win-arm64) PE machine | $($evidence['arm64'].Machine) |",
        "| native_oidc.dll (win-x64) SHA-256 | $($evidence['x64'].Hash) |",
        "| native_oidc.dll (win-arm64) SHA-256 | $($evidence['arm64'].Hash) |"
    )
    $text = $lines -join "`n"
    Write-Output $text
    if ($env:GITHUB_STEP_SUMMARY) {
        $text | Out-File -FilePath $env:GITHUB_STEP_SUMMARY -Append
    }
} finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $workDir
}