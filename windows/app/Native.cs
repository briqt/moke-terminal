// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;

[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.SafeDirectories)]

namespace MokeTerminal;

internal static unsafe partial class Native
{
    internal const uint Abi = 8;
    internal const ulong Preview = long.MaxValue;
    internal const int Closed = -3, Busy = -4;
    internal const int Empty = 1, More = 2, Pass = 3;
    private const string Dll = "moke_win.dll";

    [StructLayout(LayoutKind.Sequential)]
    internal struct Size { public int X, Y; public uint Width, Height, Dpi, Font; }
    [StructLayout(LayoutKind.Sequential)]
    internal struct Key { public uint Message, Vk, Flags, Modifiers; }
    [StructLayout(LayoutKind.Sequential)]
    internal struct Pointer { public int X, Y, Delta; public uint Action, Button, Modifiers, Clicks; }

    [LibraryImport(Dll)] internal static partial int moke_create(uint abi, nint wake, out nint host);
    [LibraryImport(Dll)] internal static partial int moke_surface(nint host, ulong view, nint window, nint panel);
    [LibraryImport(Dll)] internal static partial int moke_resize(nint host, ulong view, in Size size);
    [LibraryImport(Dll)] internal static partial int moke_material_device(out nint device);
    [LibraryImport(Dll)] internal static partial int moke_material_resize(nint host, ulong view, in Size size,
        nint surface, uint opacity, ulong token);
    // 0 dark, 1 light, 2 a contrast theme of the system.
    [LibraryImport(Dll)] internal static partial int moke_appearance(nint host, uint look);
    [LibraryImport(Dll)] internal static partial nint moke_import_list();
    [LibraryImport(Dll)] internal static partial nint moke_import_edit(nint list, byte* json, nuint length);
    [LibraryImport(Dll)] internal static partial void moke_import_release(nint list);
    [LibraryImport(Dll)] internal static partial nint moke_host_edit(byte* json, nuint length);
    [LibraryImport(Dll)] internal static partial void moke_host_edit_release(nint result);
    [LibraryImport(Dll)] internal static partial nint moke_schemes();
    [LibraryImport(Dll, StringMarshalling = StringMarshalling.Utf8)]
    internal static partial int moke_palette(string id, string tone, uint* colors);
    [LibraryImport(Dll)] internal static partial int moke_window_active(nint host, uint active);
    [LibraryImport(Dll)] internal static partial int moke_focus(nint host, ulong view, nint input);
    [LibraryImport(Dll)] internal static partial int moke_shortcut(nint host, in Key key);
    [LibraryImport(Dll)] internal static partial int moke_key(nint host, ulong view, in Key key);
    [LibraryImport(Dll)] internal static partial int moke_text(nint host, ulong view, char* text, nuint units);
    [LibraryImport(Dll)] internal static partial int moke_pointer(nint host, ulong view, in Pointer pointer);
    [LibraryImport(Dll)] internal static partial int moke_command(nint host, ulong id, byte* json, nuint size);
    [LibraryImport(Dll)] internal static partial int moke_cancel(nint host, ulong id);
    [LibraryImport(Dll)] internal static partial nuint moke_image_pixels();
    [LibraryImport(Dll)] internal static partial int moke_file_bytes(nint host, ulong view, ulong id,
        uint launch, byte* buffer, nuint capacity, out nuint bytes, out uint path);

    // JSON strings require paired surrogates. Only ill-formed names use arrays.
    internal static JsonNode FileKey(string text)
    {
        for (int i = 0; i < text.Length; i++)
        {
            if (!char.IsSurrogate(text[i])) continue;
            if (char.IsSurrogatePair(text, i)) { i++; continue; }
            var units = new JsonArray();
            foreach (char c in text) units.Add((JsonNode)(int)c);
            return units;
        }
        return JsonValue.Create(text)!;
    }

    internal static string FileName(JsonElement value)
    {
        if (value.ValueKind == JsonValueKind.String) return value.GetString()!;
        var units = new char[value.GetArrayLength()];
        int index = 0;
        foreach (var unit in value.EnumerateArray()) units[index++] = (char)unit.GetUInt16();
        return new string(units);
    }

    // The native path is a sequence of Windows characters, including any
    // unpaired surrogate. A Unicode decoder would replace that character.
    internal static string FilePath(ReadOnlySpan<byte> bytes)
    {
        if ((bytes.Length & 1) != 0) throw new ArgumentException(nameof(bytes));
        return new string(MemoryMarshal.Cast<byte, char>(bytes));
    }

    internal static int FileSelectionEnd(JsonElement field)
    {
        var text = field.GetProperty("text").GetString()!;
        int end = field.GetProperty("selectionEnd").GetInt32();
        var utf8 = System.Text.Encoding.UTF8.GetBytes(text);
        return System.Text.Encoding.UTF8.GetCharCount(utf8.AsSpan(0, end));
    }

