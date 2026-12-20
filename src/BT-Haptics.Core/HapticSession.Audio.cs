// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;
using System.Globalization;
using System.IO.MemoryMappedFiles;
using System.Text;

namespace KP70Studio.Core;

public sealed partial class HapticSession
{
    // The worker reports a failed final release on stdout. Stderr can arrive
    // later with a different failure, so retain both until the pipes drain.
    private bool releaseUnconfirmed;
    private bool forzaLive;

    // Called under gate so profile validation and the worker's first settings are atomic.
    private void StartAudioCore(string? audioProcessId = null)
    {
        DeviceInfo selected;
        bool adaptive = false;
        bool nativeRhythm = false;
        try
        {
            selected = device ?? throw new InvalidOperationException("未选择手柄。");
            StartLog("audio", selected.Pid);
            bool forza = profile.AudioResponse == "forza";
            forzaLive = false;
            adaptive = profile.AudioResponse == "adaptive";
            nativeRhythm = profile.AudioResponse is "rhythm" or "adaptive" or "forza";
            if (nativeRhythm && !selected.NativeRhythm)
                throw new InvalidOperationException("当前响应方式需要支持原生振动的鲲鹏手柄。");
            if (adaptive)
            {
                if (!OperatingSystem.IsWindowsVersionAtLeast(10, 0, 20348))
                    throw new InvalidOperationException("游戏进程音频采集需要支持进程环回的 Windows 版本。");
                if (!ValidAudioProcessId(audioProcessId)) throw new ArgumentException("请先选择正在播放声音的游戏进程。");
            }
            if (!nativeRhythm && !XInputInterop.CanUseRustGrip(selected, profile))
                throw new InvalidOperationException("连续模式需要唯一匹配的 XInput 手柄。请检查连接并切换到 XInput 模式。");
            WriteLog(forza ? "BACKEND Rust/forza" : adaptive ? "BACKEND Rust/adaptive" : nativeRhythm ? "BACKEND Rust/rhythm"
                : "BACKEND Rust/XInput");
            string mapName = "KP70Studio_" + Guid.NewGuid().ToString("N");
            currentMapName = mapName;
            stop = new EventWaitHandle(false, EventResetMode.ManualReset, mapName + "_stop");
            map = MemoryMappedFile.CreateNew(mapName, StudioSettingsSize);
            settings = map.CreateViewAccessor();
            settingsLock = new Mutex(false, mapName + "_lock");
            if (!WriteSettingsCore()) throw new TimeoutException("触觉引擎设置写入超时。");
            state = "starting";
            message = forza ? "正在打开本机遥测端口…" : "正在打开 Windows 音频与手柄输出…";
            engine = forza ? "Rust · FH5 遥测" : adaptive ? "Rust · 自适应游戏触觉" : nativeRhythm ? (selected.Shoulders ? "Rust · 六通道节奏" : "Rust · 四通道节奏") : "Rust · XInput";

            ProcessStartInfo start = new(resources.RustEnginePath)
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                StandardOutputEncoding = Encoding.UTF8,
                StandardErrorEncoding = Encoding.UTF8
            };
            start.ArgumentList.Add("--studio-calibration");
            start.ArgumentList.Add(currentMapName);
            start.ArgumentList.Add(Environment.ProcessId.ToString(CultureInfo.InvariantCulture));
            start.ArgumentList.Add(selected.Pid);
            start.ArgumentList.Add(selected.Path);
            if (adaptive)
            {
                start.ArgumentList.Add("--adaptive-process");
                start.ArgumentList.Add(audioProcessId!);
            }
            else if (forza) start.ArgumentList.Add("--forza-horizon-5");
            else if (nativeRhythm) start.ArgumentList.Add("--native-rhythm");
            Process process = new() { StartInfo = start };
            worker = process;
            process.OutputDataReceived += (_, args) =>
            {
                if (args.Data is null) return;
                lock (gate)
                {
                    if (ReferenceEquals(worker, process)) ReceiveAudio(process, args.Data);
                }
            };
            process.ErrorDataReceived += (_, args) =>
            {
                if (args.Data is null) return;
                lock (gate)
                {
                    if (!ReferenceEquals(worker, process)) return;
                    error = args.Data;
                    WriteLog(args.Data);
                }
            };
            process.Start();
            process.BeginOutputReadLine();
            process.BeginErrorReadLine();
            _ = MonitorAudioExitAsync(process);
        }
        catch (Exception ex)
        {
            string failure = ex.Message;
            WriteLog(failure);
            stop?.Set();
            ReleaseSession();
            error = failure;
            state = "error";
            message = failure;
            throw;
        }
    }

    private async Task MonitorAudioExitAsync(Process process)
    {
        // Drain both pipes before handling even an immediate startup failure.
        // Stop owns the same operation gate and may already have released this worker.
        await process.WaitForExitAsync();
        await operation.WaitAsync();
        try
        {
            lock (gate)
            {
                if (!ReferenceEquals(worker, process)) return;
                FinishAudio(process, stopTimedOut);
            }
        }
        finally { operation.Release(); }
    }

    private static bool ValidAudioProcessId(string? id)
    {
        if (id is null || id.Length > 32) return false;
        string[] parts = id.Split(':', 2);
        return parts.Length == 2 && uint.TryParse(parts[0], NumberStyles.None, CultureInfo.InvariantCulture, out uint pid)
            && pid > 0 && ulong.TryParse(parts[1], NumberStyles.None, CultureInfo.InvariantCulture, out ulong started) && started > 0;
    }

    private static List<int> BuildSettings(DeviceInfo device, Profile profile)
    {
        bool linearEffects = device.LinearEffects;
        List<int> values = new(XboxShortcutOffset / sizeof(int))
        {
            device.Shoulders && profile.Shoulder ? 1 : 0,
            profile.Grip && profile.AudioGrip ? 1 : 0,
            device.Direct && profile.TriggersActive ? 1 : 0,
            profile.Base,
            profile.Start,
            profile.Frequency,
            profile.AdaptiveFlags,
            profile.ShoulderPress ? 1 : 0,
            profile.TriggerPress ? 1 : 0
        };
        for (int index = 0; index < ChannelCount; index++)
        {
            ChannelTuning tuning = profile.OutputChannel(device, index);
            int[]? curve = tuning.Curve is { Length: FrequencyCurve.BandCount } bands ? bands : null;
            values.Add(tuning.Gain);
            values.Add(tuning.Sensitivity);
            values.Add(tuning.Threshold);
            values.Add(curve is not null ? 1 : 0);
            for (int band = 0; band < FrequencyCurve.BandCount; band++) values.Add(curve?[band] ?? 0);
        }
        values.AddRange([profile.ShoulderPress ? 1 : 0, profile.ShoulderPress ? 1 : 0, 0, 0,
            profile.TriggerPress ? 1 : 0, profile.TriggerPress ? 1 : 0]);
        ChannelTuning left = profile.OutputChannel(device, 4);
        ChannelTuning right = profile.OutputChannel(device, 5);
        values.AddRange([
            left.Base, right.Base, left.Kick, right.Kick,
            linearEffects ? PackTravel(left.Travel) : left.Start,
            linearEffects ? PackTravel(right.Travel) : right.Start,
            linearEffects ? 100 : left.Frequency,
            linearEffects ? 100 : right.Frequency,
            profile.EffectiveDialogueStrength(),
            (profile.EffectiveBgm() ? 7 : 0) | (profile.LowLatencyDialogue ? 8 : 0) | profile.SoundFlags
        ]);
        foreach (ChannelTuning? tuning in profile.Channels ?? new ChannelTuning?[ChannelCount])
        {
            double[][]? points = tuning?.Points;
            int count = tuning?.Curve is { Length: FrequencyCurve.BandCount } && FrequencyCurve.ValidPoints(points)
                ? points.Length : 0;
            values.Add(count);
            for (int index = 0; index < FrequencyCurve.MaxPoints; index++)
            {
                double[]? point = index < count ? points![index] : null;
                values.Add(point is null ? 0 : (int)Math.Round(point[0] * 10_000));
                values.Add(point is null ? 0 : (int)Math.Round(point[1] * 10_000));
            }
        }
        if (profile.AudioResponse == "adaptive" && profile.Rack is { Enabled: true } rack)
            rack.Encode(values);
        return values;
    }

    internal static byte[] PreviewSettings(Profile profile, string mode = "adaptive")
    {
        // No device access. Model the six force-trigger channels used by the 706D.
        DeviceInfo model = new("5173", "usb", "ready", true, "", true);
        var values = BuildSettings(model, (profile with { AudioResponse = mode }).Normalized(model));
        byte[] bytes = new byte[StudioSettingsSize];
        Buffer.BlockCopy(values.ToArray(), 0, bytes, 0, values.Count * sizeof(int));
        return bytes;
    }

    private bool WriteSettingsCore(Action? persist = null, int waitMilliseconds = 40)
    {
        if (settings is null || settingsLock is null || device is null) return false;
        var values = BuildSettings(device, profile);
        try
        {
            if (!settingsLock.WaitOne(waitMilliseconds)) return false;
        }
        catch (AbandonedMutexException)
        {
        }
        try
        {
            // Keep uncommitted settings hidden from the worker until the disk write finishes.
            int[]? previous = null;
            if (persist is not null)
            {
                previous = new int[values.Count + 2];
                settings.ReadArray(0, previous, 0, values.Count);
                settings.ReadArray(PlaybackCalibrationOffset, previous, values.Count, 2);
            }
            try
            {
                settings.WriteArray(0, values.ToArray(), 0, values.Count);
                settings.Write(PlaybackCalibrationOffset, playbackGeneration);
                settings.Write(PlaybackCalibrationOffset + sizeof(int), playbackGain);
                persist?.Invoke();
            }
            catch when (previous is not null)
            {
                settings.WriteArray(0, previous, 0, values.Count);
                settings.WriteArray(PlaybackCalibrationOffset, previous, values.Count, 2);
                throw;
            }
            playbackGainPending = false;
        }
        finally { settingsLock.ReleaseMutex(); }
        return true;
    }

    private void ReceiveAudio(Process process, string line)
    {
        if (!ReferenceEquals(worker, process)) return;
        if (line == "XINPUT_CLEAR_UNCONFIRMED" || line.StartsWith("NATIVE_HID_CLEAR_UNCONFIRMED ", StringComparison.Ordinal))
        {
            releaseUnconfirmed = true;
            WriteLog(line);
            return;
        }
        if (line.StartsWith("PERF ", StringComparison.Ordinal))
        {
            WriteLog(line);
            return;
        }
        if (stopping || stopTimedOut) return;
        if (line.StartsWith("SOUND ", StringComparison.Ordinal))
        {
            if (line.Split(' ') is [_, var p, var a, var b, var g, var u, var s]
                && int.TryParse(p, out int voice) && int.TryParse(a, out int protect)
                && int.TryParse(b, out int muted) && int.TryParse(g, out int gain) && int.TryParse(s, out int source))
            {
                sound = new(voice, protect, muted, gain, u == "1", source);
                soundAt = Environment.TickCount64;
            }
            return;
        }
        if (line.StartsWith("D6 ", StringComparison.Ordinal)
            || (forzaLive && line.StartsWith("FH5 ", StringComparison.Ordinal)))
        {
            diagnostics.Accept(line, Environment.TickCount64);
            return;
        }
        if (line.StartsWith("OUTPUT_RATE ", StringComparison.Ordinal))
        {
            if (double.TryParse(line["OUTPUT_RATE ".Length..], NumberStyles.Float, CultureInfo.InvariantCulture, out double hz)
                && double.IsFinite(hz) && hz >= 0)
            {
                outputRefreshRateHz = hz;
                outputRateReceivedAt = Stopwatch.GetTimestamp();
            }
            return;
        }
        if (line is "READY" or "DIALOGUE_UNAVAILABLE" or "AUDIO_RECONNECT"
            || line.StartsWith("AUDIO_ENDPOINT ", StringComparison.Ordinal)
            || line.StartsWith("AUDIO_WAKE ", StringComparison.Ordinal)
            || line.StartsWith("AUDIO_LEVEL ", StringComparison.Ordinal)
            || line.StartsWith("AUDIO_CAPTURE_ERROR ", StringComparison.Ordinal)
            || line.StartsWith("Capturing system audio:", StringComparison.Ordinal))
        {
            WriteLog(line);
        }
        if (line.StartsWith("AUDIO_ENDPOINT ", StringComparison.Ordinal))
        {
            sound = null;
            string[] fields = line["AUDIO_ENDPOINT ".Length..].Split('\t', 3);
            if (fields.Length == 3 && int.TryParse(fields[0], out int generation) && generation > 0)
            {
                playbackGeneration = generation;
                playbackRevision = Guid.NewGuid();
                captureEndpoint = fields[1];
                playbackId = ProfileStore.GainKey(captureEndpoint, profile.GamePreset);
                playbackName = string.IsNullOrWhiteSpace(fields[2]) ? "Windows 默认播放设备" : fields[2].Trim();
                playbackGain = ProfileStore.PlaybackGain(playbackGains, playbackId);
                playbackGainPending = !WriteSettingsCore(waitMilliseconds: 0);
            }
            return;
        }
        switch (line)
        {
            case "FORZA 0":
            case "FORZA 1":
                forzaLive = line == "FORZA 1";
                if (!forzaLive) ResetLevels();
                RefreshRunningStatus();
                return;
            case "DIALOGUE_UNAVAILABLE":
                dialogueUnavailable = true;
                RefreshRunningStatus();
                return;
            case "READY":
            case "XBOX_MIX_READY":
                running = true;
                RefreshRunningStatus();
                return;
            case "AUDIO_RECONNECT":
                running = false;
                playbackGeneration = 0;
                playbackRevision = null;
                playbackId = captureEndpoint = "";
                playbackName = "";
                playbackGain = 0;
                playbackGainPending = false;
                ResetLevels();
                state = "reconnecting";
                message = "正在重连播放设备…";
                return;
        }
        string[] parts = line.Split(' ');
        if (parts.Length != 11 || parts[0] != "STUDIO") return;
        int[] values = new int[10];
        for (int i = 0; i < values.Length; i++)
        {
            if (!int.TryParse(parts[i + 1], NumberStyles.Integer, CultureInfo.InvariantCulture, out values[i])) return;
        }
        padBound = values[0] != 0;
        inputLevel = values[1];
        shoulderLeft = values[2];
        shoulderRight = values[3];
        gripLeft = values[4];
        gripRight = values[5];
        triggerLeft = values[6];
        triggerRight = values[7];
        triggerState = $"左 {TriggerMode(values[8])}  ·  右 {TriggerMode(values[9])}";
        history.Enqueue(inputLevel);
        historyTimes.Enqueue(Stopwatch.GetTimestamp());
        while (history.Count > 160) history.Dequeue();
        while (historyTimes.Count > 160) historyTimes.Dequeue();
        RefreshRunningStatus();
    }

    private void RefreshRunningStatus()
    {
        if (stopping || stopTimedOut) return;
        if (playbackGainPending) WriteSettingsCore(waitMilliseconds: 0);
        if (!running) return;
        bool native = profile.AudioResponse is "rhythm" or "adaptive" or "forza";
        bool requiresBinding = (device?.Shoulders == true && profile.Shoulder && profile.ShoulderPress)
            || (native
                ? profile.TriggersActive && profile.TriggerPress && device is { Direct: true }
                  && (TriggerAudible(device, 4) || TriggerAudible(device, 5))
                : (profile.Grip && profile.AudioGrip)
                  || (device?.Direct == true && profile.Trigger && (!device.Linear || profile.TriggerPress)));
        if (requiresBinding && !padBound)
        {
            state = "waiting";
            message = "正在等待所选的 XInput 手柄。请确认同型号手柄只连接了一台。";
            return;
        }
        if (profile.AudioResponse == "forza")
        {
            state = forzaLive ? "running" : "waiting";
            message = forzaLive ? "正在接收地平线 5 遥测，扳机反馈根据滑移估算。" : "等待地平线 5 比赛数据 · 127.0.0.1:5300，当前无输出。";
            return;
        }
        state = "running";
        message = profile.EffectiveDialogueStrength() > 0 && dialogueUnavailable
            ? "人声对白抑制不可用，音频震动继续运行。"
            : "";
    }

    private bool TriggerAudible(DeviceInfo selected, int channel)
    {
        ChannelTuning tuning = profile.OutputChannel(selected, channel);
        return tuning.Kick > 0 || (profile.AudioResponse == "adaptive" && profile.AdaptiveResistance && tuning.Base > 0);
    }

    private void FinishAudio(Process process, bool forced = false)
    {
        if (!ReferenceEquals(worker, process)) return;
        bool failed = forced || releaseUnconfirmed || process.ExitCode != 0;
        WriteLog($"EXIT {process.ExitCode}");
        string finalMessage = forced ? "触觉引擎退出超时，未确认手柄退振，请重新连接手柄。"
            : releaseUnconfirmed ? "未确认手柄停止震动和释放扳机，请重新连接手柄。"
                + (string.IsNullOrWhiteSpace(error) ? "" : "\n" + OutputError(error))
            : failed ? OutputError(error) : "已停止音频触觉。";
        string finalState = failed ? "error" : "stopped";
        ReleaseSession();
        state = finalState;
        message = finalMessage;
    }

    private static int PackTravel(int travel) => 256 + (Math.Clamp(travel, 0, 100) * 255 + 50) / 100;

    private static string TriggerMode(int mode) => mode switch
    {
        1 => "基础阻力",
        2 => "反冲震动",
        3 => "音频振动",
        _ => "待机"
    };

    private static string OutputError(string? error)
    {
        if (error == "No accessible Windows playback device for loopback capture")
            return "无法连接 Windows 默认播放设备。请检查音频输出设置。";
        if (error == "FORZA_PORT_BUSY") return "无法绑定本机 UDP 5300，请检查端口是否被占用。";
        if (error == "XBOX_MIX_DISCONNECTED") return "原生+音频模式已断开，请重新连接手柄。";
        if (error == "XINPUT_CLEAR_UNCONFIRMED") return "XInput 握把退振未确认，请检查连接。";
        if (error == "AUDIO_PROCESS_EXITED") return "所选游戏进程已退出。请刷新音源并重新选择。";
        if (error is "NATIVE_HID_CANCEL_UNCONFIRMED" or "NATIVE_HID_WRITE_TIMEOUT" or "NATIVE_HID_SHORT_REPORT")
            return "手柄输出异常，已停止当前触觉会话。若仍有震动或阻力，请重新连接手柄后重试。";
        if (error == "AUDIO_PROCESS_ACTIVATION_TIMEOUT") return "打开游戏进程音频超时，请刷新音源后重试。";
        if (error == "Windows playback could not be restored") return "音频采集反复中断，请确认音源可用后重新启动。";
        string[]? parts = error?.Split(' ');
        if (parts is not { Length: 6 } || parts[0] != "CONTROL") return error ?? "输出已中断。";
        return parts[1] switch
        {
            "open" when parts[2] is "5" or "32" or "33" =>
                "控制接口被占用或拒绝访问。请从托盘退出北通智控后重试。",
            "open" when parts[2] is "2" or "3" or "1167" =>
                "原设备路径已失效，可能已从有线切换到接收器。请重新检测并选择当前连接的设备。",
            "open" => "未打开控制接口。请重连手柄或接收器后刷新设备。",
            "metadata" => $"读取控制接口信息失败（代码 {parts[2]}）。",
            "interface" => $"控制接口不匹配（HID {parts[3]}:{parts[4]}）。",
            "length" => $"控制接口输出报告只有 {parts[5]} 字节。",
            _ => error!
        };
    }
}
