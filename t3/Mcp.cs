using System;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Net.Http.Json;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace ScreenAsk.T3;

internal sealed class Mcp(HttpClient http) : IDisposable
{
    private int sequence;
    internal static async Task<Mcp> Open(bool pair)
    {
        var origin = Pairing.Server();
        var http = new HttpClient(new HttpClientHandler { AllowAutoRedirect = false, UseProxy = false })
        {
            BaseAddress = origin,
            Timeout = TimeSpan.FromSeconds(40)
        };
        try
        {
            var ticket = Pairing.Read();
            if (pair) ticket = await Pairing.Connect(http);
            if (ticket == null) throw new InvalidOperationException("Connect to T3 Code from the ScreenAsk tray menu.");
            http.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", ticket);
            var session = new Mcp(http);
            var hello = await session.Rpc("initialize", new
            {
                protocolVersion = "2025-06-18",
                capabilities = new { },
                clientInfo = new { name = "ScreenAsk", version = "1.0.0" }
            });
            http.DefaultRequestHeaders.Add("MCP-Protocol-Version", hello.Required("protocolVersion"));
            await session.Rpc("notifications/initialized", new { }, true);
            if (pair) await Pairing.Save(http, ticket);
            return session;
        }
        catch { http.Dispose(); throw; }
    }

    internal async Task<JsonElement> Tool(string name, object arguments)
    {
        var result = await Rpc("tools/call", new { name, arguments });
        if (result.TryGetProperty("isError", out var flag) && flag.GetBoolean())
        {
            var detail = result.GetProperty("content")[0].Required("text");
            throw new InvalidOperationException($"{name}: {detail[..Math.Min(240, detail.Length)]}");
        }
        return result.TryGetProperty("structuredContent", out var body) ? body :
            JsonSerializer.Deserialize<JsonElement>(result.GetProperty("content")[0].Required("text"));
    }

    private async Task<JsonElement> Rpc(string method, object args, bool notification = false)
    {
        int id = Interlocked.Increment(ref sequence);
        object payload = notification ? new { jsonrpc = "2.0", method, @params = args } :
            new { jsonrpc = "2.0", id, method, @params = args };
        using var req = new HttpRequestMessage(HttpMethod.Post, "/mcp");
        req.Headers.Add("Accept", "application/json, text/event-stream");
        req.Content = JsonContent.Create(payload);
        using var reply = await http.SendAsync(req);
        if (reply.StatusCode == HttpStatusCode.Unauthorized)
            throw new UnauthorizedAccessException("T3 access expired. Reconnect from the tray.");
        reply.EnsureSuccessStatusCode();
        if (method == "initialize" && reply.Headers.TryGetValues("Mcp-Session-Id", out var sessions))
            http.DefaultRequestHeaders.Add("Mcp-Session-Id", sessions.Single());
        if (notification) return default;
        var raw = await reply.Content.ReadAsStringAsync();
        var messages = reply.Content.Headers.ContentType?.MediaType == "text/event-stream"
            ? raw.Split('\n').Where(x => x.StartsWith("data:", StringComparison.Ordinal)).Select(x => x[5..].Trim())
            : new[] { raw };
        foreach (string line in messages.Where(x => x.Length > 0))
        {
            var json = JsonSerializer.Deserialize<JsonElement>(line);
            if (json.TryGetProperty("error", out var error))
                throw new InvalidOperationException(error.Required("message"));
            if (json.TryGetProperty("id", out var key) && key.GetInt32() == id) return json.GetProperty("result");
        }
        throw new InvalidDataException("No matching response from T3.");
    }

    internal static Uri UploadUri(Uri origin, string relative)
    {
        var url = new Uri(origin, relative);
        if (url.GetLeftPart(UriPartial.Authority) != origin.GetLeftPart(UriPartial.Authority))
            throw new InvalidDataException("T3 returned an upload address outside the local server.");
        return url;
    }

    internal async Task Upload(string relative, byte[] png)
    {
        using var bytes = new ByteArrayContent(png);
        bytes.Headers.ContentType = new MediaTypeHeaderValue("image/png");
        using var result = await http.PostAsync(UploadUri(http.BaseAddress!, relative), bytes);
        result.EnsureSuccessStatusCode();
    }
    public void Dispose() => http.Dispose();
}
