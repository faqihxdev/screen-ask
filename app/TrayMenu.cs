using System;
using System.ComponentModel;
using System.Drawing;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace ScreenAsk;

internal enum TrayCommand : uint { None, Capture, Open, Connection, Startup, Quit }
internal enum ConnectionAction { Connect, Refresh, Reconnect }

internal sealed class TrayMenu : SafeHandleZeroOrMinusOneIsInvalid
{
    private const uint Disabled = 0x01, Checked = 0x08, Separator = 0x800;
    private const uint RightButton = 0x02, ReturnCommand = 0x100;

    private TrayMenu() : base(true) => SetHandle(CreatePopupMenu());

    internal static void FollowWindowsTheme()
    {
        // Windows exposes its native popup theme opt-in by ordinal starting in Windows 10 1903.
        if (!OperatingSystem.IsWindowsVersionAtLeast(10, 0, 18362)) return;
        try { SetPreferredAppMode(1); }
        catch (EntryPointNotFoundException) { /* Keep the native default on unsupported builds. */ }
    }

    internal static TrayMenu Create(ConnectionAction connection, bool refreshing, bool hasThread, bool atSignIn)
    {
        var menu = new TrayMenu();
        if (menu.IsInvalid) throw new Win32Exception();
        try
        {
            menu.Add(TrayCommand.Capture, "&Capture\tCtrl+Alt+Space");
            menu.Add(TrayCommand.Open, "&Open latest thread", hasThread ? 0 : Disabled);
            menu.Add(TrayCommand.None, null, Separator);
            menu.Add(TrayCommand.Connection, connection switch
            {
                ConnectionAction.Refresh => "&Refresh projects",
                ConnectionAction.Reconnect => "&Reconnect to T3 Code",
                _ => "Connect to &T3 Code"
            }, refreshing ? Disabled : 0);
            menu.Add(TrayCommand.Startup, "Start at &sign-in", atSignIn ? Checked : 0);
            menu.Add(TrayCommand.None, null, Separator);
            menu.Add(TrayCommand.Quit, "&Quit ScreenAsk");
            return menu;
        }
        catch { menu.Dispose(); throw; }
    }

    private void Add(TrayCommand command, string? title, uint flags = 0)
    {
        if (!AppendMenuW(this, flags, (nuint)command, title)) throw new Win32Exception();
    }

    internal TrayCommand Show(nint owner, Point cursor)
    {
        SetForegroundWindow(owner);
        var command = TrackPopupMenu(this, ReturnCommand | RightButton, cursor.X, cursor.Y, 0, owner, 0);
        PostMessageW(owner, 0, 0, 0);
        return command;
    }

    protected override bool ReleaseHandle() => DestroyMenu(handle);

    [DllImport("uxtheme.dll", EntryPoint = "#135")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static extern int SetPreferredAppMode(int mode);
    [DllImport("user32.dll", SetLastError = true)]
    private static extern nint CreatePopupMenu();
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern bool AppendMenuW(TrayMenu menu, uint flags, nuint command, string? title);
    [DllImport("user32.dll")]
    private static extern bool DestroyMenu(nint menu);
    [DllImport("user32.dll")]
    private static extern TrayCommand TrackPopupMenu(TrayMenu menu, uint flags, int x, int y, int reserved, nint owner, nint exclude);
    [DllImport("user32.dll")]
    private static extern bool SetForegroundWindow(nint window);
    [DllImport("user32.dll")]
    private static extern bool PostMessageW(nint window, uint message, nuint wParam, nint lParam);
}