    [LibraryImport(Dll)] internal static partial int moke_poll(nint host, byte* buffer, nuint capacity, out nuint size);
    [LibraryImport(Dll)] internal static partial void moke_session_ending(int ending);
    [LibraryImport(Dll)] internal static partial uint moke_shutdown_budget_ms();
    [LibraryImport(Dll)] internal static partial int moke_shutdown_for(nint host, uint remainingMs);
    [LibraryImport(Dll)] internal static partial int moke_shutdown(nint host);
    [LibraryImport(Dll)] internal static partial int moke_destroy(nint host);
    [LibraryImport(Dll, StringMarshalling = StringMarshalling.Utf16)]
    internal static partial int moke_switched_port(string port, nuint units, int wasTelnet, int telnet);
    [LibraryImport(Dll)] internal static partial int moke_route_below(double available, double address, double route, double gap);
    [LibraryImport(Dll)] internal static partial int moke_measure(uint dpi, uint cols, uint rows, uint font, out Size result);
    [LibraryImport(Dll, StringMarshalling = StringMarshalling.Utf8)]
    private static partial int moke_message(string code, nuint length, int chinese, char* text, nuint units);

    // The desktop layer words its error codes for every platform.
    internal static string? Message(string code, bool chinese)
    {
        char* text = stackalloc char[512];
        int length = moke_message(code, (nuint)System.Text.Encoding.UTF8.GetByteCount(code), chinese ? 1 : 0, text, 512);
        return length is > 0 and <= 512 ? new string(text, 0, length) : null;
    }
    [LibraryImport(Dll)]
    private static partial nuint moke_detail(byte* row, nuint length, ulong elapsed, int chinese, char* text, nuint units);
    [LibraryImport(Dll)]
    private static partial nuint moke_close_note(byte* question, nuint length, int chinese, char* text, nuint units);

    // Empty if nothing is lost.
    internal static string CloseNote(JsonObject question, bool chinese)
    {
        byte[] data = System.Text.Encoding.UTF8.GetBytes(question.ToJsonString());
        var buffer = new char[512];
        while (true)
        {
            int length;
            fixed (byte* bytes = data)
            fixed (char* text = buffer)
                length = checked((int)moke_close_note(bytes, (nuint)data.Length, chinese ? 1 : 0, text, (nuint)buffer.Length));
            if (length <= buffer.Length) return new string(buffer, 0, length);
            buffer = new char[length];
        }
    }

    [LibraryImport(Dll)]
    private static partial ulong moke_neighbor(byte* list, nuint length, ulong gone);

    // The session to show when one goes, from the whole list in its order. Zero if it is the only one.
    internal static ulong Neighbor(IEnumerable<(ulong View, string Host, bool Folded)> list, ulong gone)
    {
        var lines = new JsonArray([.. list.Select(l => (JsonNode)new JsonObject
        {
            ["view"] = l.View, ["host"] = l.Host, ["folded"] = l.Folded
        })]);
        byte[] data = System.Text.Encoding.UTF8.GetBytes(lines.ToJsonString());
        fixed (byte* bytes = data) return moke_neighbor(bytes, (nuint)data.Length, gone);
    }

    // The second line of a session, so many seconds after its last event.
    internal static string Detail(JsonElement row, long elapsed, bool chinese)
    {
        // Nothing has been told of a new session yet.
        if (row.ValueKind == JsonValueKind.Undefined) return "";
        byte[] data = System.Text.Encoding.UTF8.GetBytes(row.GetRawText());
        var buffer = new char[512];
        while (true)
        {
            int length;
            fixed (byte* bytes = data)
            fixed (char* text = buffer)
                length = checked((int)moke_detail(bytes, (nuint)data.Length, (ulong)Math.Max(0, elapsed), chinese ? 1 : 0, text, (nuint)buffer.Length));
            if (length <= buffer.Length) return new string(buffer, 0, length);
            buffer = new char[length];
        }
    }
    [LibraryImport(Dll)]
    private static partial int moke_update(byte* question, nuint length, byte* answer, nuint capacity, out nuint size);

    [LibraryImport(Dll)]
    private static partial int moke_layout(byte* question, nuint length, byte* answer, nuint capacity, out nuint size);

    internal static JsonElement Update(JsonObject question) => Query(question, false);
    internal static JsonElement Layout(JsonObject question) => Query(question, true);

