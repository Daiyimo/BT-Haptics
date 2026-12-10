using System.Diagnostics;
using System.IO.MemoryMappedFiles;
using System.Reflection;
using System.Runtime.CompilerServices;
using KP70Studio.Core;

namespace BT.Haptics.Core.Tests;

public sealed class HapticSessionTests
{
    [Fact]
    public async Task UpdateProfileRollsBackWhenSettingsMutexCannotBeAcquired()
    {
        var device = new DeviceInfo("5173", "receiver", "ready", true, "force", true);
        Profile previous = new(Kick: 30);
        Profile updated = new(Kick: 40);
        var session = new HapticSession(null!, new ProfileStore());
        using MemoryMappedFile map = MemoryMappedFile.CreateNew(Guid.NewGuid().ToString("N"), 1552);
        using MemoryMappedViewAccessor settings = map.CreateViewAccessor();
        using Mutex settingsLock = new(false, Guid.NewGuid().ToString("N"));
        using Process worker = new();
        SetField(session, "device", device);
        SetField(session, "profile", previous);
        SetField(session, "worker", worker);
        SetField(session, "settings", settings);
        SetField(session, "settingsLock", settingsLock);

        TaskCompletionSource acquired = new(TaskCreationOptions.RunContinuationsAsynchronously);
        TaskCompletionSource release = new(TaskCreationOptions.RunContinuationsAsynchronously);
        Thread owner = new(() =>
        {
            settingsLock.WaitOne();
            acquired.SetResult();
            release.Task.GetAwaiter().GetResult();
            settingsLock.ReleaseMutex();
        });
        owner.Start();
        await acquired.Task;
        try
        {
            bool applied = await Task.Run(() => session.UpdateProfile(device.Pid, updated));

            Assert.False(applied);
            Assert.Same(previous, GetField<Profile>(session, "profile"));
        }
        finally
        {
            release.SetResult();
            owner.Join();
        }
    }

    [Fact]
    public async Task FailedStartLeavesErrorStateInsteadOfStopped()
    {
        var session = new HapticSession(null!, new ProfileStore());
        var device = new DeviceInfo("5128", "bluetooth", "grip", true, "review", false);
        var profile = new Profile(Grip: true, AudioGrip: true);

        await Assert.ThrowsAnyAsync<Exception>(() => session.StartAsync(
            device,
            profile,
            "audio",
            new DualSenseProfile([65, 65, 65, 65], [true, true, true, true])));

        Assert.Equal("error", session.GetStatus().State);
    }

    [Fact]
    public async Task PlaybackGainChangeRollsBackAndReportsWriteFailure()
    {
        var device = new DeviceInfo("5173", "receiver", "ready", true, "force", true);
        var session = new HapticSession(null!, new ProfileStore());
        using MemoryMappedFile map = MemoryMappedFile.CreateNew(Guid.NewGuid().ToString("N"), 1552);
        using MemoryMappedViewAccessor settings = map.CreateViewAccessor();
        using Mutex settingsLock = new(false, Guid.NewGuid().ToString("N"));
        using Process worker = new();
        SetField(session, "device", device);
        SetField(session, "profile", new Profile());
        SetField(session, "worker", worker);
        SetField(session, "settings", settings);
        SetField(session, "settingsLock", settingsLock);
        SetField(session, "playbackGeneration", 1);
        SetField(session, "playbackId", "endpoint");

        TaskCompletionSource acquired = new(TaskCreationOptions.RunContinuationsAsynchronously);
        TaskCompletionSource release = new(TaskCreationOptions.RunContinuationsAsynchronously);
        Thread owner = new(() =>
        {
            settingsLock.WaitOne();
            acquired.SetResult();
            release.Task.GetAwaiter().GetResult();
            settingsLock.ReleaseMutex();
        });
        owner.Start();
        await acquired.Task;
        try
        {
            await Assert.ThrowsAsync<TimeoutException>(() =>
                Task.Run(() => session.SetPlaybackGain(12)));

            Assert.Equal(0, GetField<int>(session, "playbackGain"));
            Assert.False(GetField<Dictionary<string, int>>(session, "playbackGains").ContainsKey("endpoint"));
        }
        finally
        {
            release.SetResult();
            owner.Join();
        }
    }

