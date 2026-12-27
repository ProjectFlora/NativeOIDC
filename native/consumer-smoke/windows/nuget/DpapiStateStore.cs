using System;
using System.IO;
using System.Runtime.Versioning;
using System.Security.Cryptography;
using System.Text;
using System.Threading.Tasks;
using ProjectFlora.NativeOidc;

// An example store (#491): one file per key, encrypted with DPAPI for the
// current Windows user. It follows the persistence code of
// docs/windows-dotnet-guide.md. It is not part of the published packages: the
// host chooses its store and remains responsible for its security.
//
// Stored sessions wait for each call before the next one, so the methods run
// synchronously and need no lock for one key.
[SupportedOSPlatform("windows")]
internal sealed class DpapiStateStore : IAuthenticationStateStore
{
    // Ties the data to this application, but is not a secret.
    private static readonly byte[] Entropy =
        Encoding.UTF8.GetBytes("com.example.my-app/native-oidc-store/v1");

    private readonly string directory;

    public DpapiStateStore(string directory) => this.directory = Path.GetFullPath(directory);

    // Keys are opaque and can contain characters that a file name cannot.
    public string FileFor(string key) => Path.Combine(
        directory, Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(key))) + ".bin");

    public Task<string?> LoadAsync(string key)
    {
        byte[] encrypted;
        try
        {
            encrypted = File.ReadAllBytes(FileFor(key));
        }
        catch (Exception error) when (error is FileNotFoundException or DirectoryNotFoundException)
        {
            return Task.FromResult<string?>(null);
        }
        catch (Exception error) when (StoreErrorOf(error) is { } storeError)
        {
            throw new StateStoreException(storeError);
        }

        // A CryptographicException, for example for a file from another user,
        // reaches the session as StateStoreError.Other.
        var plaintext = ProtectedData.Unprotect(encrypted, Entropy, DataProtectionScope.CurrentUser);
        try
        {
            return Task.FromResult<string?>(Encoding.UTF8.GetString(plaintext));
        }
        finally
        {
            CryptographicOperations.ZeroMemory(plaintext);
        }
    }

    public Task SaveAsync(string key, string serializedState)
    {
        var plaintext = Encoding.UTF8.GetBytes(serializedState);
        byte[] encrypted;
        try
        {
            encrypted = ProtectedData.Protect(plaintext, Entropy, DataProtectionScope.CurrentUser);
        }
        finally
        {
            CryptographicOperations.ZeroMemory(plaintext);
        }

        var file = FileFor(key);
        var temporaryFile = file + ".tmp";
        try
        {
            Directory.CreateDirectory(directory);
            using (var stream = new FileStream(
                temporaryFile, FileMode.Create, FileAccess.Write, FileShare.None, 4096, FileOptions.WriteThrough))
            {
                stream.Write(encrypted);
            }
            // Replaces the entry in one step, so that a failed save keeps the
            // previous one.
            File.Move(temporaryFile, file, overwrite: true);
        }
        catch (Exception error) when (StoreErrorOf(error) is { } storeError)
        {
            TryDelete(temporaryFile);
            throw new StateStoreException(storeError);
        }
        return Task.CompletedTask;
    }

    public Task DeleteAsync(string key)
    {
        try
        {
            // An interrupted save can leave a temporary file with a newer
            // refresh token.
            File.Delete(FileFor(key) + ".tmp");
            File.Delete(FileFor(key));  // a missing file is not an error
        }
        catch (DirectoryNotFoundException)
        {
            // Nothing was ever saved.
        }
        catch (Exception error) when (StoreErrorOf(error) is { } storeError)
        {
            throw new StateStoreException(storeError);
        }
        return Task.CompletedTask;
    }

    private static StateStoreError? StoreErrorOf(Exception error) => error switch
    {
        UnauthorizedAccessException => StateStoreError.AccessDenied,
        IOException => StateStoreError.Unavailable,
        _ => null,
    };

    private static void TryDelete(string path)
    {
        try
        {
            File.Delete(path);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
        }
    }
}
