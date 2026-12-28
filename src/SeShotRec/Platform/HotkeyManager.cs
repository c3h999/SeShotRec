using System.Windows.Input;
using System.Windows.Interop;

namespace SeShotRec.Platform;

public enum HotkeyAction
{
    CaptureRegion = 1,
    CaptureRegionFallback = 2,
    RecordFullscreen = 3,
    PauseRecording = 4,
    StopRecording = 5
}

public sealed class HotkeyManager : IDisposable
{
    private readonly HwndSource _hwndSource;
    private readonly HashSet<int> _registeredIds = [];
    private bool _disposed;

    public event Action<HotkeyAction>? HotkeyPressed;

    public HotkeyManager()
    {
        var parameters = new HwndSourceParameters("SeShotRec_HotkeyWindow")
        {
            Width = 0,
            Height = 0,
            WindowStyle = 0,
            ParentWindow = new IntPtr(-3) // HWND_MESSAGE
        };

        _hwndSource = new HwndSource(parameters);
        _hwndSource.AddHook(WndProc);
    }

    public bool Register(HotkeyAction action, string hotkeyText)
    {
        Unregister(action);

        if (!TryParseHotkey(hotkeyText, out uint modifiers, out uint vk))
            return false;

        int id = (int)action;
        bool ok = Win32Native.RegisterHotKey(_hwndSource.Handle, id, modifiers | Win32Native.MOD_NOREPEAT, vk);
        if (ok)
        {
            _registeredIds.Add(id);
        }
        return ok;
    }

    public void Unregister(HotkeyAction action)
    {
        int id = (int)action;
        if (_registeredIds.Remove(id))
        {
            Win32Native.UnregisterHotKey(_hwndSource.Handle, id);
        }
    }

    public void UnregisterAll()
    {
        foreach (int id in _registeredIds.ToArray())
        {
            Win32Native.UnregisterHotKey(_hwndSource.Handle, id);
        }
        _registeredIds.Clear();
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == Win32Native.WM_HOTKEY)
        {
            int id = wParam.ToInt32();
            if (Enum.IsDefined(typeof(HotkeyAction), id))
            {
                HotkeyPressed?.Invoke((HotkeyAction)id);
                handled = true;
            }
        }
        return IntPtr.Zero;
    }

    public static bool TryParseHotkey(string text, out uint modifiers, out uint virtualKey)
    {
        modifiers = Win32Native.MOD_NONE;
        virtualKey = 0;

        if (string.IsNullOrWhiteSpace(text)) return false;

        string[] parts = text.Split('+', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        if (parts.Length == 0) return false;

        for (int i = 0; i < parts.Length - 1; i++)
        {
            switch (parts[i].ToLowerInvariant())
            {
                case "ctrl":
                case "control":
                    modifiers |= Win32Native.MOD_CONTROL;
                    break;
                case "shift":
                    modifiers |= Win32Native.MOD_SHIFT;
                    break;
                case "alt":
                    modifiers |= Win32Native.MOD_ALT;
                    break;
                case "win":
                case "windows":
                    modifiers |= Win32Native.MOD_WIN;
                    break;
                default:
                    return false;
            }
        }

        string keyToken = parts[^1];
        Key key = keyToken.ToLowerInvariant() switch
        {
            "printscreen" or "prtsc" or "snapshot" => Key.Snapshot,
            "0" => Key.D0,
            "1" => Key.D1,
            "2" => Key.D2,
            "3" => Key.D3,
            "4" => Key.D4,
            "5" => Key.D5,
            "6" => Key.D6,
            "7" => Key.D7,
            "8" => Key.D8,
            "9" => Key.D9,
            _ => Enum.TryParse<Key>(keyToken, ignoreCase: true, out var parsed) ? parsed : Key.None
        };

        if (key == Key.None) return false;

        int vk = KeyInterop.VirtualKeyFromKey(key);
        if (vk <= 0) return false;

        virtualKey = (uint)vk;
        return true;
    }

    public static string FormatHotkey(ModifierKeys modifiers, Key key)
    {
        if (key == Key.System) key = Key.None;
        if (key is Key.LeftCtrl or Key.RightCtrl or Key.LeftShift or Key.RightShift
            or Key.LeftAlt or Key.RightAlt or Key.LWin or Key.RWin or Key.None)
        {
            return string.Empty;
        }

        var tokens = new List<string>();
        if (modifiers.HasFlag(ModifierKeys.Control)) tokens.Add("Ctrl");
        if (modifiers.HasFlag(ModifierKeys.Shift)) tokens.Add("Shift");
        if (modifiers.HasFlag(ModifierKeys.Alt)) tokens.Add("Alt");
        if (modifiers.HasFlag(ModifierKeys.Windows)) tokens.Add("Win");

        string keyName = key switch
        {
            Key.Snapshot => "PrintScreen",
            >= Key.D0 and <= Key.D9 => ((int)(key - Key.D0)).ToString(),
            _ => key.ToString()
        };

        tokens.Add(keyName);
        return string.Join("+", tokens);
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        UnregisterAll();
        _hwndSource.RemoveHook(WndProc);
        _hwndSource.Dispose();
    }
}
