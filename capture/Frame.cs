using System;
using System.IO;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Drawing = System.Drawing;
using Forms = System.Windows.Forms;
using static System.Drawing.Imaging.PixelFormat;

namespace ScreenAsk.Capture;

public sealed record Frame(BitmapSource Image, Drawing.Rectangle Bounds)
{
    public static Frame Take()
    {
        var bounds = Forms.Screen.FromPoint(Forms.Cursor.Position).Bounds;
        using var bitmap = new Drawing.Bitmap(bounds.Width, bounds.Height, Format32bppRgb);
        using (var screen = Drawing.Graphics.FromImage(bitmap))
            screen.CopyFromScreen(bounds.Location, Drawing.Point.Empty, bounds.Size, Drawing.CopyPixelOperation.SourceCopy);
        var bits = bitmap.LockBits(new Drawing.Rectangle(Drawing.Point.Empty, bounds.Size),
            System.Drawing.Imaging.ImageLockMode.ReadOnly, Format32bppRgb);
        try
        {
            var image = BitmapSource.Create(bounds.Width, bounds.Height, 96, 96, PixelFormats.Bgr32, null,
                bits.Scan0, bits.Stride * bits.Height, bits.Stride);
            image.Freeze();
            return new(image, bounds);
        }
        finally { bitmap.UnlockBits(bits); }
    }

    internal static Int32Rect Pixels(Rect area, Size view, int width, int height)
    {
        if (view.Width <= 0 || view.Height <= 0 || area.IsEmpty) throw new ArgumentException("Empty selection.");
        int X(double x) => Math.Clamp((int)Math.Round(x * width / view.Width), 0, width);
        int Y(double y) => Math.Clamp((int)Math.Round(y * height / view.Height), 0, height);
        int left = X(area.Left), top = Y(area.Top), right = X(area.Right), bottom = Y(area.Bottom);
        if (right <= left || bottom <= top) throw new ArgumentException("Select a larger area.");
        return new(left, top, right - left, bottom - top);
    }

    internal BitmapSource Crop(Rect area, Size view, DrawingGroup marks)
    {
        var pixels = Pixels(area, view, Image.PixelWidth, Image.PixelHeight);
        var crop = new CroppedBitmap(Image, pixels);
        if (marks.Children.Count == 0) { crop.Freeze(); return crop; }
        var visual = new DrawingVisual();
        using (var context = visual.RenderOpen())
        {
            context.DrawImage(crop, new Rect(0, 0, pixels.Width, pixels.Height));
            context.PushTransform(new TranslateTransform(-pixels.X, -pixels.Y));
            context.PushTransform(new ScaleTransform(Image.PixelWidth / view.Width, Image.PixelHeight / view.Height));
            context.DrawDrawing(marks);
            context.Pop();
            context.Pop();
        }
        var output = new RenderTargetBitmap(pixels.Width, pixels.Height, 96, 96, PixelFormats.Pbgra32);
        output.Render(visual);
        output.Freeze();
        return output;
    }

    public static byte[] Encode(BitmapSource selection)
    {
        var encoder = new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(selection));
        using var stream = new MemoryStream();
        encoder.Save(stream);
        return stream.ToArray();
    }
}
