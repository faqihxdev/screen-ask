using System;
using System.IO;

namespace ScreenAsk;

internal sealed class SignIn(string programs, string startup)
{
    private const string Shortcut = "ScreenAsk.lnk";
    private readonly string source = Path.Combine(programs, Shortcut);
    private readonly string target = Path.Combine(startup, Shortcut);

    internal static SignIn ForCurrentUser() => new(
        Environment.GetFolderPath(Environment.SpecialFolder.Programs),
        Environment.GetFolderPath(Environment.SpecialFolder.Startup, Environment.SpecialFolderOption.DoNotVerify));

    internal bool Enabled => Path.IsPathFullyQualified(target) && File.Exists(target);

    internal void Toggle()
    {
        if (!Path.IsPathFullyQualified(target)) throw new DirectoryNotFoundException("Windows Startup folder unavailable.");
        if (Enabled)
        {
            File.Delete(target);
            return;
        }
        if (!Path.IsPathFullyQualified(source) || !File.Exists(source))
            throw new FileNotFoundException("Install ScreenAsk to create its Start menu shortcut.");
        Directory.CreateDirectory(startup);
        File.Copy(source, target);
    }
}
