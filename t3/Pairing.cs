using System;
using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Net.Http.Json;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Threading.Tasks;
using System.Web;

namespace ScreenAsk.T3;

internal static class Pairing
{
    internal const string Access = "full-access";
    private static readonly string Home = Environment.GetEnvironmentVariable("T3CODE_HOME")
        ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".t3");
    private static readonly string Ticket = Path.Combine(Environment.GetFolderPath(
        Environment.SpecialFolder.LocalApplicationData), "ScreenAsk", "session.bin");

    internal static Uri Server()
    {
        var runtime = JsonSerializer.Deserialize<JsonElement>(File.ReadAllBytes(
            Path.Combine(Home, "userdata", "server-runtime.json")));
        var origin = new Uri(runtime.Required("origin"));
        if (origin.Scheme != "http" || origin.Host is not ("127.0.0.1" or "localhost" or "[::1]")
            || origin.UserInfo != "" || origin.AbsolutePath != "/")
            throw new InvalidOperationException("ScreenAsk only connects to a local T3 Code server.");
        using var process = Process.GetProcessById(runtime.GetProperty("pid").GetInt32());
        if (process.HasExited) throw new InvalidOperationException("Start T3 Code first.");
        return origin;
    }

    private static byte[] Entropy() => File.ReadAllBytes(Path.Combine(Home, "userdata", "environment-id"));

    internal static string? Read() => ReadTicket() is { } value && value.StartsWith(Access + "\n", StringComparison.Ordinal)
        ? value[(Access.Length + 1)..] : null;

    private static string? ReadTicket()
    {
        if (!File.Exists(Ticket)) return null;
        try
        {
            return Encoding.UTF8.GetString(ProtectedData.Unprotect(File.ReadAllBytes(Ticket),
                Entropy(), DataProtectionScope.CurrentUser));
        }
        catch (CryptographicException) { return null; }
    }

    private static async Task<string> Code()
    {
        var cli = Path.Combine(Home, "bin", "t3.cmd");
        if (!File.Exists(cli)) throw new FileNotFoundException("Open T3 Code to install its local CLI.");
        var info = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "cmd.exe"))
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            WorkingDirectory = Path.GetDirectoryName(cli),
            Arguments = "/d /c .\\t3.cmd auth pairing create --ttl 1m --label ScreenAsk " +
                "--scope orchestration:read --scope orchestration:operate " +
                "--scope settings:write --scope source-control:write --json"
        };
        using var proc = Process.Start(info) ?? throw new InvalidOperationException("T3 CLI unavailable.");
        var data = proc.StandardOutput.ReadToEndAsync();
        var error = proc.StandardError.ReadToEndAsync();
        try { await proc.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(15)); }
        catch (TimeoutException) { proc.Kill(true); throw; }
        await error;
        if (proc.ExitCode != 0) throw new InvalidOperationException("T3 couldn't issue a pairing code.");
        return JsonSerializer.Deserialize<JsonElement>(await data).Required("credential");
    }

    private static string Base64Url(byte[] bytes) =>
        Convert.ToBase64String(bytes).TrimEnd('=').Replace('+', '-').Replace('/', '_');

    internal static async Task<string> Connect(HttpClient http)
    {
        const string callback = "http://127.0.0.1:39753/oauth/callback";
        string resource = new Uri(http.BaseAddress!, "/mcp").AbsoluteUri;
        var registration = await Post("register", new
        {
            client_name = "ScreenAsk",
            redirect_uris = new[] { callback },
            token_endpoint_auth_method = "none"
        });
        string client = registration.Required("client_id");
        string verifier = Base64Url(RandomNumberGenerator.GetBytes(48));
        string state = Base64Url(RandomNumberGenerator.GetBytes(32));
        var authorization = new
        {
            client_id = client,
            redirect_uri = callback,
            state,
            resource,
            response_type = "code",
            code_challenge_method = "S256",
            code_challenge = Base64Url(SHA256.HashData(Encoding.ASCII.GetBytes(verifier)))
        };
        var approval = await Post("approval", authorization);
        if (!approval.TryGetProperty("clientName", out var name) || name.GetString() != "ScreenAsk")
            throw new InvalidOperationException("T3 rejected the ScreenAsk registration.");
        var result = await Post("decision", new
        {
            authorization,
            decision = new { _tag = "pairing-code", access = Access, code = await Code() }
        });
        var redirect = new Uri(result.Required("redirectTo"));
        var query = HttpUtility.ParseQueryString(redirect.Query);
        if (redirect.GetLeftPart(UriPartial.Path) != callback || query["state"] != state ||
            query["code"] is not string code || (query["iss"] is string issuer && new Uri(issuer) != http.BaseAddress))
            throw new InvalidOperationException("T3 declined pairing. Check Sharing & access.");
        using var form = new FormUrlEncodedContent(new System.Collections.Generic.Dictionary<string, string>
        {
            ["grant_type"] = "authorization_code",
            ["code"] = code,
            ["client_id"] = client,
            ["redirect_uri"] = callback,
            ["code_verifier"] = verifier,
            ["resource"] = resource
        });
        using var response = await http.PostAsync("/oauth/mcp/token", form);
        response.EnsureSuccessStatusCode();
        return (await response.Content.ReadFromJsonAsync<JsonElement>()).Required("access_token");

        async Task<JsonElement> Post(string path, object body)
        {
            using var message = new HttpRequestMessage(HttpMethod.Post, "/oauth/mcp/" + path);
            message.Headers.Add("Origin", http.BaseAddress!.GetLeftPart(UriPartial.Authority));
            message.Content = JsonContent.Create(body);
            using var response = await http.SendAsync(message);
            if (!response.IsSuccessStatusCode)
                throw new InvalidOperationException($"T3 pairing failed during {path} ({(int)response.StatusCode}).");
            return await response.Content.ReadFromJsonAsync<JsonElement>();
        }
    }

    internal static async Task Save(HttpClient http, string ticket)
    {
        var old = ReadTicket();
        Directory.CreateDirectory(Path.GetDirectoryName(Ticket)!);
        var temp = Ticket + "." + Guid.NewGuid().ToString("N");
        try
        {
            File.WriteAllBytes(temp, ProtectedData.Protect(Encoding.UTF8.GetBytes(Access + "\n" + ticket),
                Entropy(), DataProtectionScope.CurrentUser));
            File.Move(temp, Ticket, true);
        }
        finally { File.Delete(temp); }
        if (old == null) return;
        string previous = old[(old.IndexOf('\n') + 1)..];
        if (previous == ticket) return;
        using var form = new FormUrlEncodedContent(new System.Collections.Generic.Dictionary<string, string>
        {
            ["token"] = previous,
            ["token_type_hint"] = "access_token"
        });
        try
        {
            using var response = await http.PostAsync("/oauth/mcp/revoke", form);
            response.EnsureSuccessStatusCode();
        }
        catch (Exception ex) when (ex is HttpRequestException or TaskCanceledException)
        {
            // The new session is usable even if the previous token must expire on its own.
        }
    }

    internal static string Required(this JsonElement data, string key) =>
        data.TryGetProperty(key, out var value) && value.GetString() is { Length: > 0 } text ? text :
        throw new InvalidDataException($"T3 response missing {key}.");
}
