using System;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Input;
using System.Windows.Threading;

namespace ScreenAsk;

internal sealed partial class Notice : Window
{
    internal Notice(string title, string body, string? label, Action? action, bool sticky)
    {
        InitializeComponent();
        Heading.Text = title;
        Message.Text = body;
        Dismiss.Click += (_, _) => Close();
        PreviewKeyDown += (_, e) => { if (e.Key == Key.Escape) Close(); };
        if (action == null)
        {
            Primary.Visibility = Visibility.Collapsed;
        }
        else
        {
            ActionText.Text = label;
            AutomationProperties.SetName(Primary, label ?? "Open");
            Arrow.Visibility = label == "Open" ? Visibility.Visible : Visibility.Collapsed;
            Primary.Click += (_, _) => { Close(); action(); };
        }
        Loaded += (_, _) =>
        {
            Left = SystemParameters.WorkArea.Right - ActualWidth - 8;
            Top = SystemParameters.WorkArea.Bottom - ActualHeight - 8;
        };
        if (sticky) return;
        var timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(action == null ? 5 : 12) };
        timer.Tick += (_, _) => { if (!IsMouseOver && !IsKeyboardFocusWithin) Close(); };
        Closed += (_, _) => timer.Stop();
        timer.Start();
    }
}
