using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media.Imaging;
using ScreenAsk.Capture;
using ScreenAsk.Shared;
using ScreenAsk.T3;
using Forms = System.Windows.Forms;

namespace ScreenAsk;

internal static class Program
{
    [STAThread]
    private static void Main()
    {
        using var single = new Mutex(true, @"Local\ScreenAsk.Desktop", out bool first);
        if (!first) return;
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        using var host = new TrayHost();
        app.Startup += (_, _) => host.Start();
        app.Run();
    }
}

internal sealed class TrayHost : IDisposable
{
    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool RegisterHotKey(IntPtr window, int id, uint modifiers, uint key);
    [DllImport("user32.dll")]
    private static extern bool UnregisterHotKey(IntPtr window, int id);
    [DllImport("user32.dll")]
    private static extern bool DestroyIcon(IntPtr icon);

    private readonly HwndSource source = new(new HwndSourceParameters("ScreenAsk hotkey")
    { ParentWindow = new IntPtr(-3), Width = 0, Height = 0, WindowStyle = 0 });
    private readonly Forms.NotifyIcon tray = new();
    private readonly Forms.ContextMenuStrip menu = new();
    private readonly Icon icon = CreateIcon();
    private readonly Forms.ToolStripMenuItem open = new("Open latest thread") { Enabled = false };
    private readonly Forms.ToolStripMenuItem pair = new("Connect to T3 Code");
    private readonly SignIn signIn = SignIn.ForCurrentUser();
    private readonly List<Destination> targets = [Destination.Scratch];
    private Overlay? overlay;
    private Notice? notice;
    private Uri? latest;
    private bool refreshing;
    private bool registered;
    private bool disposed;

    private static Icon CreateIcon()
    {
        using var bitmap = new Bitmap(64, 64);
        using var g = Graphics.FromImage(bitmap);
        g.SmoothingMode = SmoothingMode.AntiAlias;
        using var white = new Pen(Color.White, 5) { LineJoin = LineJoin.Round };
        g.FillEllipse(Brushes.Black, 0, 0, 64, 64);
        g.DrawLines(white, [new System.Drawing.Point(14, 30), new(14, 16), new(29, 16)]);
        g.DrawLines(white, [new System.Drawing.Point(50, 34), new(50, 48), new(35, 48)]);
        g.DrawLine(white, 22, 42, 42, 22);
        IntPtr raw = bitmap.GetHicon();
        try { using var handle = Icon.FromHandle(raw); return (Icon)handle.Clone(); }
        finally { DestroyIcon(raw); }
    }

    internal bool RegisterShortcut()
    {
        source.AddHook(Handle);
        registered = RegisterHotKey(source.Handle, 1, 0x4003, 0x20);
        return registered;
    }

    internal void Start()
    {
        RegisterShortcut();
        tray.Icon = icon;
        tray.Text = "ScreenAsk  •  Ctrl + Alt + Space";
        tray.MouseClick += (_, e) => { if (e.Button == Forms.MouseButtons.Left) Capture(); };
        menu.Renderer = new DarkMenu();
        menu.BackColor = Color.Black;
        menu.ForeColor = Color.White;
        menu.ShowImageMargin = false;
        menu.ShowCheckMargin = true;
        menu.Items.Add("Capture     Ctrl + Alt + Space", null, (_, _) => DeferredCapture());
        open.Click += (_, _) => OpenThread(latest);
        menu.Items.Add(open);
        pair.Click += (_, _) => Refresh(true);
        menu.Items.Add(pair);
        var startup = new Forms.ToolStripMenuItem("Start at sign-in");
        menu.Opening += (_, _) => startup.Checked = signIn.Enabled;
        startup.Click += (_, _) =>
        {
            try { signIn.Toggle(); }
            catch (Exception ex) when (ex is System.IO.IOException or UnauthorizedAccessException)
            {
                Notify("Couldn’t change sign-in settings", ex.Message);
            }
        };
        menu.Items.Add(startup);
        menu.Items.Add("Quit ScreenAsk", null, (_, _) => Application.Current.Shutdown());
        tray.ContextMenuStrip = menu;
        tray.Visible = true;
        if (!registered) Notify("Shortcut unavailable", "Ctrl + Alt + Space is in use. Click the tray icon to capture.");
        Refresh(false);
    }

    private async void DeferredCapture()
    {
        await Task.Delay(200);
        if (!disposed) Capture();
    }

