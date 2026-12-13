using System;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using Button = System.Windows.Controls.Button;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using ScreenAsk.Capture;
using ScreenAsk.Shared;
using ScreenAsk.T3;

namespace ScreenAsk.Tests;

internal static class Program
{
    [STAThread]
    static void Main(string[] args)
    {
        if (args is ["--connect"])
        {
            using var session = Mcp.Open(Pairing.Read() == null).GetAwaiter().GetResult();
            var info = session.Tool("orchestrator_capabilities", new { }).GetAwaiter().GetResult();
            Check(info.Required("runtimeMode") == Pairing.Access, "Connected to T3 with full access");
            return;
        }
        if (args is ["--probe"] or ["--live"]) { Live.Probe(args[0] == "--live").GetAwaiter().GetResult(); return; }
        if (args is ["--read", var thread, var run]) { Live.Verify(new(thread, run, null)).GetAwaiter().GetResult(); return; }
        if (args is ["--desktop"])
        {
            var frame = Frame.Take();
            Check(frame.Bounds.Width == frame.Image.PixelWidth && frame.Bounds.Height == frame.Image.PixelHeight, "Active monitor capture size");
            Console.WriteLine($"Captured in memory only: {frame.Bounds.Size}");
            using var host = new TrayHost();
            Check(host.RegisterShortcut(), "Ctrl + Alt + Space registered");
            return;
        }
        Check(Frame.Pixels(new Rect(8, 6, 30, 20), new Size(100, 80), 150, 120) == new Int32Rect(12, 9, 45, 30), "150% DPI crop");
        Check(Frame.Pixels(new Rect(-4, -3, 40, 50), new Size(32, 16), 64, 32) == new Int32Rect(0, 0, 64, 32), "Clamp to monitor");
        Check(Frame.Pixels(new Rect(new Point(40, 35), new Point(10, 15)), new Size(100, 100), 125, 125)
            == new Int32Rect(12, 19, 38, 25), "Reverse selection at 125%");
        var origin = new Uri("http://127.0.0.1:3773");
        Check(Mcp.UploadUri(origin, "/files/a").Host == origin.Host, "Local upload");
        Expect<InvalidDataException>(() => Mcp.UploadUri(origin, "//invalid.example/collect"));
        Expect<InvalidDataException>(() => Mcp.UploadUri(origin, "http://127.0.0.1:9999/wrong"));
        Check(TrayHost.ThreadLink("file:///c:/windows") == null, "Reject external command URLs");
        string path = "af393f1d-bd27-46d0-9c7f-95c87bb66d9b/mcp%3Alaunch%3Aexample";
        Check(TrayHost.ThreadLink("https://app.t3.codes/threads/" + path)?.AbsoluteUri == "t3code://threads/" + path, "Desktop thread link");
        TestTrayIcon();
        TestTrayMenu();
        TestSignIn();
        Protocol().GetAwaiter().GetResult();
        TestNotice(args is ["--render", var pathToImage] ? pathToImage + ".notice.png" : null);
        TestOverlay(args is ["--render", var file] ? file : null);
    }

    [DllImport("user32.dll")]
    private static extern uint GetMenuState(TrayMenu menu, TrayCommand command, uint flags);

    [DllImport("user32.dll")]
    private static extern int GetMenuItemCount(TrayMenu menu);

    private static void TestTrayIcon()
    {
        using var icon = TrayHost.LoadTrayIcon();
        using var image = icon.ToBitmap();
        int mid = image.Width / 2;
        Check(image.GetPixel(0, 0).A == 0 && image.GetPixel(mid, mid).R > 220
            && image.GetPixel(mid, mid / 3).R < 40, "Focus tray icon has transparent corners and a white center dot");
    }

    private static void TestTrayMenu()
    {
        TrayMenu.FollowWindowsTheme();
        using var initial = TrayMenu.Create(ConnectionAction.Connect, true, false, false);
        using var ready = TrayMenu.Create(ConnectionAction.Refresh, false, true, true);
        Check(GetMenuItemCount(ready) == 7 && GetMenuState(ready, TrayCommand.Capture, 0) == 0
            && GetMenuState(ready, TrayCommand.Quit, 0) == 0, "Windows menu has five actions and two separators");
        Check(GetMenuState(initial, TrayCommand.Startup, 0) == 0 && GetMenuState(ready, TrayCommand.Startup, 0) == 8,
            "Native check mark follows sign-in preference");
        foreach (var item in new[] { TrayCommand.Open, TrayCommand.Connection })
            Check((GetMenuState(initial, item, 0) & 3) != 0 && GetMenuState(ready, item, 0) == 0, $"Native {item} availability");
    }