    [Fact]
    public async Task SavedGainIsRetriedAfterEndpointSettingsMutexBecomesAvailable()
    {
        var session = new HapticSession(null!, new ProfileStore());
        using MemoryMappedFile map = MemoryMappedFile.CreateNew(Guid.NewGuid().ToString("N"), 1552);
        using MemoryMappedViewAccessor settings = map.CreateViewAccessor();
        using Mutex settingsLock = new();
        using Process worker = new();
        SetField(session, "device", new DeviceInfo("5173", "receiver", "ready", true, "force", true));
        SetField(session, "worker", worker);
        SetField(session, "settings", settings);
        SetField(session, "settingsLock", settingsLock);
        SetField(session, "playbackGains", new Dictionary<string, int> { ["headphones"] = 12 });
        MethodInfo receive = typeof(HapticSession).GetMethod("ReceiveAudio", BindingFlags.Instance | BindingFlags.NonPublic)!;

        TaskCompletionSource acquired = new(TaskCreationOptions.RunContinuationsAsynchronously);
        TaskCompletionSource release = new(TaskCreationOptions.RunContinuationsAsynchronously);
        Thread owner = new(() =>
        {
            settingsLock.WaitOne();
            acquired.SetResult();
            release.Task.GetAwaiter().GetResult();
            settingsLock.ReleaseMutex();
        });
        owner.Start();
        await acquired.Task;
        try
        {
            receive.Invoke(session, [worker, "AUDIO_ENDPOINT 1\theadphones\tHeadphones"]);
            Assert.True(session.GetStatus().PlaybackGainPending);
        }
        finally
        {
            release.SetResult();
            owner.Join();
        }

        receive.Invoke(session, [worker, "READY"]);
        Assert.Equal(1, settings.ReadInt32(1544));
        Assert.Equal(12, settings.ReadInt32(1548));
        Assert.False(session.GetStatus().PlaybackGainPending);
    }

    [Fact]
    public void TimedOutSaveCannotOverwriteAnotherRequestsCommittedProfile()
    {
        DirectoryInfo directory = Directory.CreateTempSubdirectory("bt-haptics-profile-");
        var device = new DeviceInfo(Path.Combine(directory.FullName, "5173"), "receiver", "ready", true, "force", true);
        var store = new ProfileStore();
        var session = new HapticSession(null!, store);
        var studio = (StudioService)RuntimeHelpers.GetUninitializedObject(typeof(StudioService));
        SetField(studio, "devices", new[] { device });
        SetField(studio, "profiles", store);
        SetField(studio, "session", session);
        using MemoryMappedFile map = MemoryMappedFile.CreateNew(Guid.NewGuid().ToString("N"), 1552);
        using MemoryMappedViewAccessor settings = map.CreateViewAccessor();
        using Mutex settingsLock = new();
        using Process worker = new();
        SetField(session, "device", device);
        SetField(session, "worker", worker);
        SetField(session, "settings", settings);
        SetField(session, "settingsLock", settingsLock);
        object gate = GetField<object>(session, "gate");
        Exception? firstFailure = null;
        Thread first = new(() =>
        {
            try { studio.SaveProfile(device.Pid, new Profile(Kick: 20)); }
            catch (Exception error) { firstFailure = error; }
        }) { IsBackground = true };
        bool ownsSettingsLock = false;
        try
        {
            store.SaveProfile(device, new Profile(Kick: 10));
            lock (gate)
            {
                first.Start();
                Assert.True(SpinWait.SpinUntil(() => first.ThreadState.HasFlag(System.Threading.ThreadState.WaitSleepJoin),
                    TimeSpan.FromSeconds(5)));
                Assert.Equal(40, studio.SaveProfile(device.Pid, new Profile(Kick: 40)).Kick);
                ownsSettingsLock = settingsLock.WaitOne(TimeSpan.FromSeconds(5));
                Assert.True(ownsSettingsLock);
            }
            Assert.True(first.Join(TimeSpan.FromSeconds(5)));
            Assert.IsType<TimeoutException>(firstFailure);
            Assert.Equal(40, store.LoadProfile(device).Kick);
            Assert.Equal(40, GetField<Profile>(session, "profile").Kick);
        }
        finally
        {
            if (ownsSettingsLock) settingsLock.ReleaseMutex();
            File.Delete(AppPaths.ProfilePath(device.Pid));
            directory.Delete();
        }
    }

