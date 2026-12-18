using System;
using System.Runtime.InteropServices;

namespace ProjectFlora.NativeOidc.Tests;

/// <summary>
/// Reports whether <c>native_oidc.dll</c> can be loaded in this process. The
/// tests that need the library skip when it cannot, so the suite runs on any
/// operating system and in runs that did not build the library. The CI job
/// puts the directory of the DLL it built on <c>PATH</c> before
/// <c>dotnet test</c>; locally, place the DLL next to the test assembly or
/// on <c>PATH</c> (native/windows/README.md).
/// </summary>
internal static class NativeLibraryProbe
{
    /// <summary>
    /// Whether <c>native_oidc.dll</c> loaded once for this process. The
    /// loader keeps the module loaded, so the <c>DllImport</c> calls of the
    /// wrapper resolve to the same library.
    /// </summary>
    public static bool IsAvailable { get; } = TryLoadNativeLibrary();

    private static bool TryLoadNativeLibrary()
    {
        try
        {
            return NativeLibrary.TryLoad("native_oidc.dll", out _);
        }
        catch (Exception)
        {
            // A load failure of any kind, including a bad image (wrong
            // architecture), means the tests that need the DLL cannot run.
            return false;
        }
    }
}