    private static void TestSignIn()
    {
        var root = Directory.CreateTempSubdirectory("ScreenAsk-");
        var source = Path.Combine(root.FullName, "ScreenAsk.lnk");
        var startup = Path.Combine(root.FullName, "Startup");
        var target = Path.Combine(startup, "ScreenAsk.lnk");
        try
        {
            File.WriteAllText(source, "Start menu shortcut");
            var signIn = new SignIn(root.FullName, startup);
            Check(!signIn.Enabled, "Startup is opt-in");
            signIn.Toggle();
            var reopened = new SignIn(root.FullName, startup);
            Check(reopened.Enabled && File.ReadAllText(target) == File.ReadAllText(source), "Startup persists across launches");
            reopened.Toggle();
            Check(!signIn.Enabled && File.Exists(source), "Disabling startup preserves the Start menu shortcut");
        }
        finally { root.Delete(true); }
    }

    static void Check(bool actual, string name)
    {
        if (!actual) throw new InvalidOperationException("FAILED: " + name);
        Console.WriteLine("PASS " + name);
    }
    static void Expect<T>(Action action) where T : Exception
    {
        try { action(); }
        catch (T) { Console.WriteLine("PASS Rejected unsafe destination"); return; }
        throw new InvalidOperationException("Unsafe address accepted");
    }

    private static async Task Protocol()
    {
        using var server = new FakeT3();
        using var client = new HttpClient(server) { BaseAddress = new Uri("http://localhost") };
        using var rpc = new Mcp(client);
        using var threads = new Threads(rpc);
        var result = await threads.Read(new("thread", "run", null));
        Check(result == new Update("completed", "Answer"), "Latest assistant answer, ignoring MCP prompts and other runs");
        foreach (var target in new[] { Destination.Scratch, new Destination("demo", "Demo") })
        {
            await threads.Start(new Submission(target, "What is this?", [1, 2, 3], Guid.NewGuid().ToString("N")));
            var launch = server.LastLaunch;
            Check(!launch.TryGetProperty("runtimeMode", out _) && !launch.TryGetProperty("interactionMode", out _)
                && (target.Id == null ? launch.GetProperty("scratch").GetBoolean() : launch.Required("projectId") == target.Id),
                $"{target.Title} inherits T3's new-thread defaults");
        }
    }

