// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable annotations
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Xml.Linq;
using MokeTerminal;
using System.Diagnostics;

// Run beside the debug native library. No application window or shell is needed.
internal static unsafe class Program
{
    private static void Expect(int actual, int expected = 0)
    {
        if (actual != expected) throw new Exception($"Expected {expected}, got {actual}");
    }

    private static int Send(nint host, ulong id, string operation)
    {
        var data = Encoding.UTF8.GetBytes(operation == "info" ? "{\"op\":\"info\",\"tmuxClose\":1}" : $"{{\"op\":\"{operation}\",\"view\":1}}");
        fixed (byte* p = data) return Native.moke_command(host, id, p, (nuint)data.Length);
    }

    private static void Run(bool panic, bool immediate = false)
    {
        using var wake = new AutoResetEvent(false);
        var signal = wake.SafeWaitHandle.DangerousGetHandle();
        Expect(Native.moke_create(Native.Abi + 1, signal, out var host), -1);
        if (host != 0) throw new Exception("Started incompatible host");
        Expect(Native.moke_create(Native.Abi, signal, out host));
        Expect(Native.moke_create(Native.Abi, signal, out _), -4);
        Expect(Native.moke_destroy(host), -4);
        Expect(Native.moke_cancel(host, 1000), -2);
        Expect(Send(host, 1, "invalid"), -2);
        Expect(Send(host, 0, "copy"), -2);
        Expect(Native.moke_appearance(host, 1));
        Expect(Native.moke_appearance(host, 3), -2);
        bool info = !panic && !immediate;
        if (info)
        {
            Expect(Send(host, 1, "info"));
            if (!wake.WaitOne(TimeSpan.FromSeconds(10))) throw new TimeoutException("Host info");
        }
        int count = panic ? 1 : 128;
        for (ulong i = info ? 2UL : 1UL; i <= (ulong)count; i++)
        {
            Expect(Send(host, i, panic ? "debug.panic" : "copy"));
            if (!panic)
            {
                int cancel = Native.moke_cancel(host, i);
                if (cancel != 0 && cancel != -2) throw new Exception("Invalid cancellation status");
            }
        }
        if (!panic)
        {
            Expect(Send(host, 1, "copy"), -2);
            if (!immediate && !wake.WaitOne(TimeSpan.FromSeconds(10)))
                throw new TimeoutException("No wake after cancellation");
            Expect(Native.moke_shutdown(host));
            Expect(Send(host, (ulong)count + 1, "copy"), -3);
        }
        var seen = new HashSet<ulong>();
        var statuses = new Dictionary<string, int>();
        var timer = Stopwatch.StartNew();
        var data = Array.Empty<byte>();
        while (true)
        {
            if (timer.Elapsed > TimeSpan.FromSeconds(15)) throw new TimeoutException();
            int status;
            nuint len;
            fixed (byte* p = data) status = Native.moke_poll(host, p, (nuint)data.Length, out len);
            if (status == Native.Empty) { wake.WaitOne(100); continue; }
            // Another event can be the next one by the time it is asked again.
            if (status == Native.More) { data = new byte[checked((int)len)]; continue; }
            Expect(status);
            using var doc = JsonDocument.Parse(data.AsMemory(0, (int)len));
            var e = doc.RootElement;
            if (e.TryGetProperty("event", out var ev))
            {
                if (ev.GetString() == "stopped") break;
                continue;
            }
            var id = e.GetProperty("id").GetUInt64();
            if (!seen.Add(id) || id == 0 || id > (ulong)count) throw new Exception("Unexpected result");
            var value = e.GetProperty("status").GetString()!;
            if (panic ? (value != "error" || e.GetProperty("code").GetString() != "panic")
                      : value is not ("closed" or "cancelled" or "ok")) throw new Exception(value);
            if (info && id == 1 && (value != "ok" || e.Field("data").Int("abi") != Native.Abi ||
                e.Field("data").Int("remote") != 1 || e.Field("data").Int("tmuxClose") != 1 ||
                e.Field("data").Int("transports") != 1))
                throw new Exception("Host info mismatch");
            statuses[value] = statuses.GetValueOrDefault(value) + 1;
        }
        Expect(seen.Count, count);
        Expect(Native.moke_shutdown(host), Native.Closed);
        Expect(Native.moke_destroy(host));
        Console.WriteLine($"panic={panic}, results={count}, {string.Join(", ", statuses)}");
    }
    // Anything that shares a row or a panel with the terminal changes its size,
    // and a full screen program then draws everything again.
    private static void CheckTerminalRoom()
    {
        XNamespace x = "http://schemas.microsoft.com/winfx/2006/xaml";
        using var source = typeof(Program).Assembly.GetManifestResourceStream("MainWindow.xaml")!;
        var page = XDocument.Load(source);
        using var content = typeof(Program).Assembly.GetManifestResourceStream("PaneView.xaml")!;
        var pane = XDocument.Load(content);
        XElement Named(XDocument document, string name) =>
            document.Descendants().Single(e => (string?)e.Attribute(x + "Name") == name);
        var around = Named(pane, "Panel").Ancestors().Concat(Named(page, "PageContent").AncestorsAndSelf());
        if (around.Any(e => e.Name.LocalName == "StackPanel"))
            throw new Exception("The terminal shares a stack");
        foreach (var size in around.Where(e => e.Name.LocalName == "Grid")
            .SelectMany(g => g.Elements().Where(e => e.Name.LocalName is "Grid.RowDefinitions" or "Grid.ColumnDefinitions"))
            .SelectMany(d => d.Elements()))
            if (((string?)size.Attribute("Height") ?? (string?)size.Attribute("Width")) is "Auto")
                throw new Exception("The terminal shares its room with content of varying size");
        var layer = Named(page, "NoticeLayer");
        var workspace = Named(page, "Workspace");
        var terminal = Named(pane, "Terminal");
        if ((string?)layer.Attribute("Canvas.ZIndex") != "1" ||
            (string?)layer.Attribute("Grid.Row") != (string?)workspace.Attribute("Grid.Row") ||
            !layer.ElementsAfterSelf().Contains(workspace))
            throw new Exception("Notice actions must precede the sidebar and terminal in tab order");
        if ((string?)pane.Root!.Attribute("IsTabStop") != "False" || (string?)terminal.Attribute("IsTabStop") != "True" ||
            (string?)Named(pane, "FindBar").Attribute("TabFocusNavigation") != "Cycle")
            throw new Exception("The pane changed keyboard navigation");
    }

    private static void CheckWindowPlacement()
    {
        foreach (var (screen, workHeight, width, height, dpi) in new[]
        {
            (1366, 720, 1342, 709, 120u), (1600, 852, 1568, 831, 144u),
            (1366, 720, 1253, 632, 96u), (1920, 1032, 1872, 913, 144u)
        })
        {
            var first = WindowLayout.Placement((0, 0, screen, workHeight), width, height, null, dpi);
            if (first != ((screen - width) / 2, (workHeight - height) / 2, width, height))
                throw new Exception("Initial window is not centered in the work area");
        }

        var left = (-1552, 32, 1552, 868);
        var right = (1920, 40, 1920, 1040);
        if (WindowLayout.Placement(left, 900, 600, null, 96) != (-1226, 166, 900, 600) ||
            WindowLayout.Placement(right, 900, 600, null, 96) != (2430, 260, 900, 600) ||
            WindowLayout.Placement(left, 900, 600, (-1450, 80), 96) != (-1450, 80, 900, 600) ||
            WindowLayout.Placement(left, 1900, 1080, (2200, -200), 96) != (-1552, 32, 1552, 868) ||
            WindowLayout.Placement(right, 1000, 700, (-1800, 680), 96) != (1920, 380, 1000, 700) ||
            WindowLayout.Placement(right, 400, 300, (3600, 880), 144) != (3180, 540, 660, 540) ||
            WindowLayout.Placement((-320, 0, 320, 240), 100, 100, null, 144) != (-320, 0, 320, 240))
            throw new Exception("Window lost its work area");

        foreach (var (start, destination, frame) in new[]
        {
            (96u, 144u, (2030, 100, 900, 600)), (192u, 96u, (3200, 600, 600, 450))
        })
        {
            var saved = frame;
            for (int i = 0; i < 3; ++i)
            {
                int moves = 0;
                WindowLayout.Restore(right, saved, start, rect =>
                {
                    // Only the first move crosses monitors and scales the frame.
                    saved = ++moves == 1
                        ? (rect.X, rect.Y, (int)(rect.Width * destination / start), (int)(rect.Height * destination / start))
                        : rect;
                    return destination;
                });
                if (moves != 2 || saved != frame) throw new Exception("Window drifted after a DPI change");
            }
        }
    }

    private static void CheckAddHost()
    {
        XNamespace x = "http://schemas.microsoft.com/winfx/2006/xaml";
        using var source = typeof(Program).Assembly.GetManifestResourceStream("MainWindow.xaml")!;
        var add = XDocument.Load(source).Descendants().Single(e => (string?)e.Attribute(x + "Name") == "AddHost");
        foreach (string theme in new[] { "Light", "Dark", "HighContrast" })
        {
            var resources = add.Descendants().SingleOrDefault(e => (string?)e.Attribute(x + "Key") == theme)
                ?? throw new Exception($"Missing split button resources for {theme}");
            var keys = resources.Elements().ToDictionary(e => (string)e.Attribute(x + "Key")!, e => (string?)e.Attribute("ResourceKey"));
            foreach (string suffix in new[] { "", "PointerOver", "Pressed", "Disabled" })
                foreach (string part in new[] { "Background", "Foreground", "BorderBrush" })
                    if (keys.GetValueOrDefault("SplitButton" + part + suffix) != "AccentButton" + part + suffix)
                        throw new Exception($"Missing {theme} {part} {suffix}");
            if (keys.GetValueOrDefault("SplitButtonForegroundSecondary") != "AccentButtonForeground" ||
                keys.GetValueOrDefault("SplitButtonForegroundSecondaryPressed") != "AccentButtonForegroundPressed")
                throw new Exception($"Missing arrow contrast for {theme}");
            if (keys.GetValueOrDefault("SplitButtonBorderBrushDivider") != "SplitButtonBorderBrushCheckedDivider")
                throw new Exception($"Missing split button divider for {theme}");
        }
    }