    [Fact]
    public void FailedPlaybackPersistenceRestoresSharedSettingsAndRejectsAnOldEndpointRequest()
    {
        var session = new HapticSession(null!, new ProfileStore());
        using MemoryMappedFile map = MemoryMappedFile.CreateNew(Guid.NewGuid().ToString("N"), 1552);
        using MemoryMappedViewAccessor settings = map.CreateViewAccessor();
        using Mutex settingsLock = new();
        using Process worker = new();
        SetField(session, "device", new DeviceInfo("5173", "receiver", "ready", true, "force", true));
        SetField(session, "worker", worker);
        SetField(session, "settings", settings);
        SetField(session, "settingsLock", settingsLock);
        SetField(session, "playbackGains", new Dictionary<string, int> { ["headphones"] = 12 });
        MethodInfo receive = typeof(HapticSession).GetMethod("ReceiveAudio", BindingFlags.Instance | BindingFlags.NonPublic)!;
        MethodInfo setGain = typeof(HapticSession).GetMethod("SetPlaybackGain", BindingFlags.Instance | BindingFlags.NonPublic)!;
        receive.Invoke(session, [worker, "AUDIO_ENDPOINT 1\theadphones\tHeadphones"]);
        Guid? revision = session.GetStatus().PlaybackRevision;
        Assert.NotNull(revision);
        Action failToSave = () => throw new IOException("Unable to write settings");

        var failure = Assert.Throws<TargetInvocationException>(() => setGain.Invoke(session, [20, revision, failToSave]));
        Assert.IsType<IOException>(failure.InnerException);
        Assert.Equal(12, session.GetStatus().PlaybackGain);
        Assert.Equal(12, settings.ReadInt32(1548));
        Assert.Equal(12, session.GetPlaybackGains()["headphones"]);

        receive.Invoke(session, [worker, "AUDIO_ENDPOINT 2\tspeakers\tSpeakers"]);
        var stale = Assert.Throws<TargetInvocationException>(() => setGain.Invoke(session, [20, revision, failToSave]));
        Assert.IsType<InvalidOperationException>(stale.InnerException);
        Assert.Equal(2, settings.ReadInt32(1544));
        Assert.Equal(0, settings.ReadInt32(1548));
    }

