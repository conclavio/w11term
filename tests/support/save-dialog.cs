using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using Microsoft.Win32.SafeHandles;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;

// The common file dialog mixes Shell UIA elements and standard HWND controls.
// Query only the fixture's windows and the children of its verified modal dialog.
public static class FixtureDialog {
    private delegate bool Visitor(IntPtr hwnd, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(Visitor visit, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumChildWindows(IntPtr owner, Visitor visit, IntPtr data);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint process);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern bool IsWindowEnabled(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern int GetDlgCtrlID(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern IntPtr GetParent(IntPtr hwnd);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetClassName(IntPtr hwnd, StringBuilder name, int size);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr hwnd, StringBuilder caption, int size);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr size, StringBuilder text, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll")] private static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr hwnd, uint command);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    private static extern uint GetFinalPathNameByHandle(SafeFileHandle file, StringBuilder path, uint size, uint flags);

    private static string FinalPath(SafeFileHandle handle) {
        var result = new StringBuilder(32768);
        uint count = GetFinalPathNameByHandle(handle, result, (uint)result.Capacity, 0);
        if (count == 0 || count >= result.Capacity) throw new IOException("Cannot resolve fixture path");
        return result.ToString();
    }

    private static string DiskPath(string path) {
        using (var file = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) {
            return FinalPath(file.SafeFileHandle);
        }
    }

    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    private static extern SafeFileHandle CreateFile(string path, uint access, uint share, IntPtr security,
        uint disposition, uint flags, IntPtr template);

    public static string DirectoryPath(string path) {
        // FILE_READ_ATTRIBUTES, all sharing modes, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS.
        using (var dir = CreateFile(path, 0x80, 7, IntPtr.Zero, 3, 0x02000000, IntPtr.Zero)) {
            if (dir.IsInvalid) throw new IOException("Cannot open fixture directory: " + path);
            return FinalPath(dir);
        }
    }

    public static bool SameFile(string selected, string reported) {
        if (!File.Exists(selected) || !File.Exists(reported)) return false;
        return String.Equals(DiskPath(selected), DiskPath(reported), StringComparison.OrdinalIgnoreCase);
    }

    public static bool SameDestination(string expected, string reported) {
        if (!String.Equals(Path.GetFileName(expected), Path.GetFileName(reported), StringComparison.OrdinalIgnoreCase)) {
            return false;
        }
        // A cancelled transfer can report a destination that was never created.
        string parent = Path.GetDirectoryName(reported);
        return Directory.Exists(parent) && String.Equals(
            DirectoryPath(Path.GetDirectoryName(expected)), DirectoryPath(parent), StringComparison.OrdinalIgnoreCase);
    }

    public static IntPtr[] Windows(uint process) {
        var result = new List<IntPtr>();
        EnumWindows((hwnd, _) => {
            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if (pid == process && IsWindowVisible(hwnd)) result.Add(hwnd);
            return true;
        }, IntPtr.Zero);
        return result.ToArray();
    }

    private static string WindowClass(IntPtr hwnd) {
        var name = new StringBuilder(128);
        GetClassName(hwnd, name, name.Capacity);
        return name.ToString();
    }

    private static string WindowCaption(IntPtr hwnd) {
        var caption = new StringBuilder(512);
        GetWindowText(hwnd, caption, caption.Capacity);
        return caption.ToString();
    }

    public static IntPtr FindOwnedDialog(uint process, IntPtr owner, string title) {
        const uint gwOwner = 4;
        foreach (var hwnd in Windows(process)) {
            // Shell dialogs are Win32 windows, even when their UI Automation
            // provider has not finished publishing its class and name.
            if (GetWindow(hwnd, gwOwner) == owner && WindowClass(hwnd) == "#32770" &&
                String.Equals(WindowCaption(hwnd), title, StringComparison.OrdinalIgnoreCase)) {
                return hwnd;
            }
        }
        return IntPtr.Zero;
    }

    public static string DescribeWindows(uint process) {
        var windows = new List<string>();
        foreach (var hwnd in Windows(process)) {
            windows.Add(String.Format("hwnd={0} owner={1} class={2} title={3}",
                hwnd, GetWindow(hwnd, 4), WindowClass(hwnd), WindowCaption(hwnd)));
        }
        return String.Join(" | ", windows);
    }

    private static bool IsControl(IntPtr hwnd, string type) {
        return IsWindowVisible(hwnd) && IsWindowEnabled(hwnd) && WindowClass(hwnd) == type;
    }

    private static string EditText(IntPtr hwnd) {
        var text = new StringBuilder(32768);
        IntPtr result;
        // A visible Shell control can still be busy or be replaced. Let the
        // caller's bounded wait try the editor again.
        if (SendMessageTimeout(hwnd, 0x000D, (IntPtr)text.Capacity, text, 2, 1000, out result) == IntPtr.Zero)
            return null;
        return text.ToString();
    }

    public static bool SetFilename(IntPtr dialog, string path) {
        return SetTimestampedFilename(dialog, path, "terminal.txt");
    }

    public static bool SetEditByValue(IntPtr dialog, string current, string value) {
        bool changed = false;
        EnumChildWindows(dialog, (hwnd, _) => {
            if (!IsControl(hwnd, "Edit")) return true;
            string text = EditText(hwnd);
            if (text == null || text != current) return true;
            changed = TypeFilename(dialog, hwnd, value);
            return false;
        }, IntPtr.Zero);
        return changed;
    }

    public static bool SetFilename(IntPtr dialog, string path, string suggestedFilename) {
        return MatchFilename(dialog, suggestedFilename, false, path) != null;
    }

    public static bool SetTimestampedFilename(IntPtr dialog, string path, string original) {
        return MatchFilename(dialog, original, true, path) != null;
    }

    public static string TimestampedFilename(IntPtr dialog, string original) {
        return MatchFilename(dialog, original, true, null);
    }

    private static string MatchFilename(IntPtr dialog, string original, bool timestamped, string replacement) {
        string stem = Path.GetFileNameWithoutExtension(original);
        string extension = Path.GetExtension(original);
        string matched = null;
        EnumChildWindows(dialog, (hwnd, _) => {
            if (!IsControl(hwnd, "Edit") || !IsControl(GetParent(hwnd), "ComboBox")) return true;
            // Only the File name combo contains the suggestion we supplied to
            // IFileSaveDialog. Never type into the path bar or folder search.
            string suggested = EditText(hwnd);
            if (suggested == null) return true;
            if (timestamped) {
                // Shell can hide known extensions. Check both sides of a local minute rollover.
                var match = Regex.Match(suggested, @"\A" + Regex.Escape(stem) +
                    @"-([0-9]{6}_[0-9]{4})(?:-(?:[2-9]|[1-9][0-9]+))?(?:" + Regex.Escape(extension) + @")?\z");
                if (!match.Success) return true;
                DateTime now = DateTime.UtcNow;
                if (match.Groups[1].Value != now.ToLocalTime().ToString("yyMMdd_HHmm", CultureInfo.InvariantCulture) &&
                    match.Groups[1].Value != now.AddMinutes(-1).ToLocalTime().ToString("yyMMdd_HHmm", CultureInfo.InvariantCulture)) return true;
                if (!suggested.EndsWith(extension, StringComparison.Ordinal)) suggested += extension;
            } else if (suggested != original && suggested != stem) return true;
            if (replacement != null && !TypeFilename(dialog, hwnd, replacement)) return true;
            matched = suggested;
            return false;
        }, IntPtr.Zero);
        return matched;
    }

    public static bool SetCommonDialogFilename(IntPtr dialog, string path) {
        return SetCommonDialogFilename(dialog, path, false);
    }

    public static bool ConfirmDialogFilename(IntPtr dialog, string path) {
        return SetCommonDialogFilename(dialog, path, true);
    }

    private static bool SetCommonDialogFilename(IntPtr dialog, string path, bool verifyLater) {
        // The Shell save picker uses edit 1001. The classic Open picker
        // uses 1148 (cmb13) on both the edit and its enclosing combo.
        // The address bar can also be an Edit in a ComboBoxEx32.
        bool changed = false;
        EnumChildWindows(dialog, (hwnd, _) => {
            int id = GetDlgCtrlID(hwnd);
            if (id != 1001 && id != 1148) return true;
            IntPtr combo = GetParent(hwnd);
            if (!IsControl(hwnd, "Edit") || !IsControl(combo, "ComboBox")) return true;
            if (id == 1148 && (GetDlgCtrlID(combo) != 1148 || WindowClass(GetParent(combo)) != "ComboBoxEx32")) return true;
            string current = EditText(hwnd);
            if (current == path) changed = true;
            else if (current != null) changed = TypeFilename(dialog, hwnd, path) && !verifyLater;
            return false;
        }, IntPtr.Zero);
        return changed;
    }

    private static bool TypeFilename(IntPtr dialog, IntPtr edit, string path) {
        IntPtr result;
        SendMessageTimeout(dialog, 0x0028, edit, (IntPtr)1, 2, 1000, out result); // WM_NEXTDLGCTL
        if (SendMessageTimeout(edit, 0x00B1, IntPtr.Zero, (IntPtr)(-1), 2, 1000, out result) == IntPtr.Zero)
            return false; // EM_SETSEL
        // WM_SETTEXT can change the displayed text while the Shell keeps the
        // suggested file selected. Typing also notifies the containing combo.
        foreach (char ch in path) {
            if (SendMessageTimeout(edit, 0x0102, (IntPtr)(int)ch, (IntPtr)1, 2, 1000, out result) == IntPtr.Zero)
                return false;
        }
        return EditText(edit) == path;
    }

    public static bool SelectFileType(IntPtr dialog, string label) {
        bool selected = false;
        EnumChildWindows(dialog, (hwnd, _) => {
            if (!IsControl(hwnd, "ComboBox")) return true;
            // Only the two-format comparison picker is eligible. In particular,
            // never interpret a failed lookup on the filename combo as a match.
            IntPtr count;
            if (SendMessageTimeout(hwnd, 0x0146, IntPtr.Zero, IntPtr.Zero, 2, 1000, out count) == IntPtr.Zero ||
                count != (IntPtr)2) return true; // CB_GETCOUNT
            IntPtr index;
            if (SendMessageTimeout(hwnd, 0x0158, (IntPtr)(-1), new StringBuilder(label), 2, 1000, out index) == IntPtr.Zero ||
                (index != IntPtr.Zero && index != (IntPtr)1)) return true; // CB_FINDSTRINGEXACT
            IntPtr current;
            if (SendMessageTimeout(hwnd, 0x0147, IntPtr.Zero, IntPtr.Zero, 2, 1000, out current) == IntPtr.Zero)
                return false; // CB_GETCURSEL
            IntPtr dropped;
            if (SendMessageTimeout(hwnd, 0x0157, IntPtr.Zero, IntPtr.Zero, 2, 1000, out dropped) == IntPtr.Zero)
                return false; // CB_GETDROPPEDSTATE
            if (current == index && dropped == IntPtr.Zero) {
                selected = EditText(hwnd) == label;
                return false;
            }
            if (current != IntPtr.Zero && current != (IntPtr)1) return false;
            // Commit through the open list. A highlighted combo row alone
            // does not prove the Shell received the end-of-selection event.
            IntPtr result;
            if (dropped == IntPtr.Zero &&
                (SendMessageTimeout(dialog, 0x0028, hwnd, (IntPtr)1, 2, 1000, out result) == IntPtr.Zero ||
                 SendMessageTimeout(hwnd, 0x014F, (IntPtr)1, IntPtr.Zero, 2, 1000, out result) == IntPtr.Zero))
                return false; // WM_NEXTDLGCTL, CB_SHOWDROPDOWN
            if (SendMessageTimeout(hwnd, 0x0157, IntPtr.Zero, IntPtr.Zero, 2, 1000, out dropped) == IntPtr.Zero ||
                dropped == IntPtr.Zero) return false;
            if (current != index) {
                int key = index == (IntPtr)1 ? 0x23 : 0x24; // VK_END or VK_HOME
                ComboKey(hwnd, key);
            } else {
                ComboKey(hwnd, 0x0D); // VK_RETURN, only inside the open combo
            }
            // Return to the caller's bounded wait. Only a subsequent probe can
            // confirm the new type after the Shell processes its notifications.
            return false;
        }, IntPtr.Zero);
        return selected;
    }

    private static void ComboKey(IntPtr hwnd, int key) {
        IntPtr result;
        if (SendMessageTimeout(hwnd, 0x0100, (IntPtr)key, (IntPtr)1, 2, 1000, out result) != IntPtr.Zero)
            SendMessageTimeout(hwnd, 0x0101, (IntPtr)key, (IntPtr)unchecked((int)0xC0000001), 2, 1000, out result);
    }

    public static bool ClickButton(IntPtr dialog, int id) {
        bool clicked = false;
        EnumChildWindows(dialog, (hwnd, _) => {
            if (GetDlgCtrlID(hwnd) != id || !IsControl(hwnd, "Button")) return true;
            // BM_CLICK can be ignored on an inactive desktop. Post the enabled
            // button's BN_CLICKED notification to its parent. WM_COMMAND still
            // runs the dialog's own validation and overwrite confirmation.
            clicked = PostMessage(GetParent(hwnd), 0x0111, (IntPtr)id, hwnd);
            return !clicked;
        }, IntPtr.Zero);
        return clicked;
    }

    private static IntPtr FindNamedButton(IntPtr dialog, string label) {
        IntPtr button = IntPtr.Zero;
        EnumChildWindows(dialog, (hwnd, _) => {
            if (!IsControl(hwnd, "Button") || WindowCaption(hwnd) != label) return true;
            button = hwnd;
            return false;
        }, IntPtr.Zero);
        return button;
    }

    public static int CheckButtonState(IntPtr dialog, string label) {
        var button = FindNamedButton(dialog, label);
        IntPtr state;
        return button == IntPtr.Zero ||
            SendMessageTimeout(button, 0x00F0, IntPtr.Zero, IntPtr.Zero, 2, 1000, out state) == IntPtr.Zero
            ? -1 : state.ToInt32(); // BM_GETCHECK
    }

    public static bool SetCheckButton(IntPtr dialog, string label) {
        var button = FindNamedButton(dialog, label);
        IntPtr ignored;
        // The Shell exposes custom checkboxes as HWND buttons on desktops without a UIA toggle provider.
        return button != IntPtr.Zero &&
            SendMessageTimeout(button, 0x00F1, (IntPtr)1, IntPtr.Zero, 2, 1000, out ignored) != IntPtr.Zero && // BM_SETCHECK
            PostMessage(GetParent(button), 0x0111, (IntPtr)GetDlgCtrlID(button), button); // BN_CLICKED
    }

    public static bool ConfirmReplace(IntPtr dialog) {
        // The shell can render a Task Dialog instead of a standard HWND button.
        return PostMessage(dialog, 0x0400 + 102, (IntPtr)6, IntPtr.Zero); // TDM_CLICK_BUTTON / IDYES
    }
}