    private static void CheckNotices()
    {
        foreach (var (place, code, attached, route) in new[]
        {
            ("paste", "no_text", true, NoticeRoute.Silent), ("paste", "", true, NoticeRoute.Silent),
            ("paste", "too_large", true, NoticeRoute.Float), ("paste", "too_large", false, NoticeRoute.Silent),
            ("login", "changed", true, NoticeRoute.InPlace), ("login", "changed", false, NoticeRoute.Float),
            ("无", "unheard", false, NoticeRoute.Float)
        })
            if (Native.Notice(place, code, attached) != route) throw new Exception($"Wrong place for {place} {code}");
        if (Strings.Notice("paste", "too_large") == Strings.HostError("too_large") ||
            Strings.Notice("undo", "unheard") != Strings.OperationFailed) throw new Exception("Wrong notice text");
    }

    private static void CheckUpdates()
    {
        const string tag = "v1.3.0";
        static JsonObject Answer(object body) => new() { ["status"] = 200, ["text"] = body as string ?? ((JsonNode)body).ToJsonString() };
        static JsonElement Ask(JsonObject question, params JsonObject[] replies)
        {
            question["replies"] = new JsonArray([.. replies]);
            return Native.Update(question);
        }
        static JsonObject Check() => new() { ["ask"] = "check", ["current"] = "1.2.0", ["previews"] = false };
        static JsonObject Details() => new() { ["ask"] = "details", ["tag"] = tag, ["language"] = "en" };
        var first = Ask(Check()).Field("request");
        string project = Native.Update(new() { ["ask"] = "repository" }).Str("url");
        if (!project.StartsWith("https://github.com/")) throw new Exception("Missing repository");
        string page = $"{project}/releases/tag/{tag}";
        var newer = Ask(Check(), Answer(new JsonObject { ["tag_name"] = tag, ["html_url"] = page }));
        if (!first.Str("url").EndsWith("/releases/latest") || !first.Flag("follow") || first.Number("limit") == 0 ||
            newer.Str("state") != "newer" || newer.Str("tag") != tag || newer.Str("page") != page)
            throw new Exception("Update check");
        foreach (string version in new[] { "1.2.0-rc.1", "1.2.0" })
        {
            var remembered = Native.Update(new JsonObject
            {
                ["ask"] = "remembered", ["current"] = version, ["previews"] = (bool?)null, ["tag"] = "", ["at"] = 0, ["now"] = 0
            });
            if (remembered.Flag("previews") != version.Contains('-')) throw new Exception("Previews by default");
        }
        if (Native.Update(new JsonObject { ["ask"] = "nothing" }).ValueKind != JsonValueKind.Undefined)
            throw new Exception("Update question without sense");
        // Longer than the first buffer, and with text outside of ASCII.
        string line = new('…', 900);
        var group = new JsonObject { ["type"] = "fixed", ["items"] = new JsonArray([.. Enumerable.Repeat(line, 20).Select(item => (JsonNode)item)]) };
        var contents = Answer(new JsonObject
        {
            ["assets"] = new JsonArray(new JsonObject { ["name"] = "release-notes.json", ["size"] = 1 })
        });
        var part = new JsonObject { ["summary"] = new JsonArray(line), ["changes"] = new JsonArray(group) };
        var notes = Answer(new JsonObject
        {
            ["version"] = tag[1..],
            ["platforms"] = new JsonObject { ["windows"] = new JsonObject { ["en"] = part } }
        });
        var known = Ask(Details(), contents, notes);
        if (known.Field("package").ValueKind != JsonValueKind.False || known.Field("notes").Field("changes") is not { ValueKind: JsonValueKind.Array } changes ||
            changes[0].Field("items").GetArrayLength() != 20 || changes[0].Field("items")[19].GetString() != line)
            throw new Exception("Long release notes");
        if (Strings.Notice("update", "limited") == Strings.OperationFailed) throw new Exception("Update failure without words");
    }

    private static void CheckDetail()
    {
        static string Detail(string json)
        {
            using var doc = JsonDocument.Parse(json);
            return Strings.Detail(doc.RootElement, 0);
        }
        // A session that nothing is known of yet.
        if (Strings.Detail(default, 0) != "" ||
            Detail("""{"detail":"blocked","message":"Continue?"}""") != "Continue?" ||
            Detail("""{"detail":"working","program":"build","percent":0}""") != "0%" ||
            Detail("""{"detail":"working","program":"build","percent":null}""") != "build" ||
            Detail($$"""{"detail":"output","directory":"{{new string('/', 900)}}"}""").Length != 900)
            throw new Exception("Session detail mismatch");
    }