    [Fact]
    public void PreviousServiceRevisionIsRejectedForTheFirstEndpointAfterRestart()
    {
        var previous = new HapticSession(null!, new ProfileStore());
        var restarted = new HapticSession(null!, new ProfileStore());
        using MemoryMappedFile map = MemoryMappedFile.CreateNew(Guid.NewGuid().ToString("N"), 1552);
        using MemoryMappedViewAccessor settings = map.CreateViewAccessor();
        using Mutex settingsLock = new();
        using Process oldWorker = new();
        using Process newWorker = new();
        var device = new DeviceInfo("5173", "receiver", "ready", true, "force", true);
        SetField(previous, "worker", oldWorker);
        SetField(previous, "device", device);
        SetField(previous, "settings", settings);
        SetField(previous, "settingsLock", settingsLock);
        SetField(restarted, "worker", newWorker);
        SetField(restarted, "device", device);
        SetField(restarted, "settings", settings);
        SetField(restarted, "settingsLock", settingsLock);
        MethodInfo receive = typeof(HapticSession).GetMethod("ReceiveAudio", BindingFlags.Instance | BindingFlags.NonPublic)!;
        receive.Invoke(previous, [oldWorker, "AUDIO_ENDPOINT 1\theadphones\tHeadphones"]);
        receive.Invoke(restarted, [newWorker, "AUDIO_ENDPOINT 1\tspeakers\tSpeakers"]);

        Guid oldRevision = Assert.IsType<Guid>(previous.GetStatus().PlaybackRevision);
        Assert.NotEqual(oldRevision, restarted.GetStatus().PlaybackRevision);
        MethodInfo setGain = typeof(HapticSession).GetMethod("SetPlaybackGain", BindingFlags.Instance | BindingFlags.NonPublic)!;
        Action persist = () => throw new InvalidOperationException("The stale request must not persist.");
        var rejected = Assert.Throws<TargetInvocationException>(() => setGain.Invoke(restarted, [18, oldRevision, persist]));
        Assert.Contains("播放设备已切换", rejected.InnerException!.Message);
        Assert.Equal(0, settings.ReadInt32(1548));
    }

    [Fact]
    public void SavingAProfileDuringReconnectDoesNotReportRunningBeforeReady()
    {
        var session = new HapticSession(null!, new ProfileStore());
        using MemoryMappedFile map = MemoryMappedFile.CreateNew(Guid.NewGuid().ToString("N"), 1552);
        using MemoryMappedViewAccessor settings = map.CreateViewAccessor();
        using Mutex settingsLock = new();
        using Process worker = new();
        var device = new DeviceInfo("5173", "receiver", "ready", true, "force", true);
        SetField(session, "device", device);
        SetField(session, "worker", worker);
        SetField(session, "settings", settings);
        SetField(session, "settingsLock", settingsLock);
        MethodInfo receive = typeof(HapticSession).GetMethod("ReceiveAudio", BindingFlags.Instance | BindingFlags.NonPublic)!;

        receive.Invoke(session, [worker, "AUDIO_RECONNECT"]);
        Assert.True(session.UpdateProfile(device.Pid, new Profile(Shoulder: false, Grip: false, Trigger: false)));
        Assert.Equal("reconnecting", session.GetStatus().State);
        Assert.False(session.GetStatus().Running);

        receive.Invoke(session, [worker, "READY"]);
        Assert.Equal("running", session.GetStatus().State);
        Assert.True(session.GetStatus().Running);
    }

    [Fact]
    public void AudioProfileSaveRejectsASecondWindowsStaleSnapshot()
    {
        DirectoryInfo directory = Directory.CreateTempSubdirectory("bt-haptics-profile-");
        var device = new DeviceInfo(Path.Combine(directory.FullName, "5173"), "receiver", "ready", true, "force", true);
        var store = new ProfileStore();
        var studio = CreateStudio(device, store, new HapticSession(null!, store));
        try
        {
            Profile initial = studio.GetProfile(device.Pid);
            string tag = ProfileStore.GetETag(initial);
            studio.SaveProfile(device.Pid, initial with { GripGain = 73 }, tag);
            Assert.Throws<ConfigurationConflictException>(() =>
                studio.SaveProfile(device.Pid, initial with { ShoulderGain = 22 }, tag));

            Assert.Equal(73, studio.GetProfile(device.Pid).GripGain);
            Assert.Equal(initial.ShoulderGain, studio.GetProfile(device.Pid).ShoulderGain);
        }
        finally
        {
            File.Delete(AppPaths.ProfilePath(device.Pid));
            directory.Delete();
        }
    }

