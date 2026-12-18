using System;
using System.Runtime.InteropServices;
using Xunit;

namespace ProjectFlora.NativeOidc.Tests;

/// <summary>
/// Reports whether <c>native_oidc.dll</c> can be loaded in this process. The
/// tests that need the library skip when it cannot, so the suite runs on any
/// operating system and in runs that did not build the library. The CI job
/// puts the directory of the DLL it built on <c>PATH</c> before
/// <c>dotnet test</c> and sets <see cref="RequireVariable"/> to <c>1</c>, so
/// the same run fails instead of skipping when the DLL cannot be loaded;
/// locally, place the DLL next to the test assembly or on <c>PATH</c>
/// (native/windows/README.md).
/// </summary>
internal static class NativeLibraryProbe
{
    /// <summary>
    /// The environment variable that turns the skip into a failure: a run
    /// with this variable set to <c>1</c> requires the DLL-gated tests to
    /// run. The CI job sets it (the <c>windows_core</c> job in
    /// <c>.github/workflows/ci.yml</c>); local runs leave it unset, so the
    /// tests keep skipping on machines without the DLL.
    /// </summary>
    public const string RequireVariable = "NATIVE_OIDC_REQUIRE_NATIVE_TESTS";

    /// <summary>
    /// Whether <c>native_oidc.dll</c> loaded once for this process. The
    /// loader keeps the module loaded, so the <c>DllImport</c> calls of the
    /// wrapper resolve to the same library.
    /// </summary>
    public static bool IsAvailable { get; } = TryLoadNativeLibrary();

    /// <summary>
    /// Gates a test that needs the native library: skips it when
    /// <c>native_oidc.dll</c> cannot be loaded and the run does not require
    /// the native tests, and fails it instead when <see cref="RequireVariable"/>
    /// is set to <c>1</c>, so a CI run cannot stay green on skipped tests.
    /// </summary>
    /// <param name="skipReason">The skip message for runs without the requirement.</param>
    public static void SkipUnlessAvailable(string skipReason)
    {
        if (IsAvailable)
        {
            return;
        }

        if (Environment.GetEnvironmentVariable(RequireVariable) == "1")
        {
            throw new InvalidOperationException(
                skipReason + " This run requires the native tests ("
                + RequireVariable + "=1), so the missing library is a failure.");
        }

        Assert.Skip(skipReason);
    }

    private static bool TryLoadNativeLibrary()
    {
        try
        {
            // Resolve beside the wrapper assembly, as the wrapper's DllImport
            // does, so the "next to the test assembly" placement documented in
            // native/windows/README.md works even when the test host runs from
            // another directory. A null resolver falls back to the default
            // search, so a DLL on PATH still loads.
            return NativeLibrary.TryLoad(
                "native_oidc.dll", typeof(NativeOidcWindows).Assembly, null, out _);
        }
        catch (Exception)
        {
            // A load failure of any kind, including a bad image (wrong
            // architecture), means the tests that need the DLL cannot run.
            return false;
        }
    }
}