    private static void CheckRemote()
    {
        var saved = RemoteHost.Read(Parse("""
            {"source":"saved","id":"a","revision":"r1","name":"","group":"","address":"example.invalid","user":"u","port":22,"auth":"password","last":0}
            """)) ?? throw new Exception("Missing saved host");
        if (RemoteHost.Read(Parse("""{"source":"config","id":"a"}""")) != null ||
            RemoteHost.Draft(saved, "", "", "u", "example.invalid", "65535", out var edit) != null ||
            (string)edit["revision"] != "r1" || (int)edit["port"] != 65535 || edit.Count != 8 ||
            RemoteHost.Draft(null, "", "", "u", "::1", "22", out var create) != null || create.Count != 5 ||
            RemoteHost.Draft(null, "", "", " ", "::1", "22", out _) != "user" ||
            RemoteHost.Draft(null, "", "", "u", "u@host", "22", out _) != "address")
            throw new Exception("Host draft mismatch");
        if (!saved.SameEndpoint(saved with { Name = "New", Revision = "r2" }) ||
            saved.SameEndpoint(saved with { Id = "b" }) || saved.SameEndpoint(saved with { User = "v" }) ||
            saved.SameEndpoint(saved with { Address = "other.invalid" }) || saved.SameEndpoint(saved with { Port = 2222 }))
            throw new Exception("Connected host mismatch");
        var changedPort = saved with { Revision = "r2", Port = 2222 };
        var corrected = new Connection(saved);
        corrected.Begin(10);
        if (!corrected.Snapshot(Parse("""{"host":"a","source":"saved","attempt":1,"stage":"disconnected"}""")))
            throw new Exception("Missing disconnected session");
        corrected.Complete(Parse("""{"status":"error","code":"hostRefused"}"""));
        corrected.Edited(changedPort with { Id = "other" });
        if (corrected.EditedHost != null) throw new Exception("Changed the host of a disconnected session");
        corrected.Edited(changedPort);
        if (corrected.EditedHost != changedPort || corrected.Target != saved)
            throw new Exception("Saving replaced a session before reconnecting");
        corrected.Begin(11, corrected.EditedHost);
        if (corrected.EditedHost != null ||
            !corrected.Snapshot(Parse("""{"host":"a","source":"saved","attempt":2,"stage":"connecting"}""")) ||
            corrected.Target != changedPort ||
            corrected.Prompt(Parse("""{"attempt":2,"ask":1,"kind":"password","address":"example.invalid","user":"u","port":22}""")) ||
            !corrected.Prompt(Parse("""{"attempt":2,"ask":2,"kind":"password","address":"example.invalid","user":"u","port":2222}""")))
            throw new Exception("Reconnect accepted credentials for the wrong endpoint");
        corrected.Cancel();
        corrected.Complete(Parse("""{"status":"cancelled"}"""));
        if (!corrected.Snapshot(Parse("""{"host":"a","source":"saved","attempt":1,"stage":"disconnected","rollbackFrom":2}""")) ||
            corrected.Target != saved || corrected.EditedHost != null)
            throw new Exception("A cancelled reconnect must restore the original host");
        var control = new Connection(saved with { Protocol = "mosh" });
        control.Begin(1);
        var ready = Parse("""{"host":"a","source":"saved","attempt":9,"stage":"ready"}""");
        if (!control.Snapshot(ready)) throw new Exception("Missing mosh session");
        control.Complete(Parse("""{"status":"ok"}"""));
        if (control.RequireControl(8) || !control.RequireControl(9) || !control.AcceptsInput)
            throw new Exception("Control login blocked a running terminal");
        control.BeginControl(2);
        var askControl = Parse("""{"command":2,"attempt":9,"ask":3,"kind":"password","address":"example.invalid","user":"u","port":22}""");
        if (control.AcceptsInput || !control.Prompt(askControl) || !control.Snapshot(ready) ||
            control.ActiveQuestion == null || control.Stage != "ready")
            throw new Exception("Lost the control login question");
        control.Cancel();
        control.EndControl(false);
        if (!control.AcceptsInput || !control.ControlRequired || control.Command != 0)
            throw new Exception("Cancelling control login closed the terminal");
        control.BeginControl(4);
        if (control.Prompt(askControl)) throw new Exception("Reused a stale question");
        control.EndControl(true);
        if (!control.AcceptsInput || control.ControlRequired || control.Attempt != 9)
            throw new Exception("Replaced the terminal during control login");
        if (!control.RequireControl(9, challenge: true) || control.ControlRequired ||
            !control.ControlChallenge || !control.AcceptsInput)
            throw new Exception("Offered an unavailable control login");
        var telnet = RemoteHost.Read(Parse("""
            {"source":"saved","id":"a","revision":"r2","protocol":"telnet","auth":"none","address":"::1","port":23,"user":"",
             "telnetCharset":"GB18030","telnetBackspace":"CTRL_H","loginCommand":"show","networkId":"office"}
            """)) ?? throw new Exception("Missing Telnet card");
        if (!telnet.Telnet || telnet.Target != "[::1]" || telnet.Charset != "GB18030" || telnet.Login != "show" ||
            RemoteHost.Draft(telnet, "", "", "old", "::1", "23", out var tn, false, true) != null || (string)tn["user"] != "" ||
            telnet.RouteNetwork != "office" || telnet.HopNetwork(false) != "office" || saved.HopNetwork(false) != "" ||
            telnet.SameEndpoint(telnet with { NetworkId = "" }) ||
            saved.SameEndpoint(saved with { Protocol = "mosh" }) ||
            LoginQuestion.Read(Parse("""{"kind":"password","attempt":1,"ask":1,"user":"","address":"::1","port":23}"""), telnet) != null)
            throw new Exception("Telnet inherited SSH settings");
        var gateway = RemoteHost.Read(Parse("""
            {"source":"saved","id":"a","revision":"r2","address":"example.invalid","user":"u","port":22,
             "auth":"key","keyId":"one","startupCommand":"exec task","jumpHostId":"b","route":"via",
             "networkId":"ignored","jump":{"id":"b","address":"jump.invalid","port":2222,"user":"v","auth":"key","networkId":"hop"}}
            """)) ?? throw new Exception("Missing saved route");
        var unlock = Parse("""
            {"attempt":3,"ask":2,"kind":"passphrase","jump":true,"address":"jump.invalid","port":2222,"user":"v"}
            """);
        if (gateway.RouteNetwork != "hop" || gateway.HopNetwork(true) != "hop" || gateway.HopNetwork(false) != "" || gateway.KeyId != "one" || gateway.Startup != "exec task" || gateway.SameEndpoint(saved) ||
            LoginQuestion.Read(unlock, gateway) is not { Jump: true, Passphrase: true, Target: "v@jump.invalid:2222" } ||
            LoginQuestion.Read(unlock, saved) != null ||
            LoginQuestion.Read(Parse("""
                {"attempt":3,"ask":3,"kind":"password","jump":true,"address":"example.invalid","port":22,"user":"u"}
                """), gateway) != null)
            throw new Exception("A question crossed SSH hops");
        var mux = RemoteHost.Read(Parse("""
            {"source":"saved","id":"a","revision":"r1","name":"Original","address":"example.invalid","user":"u","port":22,"auth":"password","tmux":true}
            """)) ?? throw new Exception("Missing host");
        if (!mux.Tmux || saved.Tmux ||
            RemoteHost.Draft(mux, "", "", "u", "::1", "22", out _) != "unsupported" ||
            RemoteHost.Draft(mux, "", "", "u", "::1", "22", out var keep, true) != null || !(bool)keep["tmux"] ||
            RemoteHost.Draft(mux, "", "", "u", "::1", "22", out var disable, false) != null || (bool)disable["tmux"])
            throw new Exception("Multiplexer setting was lost");
        var management = RemoteCatalog.Read(Parse("""
            {"state":"known","generation":9,"canCreate":true,"landing":0,"defaultName":"work","ownToken":"a",
             "items":[{"token":"a","name":"one","landing":3,"canManage":true},{"token":"b","name":"two","landing":4}]}
            """));
        if (!management.CanCreate || management.DefaultName != "work" || management.Managed(management.OwnToken)?.Name != "one" ||
            management.Managed("b") != null || (management with { Busy = true }).Managed("a") != null ||
            RemoteCatalog.Read(Parse("""{"state":"known","generation":1,"canCreate":true,"items":[]}""")).CanCreate)
            throw new Exception("Missing or stale management permission");
        var managed = new Connection(mux);
        managed.BeginSelection(11, new ManagementLogin(11, 0, true, "work"));
        var question = Parse("""
            {"command":11,"ownerAttempt":0,"attempt":55,"ask":7,"kind":"password","user":"u","address":"example.invalid","port":22}
            """);
        if (managed.ManageEvent(Parse("""{"command":10,"ownerAttempt":0,"attempt":55,"ask":7,"kind":"password","user":"u","address":"example.invalid","port":22}"""), false) ||
            managed.ManageEvent(Parse("""{"command":11,"attempt":55,"ask":7,"kind":"password","user":"u","address":"example.invalid","port":22}"""), false) ||
            managed.ManageEvent(Parse("""{"command":11,"ownerAttempt":0,"attempt":55,"ask":7,"kind":"password","user":"other","address":"example.invalid","port":22}"""), false) ||
            !managed.ManageEvent(question, false) || managed.Question != null || managed.ActiveQuestion?.Attempt != 55 ||
            managed.AcceptsInput || managed.ManageEvent(question, false) ||
            managed.ManageEvent(Parse("""{"command":11,"ownerAttempt":1,"attempt":55,"ask":7}"""), true) ||
            !managed.ManageEvent(question, true) || managed.ManageEvent(question, false))
            throw new Exception("Management login was not isolated");
        var unsaved = Parse("""{"command":11,"ownerAttempt":0,"attempt":55,"jump":false}""");
        if (!managed.TrustNotice(unsaved) ||
            managed.TrustNotice(Parse("""{"command":11,"ownerAttempt":0,"attempt":56}""")))
            throw new Exception("A trust notice crossed management logins");
        managed.Cancel();
        if (managed.TrustNotice(unsaved)) throw new Exception("Cancelled login showed a warning");
        if (managed.ManageEvent(question, false) || managed.ActiveQuestion != null)
            throw new Exception("Cancelled management prompt returned");
        if (RemoteClose.Read(Parse("""{"action":"ask","unknown":true}"""), 1) != null ||
            RemoteClose.Read(Parse("""{"closeToken":"t","action":"end","unknown":false}"""), 1) != null ||
            RemoteClose.Read(Parse("""{"closeToken":"t","action":"ask","unknown":true}"""), 1) is not
                { Token: "t", Attempt: 1, Ask: true, Unknown: true })
            throw new Exception("Invalid disconnect ticket");
        var ticket = new RemoteClose(5, "token", "", false, false);
        var reversible = ticket.Arguments(true);
        if ((ulong)reversible["attempt"] != 5 || (string)reversible["closeToken"] != "token" ||
            !(bool)reversible["requireUndo"] || ticket.Arguments(false).ContainsKey("requireUndo"))
            throw new Exception("Disconnect lost its target or undo requirement");
        var unreadable = new Connection(mux);
        unreadable.Begin(12);
        if (!unreadable.Snapshot(Parse("""
            {"host":"a","source":"saved","tmux":true,"destination":"remote","attempt":4,"stage":"ready",
             "remoteList":{"state":"unreadable","canCreate":true,"landing":0}}
            """)) || unreadable.HasList(4) || !unreadable.CanRefresh(4) || unreadable.CanRefresh(5) ||
            unreadable.Catalog.CanCreate)
            throw new Exception("A failed list must remain refreshable without authorizing any entry");
        var idle = new Connection(mux);
        idle.Begin(13);
        if (!idle.Snapshot(Parse("""
            {"host":"a","source":"saved","tmux":true,"destination":"shell","attempt":5,"stage":"ready",
             "remoteList":{"state":"idle","items":[]}}
            """)) || idle.HasList(5) || !idle.CanRefresh(5) || idle.CanRefresh(4) || idle.Catalog.CanCreate)
            throw new Exception("A shell needs a fresh list before it can offer remote sessions");
        var deferred = new Connection(mux);
        deferred.Defer();
        if (deferred.AcceptsInput || deferred.Reopens(mux) || deferred.Stage != "disconnected")
            throw new Exception("An unopened view cannot stand in for a live picker");
        deferred.Begin(3);
        if (deferred.Deferred || deferred.AcceptsInput || deferred.Stage != "connecting")
            throw new Exception("Selecting a restored host must start a new login");

        var pending = new Connection(mux);
        pending.Begin(9);
        var choice = Parse("""
            {"host":"a","source":"saved","tmux":true,"destination":"pending","attempt":4,"stage":"selecting",
             "remoteList":{"state":"known","generation":6,"shell":true,"items":[{"token":"t","name":"dev","landing":3}]}}
            """);
        if (!pending.Snapshot(choice) || pending.AcceptsInput || !pending.Choosing ||
            !pending.Reopens(mux) || pending.Reopens(mux with { Revision = "r2" }) ||
            !pending.Reopens(mux with { Revision = "r2", Group = "New" }, confirmed: true) ||
            pending.Reopens(mux with { User = "other" }, confirmed: true) ||
            pending.Reopens(mux with { Tmux = false }, confirmed: true) ||
            pending.Catalog.Items.Single().Token != "t" || pending.Catalog.Generation != 6)
            throw new Exception("Unanswered connection accepted input or lost its selection");
        var names = new Dictionary<string, string> { ["b"] = "Other" };
        if (pending.Target.GroupLabel(names) != mux.Label) throw new Exception("Wrong group fallback");
        names[mux.Id] = "Renamed";
        if (pending.Target.GroupLabel(names) != "Renamed" || pending.Target != mux ||
            pending.Reopens(mux with { Name = "Renamed", Revision = "r2" }))
            throw new Exception("A label edit missed the picker or changed its login");
        pending.Complete(Parse("""{"status":"ok"}"""));
        var rejected = Parse("""{"status":"error","code":"stale","notApplied":true}""");
        var originalItem = pending.Catalog.Items.Single() with { CanManage = true };
        if (RejectedName.Read(Parse("""{"status":"error","code":"stale"}"""), 4, null, "release") != null ||
            RejectedName.Read(Parse("""{"status":"error","code":"unknown","notApplied":true}"""), 4, null, "release") != null ||
            RejectedName.Read(rejected, 4, originalItem, "release") is not { Text: "release" } draft ||
            draft.Matches(pending))
            throw new Exception("An uncertain or unauthorized name was offered again");
        if (!pending.Snapshot(Parse("""
            {"host":"a","source":"saved","tmux":true,"destination":"pending","attempt":4,"stage":"selecting",
             "remoteList":{"state":"known","generation":7,"canCreate":true,"landing":4,
              "items":[{"token":"t","name":"dev","landing":3,"canManage":true}]}}
            """)) || !draft.Matches(pending) || (draft with { Attempt = 5 }).Matches(pending) ||
            (draft with { Item = originalItem with { Token = "other" } }).Matches(pending) ||
            RejectedName.Read(rejected, 4, null, "work")?.Matches(pending) != true)
            throw new Exception("A rejected name was associated with a different session");
        pending.BeginSelection(10);
        pending.FinishSelection(Parse("""{"status":"error","code":"stale"}"""));
        if (!pending.Choosing || pending.Command != 0 || pending.AcceptsInput)
            throw new Exception("Stale selection replaced the pending connection");
        pending.BeginSelection(11);
        if (!pending.Snapshot(Parse("""{"host":"a","source":"saved","tmux":true,"attempt":5,"stage":"login"}""")) ||
            pending.Snapshot(choice) || pending.AcceptsInput || pending.Catalog.Items.Length != 0 ||
            !pending.Prompt(Parse("""{"attempt":5,"ask":12,"kind":"password","address":"example.invalid","user":"u","port":22}""")))
            throw new Exception("A new login used the old catalog or rejected its prompt");
        pending.FinishSelection(Parse("""{"status":"error","code":"auth"}"""));
        if (pending.Stage != "disconnected" || pending.Question != null || pending.AcceptsInput)
            throw new Exception("Authentication failure restored an expired choice");
        var regular = new Connection(mux);
        regular.Begin(20);
        if (!regular.Snapshot(choice)) throw new Exception("Missing choice");
        regular.Complete(Parse("""{"status":"ok"}"""));
        regular.BeginSelection(21);
        if (!regular.Snapshot(Parse("""{"host":"a","source":"saved","tmux":true,"attempt":4,"stage":"ready","destination":"shell"}""")))
            throw new Exception("Shell did not keep its connection");
        regular.FinishSelection(Parse("""{"status":"ok"}"""));
        if (!regular.AcceptsInput || regular.Pending || regular.Reopens(mux))
            throw new Exception("Regular shell was treated as unanswered");
        regular.BeginSelection(36, new ManagementLogin(36, regular.Attempt, false, "new"));
        regular.Cancel();
        if (!regular.Cancelling || regular.AcceptsInput || regular.Stage != "ready")
            throw new Exception("Cancellation changed the live connection");
        regular.FinishSelection(Parse("""{"status":"cancelled"}"""));
        if (regular.Cancelling || !regular.AcceptsInput || regular.Attempt != 4)
            throw new Exception("Cancellation left the terminal locked");
        var beforeSwitch = regular.PasteTarget();
        if (!regular.Snapshot(Parse("""{"host":"a","source":"saved","tmux":true,"attempt":4,"stage":"ready","destination":"remote","paneSample":3}""")) ||
            (ulong)beforeSwitch["paneSample"] != 0 || (ulong)regular.PasteTarget()["paneSample"] != 3 ||
            (ulong)regular.PasteTarget()["attempt"] != 4 || !regular.AcceptsInput)
            throw new Exception("Paste target did not follow the observed pane");
        if (!regular.ReuseOnly) throw new Exception("A live shell could be replaced");
        regular.BeginSelection(22);
        if (!regular.Snapshot(Parse("""{"host":"a","source":"saved","tmux":true,"attempt":7,"stage":"login","destination":"remote"}""")) ||
            !regular.Prompt(Parse("""{"attempt":7,"ask":11,"kind":"password","address":"example.invalid","user":"u","port":22}""")))
            throw new Exception("A login racing a disconnect could not present its question");
        if (!regular.TrustNotice(Parse("""{"attempt":7,"jump":false}""")) ||
            regular.TrustNotice(Parse("""{"attempt":4,"jump":false}""")) || regular.TrustNotice(unsaved))
            throw new Exception("A trust notice crossed attempts");
        regular.Cancel();
        regular.FinishSelection(Parse("""{"status":"cancelled"}"""));
        if (regular.Snapshot(choice) ||
            regular.Snapshot(Parse("""{"host":"a","source":"saved","tmux":true,"attempt":4,"rollbackFrom":6,"stage":"disconnected"}""")) ||
            !regular.Snapshot(Parse("""{"host":"a","source":"saved","tmux":true,"attempt":4,"rollbackFrom":7,"stage":"disconnected","destination":"shell"}""")) ||
            regular.Attempt != 4 || regular.Pending || regular.AcceptsInput || regular.ReuseOnly)
            throw new Exception("Cancellation did not restore only its own disconnected predecessor");
        var retry = new Connection(mux);
        retry.Begin(32);
        if (!retry.Snapshot(choice)) throw new Exception("Missing pending connection");
        retry.Complete(Parse("""{"status":"ok"}"""));
        var initial = retry.Catalog;
        if (!retry.Snapshot(Parse("""
            {"host":"a","source":"saved","tmux":true,"destination":"pending","attempt":4,"stage":"selecting",
             "remoteList":{"state":"known","generation":7,"shell":true,"items":[{"token":"t","name":"dev","landing":3}]}}
            """)) || retry.Catalog.Generation != 7 || !ReferenceEquals(retry.Catalog.Items, initial.Items) ||
            !retry.HasList(4) || retry.HasList(5))
            throw new Exception("An unchanged refresh discarded its rows or reused another attempt");
        retry.BeginSelection(33);
        if (!retry.Snapshot(Parse("""{"host":"a","source":"saved","tmux":true,"attempt":8,"stage":"login","destination":"remote"}""")))
            throw new Exception("The candidate did not begin");
        retry.Cancel();
        if (!retry.Snapshot(Parse("""{"host":"a","source":"saved","tmux":true,"attempt":4,"rollbackFrom":8,"stage":"disconnected","destination":"pending"}""")))
            throw new Exception("Rollback before command completion was lost");
        retry.FinishSelection(Parse("""{"status":"cancelled"}"""));
        if (!retry.Reopens(mux) || retry.Attempt != 4 || retry.AcceptsInput || retry.HasList(4))
            throw new Exception("Reopening after cancellation lost the original pending row");
        var ended = RemoteCatalog.Read(Parse("""
            {"state":"known","generation":2,"ended":true,"items":[{"name":"dev","token":"replacement","landing":3,"selected":true}]}
            """));
        if (ended.Items.Single().Selected)
            throw new Exception("A replacement session inherited the Enter shortcut");
        var details = RemoteCatalog.Read(Parse("""
            {"state":"known","generation":3,"items":[
                {"token":"a","name":"a","landing":1,"elsewhere":1,"here":true,"front":true,"ownClientsExcluded":false},
                {"token":"b","name":"b","landing":2,"elsewhere":2,"here":true},
                {"token":"c","name":"c","landing":2,"elsewhere":1,"here":true,"ownClientsExcluded":true},
                {"token":"d","name":"d","landing":3,"windows":2,"elsewhere":2,"here":true,"front":true,"ownClientsExcluded":true},
                {"token":"e","name":"e","landing":4,"windows":2,"elsewhere":0,"ownClientsExcluded":true},
                {"token":"f","name":"f","landing":0,"elsewhere":null},
                {"token":"g","name":"g","landing":0,"windows":2,"elsewhere":2,"ownClientsExcluded":false}
            ]}
            """)).Items.Select(Strings.RemoteDetails);
        string[] expected = Strings.Language == "zh"
            ? ["已有 1 个连接", "已有 2 个连接", "另有 1 个连接", "2 个窗口 · 另有 2 个连接",
                "2 个窗口", "", "2 个窗口 · 已有 2 个连接"]
            : ["1 connection", "2 connections", "1 other connection", "2 windows · 2 other connections",
                "2 windows", "", "2 windows · 2 connections"];
        if (!details.SequenceEqual(expected)) throw new Exception("Remote connection count mismatch");
        if (RemoteCatalog.Read(Parse("""{"state":"known","generation":1}""")).State != "unreadable" ||
            RemoteCatalog.Read(Parse("""{"state":"known","generation":1,"items":[]}""")).State != "known" ||
            !RemoteCatalog.Read(Parse("""{"state":"notInstalled","shell":true}""")).Shell)
            throw new Exception("Unavailable list was treated like an empty list");
        foreach (string port in new[] { "", "0", "-1", "+1", "65536", "2.2" })
            if (RemoteHost.Draft(null, "", "", "u", "::1", port, out _) != "port")
                throw new Exception("Invalid port accepted");

        var file = RemoteHost.Read(Parse("""
            {"source":"config","id":"a","revision":"r1","name":"entry","user":"u","address":"example.invalid","port":22,
             "file":"config","line":2,"mode":"native","route":"frozen","aliases":["other"],"unused":["ForwardAgent"]}
            """)) ?? throw new Exception("Missing configured host");
        if (!file.CanConnect || !file.Config || file.Aliases != "other" || file.Unused != "ForwardAgent" ||
            file.SameEndpoint(saved) || file.SameEndpoint(file with { Route = "changed" }) ||
            (file with { Mode = "local" }).CanConnect || (file with { Mode = "blocked" }).CanConnect ||
            (string)file.Reference()["source"] != "config" || file.Reference().Count != 3 ||
            RemoteHost.Draft(file, "", "", "u", "example.invalid", "22", out _) != "unsupported")
            throw new Exception("Configuration changed identity or permitted a write");
        var incomplete = RemoteHost.Read(Parse("""
            {"source":"config","id":"a","revision":"r2","name":"entry","file":"config","line":2,"route":"partial",
             "mode":"local","reason":"systemConfigUnreadable","reasonFile":"site/route.conf"}
            """)) ?? throw new Exception("Missing local-only host");
        var explanation = Strings.ConfigReason(incomplete.Mode, incomplete.Reason, incomplete.ReasonFile);
        if (incomplete.CanConnect || incomplete.File != "config" || !explanation.Contains("site/route.conf") ||
            explanation.Contains("systemConfigUnreadable"))
            throw new Exception("Unreadable system configuration lost the source or allowed a connection");
        var remote = new Connection(file);
        remote.Begin(1);
        if (remote.Snapshot(Parse("""{"source":"saved","host":"a","attempt":2,"stage":"ready"}""")) ||
            remote.Snapshot(Parse("""{"source":"config","host":"a","attempt":2,"stage":"ready","route":"changed"}""")) ||
            !remote.Snapshot(Parse("""{"source":"config","host":"a","attempt":2,"stage":"ready","route":"frozen"}""")))
            throw new Exception("Configuration session identity mismatch");
        var login = new Connection(saved);
        var password = Parse("""
            {"attempt":5,"ask":9,"kind":"password","address":"example.invalid","port":22,"user":"u"}
            """);
        login.Begin(13);
        var trust = Parse("""
            {"attempt":5,"ask":8,"kind":"trust","address":"example.invalid","port":22,"user":"u","algorithm":"key","fingerprint":"sample"}
            """);
        if (login.Prompt(password) ||
            !login.Snapshot(Parse("""{"source":"saved","host":"a","attempt":5,"stage":"connecting"}""")) ||
            login.AcceptsInput || !login.Prompt(trust) || !login.Question.Trust || !login.Dismiss(5, 8) ||
            login.Prompt(trust) || !login.Prompt(password) || login.Dismiss(4, 9) || login.Dismiss(5, 8))
            throw new Exception("Question mismatch");
        var bytes = new System.Buffers.ArrayBufferWriter<byte>();
        const string sample = " \u03BB\"\\ ";
        login.Question.WritePassword(bytes, 7, sample, false);
        using (var doc = JsonDocument.Parse(bytes.WrittenMemory))
        {
            var command = doc.RootElement;
            if (command.Str("op") != "answer" || command.Number("view") != 7 || command.Flag("save") ||
                command.Number("attempt") != 5 || command.Number("ask") != 9 || command.Str("value") != sample)
                throw new Exception("Answer mismatch");
        }
        bytes.GetSpan(1)[0] = 1;
        LoginQuestion.Wipe(bytes);
        if (bytes.WrittenCount != 0 || bytes.GetSpan().ContainsAnyExcept((byte)0))
            throw new Exception("Password buffer was not fully erased");
        // Refused, the same connection asks once more.
        var again = Parse("""
            {"attempt":5,"ask":10,"kind":"password","again":true,"address":"example.invalid","port":22,"user":"u"}
            """);
        var first = login.Question;
        login.Answered(first, true);
        if (first.Again || login.SavesAgain(first) || !login.Dismiss(5, 9) || !login.Prompt(again) ||
            !login.Question.Again || !login.SavesAgain(login.Question))
            throw new Exception("Missing second password question");
        // The choice was made for this hop, attempt and command, and can be undone.
        if (login.SavesAgain(login.Question with { Jump = true }) || login.SavesAgain(login.Question with { Attempt = 6 }) ||
            login.SavesAgain(login.Question with { Command = 3 })) throw new Exception("Another password would be saved");
        login.Answered(login.Question, false);
        if (login.SavesAgain(login.Question)) throw new Exception("An unwanted password would be saved");
        login.Answered(login.Question, true);
        if (!login.SaveNotice(Parse("""{"attempt":5,"jump":false}""")) || login.SaveNotice(Parse("""{"attempt":4}""")) ||
            !login.SaveNotice(Parse("""{"attempt":9,"ownerAttempt":5,"command":3}""")) ||
            login.SaveNotice(Parse("""{"attempt":5,"ownerAttempt":4}"""))) throw new Exception("Notice of another login");
        login.Question.WritePassword(bytes, 7, sample, true);
        using (var doc = JsonDocument.Parse(bytes.WrittenMemory))
            if (!doc.RootElement.Flag("save") || doc.RootElement.Number("ask") != 10)
                throw new Exception("The password would not be saved");
        login.Cancel();
        if (login.Question != null || login.Prompt(password)) throw new Exception("Cancelled prompt returned");
        login.Complete(Parse("""{"status":"cancelled"}"""));
        login.Begin(14);
        if (login.Prompt(password) || login.AcceptsInput ||
            !login.Snapshot(Parse("""{"source":"saved","host":"a","attempt":6,"stage":"asking"}""")) ||
            login.AcceptsInput ||
            !login.Snapshot(Parse("""{"source":"saved","host":"a","attempt":6,"stage":"asking","question":17}""")) ||
            !login.AcceptsInput || login.Prompt(password)) throw new Exception("Server question mismatch");
        var firstPaste = login.PasteTarget();
        if (!login.Snapshot(Parse("""{"source":"saved","host":"a","attempt":6,"stage":"asking","question":18}""")) ||
            (ulong)firstPaste["question"] != 17 || (ulong)login.PasteTarget()["question"] != 18 ||
            (ulong)firstPaste["attempt"] != 6 || !login.Snapshot(Parse("""{"source":"saved","host":"a","attempt":6,"stage":"opening"}""")) ||
            login.AcceptsInput)
            throw new Exception("Input carried across connection attempts");
    }