    private IntPtr Handle(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == 0x0312 && wParam == 1)
        {
            handled = true;
            Capture();
        }
        return IntPtr.Zero;
    }

    private async void Refresh(bool interactive)
    {
        if (refreshing) return;
        refreshing = true;
        pair.Enabled = false;
        try
        {
            if (!interactive && !Threads.Paired)
            {
                ShowPairing();
                return;
            }
            using var client = await Threads.Open(interactive && pair.Text != "Refresh projects");
            var projects = await client.Projects();
            targets.Clear();
            targets.AddRange(projects);
            pair.Text = "Refresh projects";
            if (interactive) Notify("Connected to T3 Code", "Press Ctrl + Alt + Space to capture.");
        }
        catch (Exception ex)
        {
            if (ex is UnauthorizedAccessException) pair.Text = "Reconnect to T3 Code";
            Notify("T3 Code unavailable", Friendly(ex), "Try again", () => Refresh(true));
        }
        finally { refreshing = false; pair.Enabled = true; }
    }

    private void ShowPairing() => Notify("Connect to T3 Code", "Allow full access and use each project’s default mode.", "Connect", () => Refresh(true));

    private void Capture()
    {
        if (overlay != null) { overlay.Activate(); return; }
        if (notice != null) { notice.Close(); DeferredCapture(); return; }
        try
        {
            if (!Threads.Paired)
            {
                ShowPairing();
                return;
            }
            overlay = new Overlay(Frame.Take(), targets, Submit);
            overlay.Closed += (_, _) => overlay = null;
            overlay.Show();
        }
        catch (Exception ex) { overlay = null; Notify("Capture failed", Friendly(ex)); }
    }

    private async void Submit(Destination target, string prompt, BitmapSource image)
    {
        try
        {
            var data = await Task.Run(() => Frame.Encode(image));
            await Send(new(target, prompt, data, Guid.NewGuid().ToString("N")));
        }
        catch (Exception ex) { Notify("Couldn’t prepare this image", Friendly(ex)); }
    }

    private async Task Send(Submission request)
    {
        Launch launch;
        try
        {
            using var client = await Threads.Open();
            launch = await client.Start(request);
        }
        catch (Exception ex)
        {
            if (ex is UnauthorizedAccessException)
            {
                pair.Text = "Reconnect to T3 Code";
                Notify("T3 access expired", "Connect again to send this selection.", "Connect and retry", () => Reconnect(request), true);
            }
            else Notify("Couldn’t confirm delivery", Friendly(ex), "Retry", () => _ = Send(request), true);
            return;
        }

        var link = ThreadLink(launch.Link);
        latest = link;
        open.Enabled = link != null;
        Notify("Started in " + request.Target.Title, request.Prompt, "Open", () => OpenThread(link));
        _ = Follow(launch, link);
    }

    private async void Reconnect(Submission request)
    {
        try
        {
            using var client = await Threads.Open(true);
            pair.Text = "Refresh projects";
            await Send(request);
        }
        catch (Exception ex) { Notify("Couldn’t reconnect", Friendly(ex), "Retry", () => Reconnect(request), true); }
    }

    internal static Uri? ThreadLink(string? link)
    {
        if (!Uri.TryCreate(link, UriKind.Absolute, out var url) || url.Scheme != "https" ||
            url.Host != "app.t3.codes" || url.Segments.Length != 4 || url.Segments[1] != "threads/" ||
            !Guid.TryParse(url.Segments[2].TrimEnd('/'), out _)) return null;
        return new Uri("t3code://threads/" + url.Segments[2] + url.Segments[3]);
    }

    private async Task Follow(Launch launch, Uri? link)
    {
        try
        {
            using var client = await Threads.Open();
            for (var i = 0; i < 720 && !disposed; i++)
            {
                await Task.Delay(i < 10 ? 2000 : 10000);
                if (disposed) return;
                var result = await client.Read(launch);
                if (result.Status is "running" or "preparing" or "queued" or "starting") continue;
                string title = result.Status switch
                {
                    "completed" => "T3 replied",
                    "waiting" => "T3 needs your input",
                    _ => "Thread " + result.Status
                };
                Notify(title, result.Answer ?? "View the thread in T3 Code.", "Open", () => OpenThread(link));
                return;
            }
        }
        catch (Exception ex) { Notify("Couldn’t check the reply", Friendly(ex), "Open", () => OpenThread(link)); }
    }

    private void OpenThread(Uri? uri)
    {
        if (uri == null) { Notify("Open T3 Code", "Find the thread in your recent conversations."); return; }
        try { Process.Start(new ProcessStartInfo(uri.AbsoluteUri) { UseShellExecute = true }); }
        catch (Win32Exception ex) { Notify("Couldn’t open T3 Code", ex.Message); }
    }

    private static string Friendly(Exception error) => error switch
    {
        System.IO.FileNotFoundException or System.IO.DirectoryNotFoundException or ArgumentException
            => "Start the T3 Code desktop app and try again.",
        System.Net.Http.HttpRequestException => "Check that T3 Code is running and try again.",
        _ => error.Message
    };

    private void Notify(string title, string body, string? label = null, Action? action = null, bool sticky = false)
    {
        if (disposed) return;
        notice?.Close();
        var popup = new Notice(title, body, label, action, sticky);
        notice = popup;
        popup.Closed += (_, _) => { if (notice == popup) notice = null; };
        popup.Show();
    }

    public void Dispose()
    {
        disposed = true;
        if (registered) UnregisterHotKey(source.Handle, 1);
        source.Dispose();
        tray.Visible = false;
        tray.Dispose();
        menu.Dispose();
        icon.Dispose();
    }

    private sealed class DarkMenu : Forms.ToolStripProfessionalRenderer
    {
        protected override void OnRenderImageMargin(Forms.ToolStripRenderEventArgs e)
        {
            e.Graphics.FillRectangle(Brushes.Black, e.AffectedBounds);
        }

        protected override void OnRenderItemCheck(Forms.ToolStripItemImageRenderEventArgs e)
        {
            var b = e.ImageRectangle;
            using var pen = new Pen(Color.White, 2) { StartCap = LineCap.Round, EndCap = LineCap.Round };
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            e.Graphics.DrawLines(pen, [new System.Drawing.Point(b.Left + b.Width / 6, b.Top + b.Height / 2),
                new(b.Left + b.Width * 2 / 5, b.Top + b.Height * 3 / 4),
                new(b.Left + b.Width * 5 / 6, b.Top + b.Height / 4)]);
        }

        protected override void OnRenderMenuItemBackground(Forms.ToolStripItemRenderEventArgs e)
        {
            e.Graphics.FillRectangle(e.Item.Selected ? Brushes.DimGray : Brushes.Black, new Rectangle(System.Drawing.Point.Empty, e.Item.Size));
        }
        protected override void OnRenderItemText(Forms.ToolStripItemTextRenderEventArgs e)
        {
            e.TextColor = e.Item.Enabled ? Color.White : Color.Gray;
            base.OnRenderItemText(e);
        }
    }
}
