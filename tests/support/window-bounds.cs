using System;
using System.Runtime.InteropServices;

public static class WindowBounds {
    [StructLayout(LayoutKind.Sequential)]
    private struct Rect {
        public int Left, Top, Right, Bottom;
        public override string ToString() {
            return String.Format("{0},{1},{2},{3}", Left, Top, Right, Bottom);
        }
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct Info {
        public int Size;
        public Rect Monitor, Work;
        public uint Flags;
    }
    [DllImport("user32.dll")] private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
    [DllImport("user32.dll")] private static extern bool GetMonitorInfoW(IntPtr monitor, ref Info info);
    [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] private static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern int GetWindowLongW(IntPtr hwnd, int index);
    public static bool IsTopmost(IntPtr hwnd) { return (GetWindowLongW(hwnd, -20) & 0x8) != 0; }

    public static string Read(IntPtr hwnd) {
        IntPtr previous = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            Rect rect;
            if (!GetWindowRect(hwnd, out rect)) throw new InvalidOperationException("Window rectangle is unavailable");
            return rect.ToString();
        } finally { SetThreadDpiAwarenessContext(previous); }
    }

    public static string Target(IntPtr hwnd, int percent) {
        IntPtr previous = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            var info = new Info { Size = Marshal.SizeOf(typeof(Info)) };
            if (!GetMonitorInfoW(MonitorFromWindow(hwnd, 2), ref info)) throw new InvalidOperationException("Monitor is unavailable");
            if (percent == 100) return info.Monitor.ToString();
            Rect rect = info.Work;
            rect.Bottom = rect.Top + (rect.Bottom - rect.Top) * percent / 100;
            return rect.ToString();
        } finally { SetThreadDpiAwarenessContext(previous); }
    }
}
