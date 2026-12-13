using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;
using ScreenAsk.Shared;

namespace ScreenAsk.T3;

public record Launch(string ThreadId, string RunId, string? Link);
public record Update(string Status, string? Answer);

public sealed class Threads : IDisposable
{
    private readonly Mcp rpc;
    internal Threads(Mcp session) => rpc = session;
    public static bool Paired => Pairing.Read() != null;
    public static async Task<Threads> Open(bool connect = false) => new(await Mcp.Open(connect));

    public async Task<List<Destination>> Projects()
    {
        List<Destination> projects = [Destination.Scratch];
        int cursor = 0;
        do
        {
            var page = await rpc.Tool("t3_project_list", new { cursor, limit = 100 });
            foreach (var project in page.GetProperty("projects").EnumerateArray())
            {
                if (project.TryGetProperty("archivedAt", out var archived) && archived.ValueKind == JsonValueKind.String ||
                    project.TryGetProperty("deletedAt", out var deleted) && deleted.ValueKind == JsonValueKind.String) continue;
                var title = project.Required("title");
                if (title != "Scratch") projects.Add(new(project.Required("id"), title));
            }
            if (!page.TryGetProperty("nextCursor", out var next) || next.ValueKind == JsonValueKind.Null) break;
            int value = next.GetInt32();
            if (value <= cursor) throw new InvalidDataException("T3 returned an invalid project cursor.");
            cursor = value;
        } while (true);
        return projects;
    }

    internal async Task<string> Upload(byte[] png)
    {
        var reply = await rpc.Tool("t3_attachment_prepare_upload", new
        {
            upload = new { name = "selection.png", type = "image", mimeType = "image/png", sizeBytes = png.Length }
        });
        var id = reply.Required("attachmentId");
        try { await rpc.Upload(reply.Required("relativeUrl"), png); }
        catch { await Discard(id); throw; }
        return id;
    }

    internal async Task Discard(string id)
    {
        try { await rpc.Tool("t3_attachment_discard", new { attachmentId = id }); }
        catch (Exception) { /* Unclaimed uploads expire on the server. */ }
    }

    public async Task<Launch> Start(Submission submission)
    {
        string id = await Upload(submission.Png);
        try
        {
            string title = submission.Prompt.Split('\n', 2)[0].Trim();
            if (title.Length > 72) title = title[..(char.IsHighSurrogate(title[71]) ? 71 : 72)];
            var args = new Dictionary<string, object>
            {
                ["message"] = submission.Prompt,
                ["title"] = title,
                ["clientRequestId"] = submission.RequestId,
                ["runtimeMode"] = "approval-required",
                ["attachments"] = new[] { new { id, name="selection.png", type="image", mimeType="image/png",
                    sizeBytes=submission.Png.Length } }
            };
            if (submission.Target.Id is string project) args["projectId"] = project;
            else args["scratch"] = true;
            var result = await rpc.Tool("t3_thread_launch", args);
            return new(result.Required("threadId"), result.Required("runId"),
                result.TryGetProperty("link", out var link) ? link.GetString() : null);
        }
        catch { await Discard(id); throw; }
    }

    public async Task<Update> Read(Launch launch)
    {
        var data = await rpc.Tool("t3_thread_read", new { threadId = launch.ThreadId, limit = 8, maxCharsPerItem = 600 });
        var run = data.GetProperty("recentRuns").EnumerateArray().FirstOrDefault(x => x.Required("runId") == launch.RunId);
        if (run.ValueKind == JsonValueKind.Undefined) return new("unknown", null);
        var item = data.GetProperty("items").EnumerateArray().Where(x =>
            x.Required("type") == "assistant_message" && x.GetProperty("runId").GetString() == launch.RunId
            && x.GetProperty("text").ValueKind == JsonValueKind.String).OrderByDescending(x => x.GetProperty("position").GetInt32()).FirstOrDefault();
        return new(run.Required("status"), item.ValueKind == JsonValueKind.Undefined ? null : item.GetProperty("text").GetString());
    }

    public void Dispose() => rpc.Dispose();
}