    private static JsonElement Parse(string json)
    {
        using var doc = JsonDocument.Parse(json);
        return doc.RootElement.Clone();
    }

    private static void CheckConfiguredJump()
    {
        void Check(string? actual, string? expected, string what)
        {
            if (actual != expected) throw new Exception($"{what}: {actual ?? "null"}");
        }
        static string Trust(string user, string address, int port) => LoginQuestion.Read(Parse($$"""
            {"attempt":3,"ask":1,"kind":"trust","jump":true,"address":"{{address}}","port":{{port}},"user":"{{user}}",
             "algorithm":"key","fingerprint":"sample"}
            """), Over)?.Target ?? "";
        Check(Over.Jump?.Name, "gate", "Name of a configured jump host");
        Check(Over.Destination(true), "v@jump.invalid:2222", "Address of a configured jump host");
        Check(Trust("v", "jump.invalid", 2222), "v@jump.invalid:2222", "Question about a configured jump host");
        Check(Trust("u", "example.invalid", 22), "", "Question that takes the destination for the jump host");
        bool zh = Strings.Language == "zh";
        Check(Strings.ConfigReason("local", "JumpChain", ""), zh
            ? "仅支持一台跳板机  ·  此配置需要在本机终端使用 ssh 连接。"
            : "Only one jump host is supported  ·  Use ssh in a local terminal for this configuration.", "Two jump hosts");
        Check(Strings.ConfigReason("local", "ProxyCommand", "", "gate"), zh
            ? "跳板机 gate：ProxyCommand  ·  此配置需要在本机终端使用 ssh 连接。"
            : "Jump host gate: ProxyCommand  ·  Use ssh in a local terminal for this configuration.", "Setting of a jump host");
    }

