using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using ScreenAsk.Shared;

namespace ScreenAsk.Capture;

public partial class Overlay : Window
{
    private readonly Frame frame;
    private readonly DrawingGroup marks = new();
    private readonly List<Destination> targets;
    private Rect selection = Rect.Empty;
    private Point? start;
    private PolyLineSegment? stroke;
    private bool pen;
    private bool submitted;
    private readonly Action<Destination, string, BitmapSource> send;
    private Destination destination = Destination.Scratch;
    private Popup? popup;
    private Rect Whole => new(Surface.RenderSize);

    [DllImport("user32.dll")]
    private static extern bool SetWindowPos(IntPtr hwnd, IntPtr insertAfter, int x, int y, int width, int height, uint flags);

    [DllImport("user32.dll")]
    private static extern bool SetForegroundWindow(IntPtr hwnd);

    public Overlay(Frame frame, List<Destination> projects, Action<Destination, string, BitmapSource> send)
    {
        this.frame = frame;
        targets = projects;
        this.send = send;
        InitializeComponent();
        Photo.Source = frame.Image;
        TargetName.Text = destination.Title;
        SourceInitialized += (_, _) => Position();
        Loaded += (_, _) => { Position(); Activate(); SetForegroundWindow(new WindowInteropHelper(this).Handle); Focus(); };
        Closed += (_, _) => { if (popup != null) popup.IsOpen = false; };
        State();
    }

    private void Position()
    {
        var b = frame.Bounds;
        SetWindowPos(new WindowInteropHelper(this).Handle, new IntPtr(-1), b.Left, b.Top, b.Width, b.Height, 0x0010);
    }

    private static void Put(FrameworkElement element, double x, double y)
    {
        Canvas.SetLeft(element, x);
        Canvas.SetTop(element, y);
    }

    private void LayoutChanged(object sender, SizeChangedEventArgs e)
    {
        if (!selection.IsEmpty) Clear();
        else ArrangeTools();
    }

    private void ArrangeTools()
    {
        var view = Whole;
        if (view.Width < 1 || view.Height < 1) return;
        var available = new Size(double.PositiveInfinity, double.PositiveInfinity);
        Tools.Measure(available);
        Help.Measure(available);
        Put(Tools, (view.Width - Tools.DesiredSize.Width) / 2, 20);
        Put(Help, (view.Width - Help.DesiredSize.Width) / 2, view.Height - Help.DesiredSize.Height - 36);
        Shade.Data = selection.IsEmpty ? new RectangleGeometry(view) :
            new CombinedGeometry(GeometryCombineMode.Exclude, new RectangleGeometry(view), new RectangleGeometry(selection));
        if (selection.IsEmpty) return;
        foreach (var line in new[] { Outline, Rim })
        {
            Put(line, selection.X, selection.Y);
            line.Width = selection.Width;
            line.Height = selection.Height;
        }
        Ink.Clip = new RectangleGeometry(selection);
        Editor.Width = Math.Min(486, Math.Max(1, view.Width - 24));
        Editor.Measure(available);
        var size = Editor.DesiredSize;
        double x = Math.Clamp(selection.X + (selection.Width - size.Width) / 2, 12, Math.Max(12, view.Width - size.Width - 12));
        double y = selection.Bottom + 14;
        if (y + size.Height + 12 > view.Height)
            y = selection.Top - size.Height - 14 >= 82 ? selection.Top - size.Height - 14 : view.Height - size.Height - 20;
        Put(Editor, x, y);
    }

    private void State()
    {
        var active = !selection.IsEmpty && start is null;
        Editor.Visibility = active ? Visibility.Visible : Visibility.Collapsed;
        Help.Visibility = selection.IsEmpty && start == null ? Visibility.Visible : Visibility.Collapsed;
        Tools.Visibility = start != null ? Visibility.Hidden : Visibility.Visible;
        Outline.Visibility = Rim.Visibility = selection.IsEmpty || selection == Whole ? Visibility.Hidden : Visibility.Visible;
        PenTool.IsEnabled = active;
        UndoTool.IsEnabled = marks.Children.Count > 0;
        Dispatch.IsEnabled = !string.IsNullOrWhiteSpace(Prompt.Text);
        StyleTool(Area, !pen && selection != Whole);
        StyleTool(Screen, !pen && selection == Whole);
        StyleTool(PenTool, pen);
        Pad.Cursor = pen ? Cursors.Pen : Cursors.Cross;
        ArrangeTools();

        static void StyleTool(Button tool, bool on)
        {
            tool.Background = on ? Brushes.White : Brushes.Black;
            tool.Foreground = on ? Brushes.Black : Brushes.White;
        }
    }

    private void Clear()
    {
        start = null;
        stroke = null;
        pen = false;
        selection = Rect.Empty;
        Ink.Children.Clear();
        marks.Children.Clear();
        Pad.ReleaseMouseCapture();
        State();
        Focus();
    }

    private void Reselect(object sender, RoutedEventArgs e) => Clear();

    internal void Select(Rect region)
    {
        selection = Rect.Intersect(Whole, region);
        State();
        Prompt.Focus();
    }

