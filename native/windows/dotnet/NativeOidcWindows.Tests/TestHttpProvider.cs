using System;
using System.Collections.Generic;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace ProjectFlora.NativeOidc.Tests;

/// <summary>
/// A minimal in-process HTTP provider for the wrapper tests (#472): it
/// listens on an ephemeral 127.0.0.1 port and serves one scripted request —
/// either a fixed response (<see cref="ServeOnceAsync"/>) or a stall
/// (<see cref="StallOnceAsync"/>: the request is read and never answered) —
/// recording the method, target, and form fields of the request. The request
/// and response shapes follow the consumer-smoke fixture
/// (native/consumer-smoke/windows/mock-provider/Program.cs), so the wrapper
/// sees the traffic of a real broker. No new dependencies: raw sockets, like
/// the mock provider. Disposing the provider ends every pending exchange, so
/// a test can never hang the test host: the exchange tasks complete with
/// <c>null</c> when the provider is disposed mid-exchange.
/// </summary>
internal sealed class TestHttpProvider : IAsyncDisposable
{
    private readonly TcpListener _listener;
    private readonly CancellationTokenSource _lifetime = new();

    public TestHttpProvider()
    {
        _listener = new TcpListener(IPAddress.Loopback, 0);
        _listener.Start();
        BaseUrl = $"http://127.0.0.1:{((IPEndPoint)_listener.LocalEndpoint).Port}";
    }

    /// <summary>
    /// The provider's base URL, for example <c>http://127.0.0.1:50345</c>.
    /// </summary>
    public string BaseUrl { get; }

    /// <summary>
    /// Serves one <c>POST</c> to <paramref name="path"/> with a <c>200</c> and
    /// the scripted body, then completes with the recorded request. Any other
    /// request is answered with <c>400</c> and also recorded, so the wrapper
    /// surfaces it and the test's assertions report the mismatch.
    /// </summary>
    public async Task<RecordedRequest?> ServeOnceAsync(string path, string contentType, string responseBody)
    {
        try
        {
            using var connection = await _listener.AcceptTcpClientAsync(_lifetime.Token);
            using var stream = connection.GetStream();
            var request = await HttpRequest.ReadAsync(stream, _lifetime.Token);
            if (request is null)
            {
                throw new InvalidOperationException("the connection closed before a complete request");
            }

            var recorded = new RecordedRequest(
                request.Method, request.Target, HttpRequest.ParseForm(request.Body));
            if (IsExpected(request, path))
            {
                await WriteResponseAsync(stream, 200, contentType, responseBody, _lifetime.Token);
            }
            else
            {
                await WriteResponseAsync(stream, 400, "text/plain", "", _lifetime.Token);
            }
            return recorded;
        }
        catch (OperationCanceledException)
        {
            // The provider was disposed while the exchange was pending.
            return null;
        }
    }

    /// <summary>
    /// Accepts one <c>POST</c> to <paramref name="path"/>, reads it, releases
    /// <paramref name="requestRead"/>, and then holds the connection open
    /// without answering, until the client gives up (the cancellation aborts
    /// the request) or the provider is disposed. Completes with the recorded
    /// request once the connection ends. Any other request is answered with
    /// <c>404</c> without the release, so the test fails instead of passing
    /// against the wrong endpoint.
    /// </summary>
    public async Task<RecordedRequest?> StallOnceAsync(string path, SemaphoreSlim requestRead)
    {
        try
        {
            using var connection = await _listener.AcceptTcpClientAsync(_lifetime.Token);
            using var stream = connection.GetStream();
            var request = await HttpRequest.ReadAsync(stream, _lifetime.Token);
            if (request is null)
            {
                throw new InvalidOperationException("the connection closed before a complete request");
            }

            var recorded = new RecordedRequest(
                request.Method, request.Target, HttpRequest.ParseForm(request.Body));
            if (!IsExpected(request, path))
            {
                await WriteResponseAsync(stream, 404, "text/plain", "", _lifetime.Token);
                return recorded;
            }
            requestRead.Release();

            // Wait until the client closes the connection or the provider is
            // disposed; the response never arrives.
            var buffer = new byte[256];
            while (await stream.ReadAsync(buffer.AsMemory(), _lifetime.Token) > 0)
            {
            }
            return recorded;
        }
        catch (OperationCanceledException)
        {
            return null;
        }
    }

    public ValueTask DisposeAsync()
    {
        // Cancelling ends every pending exchange (its catch returns null);
        // the source is not disposed, so a token a pending read still holds
        // can never observe an ObjectDisposedException.
        _lifetime.Cancel();
        _listener.Stop();
        return ValueTask.CompletedTask;
    }

    private static bool IsExpected(HttpRequest request, string path) =>
        request.Method == "POST" && request.Target == path;