    [Fact]
    public void ConcurrentDualSenseSavesKeepDiskAndRuntimeOnTheSameRevision()
    {
        DirectoryInfo directory = Directory.CreateTempSubdirectory("bt-haptics-dualsense-");
        var device = new DeviceInfo(Path.Combine(directory.FullName, "5173"), "receiver", "ready", true, "force", true);
        var store = new ProfileStore();
        var session = new HapticSession(null!, store);
        var studio = CreateStudio(device, store, session);
        using MemoryMappedFile map = MemoryMappedFile.CreateNew(Guid.NewGuid().ToString("N"), 32);
        using MemoryMappedViewAccessor settings = map.CreateViewAccessor();
        SetField(session, "device", device);
        SetField(session, "settings", settings);
        SetField(session, "dsSession", true);
        string tag = ProfileStore.GetETag(studio.GetDualSense(device.Pid));
        DualSenseProfile first = new([65, 65, 25, 65], [true, true, true, true]);
        DualSenseProfile second = new([65, 65, 80, 65], [true, true, true, true]);
        Exception? failure = null;
        Thread delayed = new(() =>
        {
            try { studio.SaveDualSense(device.Pid, first, tag); }
            catch (Exception error) { failure = error; }
        }) { IsBackground = true };
        try
        {
            lock (GetField<object>(session, "gate"))
            {
                delayed.Start();
                Assert.True(SpinWait.SpinUntil(() => delayed.ThreadState.HasFlag(System.Threading.ThreadState.WaitSleepJoin),
                    TimeSpan.FromSeconds(5)));
                Assert.Equal(80, studio.SaveDualSense(device.Pid, second, tag).Gains[2]);
            }
            Assert.True(delayed.Join(TimeSpan.FromSeconds(5)));
            Assert.IsType<ConfigurationConflictException>(failure);
            Assert.Equal(80, studio.GetDualSense(device.Pid).Gains[2]);
            Assert.Equal(80, settings.ReadInt32(12));
        }
        finally
        {
            File.Delete(AppPaths.DualSensePath(device.Pid));
            directory.Delete();
        }
    }

    [Fact]
    public async Task DualSenseStopRejectsAnOldSessionAndLetsTheBridgeRestoreTheDevice()
    {
        var device = new DeviceInfo("5173", "receiver", "ready", true, "force", true);
        var store = new ProfileStore();
        var session = new HapticSession(null!, store);
        var studio = CreateStudio(device, store, session);
        SetField(studio, "drivers", new DriverManager(null!));
        using MemoryMappedFile map = MemoryMappedFile.CreateNew(Guid.NewGuid().ToString("N"), 32);
        using MemoryMappedViewAccessor settings = map.CreateViewAccessor();
        using Process worker = new();
        Guid sessionId = Guid.NewGuid();
        SetField(session, "worker", worker);
        SetField(session, "device", device);
        SetField(session, "settings", settings);
        SetField(session, "dsSession", true);
        SetField(session, "sessionId", sessionId);
        SetField(session, "state", "running");

        await Assert.ThrowsAsync<InvalidOperationException>(() => studio.StopSessionAsync(Guid.NewGuid()));
        Assert.Equal(0, settings.ReadInt32(0));
        Assert.Equal("running", session.GetStatus().State);

        await studio.StopSessionAsync(sessionId);
        Assert.Equal(1, settings.ReadInt32(0));
        Assert.Equal("restoring", session.GetStatus().State);
        Assert.Same(worker, GetField<Process>(session, "worker"));
        Assert.False(studio.TryBeginShutdown());
    }

    private static StudioService CreateStudio(DeviceInfo device, ProfileStore store, HapticSession session)
    {
        var studio = (StudioService)RuntimeHelpers.GetUninitializedObject(typeof(StudioService));
        SetField(studio, "devices", new[] { device });
        SetField(studio, "profiles", store);
        SetField(studio, "session", session);
        return studio;
    }

    private static void SetField(object target, string name, object value) =>
        target.GetType().GetField(name, BindingFlags.Instance | BindingFlags.NonPublic)!.SetValue(target, value);

    private static T GetField<T>(object target, string name) =>
        (T)target.GetType().GetField(name, BindingFlags.Instance | BindingFlags.NonPublic)!.GetValue(target)!;
}
