// SPDX-License-Identifier: GPL-3.0-only
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;

// The isolated preview alone opts in. Keep this process independent of the
// Web watchdog so a killed bridge also closes the lease pipe and rolls back.
internal sealed class Isolation : IDisposable
{
    private static readonly StringComparer Eq = StringComparer.OrdinalIgnoreCase;
    private static readonly string Root = Path.Combine(Environment.GetFolderPath(
        Environment.SpecialFolder.LocalApplicationData), "BT-Haptics-Public");
    private static readonly string Journal = Path.Combine(Root, "isolation.json");
    private readonly Process guard;
    private bool disposed;

    public Isolation(string pid, string path, string engine)
    {
        var start = new ProcessStartInfo(Environment.ProcessPath!)
        {
            UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardInput = true, RedirectStandardOutput = true
        };
        foreach (var arg in new[] { "--isolation-guard", pid, path, engine }) start.ArgumentList.Add(arg);
        guard = Process.Start(start) ?? throw new IOException("Cannot start isolation guard.");
        try
        {
            if (guard.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(20)).GetAwaiter().GetResult() != "ISOLATED")
                throw new IOException("HidHide isolation unavailable.");
        }
        catch { Dispose(); throw; }
    }

    public void Check()
    {
        if (guard.HasExited) throw new IOException("Isolation guard lost.");
    }

    public void Dispose()
    {
        if (disposed) return;
        disposed = true;
        using (guard)
        {
            guard.StandardInput.Close();
            if (!guard.WaitForExit(18000) || guard.ExitCode != 0)
                throw new IOException("Isolation not confirmed. Check isolation.json and Recover-Isolation.cmd.");
        }
    }

    private record Delta(string Pid, string[] Devices, string[] Apps, bool Enable, string? PreviewHash = null);
    private record State(bool On, HashSet<string> Devices, HashSet<string> Apps);
    private record Node(bool present, bool gamingDevice, string deviceInstancePath,
        string baseContainerDeviceInstancePath, string? xusbDeviceInstancePath, string? symbolicLink);
    private record Group(Node[] devices);

    private static State Parse(string output)
    {
        bool? on = null, inverse = null;
        HashSet<string> devices = new(Eq), apps = new(Eq);
        foreach (string line in output.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            if (line is "--cloak-on" or "--cloak-off" && on is null) on = line.EndsWith("-on", StringComparison.Ordinal);
            else if (line is "--inv-on" or "--inv-off" && inverse is null) inverse = line.EndsWith("-on", StringComparison.Ordinal);
            else
            {
                var match = Regex.Match(line, "^--(dev-hide|app-reg)\\s+\"([^\"]+)\"$");
                if (!match.Success) throw new InvalidDataException("Unexpected HidHide response.");
                (match.Groups[1].Value == "dev-hide" ? devices : apps).Add(match.Groups[2].Value);
            }
        }
        if (inverse != false || on is null) throw new InvalidDataException("Missing or inverse HidHide state.");
        return new(on.Value, devices, apps);
    }

    private static bool ValidId(string id, string pid) =>
        Regex.IsMatch(pid, @"\A51(7[34]|8[A-D]|9[B-E])\z") &&
        Regex.IsMatch(id, @"\A(HID|USB)\\VID_20BC&PID_" + pid + @"(&[A-Z0-9_]+)*\\[A-Z0-9&_.-]+\z",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

    private static string[] Select(string json, string pid, string path)
    {
        var all = JsonSerializer.Deserialize<Group[]>(json)!.SelectMany(g => g.devices)
            .Where(n => n.present).ToArray();
        var matches = all.Where(n => Eq.Equals(n.symbolicLink, path)).ToArray();
        if (matches.Length != 1) throw new InvalidDataException("Selected interface missing or ambiguous.");
        var target = matches[0];
        string parent = target.baseContainerDeviceInstancePath;
        if (!ValidId(target.deviceInstancePath, pid) || !ValidId(parent, pid)
            || !parent.StartsWith("USB\\", StringComparison.OrdinalIgnoreCase))
            throw new InvalidDataException("Unexpected HID container.");
        var games = all.Where(n => n.gamingDevice && Eq.Equals(parent, n.baseContainerDeviceInstancePath)).ToArray();
        var ids = games.SelectMany(n => new[] { n.deviceInstancePath, n.xusbDeviceInstancePath })
            .OfType<string>().Where(s => s.Length != 0).Append(parent).Distinct(Eq).ToArray();
        if (games.Length == 0 || ids.Any(id => !ValidId(id, pid)))
            throw new InvalidDataException("No unambiguous gaming interfaces.");
        return ids;
    }

    private static Delta Plan(State before, string pid, string[] devices, string[] apps)
    {
        if (!before.On && before.Devices.Count > 0 || before.Devices.Overlaps(devices))
            throw new InvalidDataException("Conflicting hidden devices. Review HidHide settings first.");
        return new(pid, devices, apps.Except(before.Apps, Eq).ToArray(), !before.On, CurrentPreviewHash());
    }

    private static string[] Changes(Delta d, State current, bool restore)
    {
        List<string> flags = [];
        foreach (string app in d.Apps.Where(a => current.Apps.Contains(a) == restore))
            flags.AddRange([restore ? "--app-unreg" : "--app-reg", app]);
        foreach (string id in d.Devices.Where(id => current.Devices.Contains(id) == restore))
            flags.AddRange([restore ? "--dev-unhide" : "--dev-hide", id]);
        if (d.Enable && current.On == restore && (!restore || current.Devices.IsSubsetOf(d.Devices)))
            flags.Add(restore ? "--cloak-off" : "--cloak-on");
        return flags.ToArray();
    }

    private static string Invoke(string[] args)
    {
        var dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            @"Nefarius Software Solutions\HidHide");
        string cli = Path.Combine(dir, "HidHideCLI.exe");
        if (!File.Exists(cli)) cli = Path.Combine(dir, "x64", "HidHideCLI.exe");
        if (!File.Exists(cli)) throw new IOException("HidHideCLI is not installed.");
        var start = new ProcessStartInfo(cli)
        {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true,
            RedirectStandardError = true, RedirectStandardInput = true
        };
        foreach (string arg in args) start.ArgumentList.Add(arg);
        using var child = Process.Start(start) ?? throw new IOException("Cannot start HidHideCLI.");
        child.StandardInput.Close();
        using var data = new MemoryStream();
        var stdout = child.StandardOutput.BaseStream.CopyToAsync(data);
        var stderr = child.StandardError.ReadToEndAsync();
        if (!child.WaitForExit(4000))
        {
            child.Kill();
            child.WaitForExit(1000);
            throw new TimeoutException("HidHideCLI timeout.");
        }
        stdout.GetAwaiter().GetResult();
        if (child.ExitCode != 0 || !string.IsNullOrWhiteSpace(stderr.GetAwaiter().GetResult()))
            throw new IOException("HidHideCLI failed. Close the configuration client and retry.");
        byte[] bytes = data.ToArray();
        var encoding = bytes.Length > 1 && (bytes[1] == 0 || bytes[0] == 0xff) ? Encoding.Unicode : new UTF8Encoding(false, true);
        return encoding.GetString(bytes).TrimStart('\uFEFF');
    }

    private static State Snapshot() => Parse(Invoke(["--cloak-state", "--inv-state", "--dev-list", "--app-list"]));

    private static void Restore(Delta delta, Func<State> snapshot, Action<string[]> run)
    {
        string[] flags = Changes(delta, snapshot(), true);
        if (flags.Length != 0) run(flags);
        if (Changes(delta, snapshot(), true).Length != 0)
            throw new IOException("HidHide restoration incomplete. Retry Recover-Isolation.cmd.");
    }

    private static string EnginePath(string hash) => Path.Combine(Root, "rust-engine", hash, "bt-haptics-engine.exe");
    private static bool AllowedApp(string app) =>
        Eq.Equals(app, Environment.ProcessPath) ||
        Path.GetFileName(Path.GetDirectoryName(app)) is string hash &&
        Regex.IsMatch(hash, @"\A[0-9A-F]{64}\z") && Eq.Equals(app, EnginePath(hash));

    // A saved journal names the executable that made the change. Recovery must
    // still work after that directory was moved or renamed, so only starting a
    // new guard session requires the current process path.
    private static string CurrentPreviewHash() =>
        Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(Environment.ProcessPath!)));

    private static bool RecoverableApp(string app, string? previewHash)
    {
        if (AllowedApp(app)) return true;
        if (!Path.IsPathFullyQualified(app) || app.StartsWith(@"\\", StringComparison.Ordinal)
            || !Eq.Equals(Path.GetFileName(app), "KunpengBridge.Preview.exe")) return false;
        try
        {
            if (Path.GetFullPath(app) != app) return false;
            // Legacy journals carry no exe identity. New journals accept the old path
            // only when the running Preview binary is the one that wrote the journal.
            return previewHash is null || Eq.Equals(CurrentPreviewHash(), previewHash);
        }
        catch (Exception error) when (error is ArgumentException or NotSupportedException or IOException or UnauthorizedAccessException)
        { return false; }
    }

    public static int RunGuard(string[] args)
    {
        using var singleton = new Mutex(false, @"Global\BT-Haptics.Isolation", out bool first);
        if (!first) throw new IOException("Another isolation guard is active.");
        if (args is ["--recover-isolation"])
        {
            if (!File.Exists(Journal)) { Console.WriteLine("No pending isolation."); return 0; }
            var saved = JsonSerializer.Deserialize<Delta>(File.ReadAllText(Journal))!;
            if (saved.Devices.Length == 0 || !saved.Devices.All(id => ValidId(id, saved.Pid))
                || !saved.Apps.All(app => RecoverableApp(app, saved.PreviewHash))) throw new InvalidDataException("Invalid isolation journal.");
            Restore(saved, Snapshot, flags => Invoke(flags));
            File.Delete(Journal);
            Console.WriteLine("HidHide changes reverted.");
            return 0;
        }
        if (args is not ["--isolation-guard", var pid, var path, var engine] || !Console.IsInputRedirected
            || !Console.IsOutputRedirected || !AllowedApp(engine)
            || !Eq.Equals(engine, EnginePath(Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(engine)))))
            || !Eq.Equals(Path.GetFileName(Environment.ProcessPath), "KunpengBridge.Preview.exe"))
            throw new ArgumentException("Invalid guard parameters.");
        if (File.Exists(Journal)) throw new IOException("First run Recover-Isolation.cmd.");
        var devices = Select(Invoke(["--dev-all"]), pid, path);
        var before = Snapshot();
        var delta = Plan(before, pid, devices, [Environment.ProcessPath!, engine]);
        Directory.CreateDirectory(Root);
        using (var file = new FileStream(Journal, FileMode.CreateNew, FileAccess.Write, FileShare.None))
        {
            JsonSerializer.Serialize(file, delta);
            file.Flush(true);
        }
        try
        {
            Invoke(Changes(delta, before, false));
            var after = Snapshot();
            if (!after.On || !after.Devices.IsSupersetOf(devices) || !after.Apps.Contains(engine)
                || !after.Apps.Contains(Environment.ProcessPath!)) throw new IOException("Isolation verification failed.");
            Console.WriteLine("ISOLATED");
            Console.ReadLine();
        }
        finally
        {
            Restore(delta, Snapshot, flags => Invoke(flags));
            File.Delete(Journal);
        }
        return 0;
    }

    internal static void SelfTest()
    {
        const string hid = @"HID\VID_20BC&PID_5173&IG_00\1&2";
        const string usb = @"USB\VID_20BC&PID_5173\1&3";
        var json = JsonSerializer.Serialize(new[] { new Group([
            new(true, true, hid, usb, "", "target"), new(true, true, "other", "elsewhere", "", "other")]) });
        var ids = Select(json, "5173", "TARGET");
        var before = Parse("--cloak-off\n--inv-off\n--app-reg \"old\"");
        var d = Plan(before, "5173", ids, ["old", "new"]);
        if (!Changes(d, before, false).SequenceEqual(["--app-reg","new","--dev-hide",hid,"--dev-hide",usb,"--cloak-on"]))
            throw new InvalidDataException("Unexpected isolation changes.");
        var partial = Parse($"--cloak-on\n--inv-off\n--app-reg \"old\"\n--dev-hide \"{hid}\"");
        Restore(d, () => partial, args =>
        {
            if (!args.SequenceEqual(["--dev-unhide",hid,"--cloak-off"])) throw new InvalidDataException("Bad rollback.");
            partial = before;
        });
        var foreign = Parse("--cloak-on\n--inv-off\n--dev-hide \"another\"\n--app-reg \"new\"");
        if (!Changes(d, foreign, true).SequenceEqual(["--app-unreg","new"])) throw new InvalidDataException("Foreign changes lost.");
        static void Reject(Action act)
        {
            try { act(); } catch (InvalidDataException) { return; }
            throw new InvalidOperationException("Invalid isolation state accepted.");
        }
        Reject(() => Parse("--cloak-on\n--inv-on"));
        Reject(() => Parse("--inv-off"));
        Reject(() => Select(json, "5174", "target"));
        Reject(() => Select(json, "5173", "missing"));
        Reject(() => Select(json.Replace("other", "target"), "5173", "target"));
        Reject(() => Plan(foreign with { On = false }, "5173", ids, []));
        string previewHash = CurrentPreviewHash();
        if (!RecoverableApp(@"C:\moved\KunpengBridge.Preview.exe", null)
            || !RecoverableApp(@"C:\moved\KunpengBridge.Preview.exe", previewHash)
            || RecoverableApp(@"C:\moved\KunpengBridge.Preview.exe", new string('0', 64))
            || RecoverableApp(@"relative\KunpengBridge.Preview.exe", previewHash)
            || RecoverableApp(@"C:\moved\notepad.exe", previewHash)
            || RecoverableApp(@"\\server\share\KunpengBridge.Preview.exe", previewHash)
            || RecoverableApp(@"C:\moved\..\KunpengBridge.Preview.exe", previewHash))
            throw new InvalidDataException("Moved program path identity was not enforced.");
        var legacy = JsonSerializer.Deserialize<Delta>("{\"Pid\":\"5173\",\"Devices\":[\"x\"],\"Apps\":[],\"Enable\":false}")!;
        if (legacy.PreviewHash is not null || d.PreviewHash != previewHash)
            throw new InvalidDataException("Legacy journal identity compatibility mismatch.");
    }
}