    private static async Task WriteResponseAsync(
        NetworkStream stream,
        int status,
        string contentType,
        string body,
        CancellationToken cancellation)
    {
        var reason = status switch
        {
            200 => "OK",
            400 => "Bad Request",
            404 => "Not Found",
            _ => "Service Unavailable",
        };
        var bodyBytes = Encoding.UTF8.GetBytes(body);
        var head = $"HTTP/1.1 {status} {reason}\r\n"
            + $"Content-Type: {contentType}\r\n"
            + $"Content-Length: {bodyBytes.Length}\r\n"
            + "Connection: close\r\n\r\n";
        await stream.WriteAsync(Encoding.ASCII.GetBytes(head).AsMemory(), cancellation);
        await stream.WriteAsync(bodyBytes.AsMemory(), cancellation);
        await stream.FlushAsync(cancellation);
    }

    /// <summary>
    /// One request the provider received: its method, target, and decoded
    /// form fields.
    /// </summary>
    internal sealed record RecordedRequest(
        string Method,
        string Target,
        IReadOnlyDictionary<string, string> Form)
    {
        /// <summary>
        /// The value of a form field, or <c>null</c> when the request did not
        /// carry it.
        /// </summary>
        public string? Field(string name) =>
            Form.TryGetValue(name, out var value) ? value : null;
    }

    /// <summary>
    /// The request reader and response-independent form parsing of the mock
    /// provider (native/consumer-smoke/windows/mock-provider/Program.cs): the
    /// request line and headers up to the blank line, then exactly
    /// Content-Length body bytes. It never waits for the client to close the
    /// connection, because the client keeps it open for the response.
    /// </summary>
    private sealed record HttpRequest(string Method, string Target, byte[] Body)
    {
        private const int MaxHeaderBytes = 16 * 1024;
        private const int MaxBodyBytes = 64 * 1024;

        public static async Task<HttpRequest?> ReadAsync(NetworkStream stream, CancellationToken cancellation)
        {
            var buffer = new List<byte>();
            var chunk = new byte[4096];
            var headerEnd = -1;
            while (headerEnd < 0)
            {
                var read = await stream.ReadAsync(chunk.AsMemory(), cancellation);
                if (read == 0)
                {
                    return null;
                }
                buffer.AddRange(chunk.AsSpan(0, read).ToArray());
                headerEnd = FindHeaderEnd(buffer);
                if (headerEnd < 0 && buffer.Count > MaxHeaderBytes)
                {
                    throw new InvalidOperationException("request headers are too large");
                }
            }

            var head = Encoding.ASCII.GetString(buffer.GetRange(0, headerEnd).ToArray());
            var lines = head.Split("\r\n");
            var requestLine = lines[0].Split(' ');
            if (requestLine.Length != 3)
            {
                throw new InvalidOperationException($"malformed request line '{lines[0]}'");
            }

            var contentLength = 0;
            foreach (var line in lines[1..])
            {
                var separator = line.IndexOf(':');
                if (separator > 0
                    && line[..separator].Trim().Equals("Content-Length", StringComparison.OrdinalIgnoreCase))
                {
                    contentLength = int.Parse(line[(separator + 1)..].Trim());
                }
            }
            if (contentLength < 0 || contentLength > MaxBodyBytes)
            {
                throw new InvalidOperationException($"unsupported Content-Length {contentLength}");
            }

            var body = new byte[contentLength];
            var buffered = Math.Min(buffer.Count - (headerEnd + 4), contentLength);
            buffer.CopyTo(headerEnd + 4, body, 0, buffered);
            var filled = buffered;
            while (filled < contentLength)
            {
                var read = await stream.ReadAsync(body.AsMemory(filled), cancellation);
                if (read == 0)
                {
                    return null;
                }
                filled += read;
            }

            return new HttpRequest(requestLine[0], requestLine[1], body);
        }

        public static Dictionary<string, string> ParseForm(byte[] body)
        {
            var form = new Dictionary<string, string>(StringComparer.Ordinal);
            foreach (var pair in Encoding.ASCII.GetString(body).Split('&', StringSplitOptions.RemoveEmptyEntries))
            {
                var separator = pair.IndexOf('=');
                var name = WebUtility.UrlDecode(separator < 0 ? pair : pair[..separator]);
                var value = separator < 0 ? "" : WebUtility.UrlDecode(pair[(separator + 1)..]);
                if (!form.TryAdd(name, value))
                {
                    throw new InvalidOperationException($"duplicate form field {name}");
                }
            }
            return form;
        }

        private static int FindHeaderEnd(List<byte> buffer)
        {
            for (var index = 0; index + 3 < buffer.Count; index++)
            {
                if (buffer[index] == '\r' && buffer[index + 1] == '\n'
                    && buffer[index + 2] == '\r' && buffer[index + 3] == '\n')
                {
                    return index;
                }
            }
            return -1;
        }
    }
}