    private static RemoteHost Over => RemoteHost.Read(Parse("""
        {"source":"config","id":"a","revision":"r1","name":"entry","user":"u","address":"example.invalid","port":22,
         "file":"config","line":2,"mode":"native","route":"frozen","jumpHostId":"a-jump",
         "jump":{"id":"a-jump","name":"gate","address":"jump.invalid","port":2222,"user":"v"}}
        """)) ?? throw new Exception("Missing configured host with a jump host");

    // The words come from the shared layer, which has its own tests. This is the way there and back.
    private static void CheckCloseNote()
    {
        string many = string.Concat(Enumerable.Repeat("box", 300));
        foreach (string name in new[] { "box", many })
        {
            var host = new JsonObject { ["name"] = name, ["stage"] = "ready", ["destination"] = "", ["moshWait"] = "" };
            string note = Strings.CloseNote(new() { ["local"] = null, ["hosts"] = new JsonArray(host) });
            if (note.Split('\n') is not [_, var last] || !last.Contains(name)) throw new Exception($"Said “{note}”");
        }
        if (Strings.CloseNote(new() { ["hosts"] = new JsonArray() }) != "") throw new Exception("Asked about nothing");
    }

    // The entries of the shortcut table, and nothing else, may be taken from a focused terminal.
    private static void CheckTerminalKeys()
    {
        var taken = new HashSet<(uint Mods, uint Key)>
        {
            (0, 93), // Menu key
            (8, 9), (12, 9), (12, 'J'), (12, 'T'), (12, 'W'), (12, 'H'), (12, 'B'), (12, 'F'),
            (8, 117), (8, 188), (8, 187), (12, 187), (8, 107), (12, 107), (8, 189), (8, 109), (8, '0'), (8, 96)
        };
        for (uint n = '1'; n <= '9'; n++) { taken.Add((12, n)); taken.Add((24, n)); }
        for (uint key = 1; key < 255; key++)
            for (uint mods = 0; mods <= 28; mods += 4)
            {
                if (WindowShortcuts.For(key, mods, true, false) != WindowKey.None != taken.Contains((mods, key)))
                    throw new Exception($"Key {key} with modifiers {mods} went to the wrong side");
                if (WindowShortcuts.For(key, mods, true, true) != WindowKey.None != (taken.Contains((mods, key)) || (mods, key) == (0, 27)))
                    throw new Exception($"Key {key} with modifiers {mods} went to the wrong side during a search");
            }
        if (WindowShortcuts.For(117, 0, false, false) != WindowKey.ChangeFocus)
            throw new Exception("F6 did not move focus between window controls");
    }

    private static void CheckPaneKeyboard()
    {
        var left = new PaneKeyboard();
        var right = new PaneKeyboard();
        left.ClaimPaste(13);
        if (right.ConsumePaste(13, false, false) || !left.ConsumePaste(13, true, true) ||
            !left.ConsumePaste(13, false, false) || left.ConsumePaste(13, false, false))
            throw new Exception("Paste confirmation crossed panels or consumed a fresh key");

        if (!left.AcceptRemote(65, true, false) || right.AcceptRemote(65, false, false) ||
            !right.AcceptRemote(66, true, false)) throw new Exception("Key ownership crossed panels");
        left.Character('\ud83d');
        right.Character('\ud83d');
        left.Leave(remote: true);
        if (left.AcceptRemote(65, true, true) || left.AcceptRemote(65, false, false) ||
            !right.AcceptRemote(66, false, false) || right.Character('\ude00') != "\U0001f600")
            throw new Exception("Leaving a panel kept stale keys or lost its neighbor's text");
        if (left.Character('a') != "") throw new Exception("A stale character crossed a prompt");
        left.BeginText();
        if (left.Character('\ude00') != "" || left.Character('b') != "b")
            throw new Exception("A partial character survived focus loss or the first new key was lost");
    }

