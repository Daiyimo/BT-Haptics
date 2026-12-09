using System.Diagnostics;
using System.Globalization;
using System.IO.MemoryMappedFiles;
using System.Text;

namespace KP70Studio.Core;

public sealed partial class HapticSession
{
    private Task StartAudioCore(bool forceCompatibility)
    {
        DeviceInfo selected;
        long revision;
        lock (gate)
        {
            selected = device ?? throw new InvalidOperationException("未选择手柄。");
            revision = sessionRevision;
            StartLog("audio", selected.Pid);
            rustAudioSession = !forceCompatibility && XInputInterop.CanUseRustGrip(selected, profile);
            WriteLog(rustAudioSession ? "BACKEND Rust/XInput" : "BACKEND compatibility");
            string mapName = "KP70Studio_" + Guid.NewGuid().ToString("N");
            currentMapName = mapName;
            stop = new EventWaitHandle(false, EventResetMode.ManualReset, mapName + "_stop");
            map = MemoryMappedFile.CreateNew(mapName, StudioSettingsSize);
            settings = map.CreateViewAccessor();
            settingsLock = new Mutex(false, mapName + "_lock");
            WriteSettingsCore();
            state = "starting";
            message = "正在打开 Windows 音频与手柄输出…";
            engine = rustAudioSession ? "Rust · XInput" : "兼容音频引擎";
        }

        try
        {
            ProcessStartInfo start = new(rustAudioSession ? resources.RustEnginePath : resources.EnginePath)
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
            Process process = new() { StartInfo = start, EnableRaisingEvents = true };
            lock (gate) worker = process;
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
            process.Exited += (_, _) =>
            {
                _ = Task.Run(async () =>
                {
                    await process.WaitForExitAsync();
                    bool retry;
                    lock (gate)
                    {
                        if (!ReferenceEquals(worker, process)) return;
                        retry = process.ExitCode != 0 && rustAudioSession && !stopping;
                        FinishAudio(process);
                    }
                    if (retry)
                    {
                        await Task.Delay(100);
                        await operation.WaitAsync();
                        try
                        {
                            lock (gate)
                            {
                                if (sessionRevision == revision && worker is null && device is not null)
                                    _ = StartAudioCore(forceCompatibility: true);
                            }
                        }
                        finally { operation.Release(); }
                    }
                });
            };
            process.Start();
            process.BeginOutputReadLine();
            process.BeginErrorReadLine();
            return Task.CompletedTask;
        }
        catch (Exception ex)
        {
            bool retry = rustAudioSession && !forceCompatibility;
            lock (gate)
            {
                error = ex.Message;
                WriteLog(ex.Message);
                state = "error";
                message = ex.Message;
                ReleaseSession();
            }
            if (retry && device is not null) return StartAudioCore(forceCompatibility: true);
            throw;
        }
    }

    private void WriteSettingsCore()
    {
        if (settings is null || settingsLock is null || device is null) return;
        bool linearEffects = device.LinearEffects;
        List<int> values = new(XboxShortcutOffset / sizeof(int))
        {
            device.Shoulders && profile.Shoulder ? 1 : 0,
            profile.Grip && profile.AudioGrip ? 1 : 0,
            device.Direct && profile.Trigger ? 1 : 0,
            profile.Base,
            profile.Start,
            profile.Frequency,
            0,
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
            (profile.EffectiveBgm() ? 7 : 0) | (profile.LowLatencyDialogue ? 8 : 0)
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
        try
        {
            if (!settingsLock.WaitOne(40)) return;
        }
        catch (AbandonedMutexException)
        {
        }
        try
        {
            settings.WriteArray(0, values.ToArray(), 0, values.Count);
            settings.Write(PlaybackCalibrationOffset, playbackGeneration);
            settings.Write(PlaybackCalibrationOffset + sizeof(int), playbackGain);
        }
        finally { settingsLock.ReleaseMutex(); }
    }

    private void ReceiveAudio(Process process, string line)
    {
        if (!ReferenceEquals(worker, process) || stopping) return;
        if (line is "READY" or "DIALOGUE_UNAVAILABLE" or "AUDIO_RECONNECT"
            || line.StartsWith("AUDIO_ENDPOINT ", StringComparison.Ordinal)
            || line.StartsWith("AUDIO_LEVEL ", StringComparison.Ordinal)
            || line.StartsWith("AUDIO_CAPTURE_ERROR ", StringComparison.Ordinal)
            || line.StartsWith("Capturing system audio:", StringComparison.Ordinal))
        {
            WriteLog(line);
        }
        if (line.StartsWith("AUDIO_ENDPOINT ", StringComparison.Ordinal))
        {
            string[] fields = line["AUDIO_ENDPOINT ".Length..].Split('\t', 3);
            if (fields.Length == 3 && int.TryParse(fields[0], out int generation) && generation > 0)
            {
                playbackGeneration = generation;
                playbackId = fields[1];
                playbackGain = playbackGains.GetValueOrDefault(playbackId);
                message = fields[2];
                WriteSettingsCore();
            }
            return;
        }
        switch (line)
        {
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
                playbackId = "";
                playbackGain = 0;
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
        while (history.Count > 160) history.Dequeue();
        RefreshRunningStatus();
    }

    private void RefreshRunningStatus()
    {
        if (stopping) return;
        bool requiresBinding = (profile.Grip && profile.AudioGrip)
            || (device?.Direct == true && profile.Trigger && (!device.Linear || profile.TriggerPress))
            || (device?.Shoulders == true && profile.Shoulder && profile.ShoulderPress);
        if (requiresBinding && !padBound)
        {
            state = "waiting";
            message = rustAudioSession
                ? "正在等待所选的 XInput 手柄。请确认同型号手柄只连接了一台。"
                : "正在识别手柄。若未自动绑定，可同时按住手柄的 LB + RB。";
            return;
        }
        state = "running";
        message = profile.EffectiveDialogueStrength() > 0 && dialogueUnavailable
            ? "人声对白抑制不可用，音频震动继续运行。"
            : "";
    }

    private void FinishAudio(Process process)
    {
        if (!ReferenceEquals(worker, process)) return;
        bool failed = process.ExitCode != 0;
        WriteLog($"EXIT {process.ExitCode}");
        string finalMessage = failed ? OutputError(error) : "已停止音频触觉。";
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
        if (error == "XBOX_MIX_DISCONNECTED") return "原生+音频模式已断开，请重新连接手柄。";
        string[]? parts = error?.Split(' ');
        if (parts is not { Length: 6 } || parts[0] != "CONTROL") return error ?? "输出已中断。";
        return parts[1] switch
        {
            "open" when parts[2] is "5" or "32" or "33" =>
                "控制接口被占用或拒绝访问。请从托盘退出北通智控后重试。",
            "open" => "未打开控制接口。请重连手柄或接收器后刷新设备。",
            "metadata" => $"读取控制接口信息失败（代码 {parts[2]}）。",
            "interface" => $"控制接口不匹配（HID {parts[3]}:{parts[4]}）。",
            "length" => $"控制接口输出报告只有 {parts[5]} 字节。",
            _ => error!
        };
    }
}