    private void Full(object sender, RoutedEventArgs e)
    {
        Clear();
        Select(Whole);
    }

    private void TogglePen(object sender, RoutedEventArgs e)
    {
        pen = !pen;
        State();
        Prompt.Focus();
    }

    private void Undo(object sender, RoutedEventArgs e)
    {
        if (marks.Children.Count > 0)
        {
            marks.Children.RemoveAt(marks.Children.Count - 1);
            Ink.Children.RemoveAt(Ink.Children.Count - 1);
        }
        State();
        Prompt.Focus();
    }

    private void Begin(object sender, MouseButtonEventArgs e)
    {
        var p = e.GetPosition(Surface);
        if (pen && !selection.Contains(p)) return;
        if (!pen) Clear();
        start = p;
        if (pen) BeginStroke(p);
        Pad.CaptureMouse();
        State();
    }

    internal void BeginStroke(Point p)
    {
        stroke = new PolyLineSegment();
        var path = new PathGeometry([new PathFigure(p, [stroke], false)]);
        var drawing = new DrawingGroup();
        foreach (var (brush, width) in new[] { (Brushes.Black, 5d), (Brushes.White, 3d) })
        {
            var outline = new Pen(brush, width) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round, LineJoin = PenLineJoin.Round };
            drawing.Children.Add(new GeometryDrawing(null, outline, path));
        }
        marks.Children.Add(drawing);
        Ink.Children.Add(new InkStroke(drawing) { Width = Whole.Width, Height = Whole.Height });
    }

    private sealed class InkStroke(DrawingGroup drawing) : FrameworkElement
    {
        protected override void OnRender(DrawingContext dc) => dc.DrawDrawing(drawing);
    }

    internal void Extend(Point point)
    {
        if (stroke != null)
        {
            stroke.Points.Add(point);
            return;
        }
        if (start is not Point anchor) return;
        selection = Rect.Intersect(new Rect(anchor, point), Whole);
        Outline.Visibility = Rim.Visibility = Visibility.Visible;
        ArrangeTools();
    }

    private void Move(object sender, MouseEventArgs e)
    {
        if (start != null) Extend(e.GetPosition(Surface));
    }

    private void End(object sender, MouseButtonEventArgs e)
    {
        if (start == null) return;
        Extend(e.GetPosition(Surface));
        Pad.ReleaseMouseCapture();
        stroke = null;
        start = null;
        if (selection.Width < 4 || selection.Height < 4) { Clear(); return; }
        Select(selection);
    }

    private void PromptChanged(object sender, TextChangedEventArgs e)
    {
        Placeholder.Visibility = Prompt.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
        if (Dispatch != null) Dispatch.IsEnabled = !string.IsNullOrWhiteSpace(Prompt.Text);
    }

    private void KeyPressed(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape) { Close(); e.Handled = true; }
        else if (e.Key == Key.Space && selection.IsEmpty && start == null) { Full(this, e); e.Handled = true; }
        else if (e.Key == Key.Enter && Keyboard.Modifiers == ModifierKeys.None && e.OriginalSource == Prompt)
        {
            e.Handled = true;
            Send(this, e);
        }
        else if (e.Key == Key.Z && Keyboard.Modifiers == ModifierKeys.Control && pen && !Prompt.CanUndo)
        {
            Undo(this, e); e.Handled = true;
        }
    }

    private void ChooseProject(object sender, RoutedEventArgs e)
    {
        var choices = new StackPanel();
        Button? selected = null;
        foreach (var project in targets)
        {
            var choice = new Button
            {
                Content = project.Title,
                MinWidth = 170,
                MaxWidth = 360,
                ToolTip = project.Title,
                Style = (Style)FindResource(typeof(Button))
            };
            if (project == destination) { choice.Background = Brushes.White; choice.Foreground = Brushes.Black; selected = choice; }
            choice.Click += (_, _) =>
            {
                destination = project;
                TargetName.Text = project.Title;
                popup!.IsOpen = false;
                Prompt.Focus();
            };
            choices.Children.Add(choice);
        }
        popup = new Popup
        {
            PlacementTarget = Target,
            Placement = PlacementMode.Top,
            StaysOpen = false,
            AllowsTransparency = true,
            Child = new Border
            {
                Style = (Style)FindResource("Panel"),
                Padding = new Thickness(6),
                Child = new ScrollViewer { Content = choices, MaxHeight = Math.Min(320, ActualHeight * .45), VerticalScrollBarVisibility = ScrollBarVisibility.Auto }
            }
        };
        popup.Child.PreviewKeyDown += (_, args) => { if (args.Key == Key.Escape) { popup.IsOpen = false; Prompt.Focus(); args.Handled = true; } };
        popup.IsOpen = true;
        selected?.Focus();
    }

    private void Send(object sender, RoutedEventArgs e)
    {
        string prompt = Prompt.Text.Trim();
        if (submitted || selection.IsEmpty || start != null || prompt.Length == 0) return;
        submitted = true;
        var frozen = frame.Crop(selection, Surface.RenderSize, marks);
        Close();
        send(destination, prompt, frozen);
    }
    private void Cancel(object sender, RoutedEventArgs e) => Close();
}