    private static void CheckDefaultHosts()
    {
        void Check(bool actual, bool expected, string what) { if (actual != expected) throw new Exception(what); }
        RemoteHost Host(string id, string source = "saved", string aliases = "") =>
            new(id, "", id, "", "10.0.0.1", 22, "dev", 0) { Source = source, Aliases = aliases };
        List<RemoteHost> saved = [Host("web")], entries = [Host("forge", "config")];
        var host = new OpenChoice("saved", "web");
        Check(host.Gone(saved, entries), false, "Listed default host");
        Check(host.Gone(null, entries), false, "Unread host list");
        Check(host.Gone([], entries), true, "Deleted default host");
        Check(host.Gone([], null), true, "Deleted default host beside an unreadable configuration");
        var alias = new OpenChoice("config", "forge");
        Check(alias.Gone(saved, entries), false, "Listed default alias");
        Check(alias.Gone(saved, null), false, "Unreadable configuration");
        Check(alias.Gone(saved, []), true, "Default alias that left the configuration");
        // The saved host with the same destination is listed instead of the entry.
        Check(alias.Gone([Host("web", aliases: "build, forge")], []), false, "Represented default alias");
        // Another name of an entry, for example after its names changed places.
        Check(alias.Gone([], [Host("build", "config", "forge, ci")]), false, "Default alias that is not the first name");
        Check(OpenChoice.Shell("cmd").Gone([], []), false, "Local default");
        string text = Strings.DefaultGone(host, "web-01", "PowerShell");
        if (!text.Contains(" web-01 ") || !text.Contains("PowerShell")) throw new Exception(text);
        if (Strings.DefaultGone(host, "", "PowerShell").Contains("  ")) throw new Exception("Unnamed default host");
        if (Strings.DefaultGone(alias, "web-01", "PowerShell") is var other && (!other.Contains(" forge ") || other.Contains("web-01")))
            throw new Exception(other);
    }

    private static void CheckNetworkWait()
    {
        var target = new RemoteHost("web", "", "web", "", "", 0, "", 0);
        var needed = JsonDocument.Parse("""{"status":"error","code":"NOT_INITIALIZED"}""").RootElement;
        var login = new Connection(target with { Lookup = new("saved", "web") });
        login.Begin(1);
        if (!login.AwaitNetwork(needed) || login is not { AwaitingNetwork: true, Stage: "connecting", Error: "", Command: 0 })
            throw new Exception("A default host failed while its network was starting");
        login.Begin(2);
        if (login.AwaitingNetwork || login.AwaitNetwork(JsonDocument.Parse("""{"status":"error","code":"missing"}""").RootElement))
            throw new Exception("Another failure waited for the network");
        login.Complete(needed);
        if (login is not { AwaitingNetwork: false, Stage: "disconnected", Error: "NOT_INITIALIZED" })
            throw new Exception("A network that did not start left the row connecting");
        // The network of a host that is not looked up is known, and started, before it connects.
        login = new Connection(target);
        login.Begin(1);
        if (login.AwaitNetwork(needed)) throw new Exception("A listed host waited for its network");
    }

    private static void CheckRestoredRoute()
    {
        var login = new Connection(new RemoteHost("web", "", "web", "", "", 0, "", 0));
        static JsonElement End(string reason) => Parse($$"""
            {"source":"saved","host":"web","attempt":4,"phase":"ended","stage":"disconnected","reason":"{{reason}}"}
            """);
        if (!login.Snapshot(End("")) || !login.Snapshot(End("conflict")) || login.Error != "conflict" ||
            !login.Snapshot(End("")) || login.Error.Length != 0 || login.Stage != "disconnected")
            throw new Exception("A restored route kept the conflict instead of offering reconnect");
    }

    private static void CheckUntried()
    {
        var login = new Connection(new RemoteHost("web", "", "web", "", "", 0, "", 0));
        static JsonElement Told(ulong attempt, string reason) => Parse($$"""
            {"source":"saved","host":"web","attempt":{{attempt}},"phase":"failed","stage":"disconnected","reason":"{{reason}}"}
            """);
        static JsonElement Failed(string code) => Parse($$"""{"status":"error","code":"{{code}}"}""");
        login.Begin(1);
        bool told = login.Snapshot(Told(4, "changed"));
        login.Complete(Failed("changed"));
        if (!told || login is not { Attempt: 4, Stage: "disconnected", Error: "changed" }) throw new Exception("A failed attempt was not told");
        if (!login.Snapshot(Told(4, "clearedPin")) || login.Error != "clearedPin")
            throw new Exception("The snapshot did not report the cleared comparison");
        login.Begin(2);
        if (login.Snapshot(Told(4, "changed"))) throw new Exception("The attempt before was told as the next one");
        login.Complete(Failed("missing"));
        if (!login.Snapshot(Told(4, "missing")) || login is not { Attempt: 4, Stage: "disconnected", Error: "missing" })
            throw new Exception("A connection that was not tried again kept what was found out before");
        // The answer can overtake what is told of the attempt.
        login.Begin(3);
        login.Complete(Failed("changed"));
        if (!login.Snapshot(Told(5, "changed")) || login.Attempt != 5 || login.Snapshot(Told(4, "missing")))
            throw new Exception("An attempt that was told late was lost");
        login.Begin(4);
        login.Complete(Parse("""{"status":"cancelled"}"""));
        if (login.Snapshot(Told(5, "changed")) || login.Error != "cancelled") throw new Exception("Giving up was not told");
    }

    private static void CheckTitleEdits()
    {
        // The worker puts the remote session in front of whatever is saved here.
        static JsonElement Row(string own, string automatic) =>
            JsonDocument.Parse($$"""{"title":"tools · {{(own == "" ? automatic : own)}} (2)","automaticTitle":"{{automatic}}","userTitle":"{{own}}","remoteName":"tools"}""").RootElement;
        void Check(string? actual, string? expected, string what) { if (actual != expected) throw new Exception($"{what}: {actual ?? "null"}"); }
        var first = TitleEdit.Of(Row("", "Index tests"));
        Check(first.Text, "Index tests", "Title without the remote session and the copy number");
        Check(first.Save("Index tests"), null, "Unchanged automatic title");
        Check(first.Save(" Debug "), "Debug", "First edit");
        var second = TitleEdit.Of(Row("Debug", "Index tests"));
        Check(second.Text, "Debug", "Own title without the remote session");
        Check(second.Save("Debug"), null, "Unchanged own title");
        Check(second.Save("Debug 2"), "Debug 2", "Second edit");
        Check(second.Save(" "), "", "Blank title");
        Check(TitleEdit.Of(Row("", "")).Text, "", "Remote session without a title");
    }

    private static void CheckImportChoices()
    {
        static string Row(int id, string name, string status, string more = "") =>
            $"{{\"id\":{id},\"name\":\"{name}\",\"address\":\"10.0.0.{id}\",\"port\":22,\"user\":\"dev\",\"status\":\"{status}\"{more}}}";
        static JsonElement List(string revision, string rows, string hidden = "") => JsonDocument.Parse(
            $"{{\"revision\":\"{revision}\",\"groups\":[{{\"name\":\"config\",\"rows\":[{rows}]}}],\"codeHosts\":[{hidden}]}}").RootElement;
        const string add = ",\"checked\":true,\"actions\":[\"add\"]", either = ",\"actions\":[\"add\",\"update\"]";
        var rows = string.Join(',', Row(0, "gate", "new", add), Row(1, "app", "new", add + ",\"brings\":0"),
            Row(2, "nas", "sameName", either), Row(3, "inner", "new", ",\"actions\":[\"add\"],\"waitsFor\":2"), Row(4, "done", "imported"));
        var list = List("a", rows, Row(5, "code", "new", add));
        var choices = new ImportChoices(list);
        string Taken() => string.Join(' ', choices.Taken.Select(r => $"{r.Name}:{choices.Action(r)}"));
        void Check(string expected) { if (Taken() != expected) throw new Exception($"Import choices {Taken()}, not {expected}"); }
        Check("gate:add app:add");
        // The jump host stays as long as a host needs it.
        choices.Set(choices.Row(0), false);
        if (!choices.Held(choices.Row(0))) throw new Exception("Jump host left out");
        Check("gate:add app:add");
        choices.Set(choices.Row(1), false);
        Check("");
        if (choices.State(choices.Groups[0]) != false) throw new Exception("Group state");
        // The user decides about a jump host with a known name before the host behind it can be chosen.
        choices.Set(choices.Row(3), true);
        if (choices.Open(choices.Row(3))) throw new Exception("Undecided jump host");
        Check("");
        choices.Pick(choices.Row(2), "update");
        Check("nas:update inner:add");
        if (choices.State(choices.Groups[0]) != null) throw new Exception("Mixed group state");
        // A new list keeps the choices for rows that say the same.
        choices = choices.On(List("b", string.Join(',', Row(0, "gate", "imported"), Row(1, "app", "new", add),
            Row(2, "extra", "new", add), Row(3, "nas", "sameName", either), Row(4, "inner", "new", ",\"actions\":[\"add\"],\"waitsFor\":3"))));
        Check("extra:add nas:update inner:add");
        if (choices.Request().ToJsonString() != "[{\"row\":2,\"action\":\"add\"},{\"row\":3,\"action\":\"update\"},{\"row\":4,\"action\":\"add\"}]")
            throw new Exception("Import request " + choices.Request().ToJsonString());
        choices = new ImportChoices(list, "app");
        Check("gate:add app:add");
        choices = new ImportChoices(list, "done");
        Check("");
        // A hidden host is only listed when it was asked for.
        choices = new ImportChoices(list, "code");
        Check("code:add");
        Expect(choices.Groups.Length, 2);
        // It is still the one that was asked for in a list that was made anew.
        choices = choices.On(List("b", string.Join(',', rows, Row(6, "other", "new", add)), Row(5, "code", "new", add)));
        Check("code:add");
        choices = choices.On(List("c", rows, Row(5, "code", "new", add + ",\"digest\":\"moved\"")));
        Check("code:add");

        // A host that would become another one takes over no choice.
        const string change = "\"changes\":[{\"field\":\"address\",\"from\":\"10.0.0.9\",\"to\":\"10.0.0.2\"}]";
        foreach (string other in new[] { "\"digest\":\"two\"," + change, "\"digest\":\"one\"",
            "\"digest\":\"one\",\"via\":[\"gate\"]," + change, "\"digest\":\"one\",\"savedName\":\"NAS\"," + change })
        {
            string Nas(string more) => string.Join(',', Row(0, "app", "new", add), Row(2, "nas", "sameName", $"{either},{more}"));
            choices = new ImportChoices(List("a", Nas("\"digest\":\"one\"," + change)));
            choices.Pick(choices.Row(2), "update");
            choices.Set(choices.Row(0), false);
            choices = choices.On(List("b", Nas("\"digest\":\"one\"," + change)));
            Check("nas:update");
            choices = choices.On(List("c", Nas(other)));
            Check("");
            choices.Set(choices.Row(2), true);
            Check("nas:add");
        }
    }

