using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;

namespace ScreenAsk;

internal sealed class Notice : Window
{
    internal Notice(string title, string body, string? label, Action? action, bool sticky)
    {
        Title = "ScreenAsk";
        WindowStyle = WindowStyle.None;
        ResizeMode = ResizeMode.NoResize;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowActivated = false;
        ShowInTaskbar = false;
        Topmost = true;
        Width = 392;
        SizeToContent = SizeToContent.Height;
        var stack = new StackPanel();
        var top = new DockPanel();
        var close = new Button
        {
            Content = "×",
            FontSize = 18,
            Foreground = Brushes.White,
            Background = Brushes.Black,
            BorderThickness = new Thickness(0),
            Width = 24,
            ToolTip = "Dismiss"
        };
        close.Click += (_, _) => Close();
        DockPanel.SetDock(close, Dock.Right);
        top.Children.Add(close);
        top.Children.Add(new TextBlock { Text = title, FontSize = 15, Foreground = Brushes.White, FontWeight = FontWeights.SemiBold });
        stack.Children.Add(top);
        stack.Children.Add(new TextBlock
        {
            Text = body,
            FontSize = 14,
            Foreground = Brushes.LightGray,
            MaxHeight = 82,
            TextWrapping = TextWrapping.Wrap,
            TextTrimming = TextTrimming.CharacterEllipsis,
            Margin = new Thickness(0, 5, 0, 0)
        });
        if (action != null)
        {
            var button = new Button
            {
                Content = label,
                Padding = new Thickness(12, 4, 12, 4),
                Foreground = Brushes.Black,
                Background = Brushes.White,
                BorderThickness = new Thickness(0),
                HorizontalAlignment = HorizontalAlignment.Right,
                Margin = new Thickness(0, 12, 0, 0)
            };
            button.Click += (_, _) => { Close(); action(); };
            stack.Children.Add(button);
        }
        Content = new Border
        {
            Background = Brushes.Black,
            BorderBrush = Brushes.DimGray,
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(14),
            Padding = new Thickness(17, 13, 14, 14),
            Child = stack
        };
        Loaded += (_, _) =>
        {
            Left = SystemParameters.WorkArea.Right - ActualWidth - 18;
            Top = SystemParameters.WorkArea.Bottom - ActualHeight - 18;
        };
        if (sticky) return;
        var timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(action == null ? 5 : 12) };
        timer.Tick += (_, _) => { if (!IsMouseOver) Close(); };
        Closed += (_, _) => timer.Stop();
        timer.Start();
    }
}
