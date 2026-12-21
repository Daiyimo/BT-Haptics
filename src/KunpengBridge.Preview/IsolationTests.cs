// SPDX-License-Identifier: GPL-3.0-only
using System.Text.Json;

internal sealed partial class Isolation
{
    // No drivers or devices are touched by --self-test.
    private static void TestRecoveryAndSelection(string[] live)
    {
        const string pid = "5173";
        const string history = """
        [{"devices":[
          {"description":"游戏手柄","present":true,"deviceInstancePath":"HID\\VID_20BC&PID_5173&IG_00\\1&2","baseContainerDeviceInstancePath":"USB\\VID_20BC&PID_5173\\1&3","xusbDeviceInstancePath":""},
          {"present":false,"deviceInstancePath":"HID\\VID_20BC&PID_5173&IG_01\\1&7","baseContainerDeviceInstancePath":"USB\\VID_20BC&PID_5173\\1&3"},
          {"present":false,"deviceInstancePath":"HID\\VID_20BC&PID_5173&IG_02\\1&8","baseContainerDeviceInstancePath":"USB\\VID_20BC&PID_5173\\2&3"}]}]
        """;
        static void Check(bool ok)
        {
            if (!ok) throw new InvalidOperationException("Isolation selection or recovery test failed.");
        }
        static void Reject<T>(Action action) where T : Exception
        {
            try { action(); } catch (T) { return; }
            throw new InvalidOperationException($"Expected {typeof(T).Name}.");
        }
        var all = IncludeHistory(live, pid, history);
        Check(all.Length == live.Length + 1 && all.Contains(@"HID\VID_20BC&PID_5173&IG_01\1&7"));
        Check(IncludeHistory(live, pid, "[{\"devices\":[{\"description\":\"").SequenceEqual(live));
        Check(IncludeHistory(live, pid, "[]").SequenceEqual(live));
        Reject<InvalidDataException>(() => IncludeHistory(live, pid, history.Replace("IG_02", "IG_01").Replace("1&8","1&7")));
        VerifyTarget(all, [all[^1], live[1], live[2]]);
        Reject<InvalidDataException>(() => VerifyTarget(all, [@"USB\VID_20BC&PID_5173\2&3"]));
        Reject<TimeoutException>(() => WaitForReturn(all, () => throw new InvalidDataException(), 1));
        var journal = Path.GetTempFileName();
        try
        {
            var state = new State(true, new(all, Eq), new(["existing"], Eq));
            var delta = new Delta(pid, all, [], true, CurrentPreviewHash());
            File.WriteAllText(journal, "{");
            Reject<JsonException>(() => RecoverPending(journal, true, () => state, _ => Check(false)));
            File.WriteAllText(journal, JsonSerializer.Serialize(delta with { PreviewHash = new string('0',64) }));
            Reject<InvalidDataException>(() => RecoverPending(journal, true, () => state, _ => Check(false)));
            File.WriteAllText(journal, JsonSerializer.Serialize(delta));
            Reject<IOException>(() => RecoverPending(journal, true, () => state, _ => { }));
            Check(File.Exists(journal));
            RecoverPending(journal, true, () => state, flags =>
            {
                Check(flags.Contains("--cloak-off") && !flags.Contains("--app-unreg"));
                state = new(false, new(Eq), state.Apps);
            });
            Check(!File.Exists(journal) && state.Apps.Contains("existing"));
        }
        finally { File.Delete(journal); }
    }
}