    // Only a private key that the page names beside a ticked box may be read without another click.
    private static void CheckImportKeys()
    {
        static JsonElement List(string keys) => JsonDocument.Parse($$"""
            {"revision":"a","codeHosts":[],"groups":[{"name":"config","rows":[
              {"id":0,"name":"one","status":"new","checked":true,"actions":["add"]},
              {"id":1,"name":"two","status":"changedBoth","actions":["update","add"]}]}],"keys":[{{keys}}]}
            """).RootElement;
        const string one = """{"name":"k","path":"C:\\k","rows":[0]}""", none = """{"name":"gone","path":null,"rows":[0]}""";
        var choices = new ImportChoices(List(one + "," + none));
        string Reads() => string.Join(' ', choices.KeysToRead);
        void Check(string shown, string read)
        {
            string names = string.Join(' ', choices.Keys.Select(k => k.Name));
            if (names != shown || Reads() != read) throw new Exception($"Import shows the keys [{names}] and reads [{Reads()}]");
        }
        Check("k", "");
        choices.WithKeys = true;
        Check("k", @"C:\k");
        // Saved as a new host this one needs a key that the page does not name.
        choices.Pick(choices.Row(1), "add");
        Check("k", @"C:\k");
        // A box that went away comes back empty.
        choices.Set(choices.Row(0), false);
        Check("", "");
        choices.Set(choices.Row(0), true);
        Check("k", "");
        choices.WithKeys = true;
        choices = choices.On(List(one));
        Check("k", @"C:\k");
        choices = choices.On(List(one.Replace("C:", "D:")));
        Check("k", "");

        // A command and forwarded ports are only saved with a new host, or with a jump host that comes along.
        choices = new ImportChoices(JsonDocument.Parse("""
            {"revision":"a","codeHosts":[],"groups":[{"name":"config","rows":[
              {"id":0,"name":"web","status":"changedBoth","actions":["update","add"],"extras":[
                {"jump":"","startupCommand":"tmux \u202Enew","forwardPorts":[8080,5432]},
                {"jump":"gate1","startupCommand":"reboot","forwardPorts":[]}]},
              {"id":1,"name":"plain","status":"new","checked":true,"actions":["add"],"extras":[]}]}]}
            """).RootElement);
        string Shown(uint id) => string.Join(" | ", choices.Extras(choices.Row(id)));
        bool chinese = Strings.Language == "zh";
        string gate = chinese ? "跳板机 gate1 的启动命令：reboot" : "Startup command of jump host gate1: reboot";
        Says(0, gate, "Commands of an update");
        choices.Pick(choices.Row(0), "add");
        // What would change how the rest reads is written out.
        Says(0, (chinese ? "启动命令：tmux \\u202Enew | 转发端口：8080, 5432 | " : "Startup command: tmux \\u202Enew | Forward ports: 8080, 5432 | ") + gate, "Commands of a new host");
        Says(1, "", "Commands of a plain host");
        void Says(uint id, string expected, string what) { if (Shown(id) != expected) throw new Exception($"{what}: {Shown(id)}"); }

        // The reasons of the kernel that are no settings are put into words.
        foreach (string reason in new[] { "Unknown", "Encoding" })
        {
            choices = new ImportChoices(JsonDocument.Parse($$$"""
                {"groups":[{"rows":[
                {"id":0,"name":"a","status":"unsupported","problem":{"reason":"line","name":"{{{reason}}}","file":"config","line":3}}
                ]}]}
                """).RootElement);
            if (choices.Note(choices.Row(0)) is var text && (text.Contains(reason) || !text.Contains("config"))) throw new Exception(text);
        }
        if (Strings.Language != "zh" && (Strings.ImportKeys(["a"]).Contains("keys") || !Strings.ImportKeys(["a", "b"]).Contains("keys")))
            throw new Exception(Strings.ImportKeys(["a"]));
    }

    private static void CheckSettingsKeys()
    {
        var keys = new WindowShortcuts();
        foreach (var (vk, mods) in new (uint, uint)[] { (37, 16), (117, 0), (117, 8), (166, 0), (87, 8), (87, 12) })
            if (!WindowShortcuts.SettingsBack(vk, mods)) throw new Exception("Missing settings back key");
        if (WindowShortcuts.SettingsBack(37, 0) || WindowShortcuts.SettingsBack(87, 24) ||
            WindowShortcuts.SettingsBack(115, 16) || WindowShortcuts.SettingsBack(9, 8))
            throw new Exception("Settings intercepted navigation or window close");

        // After returning to a session, the modifier can be released before the key.
        foreach (uint vk in new uint[] { 27, 37, 87 })
        {
            keys.Claim(vk);
            if (!keys.ConsumeRemainder(vk, true, true) || !keys.ConsumeRemainder(vk, false, true) ||
                keys.ConsumeRemainder(vk, true, false))
                throw new Exception("Back key crossed the page boundary");
        }
        keys.Claim(9);
        if (keys.ConsumeRemainder(9, true, true)) throw new Exception("Held session switch stopped repeating");
    }

    private static void CheckBackups()
    {
        if (BackupCommand.LongEnough("123456🧭") || !BackupCommand.LongEnough("1234567🧭"))
            throw new Exception("Backup password length counted UTF-16 units");
        var fields = new JsonObject { ["username"] = "test" };
        using (var command = new BackupCommand("configure", fields, " server ", " 🔐 password "))
        {
            using var doc = JsonDocument.Parse(command.Bytes.ToArray());
            if (doc.RootElement.Str("password") != " server " || doc.RootElement.Str("passphrase") != " 🔐 password " ||
                fields.ContainsKey("password") || fields.ContainsKey("passphrase")) throw new Exception("Credential encoding");
        }
        using (var reuse = new BackupCommand("export", null, null, null))
        {
            using var doc = JsonDocument.Parse(reuse.Bytes.ToArray());
            if (doc.RootElement.TryGetProperty("passphrase", out _)) throw new Exception("Expected saved password");
        }
        foreach (int length in new[] { 0, 12, 32768, 32769 })
        {
            using var time = new CancellationTokenSource();
            using var source = new MemoryStream(Enumerable.Repeat((byte)42, length).ToArray());
            using var reply = new BackupResponse();
            bool fits = reply.Read(source, 32768, time, TimeSpan.FromSeconds(5)).GetAwaiter().GetResult();
            if (fits != (length <= 32768)) throw new Exception("Backup response size");
            byte[] buffer = reply.Bytes;
            if (fits)
            {
                reply.Complete(200, "\"tag\"", null);
                using var doc = JsonDocument.Parse(reply.Metadata.WrittenMemory);
                if (doc.RootElement.Str("etag") != "\"tag\"" || reply.Length != length)
                    throw new Exception("Backup response metadata");
            }
            else
            {
                reply.Fail("TooLarge");
                if (reply.Length != 0) throw new Exception("Partial response");
            }
            reply.Dispose();
            if (buffer.Any(b => b != 0)) throw new Exception("Retained backup response");
        }
    }

    private static void CheckFileListing()
    {
        using var source = typeof(Program).Assembly.GetManifestResourceStream("listing.json")!;
        using var fixture = JsonDocument.Parse(source);
        var expected = fixture.RootElement.Field("expected");
        var list = new FileListing();
        foreach (var item in fixture.RootElement.Field("events").EnumerateArray())
        {
            list.Apply(item);
            if (item.Number("revision") == 11 && item.Str("kind") != "end" && list.Revision != 10)
                throw new Exception("A refreshing list accepted a future revision");
        }
        if (list.Revision != expected.Number("revision") ||
            !list.Rows.Select(r => r.Key).SequenceEqual(expected.Field("keys").EnumerateArray().Select(Native.FileName)) ||
            !list.Selection.Select(r => r.Key).SequenceEqual(expected.Field("selected").EnumerateArray().Select(Native.FileName)) ||
            !list.Items[expected.Str("folder")].Data.Directory ||
            list.Items[expected.Str("sizeKey")].Data.Size != expected.Str("sizeLabel"))
            throw new Exception("File listing differs from the shared event stream");
        list.SelectAll(true);
        list.Select(expected.Str("folder"), false);
        Expect(list.SelectedCount, list.Rows.Count - 1);

        // Insert ahead of a selected key before its command finishes. The
        // control gets a fresh source, then the echo arrives before the reply.
        var loading = new FileListing();
        loading.Apply(Parse("""{"kind":"rows","revision":1,"block":{"insert":[[0,{"name":"log","key":"log"}]]}}"""));
        loading.Select("log", true);
        long request = loading.BeginSelection();
        var insert = loading.Apply(Parse("""{"kind":"rows","revision":1,"block":{"insert":[[0,{"name":"bin","key":"bin"}]]}}"""));
        int highlighted = loading.ReplaySelection(insert) ? loading.Selection.Single().Position : -1;
        Expect(highlighted, 1);
        var echo = loading.Apply(Parse("""{"kind":"rows","revision":1,"block":{"keys":["log"],"selected":true}}"""));
        if (loading.ReplaySelection(echo) || !loading.FinishSelection(request, out var replay) || !replay ||
            !loading.Selected(loading.Rows[highlighted].Key))
            throw new Exception("A listing update dropped the pending selection");
    }

