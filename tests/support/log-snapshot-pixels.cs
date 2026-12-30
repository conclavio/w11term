using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

// Capture only the fixture HWND, even on a private desktop. Like title-tools-ui,
// use physical window coordinates to sample the bounds reported by UI Automation.
public static class LogSnapshotPixels {
    [StructLayout(LayoutKind.Sequential)]
    struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr hwnd, ref Point point);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr hwnd, IntPtr target, uint flags);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);

    static string Check(Bitmap frame, string name, Rectangle area, bool text) {
        area.Intersect(new Rectangle(Point.Empty, frame.Size));
        if (area.Width <= 0 || area.Height <= 0) return name + " outside capture";
        int dark = 0, light = 0, samples = 0;
        for (int y = area.Top; y < area.Bottom; y += 2) {
            for (int x = area.Left; x < area.Right; x += 2) {
                Color c = frame.GetPixel(x, y);
                int value = (3*c.R + 6*c.G + c.B) / 10;
                if (value < 90) dark++;
                if (value >= 145) light++;
                samples++;
            }
        }
        // Do not pass a black or blank compositor frame. Both the log and
        // summary must contain readable ink on a predominantly dark surface.
        if (dark >= samples * (text ? 0.65 : 0.95) && (!text || light >= 10)) return "";
        return String.Format("{0}: {1} dark and {2} light of {3} samples. ", name, dark, light, samples);
    }

    static string CheckHighlight(Bitmap frame, Rectangle log, int inset) {
        // In the shortcut fixture, "needle" follows the number and "event ".
        // Sample the text columns past the gutter, within the log UIA bounds.
        log.Intersect(new Rectangle(log.Left + 12*inset, log.Top, 28*inset, log.Height));
        log.Intersect(new Rectangle(Point.Empty, frame.Size));
        int cyan = 0;
        for (int y = log.Top; y < log.Bottom; y++) {
            for (int x = log.Left; x < log.Right; x++) {
                Color c = frame.GetPixel(x, y);
                // Allow antialiasing toward the dark background. The highlight
                // (88,218,255) has twice the green/red gap of (134,199,255).
                if (c.R >= 60 && c.R <= 105 && c.G >= 170 && c.G <= 232 &&
                    c.B >= 200 && c.G - c.R >= 95 && c.B - c.G >= 18 && c.B - c.G <= 54) {
                    if (++cyan >= 8) return "";
                }
            }
        }
        return String.Format("Search highlight: {0} cyan text pixels, expected at least 8. ", cyan);
    }

    public static string Inspect(IntPtr hwnd, Rectangle caption, Rectangle log, string save, bool checkSearchHighlight) {
        IntPtr previous = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            Rect window, client;
            Point origin = Point.Empty;
            if (!GetWindowRect(hwnd, out window) || !GetClientRect(hwnd, out client) ||
                !ClientToScreen(hwnd, ref origin)) throw new InvalidOperationException("Snapshot bounds unavailable");
            using (var frame = new Bitmap(window.Right-window.Left, window.Bottom-window.Top, PixelFormat.Format32bppRgb)) {
                using (var g = Graphics.FromImage(frame)) {
                    IntPtr dc = g.GetHdc();
                    try {
                        if (!PrintWindow(hwnd, dc, 2)) return "PrintWindow failed";
                    } finally { g.ReleaseHdc(dc); }
                }
                if (!String.IsNullOrEmpty(save)) frame.Save(save, ImageFormat.Png);
                caption.Offset(-window.Left, -window.Top);
                log.Offset(-window.Left, -window.Top);
                origin.Offset(-window.Left, -window.Top);
                int inset = Math.Max(2, (int)GetDpiForWindow(hwnd) / 16);
                int x = origin.X + inset, y = origin.Y + inset;
                int width = client.Right - 2*inset, height = client.Bottom - 2*inset;
                log.Height = Math.Min(log.Height, 24*inset);
                return Check(frame, "summary", caption, true) + Check(frame, "log", log, true)
                    + (checkSearchHighlight ? CheckHighlight(frame, log, inset) : "")
                    + Check(frame, "left", new Rectangle(x, y, 2, height), false)
                    + Check(frame, "right", new Rectangle(x+width-2, y, 2, height), false)
                    + Check(frame, "top", new Rectangle(x, y, width, 2), false)
                    + Check(frame, "bottom", new Rectangle(x, y+height-2, width, 2), false);
            }
        } finally { SetThreadDpiAwarenessContext(previous); }
    }
}
