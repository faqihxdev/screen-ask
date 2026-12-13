using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Threading.Tasks;
using ScreenAsk.Shared;
using ScreenAsk.T3;

namespace ScreenAsk.Tests;

internal static class Live
{
    private const string Code = "MINT 427";
    internal static async Task Probe(bool launch)
    {
        using var client = await Threads.Open(Pairing.Read() == null);
        var projects = await client.Projects();
        Console.WriteLine($"Connected. {projects.Count} destinations.");
        using var bitmap = new Bitmap(620, 180);
        using var graphics = Graphics.FromImage(bitmap);
        using var font = new Font("Consolas", 60, FontStyle.Bold);
        graphics.Clear(Color.Black);
        graphics.DrawString(Code, font, Brushes.White, 40, 30);
        using var memory = new MemoryStream();
        bitmap.Save(memory, ImageFormat.Png);
        if (!launch)
        {
            var upload = await client.Upload(memory.ToArray());
            await client.Discard(upload);
            Console.WriteLine("Test upload accepted and discard requested.");
            return;
        }

        var thread = await client.Start(new Submission(Destination.Scratch,
            "Read the code in the attached test image. Respond with just the code, without formatting. Do not use the filesystem or change anything.",
            memory.ToArray(), "screenask-smoke-" + Guid.NewGuid().ToString("N")));
        Console.WriteLine(thread);
        await Verify(thread);
    }

    internal static async Task Verify(Launch thread)
    {
        using var client = await Threads.Open();
        for (int i = 0; i < 60; i++)
        {
            var result = await client.Read(thread);
            if (result.Status is "completed" or "failed" or "waiting" or "cancelled" or "interrupted")
            {
                Console.WriteLine(result);
                if (result.Answer?.Trim() != Code) throw new InvalidOperationException("Unexpected image transcription.");
                return;
            }
            await Task.Delay(2500);
        }
        throw new TimeoutException("Still waiting for T3.");
    }
}