    private static void CheckPaneLayout()
    {
        var map = new TabList();
        map.Receive(Parse("""
            {"revision":6,"tabs":[{"root":{"split":{"axis":"row","parts":[
                {"weight":2251799813685248,"node":{"pane":1}},
                {"weight":2251799813685248,"node":{"pane":2}}]}},"zoom":1}]}
            """));
        var tab = map.Get(1)!;
        foreach (double scale in new[] { 1.0, 1.25, 1.5, 1.75 })
        {
            // The preview and the native terminal must agree about both
            // cell rounding and the amount of space left by the caption.
            uint dpi = (uint)(96 * scale);
            Expect(Native.moke_measure(dpi, 40, 1, 21, out var compact));
            Expect(Native.moke_measure(dpi, 80, 1, 21, out var full));
            double room = 340 + compact.Width / scale;
            if (WindowLayout.FilePane(room + 0.01, 340, scale, compact.Width) != (340.0, false) ||
                WindowLayout.FilePane(room - 1 / scale, 340, scale, compact.Width) != (340.0, true) ||
                WindowLayout.FilePane(440, 560, scale, compact.Width) != (408.0, true) ||
                WindowLayout.SidebarLimit(room, scale, full.Width) >= 200)
                throw new Exception("File pane width or overlay threshold changed");
            int width = (int)(725 * scale), height = (int)(533 * scale);
            var zoom = new PaneLayout(tab, width, height, scale, 21);
            Expect(zoom.Slots.Count, 1);
            var layout = new PaneLayout(tab, width, height, scale, 21, covered: true);
            var left = layout.Slots[1];
            var right = layout.Slots[2];
            var line = layout.Lines.Single();
            if (!line.Vertical || layout.Separate || left.Right != line.Rect.Left ||
                right.Left != line.Rect.Right || right.Right != width || left.Top + layout.Strip != 0)
                throw new Exception("The divider must share both physical edges");
            var (columns, rows) = layout.GridSize(left);
            Expect(Native.moke_measure((uint)(96 * scale), (uint)columns, (uint)rows, 21, out var size));
            if (left.Width - size.Width < 0 || left.Width - size.Width >= layout.CellWidth ||
                height - size.Height < 0 || height - size.Height >= layout.CellHeight)
                throw new Exception("Resize preview differs from the terminal grid");
            var narrow = new PaneLayout(tab, (int)(490 * scale), height, scale, 21, covered: true);
            if (!narrow.Separate || narrow.Slots[1].Top != 0 ||
                narrow.Place(new() { ["ask"] = "place", ["view"] = 3, ["drag"] = "tab",
                    ["source"] = new JsonObject { ["root"] = new JsonObject { ["pane"] = 3 } },
                    ["target"] = 1, ["zone"] = "right" }) != null)
                throw new Exception("Insufficient space for a third pane");
        }
        map.Receive(Parse("""{"revision":6,"undo":{"kind":"resize"},"tabs":[]}"""));
        map.Receive(Parse("""{"revision":5,"undo":null,"tabs":[]}"""));
        if (!map.CanUndo || map.Get(1) != tab) throw new Exception("A late snapshot changed the tab");
    }

    public static void Main(string[] args)
    {
        CheckBackups();
        foreach (var path in new[] { @"C:\", @"\\server\share\", "x\ud800y", "\udc00", "a🧭" })
        {
            using var key = JsonDocument.Parse(Native.FileKey(path).ToJsonString());
            if (Native.FileName(key.RootElement) != path) throw new Exception("File key changed");
            var bytes = System.Runtime.InteropServices.MemoryMarshal.AsBytes(path.AsSpan());
            if (Native.FilePath(bytes) != path) throw new Exception("Copy path changed");
        }
        using (var edit = JsonDocument.Parse("""{"text":"报🧭.txt","selectionEnd":7}"""))
            Expect(Native.FileSelectionEnd(edit.RootElement), 3);
        foreach (string path in new[] { @"C:\", @"\\server\share", @"\\wsl$\D\home", @"\\?\C:\src", @"\\?\UNC\server\share" })
            if (!FolderPath.Accepts(path)) throw new Exception($"Folder rejected: {path}");
        foreach (string path in new[] { "", "relative", @"\\.\device", @"\\?\GLOBALROOT\Device", "//?/globalroot/path", @"\??\C:\", @"\??\GLOBALROOT\Device", "D:\\a\0b" })
            if (FolderPath.Accepts(path)) throw new Exception($"Invalid folder: {path}");

        foreach (var (last, settings, hosts, editing, close) in new[] {
            (true, false, true, false, false), (true, false, false, true, false),
            (true, false, false, false, true), (true, true, false, false, false),
            (false, false, false, false, false)
        })
            if (WindowLayout.CloseOnExit(last, settings, hosts, editing) != close)
                throw new Exception("Unexpected window close on session exit");
        CheckImportKeys();
        CheckTerminalKeys();
        CheckPaneKeyboard();
        CheckPaneLayout();
        CheckFileListing();
        CheckConfiguredJump();
        CheckCloseNote();
        // The last session of this computer gives way to the one above it, and a folded host to one in sight.
        (ulong, string, bool)[] list = [(1, "", false), (2, "", false), (3, "a", true), (4, "b", false)];
        foreach (var (gone, next) in new (ulong, ulong)[] { (1, 2), (2, 1), (3, 4), (4, 2) })
            if (Native.Neighbor(list, gone) is var found && found != next)
                throw new Exception($"Session {found} instead of {next} after {gone}");
        if (Native.Neighbor([(1, "", false)], 1) != 0) throw new Exception("A session after the only one");
        CheckSettingsKeys();
        Expect(WindowLayout.CaptionPixels(0, 1.25), 40);
        Expect(WindowLayout.CaptionPixels(49, 1.5), 49);
        Expect(WindowLayout.SidebarLimit(917, 1, 668), 248);
        Expect(WindowLayout.SidebarLimit(916, 1, 668), 247);
        var add = WindowLayout.Hit(52, 2, 28, 28, 1.125);
        var drop = WindowLayout.Hit(80, 2, 28, 28, 1.125);
        Expect(add.X + add.Width, drop.X);
        Expect(add.Y + add.Height, 34);
        CheckTerminalRoom();
        CheckAddHost();
        CheckWindowPlacement();
        CheckDetail();
        CheckRemote();
        CheckDefaultHosts();
        CheckTitleEdits();
        CheckNetworkWait();
        CheckUntried();
        CheckRestoredRoute();
        CheckImportChoices();
        Expect(sizeof(Native.Size), 24);
        Expect(sizeof(Native.Pointer), 28);
        Expect(sizeof(Native.Key), 16);
        Expect(sizeof(KeyMessage), 48);
        Expect(sizeof(MinMaxInfo), 40);
        if (args is ["--protocol"])
        {
            Console.WriteLine("ABI layout, session details, saved hosts and SSH input checks passed");
            return;
        }
        Expect(Native.moke_switched_port("22", 2, 0, 1), 23);
        Expect(Native.moke_switched_port("23", 2, 1, 0), 22);
        Expect(Native.moke_switched_port("2200", 4, 0, 1), 0);
        if (Native.Message("hostRefused", false) != "The host refused the connection." ||
            Native.Message("hostRefused", true) != "目标主机拒绝连接。" || Native.Message("no such code", false) != null ||
            Strings.HostError("config.permission") != Strings.HostError("permission"))
            throw new Exception("Wrong error text");
        var map = new TabList();
        map.Receive(Parse("""
            {"revision":2,"tabs":[{"root":{"split":{"axis":"row","parts":[
                {"weight":2251799813685248,"node":{"pane":1}},
                {"weight":2251799813685248,"node":{"pane":2}}]}},"zoom":2},{"root":{"pane":3}}]}
            """));
        map.Receive(Parse("""{"revision":1,"tabs":[]}"""));
        map.Receive(Parse("""{"revision":2,"tabs":[]}"""));
        (ulong, string, bool)[] places = [(1, "a", false), (2, "b", true), (3, "a", false)];
        if (map.First(2) != 1 || map.Visible(1) != 2 ||
            map.Neighbor(places, 3, default) != 2 ||
            map.Neighbor(places, 2, Parse("""{"tabClosed":false,"recipients":[1]}""")) != 1)
            throw new Exception("Tab membership or focus after close");
        CheckNotices();
        CheckUpdates();
        Expect(Native.moke_measure(96, 120, 30, 21, out var normal));
        Expect(Native.moke_measure(192, 120, 30, 21, out var large));
        Expect((int)large.Width, (int)normal.Width * 2);
        Expect((int)large.Height, (int)normal.Height * 2);
        Expect(Native.moke_measure(0, 120, 30, 21, out _), -2);
        Expect(Native.moke_measure(96, 120, 30, 0, out var automatic));
        Expect((int)automatic.Width, (int)normal.Width);
        Expect((int)automatic.Height, (int)normal.Height);
        Expect(Native.moke_measure(96, 120, 30, 11, out _), -2);
        Expect(Native.moke_measure(96, 120, 30, 73, out _), -2);
        Expect(Native.moke_measure(96, 120, 30, 72, out var biggest));
        if (biggest.Width <= normal.Width || biggest.Height <= normal.Height)
            throw new Exception("Font size ignored");
        Console.WriteLine("ABI layout, font metrics and session details passed");
        Run(false);
        Run(false, true);
        Run(true);
    }
}