    // Undefined if the question makes no sense.
    private static JsonElement Query(JsonObject question, bool layout)
    {
        byte[] data = System.Text.Encoding.UTF8.GetBytes(question.ToJsonString()), buffer = new byte[16 * 1024];
        while (true)
        {
            int status;
            nuint size;
            fixed (byte* asked = data, answer = buffer)
                status = layout ? moke_layout(asked, (nuint)data.Length, answer, (nuint)buffer.Length, out size)
                    : moke_update(asked, (nuint)data.Length, answer, (nuint)buffer.Length, out size);
            if (status == More) { buffer = new byte[checked((int)size)]; continue; }
            if (status != 0) return default;
            using var document = JsonDocument.Parse(buffer.AsMemory(0, (int)size));
            return document.RootElement.Clone();
        }
    }
    [LibraryImport(Dll)] internal static partial int moke_menu_point(nint host, ulong view, out int x, out int y);
    [LibraryImport(Dll)] internal static partial int moke_strip(nint host, ulong view, uint reach, int was, int preferBottom);
    [LibraryImport(Dll, StringMarshalling = StringMarshalling.Utf8)]
    private static partial int moke_notice(string place, nuint placeLength, string code, nuint codeLength, int attached);

    internal static NoticeRoute Notice(string place, string code, bool attached)
    {
        int route = moke_notice(place, (nuint)System.Text.Encoding.UTF8.GetByteCount(place),
            code, (nuint)System.Text.Encoding.UTF8.GetByteCount(code), attached ? 1 : 0);
        // Rather say too much than swallow a failure.
        return route is >= 0 and <= 2 ? (NoticeRoute)route : NoticeRoute.Float;
    }
    [LibraryImport("kernel32", EntryPoint = "OutputDebugStringW", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial void OutputDebugString(string message);
    [LibraryImport("kernel32", EntryPoint = "CreateMutexW", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial nint CreateMutex(nint attributes, int initialOwner, string name);
    [LibraryImport("user32")] internal static partial uint GetDoubleClickTime();
    [LibraryImport("user32")] internal static partial int GetSystemMetrics(int index);
    [LibraryImport("user32")] internal static partial int GetSystemMetricsForDpi(int index, uint dpi);
    [LibraryImport("user32")] internal static partial int IsChild(nint parent, nint child);
    [LibraryImport("user32")] internal static partial uint GetDpiForWindow(nint window);

    [StructLayout(LayoutKind.Sequential)]
    private struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    private struct MonitorInfo
    {
        public uint Size;
        public Rect Monitor, Work;
        public uint Flags;
    }

    [LibraryImport("user32")] private static partial nint MonitorFromRect(in Rect rect, uint flags);
    [LibraryImport("user32")] private static partial nint MonitorFromWindow(nint window, uint flags);
    [LibraryImport("user32")] private static partial int GetMonitorInfoW(nint monitor, ref MonitorInfo info);

    // rcWork uses the same virtual desktop coordinates as the saved outer frame.
    internal static (int X, int Y, int Width, int Height) WorkArea(nint window,
        (int X, int Y, int Width, int Height)? saved)
    {
        const uint nearest = 2; // MONITOR_DEFAULTTONEAREST
        var monitor = saved is { } r
            ? MonitorFromRect(new Rect
            {
                Left = r.X, Top = r.Y, Right = checked(r.X + r.Width), Bottom = checked(r.Y + r.Height)
            }, nearest)
            : MonitorFromWindow(window, nearest);
        var info = new MonitorInfo { Size = (uint)sizeof(MonitorInfo) };
        if (GetMonitorInfoW(monitor, ref info) == 0) throw new InvalidOperationException();
        var work = info.Work;
        return (work.Left, work.Top, work.Right - work.Left, work.Bottom - work.Top);
    }

    [LibraryImport("user32")] internal static partial nint GetFocus();
    [LibraryImport("user32")] internal static partial int IsZoomed(nint window);
    [LibraryImport("user32")] internal static partial int ShowWindow(nint window, int command);
    [LibraryImport("user32")] internal static partial int IsIconic(nint window);
    [LibraryImport("shell32")] internal static partial void SHChangeNotify(int kind, uint flags, nint item, nint other);
    [LibraryImport("user32")] internal static partial int IsWindow(nint window);
    [LibraryImport("user32")] internal static partial int IsWindowVisible(nint window);
    [LibraryImport("user32")] internal static partial uint GetWindowThreadProcessId(nint window, out uint process);
    [LibraryImport("user32", EntryPoint = "FindWindowExW", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial nint FindWindowEx(nint parent, nint after, string? type, string? title);
    [LibraryImport("user32")] internal static partial int SetForegroundWindow(nint window);
    [LibraryImport("user32", EntryPoint = "RegisterWindowMessageW", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial uint RegisterWindowMessage(string name);
    [LibraryImport("user32", EntryPoint = "SendMessageTimeoutW", SetLastError = true)]
    internal static partial nint SendMessageTimeout(nint window, uint message, nuint wParam, nint lParam,
        uint flags, uint milliseconds, out nint result);
    [LibraryImport("shell32", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial int SetCurrentProcessExplicitAppUserModelID(string id);
}

internal enum NoticeRoute { Silent, InPlace, Float }