    private sealed class FakeT3 : HttpMessageHandler
    {
        internal JsonElement LastLaunch { get; private set; }

        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            if (request.RequestUri?.AbsolutePath == "/upload") return new HttpResponseMessage(HttpStatusCode.OK);
            var call = JsonSerializer.Deserialize<JsonElement>(await request.Content!.ReadAsStringAsync(cancellationToken));
            var parameters = call.GetProperty("params");
            var id = call.GetProperty("id").GetInt32();
            HttpResponseMessage Reply(object data) => new(HttpStatusCode.OK)
            {
                Content = new StringContent(JsonSerializer.Serialize(new { jsonrpc = "2.0", id, result = new { structuredContent = data } }),
                    Encoding.UTF8, "application/json")
            };
            switch (parameters.Required("name"))
            {
                case "t3_attachment_prepare_upload": return Reply(new { attachmentId = "pending", relativeUrl = "/upload" });
                case "t3_thread_launch":
                    LastLaunch = parameters.GetProperty("arguments");
                    return Reply(new { threadId = "thread", runId = "run" });
                case "t3_thread_read": break;
                default: throw new InvalidOperationException("Unexpected MCP tool");
            }
            const string body = """
                {
                  "recentRuns":[{"runId":"run","status":"completed"}],
                  "items":[{"type":"user_message","createdBy":"agent","runId":"run","position":0,"text":"Prompt"},
                           {"type":"assistant_message","runId":"run","position":5,"text":"Answer"},
                           {"type":"assistant_message","runId":"run","position":1,"text":"Earlier"},
                           {"type":"assistant_message","runId":"other","position":6,"text":"Other"}]}
                """;
            return Reply(JsonSerializer.Deserialize<JsonElement>(body));
        }
    }

    private static void TestNotice(string? path)
    {
        int opened = 0;
        var toast = new Notice("Started in Scratch", "Tell me the details of this flight.", "Open", () => opened++, true);
        var view = toast.Surface;
        view.Measure(new Size(toast.Width, double.PositiveInfinity));
        view.Arrange(new Rect(0, 0, toast.Width, view.DesiredSize.Height));
        view.UpdateLayout();
        Check(view.ActualHeight <= 104 && toast.Message.ActualHeight < 24, "Short notices fit in two lines");
        Check(toast.Dismiss.ToolTip == null && toast.Dismiss.ActualWidth >= 32, "Accessible dismissal without an overlapping tooltip");
        if (path != null)
        {
            var bitmap = new RenderTargetBitmap((int)Math.Ceiling(view.ActualWidth * 1.5),
                (int)Math.Ceiling(view.ActualHeight * 1.5), 144, 144, PixelFormats.Pbgra32);
            bitmap.Render(view);
            File.WriteAllBytes(path, Frame.Encode(bitmap));
        }
        toast.Primary.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
        Check(opened == 1, "Open action");
        var other = new Notice("T3 replied", "A response", "Open", () => opened++, true);
        other.Dismiss.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
        Check(opened == 1, "Dismiss leaves the thread closed");
    }

    private static BitmapSource Sample()
    {
        var art = new DrawingVisual();
        using (var g = art.RenderOpen())
        {
            g.DrawRectangle(Brushes.White, null, new Rect(0, 0, 1000, 620));
            g.DrawRectangle(Brushes.Gainsboro, null, new Rect(0, 0, 1000, 48));
            void Text(string text, int x, int y, double size)
            {
                var label = new FormattedText(text, System.Globalization.CultureInfo.InvariantCulture,
                    FlowDirection.LeftToRight, new Typeface("Segoe UI"), size, Brushes.Black, 1);
                g.DrawText(label, new Point(x, y));
            }
            Text("Storefront     /     Orders", 45, 12, 16);
            Text("Recent orders", 100, 110, 27);
            for (int i = 0; i < 6; i++)
            {
                int top = 186 + i * 60;
                g.DrawLine(new Pen(Brushes.Silver, 1), new Point(100, top), new Point(900, top));
                Text("#" + (1456 - i), 105, top + 14, 18);
                Text(i == 1 ? "Payment failed" : "Paid", 415, top + 14, 18);
                Text("$" + (96 - 7 * i) + ".00", 790, top + 14, 18);
            }
        }
        var sample = new RenderTargetBitmap(1000, 620, 96, 96, PixelFormats.Pbgra32);
        sample.Render(art); sample.Freeze(); return sample;
    }

    private static void TestOverlay(string? output)
    {
        var frame = new Frame(Sample(), new System.Drawing.Rectangle(0, 0, 1000, 620));
        int sent = 0;
        BitmapSource? attachment = null;
        var overlay = new Overlay(frame, [Destination.Scratch, new("selected", "Demo")], (target, question, image) =>
        {
            sent++; attachment = image;
            Check(target == Destination.Scratch && question == "Why did this payment fail?", "Default destination and prompt");
        });
        var view = overlay.Surface;
        void Layout()
        {
            view.Measure(new Size(1000, 620));
            view.Arrange(new Rect(0, 0, 1000, 620));
            view.UpdateLayout();
        }
        void Click(Button button) => button.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
        Layout();
        Click(overlay.Screen);
        Check(overlay.Editor.IsVisible || overlay.Editor.Visibility == Visibility.Visible, "Full screen opens composer");
        Check(!overlay.Dispatch.IsEnabled, "Empty prompt blocked");
        Click(overlay.Area);
        Check(overlay.Editor.Visibility == Visibility.Collapsed, "Reselect");
        overlay.Select(new Rect(96, 221, 803, 98));
        overlay.Prompt.Text = "Why did this payment fail?";
        Click(overlay.PenTool);
        overlay.BeginStroke(new Point(397, 252));
        overlay.Extend(new Point(520, 252));
        Click(overlay.UndoTool);
        overlay.BeginStroke(new Point(472, 249));
        for (int i = 0; i <= 80; i++)
        {
            double angle = i * Math.PI / 40 - Math.PI / 2;
            overlay.Extend(new Point(472 + 87 * Math.Cos(angle), 273 + 24 * Math.Sin(angle)));
        }
        Layout();
        var proof = new RenderTargetBitmap(1000, 620, 96, 96, PixelFormats.Pbgra32);
        proof.Render(view);
        if (output != null) File.WriteAllBytes(output, Frame.Encode(proof));
        using var source = new System.Windows.Interop.HwndSource(new System.Windows.Interop.HwndSourceParameters("ScreenAsk test")
        { WindowStyle = 0, Width = 1, Height = 1 });
        var enter = new System.Windows.Input.KeyEventArgs(System.Windows.Input.Keyboard.PrimaryDevice, source, 0, System.Windows.Input.Key.Enter)
        { RoutedEvent = System.Windows.Input.Keyboard.PreviewKeyDownEvent, Source = overlay.Prompt };
        overlay.Prompt.RaiseEvent(enter);
        Check(sent == 1 && enter.Handled, "Enter launches the thread");
        Click(overlay.Dispatch);
        Check(sent == 1 && attachment is { PixelWidth: 803, PixelHeight: 98, IsFrozen: true }, "Single cropped submission");
        var bytes = Frame.Encode(attachment!);
        using var stream = new MemoryStream(bytes);
        var uploaded = BitmapFrame.Create(stream, BitmapCreateOptions.None, BitmapCacheOption.OnLoad);
        Check(uploaded.PixelWidth == 803 && uploaded.PixelHeight == 98, "PNG dimensions");
        var original = frame.Crop(new Rect(96, 221, 803, 98), new Size(1000, 620), new DrawingGroup());
        static byte[] Pixels(BitmapSource bitmap)
        {
            int stride = bitmap.PixelWidth * 4;
            byte[] data = new byte[stride * bitmap.PixelHeight];
            bitmap.CopyPixels(data, stride, 0); return data;
        }
        var before = Pixels(original);
        var after = Pixels(attachment!);
        var differences = Enumerable.Range(0, 803 * 98).Where(i => before[4 * i] != after[4 * i]).ToArray();
        Check(differences.Length > 100 && differences.All(i => i % 803 is > 280 and < 470), "Markup confined to selected pixels, no chrome");
    }
}
