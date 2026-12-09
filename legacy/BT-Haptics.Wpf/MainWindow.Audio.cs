using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.IO.MemoryMappedFiles;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;

namespace KP70Studio;

public partial class MainWindow
{
	private const int ChannelCount = 6;

	private const int XboxShortcutOffset = 1540;

	private const int PlaybackCalibrationOffset = 1544;

	private const int StudioSettingsSize = 1552;

	private StreamWriter? audioLog;

	private Process? worker;

	private EventWaitHandle? stop;

	private MemoryMappedFile? map;

	private MemoryMappedViewAccessor? settings;

	private Mutex? settingsLock;

	private bool running;

	private bool stopping;

	private bool padBound;

	private bool dialogueUnavailable;
	private bool rustAudioSession;

	private string? error;

	private Dictionary<string, int> playbackGains = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);

	private int playbackGeneration;

	private string playbackId = "";

	private bool loadingPlaybackGain;

	private void WriteSettings()
	{
		if (settings is not { } view || settingsLock is not { } mutex)
		{
			return;
		}

		Profile profile = Read();
		bool linearEffects = selected?.LinearEffects == true;
		var values = new List<int>(XboxShortcutOffset / sizeof(int))
		{
			selected?.Shoulders == true && profile.Shoulder ? 1 : 0,
			profile.Grip && profile.AudioGrip ? 1 : 0,
			selected?.Direct == true && profile.Trigger ? 1 : 0,
			profile.Base,
			profile.Start,
			profile.Frequency,
			0, // Reserved in the calibration ABI.
			profile.ShoulderPress ? 1 : 0,
			profile.TriggerPress ? 1 : 0
		};

		for (int index = 0; index < ChannelCount; index++)
		{
			ChannelTuning tuning = channels[index] ?? CommonTuning(profile, index);
			int[]? curve = tuning.Curve is { Length: FrequencyCurve.BandCount } bands ? bands : null;
			values.Add(tuning.Gain);
			values.Add(tuning.Sensitivity);
			values.Add(tuning.Threshold);
			values.Add(curve is not null ? 1 : 0);
			for (int band = 0; band < FrequencyCurve.BandCount; band++)
			{
				values.Add(curve?[band] ?? 0);
			}
		}

		// The worker groups the paired trigger fields by parameter, with the left value first.
		values.AddRange([profile.ShoulderPress ? 1 : 0, profile.ShoulderPress ? 1 : 0, 0, 0,
			profile.TriggerPress ? 1 : 0, profile.TriggerPress ? 1 : 0]);
		ChannelTuning left = channels[4] ?? CommonTuning(profile, 4);
		ChannelTuning right = channels[5] ?? CommonTuning(profile, 5);
		values.AddRange([
			left.Base, right.Base,
			left.Kick, right.Kick,
			linearEffects ? PackTravel(left.Travel) : left.Start,
			linearEffects ? PackTravel(right.Travel) : right.Start,
			linearEffects ? 100 : left.Frequency,
			linearEffects ? 100 : right.Frequency,
			profile.EffectiveDialogueStrength(),
			(profile.EffectiveBgm() ? 7 : 0) | (profile.LowLatencyDialogue ? 8 : 0)
		]);

		foreach (ChannelTuning? tuning in channels)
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
			if (!mutex.WaitOne(40))
			{
				return;
			}
		}
		catch (AbandonedMutexException)
		{
			// The waiter now owns the mutex and replaces the previous settings.
		}
		try
		{
			view.WriteArray(0, values.ToArray(), 0, values.Count);
			view.Write(PlaybackCalibrationOffset, playbackGeneration);
			view.Write(PlaybackCalibrationOffset + sizeof(int), (int)PlaybackGain.Value);
		}
		finally
		{
			mutex.ReleaseMutex();
		}

		static int PackTravel(int travel) => 256 + (Math.Clamp(travel, 0, 100) * 255 + 50) / 100;
	}

	private void ToggleRun(object sender, RoutedEventArgs args)
	{
		if (!switchingMode)
		{
			if (worker != null)
			{
				StopWorker();
			}
			else if (dsMode)
			{
				StartDualSense();
			}
			else
			{
				StartAudio();
			}
		}
	}

	private void StartAudio(bool forceCompatibility = false)
	{
		Device? device = selected;
		if (device is null)
		{
			return;
		}
		try
		{
			StartAudioLog(device.Pid);
			rustAudioSession = !forceCompatibility && App.RustEnginePath is not null && CanUseRustGrip(device, Read());
			WriteAudioLog(rustAudioSession ? "BACKEND Rust/XInput" : "BACKEND compatibility");
			string text = "KP70Studio_" + Guid.NewGuid().ToString("N");
			stop = new EventWaitHandle(initialState: false, EventResetMode.ManualReset, text + "_stop");
			map = MemoryMappedFile.CreateNew(text, StudioSettingsSize);
			settings = map.CreateViewAccessor();
			settingsLock = new Mutex(initiallyOwned: false, text + "_lock");
			WriteSettings();
			ProcessStartInfo processStartInfo = EngineStartInfo(rustAudioSession ? App.RustEnginePath : null);
			processStartInfo.StandardOutputEncoding = Encoding.UTF8;
			processStartInfo.StandardErrorEncoding = Encoding.UTF8;
			processStartInfo.ArgumentList.Add("--studio-calibration");
			processStartInfo.ArgumentList.Add(text);
			processStartInfo.ArgumentList.Add(Environment.ProcessId.ToString());
			processStartInfo.ArgumentList.Add(device.Pid);
			processStartInfo.ArgumentList.Add(device.Path);
			Process process = new Process
			{
				StartInfo = processStartInfo,
				EnableRaisingEvents = true
			};
			worker = process;
			UpdateEngineLabel();
			error = null;
			padBound = false;
			dialogueUnavailable = false;
			process.OutputDataReceived += delegate(object _, DataReceivedEventArgs e)
			{
				string? line = e.Data;
				if (line != null)
				{
					base.Dispatcher.BeginInvoke((Action)delegate
					{
						Receive(process, line);
					});
				}
			};
			process.ErrorDataReceived += delegate(object _, DataReceivedEventArgs e)
			{
				string? line = e.Data;
				if (line != null)
				{
					base.Dispatcher.BeginInvoke((Action)delegate
					{
						if (worker == process)
						{
							error = line;
							WriteAudioLog(line);
						}
					});
				}
			};
			process.Exited += delegate
			{
				Task.Run(delegate
				{
					process.WaitForExit();
					base.Dispatcher.BeginInvoke((Action)delegate
					{
						Finish(process);
					});
				});
			};
			process.Start();
			process.BeginOutputReadLine();
			process.BeginErrorReadLine();
			StatusPill.Text = "连接中";
			StatusLine.Text = "正在打开 Windows 音频与手柄输出…";
			RunButton.Content = "停止";
			BackButton.IsEnabled = false;
			ModePicker.IsEnabled = false;
			RefreshControls();
			RefreshDriverButton();
		}
		catch (Exception ex)
		{
			bool retry = rustAudioSession && !forceCompatibility;
			WriteAudioLog(ex.Message);
			StatusPill.Text = "启动失败";
			StatusLine.Text = ex.Message;
			ReleaseSession();
			if (retry)
			{
				StartAudio(forceCompatibility: true);
			}
		}
	}

	private static bool CanUseRustGrip(Device device, Profile profile)
	{
		if ((device.Shoulders && profile.Shoulder) || (device.Direct && profile.Trigger)
			|| !profile.Grip || !profile.AudioGrip || profile.EffectiveBgm()
			|| profile.EffectiveDialogueStrength() > 0
			|| !ushort.TryParse(device.Pid, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out ushort product))
		{
			return false;
		}
		try
		{
			int matching = 0;
			for (uint slot = 0; slot < 4; slot++)
			{
				if (MatchesPad(slot, product))
				{
					matching++;
				}
			}
			return matching == 1;
		}
		catch (EntryPointNotFoundException)
		{
			return false;
		}
	}

	private void UpdateEngineLabel()
	{
		EngineLabel.Text = demoMode ? string.Empty : dsMode ? "DualSense 桥接"
			: worker is null ? "音频引擎 · 自动选择"
			: rustAudioSession ? "Rust · XInput" : "兼容音频引擎";
	}

	private void StartAudioLog(string product)
	{
		try
		{
			Directory.CreateDirectory(LogDirectory);
			audioLog = new StreamWriter(Path.Combine(LogDirectory, $"audio-{DateTime.Now:yyyyMMdd-HHmmss-fff}.log"))
			{
				AutoFlush = true
			};
			WriteAudioLog("START " + product);
		}
		catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
		{
		}
	}

	private void WriteAudioLog(string line)
	{
		try
		{
			audioLog?.WriteLine($"{DateTime.Now:O} {line}");
		}
		catch (IOException)
		{
		}
	}

	private void StopWorker()
	{
		if (!stopping)
		{
			stopping = true;
			if (dsSession)
			{
				settings?.Write(0L, 1);
			}
			else
			{
				stop?.Set();
			}
			RunButton.IsEnabled = false;
			StatusPill.Text = "停止中";
			StatusLine.Text = "";
		}
	}

	private void Receive(Process process, string line)
	{
		if (worker != process || stopping)
		{
			return;
		}
		bool flag;
		switch (line)
		{
		case "DIALOGUE_UNAVAILABLE":
		case "READY":
		case "AUDIO_RECONNECT":
			flag = true;
			break;
		default:
			flag = false;
			break;
		}
		if (flag || line.StartsWith("AUDIO_ENDPOINT ", StringComparison.Ordinal)
			|| line.StartsWith("AUDIO_LEVEL ", StringComparison.Ordinal)
			|| line.StartsWith("AUDIO_CAPTURE_ERROR ", StringComparison.Ordinal)
			|| line.StartsWith("Capturing system audio:", StringComparison.Ordinal))
		{
			WriteAudioLog(line);
		}
		if (line.StartsWith("AUDIO_ENDPOINT ", StringComparison.Ordinal))
		{
			int length = "AUDIO_ENDPOINT ".Length;
			string[] array = line.Substring(length, line.Length - length).Split('\t', 3);
			if (array.Length == 3 && int.TryParse(array[0], out var result) && result > 0)
			{
				SetPlaybackCalibration(result, array[1], array[2]);
			}
			return;
		}
		switch (line)
		{
		case "DIALOGUE_UNAVAILABLE":
			dialogueUnavailable = true;
			if (running)
			{
				RefreshRunningStatus();
			}
			return;
		case "READY":
		case "XBOX_MIX_READY":
			running = true;
			RefreshRunningStatus();
			return;
		case "AUDIO_RECONNECT":
			running = false;
			SetPlaybackCalibration();
			InputMeter.Value = 0.0;
			InputValue.Text = "0%";
			InputHistory.Clear();
			StatusPill.Text = "重连音频";
			StatusLine.Text = "正在重连播放设备…";
			return;
		}
		string[] array2 = line.Split(' ');
		if (array2.Length != 11 || array2[0] != "STUDIO")
		{
			return;
		}
		int[] array3 = new int[10];
		for (int i = 0; i < array3.Length; i++)
		{
			if (!int.TryParse(array2[i + 1], out array3[i]))
			{
				return;
			}
		}
		padBound = array3[0] != 0;
		InputMeter.Value = array3[1];
		InputValue.Text = $"{array3[1]}%";
		InputHistory.Record(array3[1]);
		ShoulderL.Value = array3[2];
		ShoulderR.Value = array3[3];
		GripL.Value = array3[4];
		GripR.Value = array3[5];
		TriggerL.Value = array3[6];
		TriggerR.Value = array3[7];
		TriggerStatus.Text = "左 " + TriggerMode(array3[8]) + "  ·  右 " + TriggerMode(array3[9]);
		RefreshRunningStatus();
	}

	private static string TriggerMode(int mode)
	{
		return mode switch
		{
			1 => "基础阻力", 
			2 => "反冲震动", 
			3 => "音频振动", 
			_ => "待机", 
		};
	}

	private void RefreshRunningStatus()
	{
		Profile profile = Read();
		bool requiresPadBinding = (profile.Grip && profile.AudioGrip)
			|| (selected?.Direct == true && profile.Trigger && (!selected.Linear || profile.TriggerPress))
			|| (selected?.Shoulders == true && profile.Shoulder && profile.ShoulderPress);
		bool waitingForPad = requiresPadBinding && !padBound;
		StatusPill.Text = waitingForPad ? "等待绑定" : "运行中";
		if (waitingForPad)
		{
			StatusLine.Text = rustAudioSession
				? "正在等待所选的 XInput 手柄。请确认同型号手柄只连接了一台。"
				: "正在识别手柄。若未自动绑定，可同时按住手柄的 LB + RB。";
		}
		else
		{
			StatusLine.Text = profile.EffectiveDialogueStrength() > 0 && dialogueUnavailable
				? "人声对白抑制不可用，音频震动继续运行。"
				: "";
		}
	}

	private void Finish(Process process)
	{
		if (worker == process)
		{
			bool flag = process.ExitCode != 0;
			bool retry = flag && rustAudioSession && !stopping && !closing && !switchingMode;
			WriteAudioLog($"EXIT {process.ExitCode}");
			StatusPill.Text = (flag ? "已中断" : "已停止");
			StatusLine.Text = (flag ? OutputError(error) : "已停止音频触觉。");
			ReleaseSession(!flag);
			if (retry)
			{
				StartAudio(forceCompatibility: true);
			}
			else if (closing)
			{
				Close();
			}
		}
	}

	private static string OutputError(string? message)
	{
		if (message == "No accessible Windows playback device for loopback capture")
		{
			return "无法连接 Windows 默认播放设备。请检查音频输出设置。";
		}
		if (message == "XBOX_MIX_DISCONNECTED")
		{
			return "原生+音频模式已断开，请重新连接手柄。";
		}
		string[]? array = message?.Split(' ');
		if (array == null || array.Length != 6 || array[0] != "CONTROL")
		{
			return message ?? "输出已中断。请检查手柄连接后重试。";
		}
		switch (array[1])
		{
		case "open":
		{
			bool flag;
			switch (array[2])
			{
			case "5":
			case "32":
			case "33":
				flag = true;
				break;
			default:
				flag = false;
				break;
			}
			if (flag)
			{
				return "控制接口被占用或拒绝访问（Windows " + array[2] + "）。请从托盘退出北通智控后重试。";
			}
			return "未打开控制接口（Windows " + array[2] + "）。请重连手柄或接收器，返回设备页刷新。";
		}
		case "metadata":
			return "读取控制接口信息失败（代码 " + array[2] + "）。";
		case "interface":
			return $"控制接口不匹配（HID {array[3]}:{array[4]}，输出 {array[5]} 字节）。";
		case "length":
			return "控制接口的输出报告只有 " + array[5] + " 字节，当前协议需要至少 64 字节。";
		default:
			return message!;
		}
	}

	private void ReleaseSession(bool clean = false)
	{
		worker?.Dispose();
		worker = null;
		rustAudioSession = false;
		UpdateEngineLabel();
		try
		{
			audioLog?.Dispose();
		}
		catch (IOException)
		{
		}
		audioLog = null;
		settings?.Dispose();
		settings = null;
		map?.Dispose();
		map = null;
		settingsLock?.Dispose();
		settingsLock = null;
		SetPlaybackCalibration();
		stop?.Dispose();
		stop = null;
		running = (stopping = false);
		dsSession = false;
		dsInstance?.Dispose();
		dsInstance = null;
		ModePicker.IsEnabled = true;
		RefreshControls();
		RefreshDriverButton();
		RunButton.Content = (dsMode ? "启动兼容" : "启动音频震动");
		RunButton.IsEnabled = true;
		BackButton.IsEnabled = true;
		InputValue.Text = "0%";
		InputHistory.Clear();
		TriggerStatus.Text = "左 待机  ·  右 待机";
		System.Windows.Controls.ProgressBar inputMeter = InputMeter;
		System.Windows.Controls.ProgressBar shoulderL = ShoulderL;
		System.Windows.Controls.ProgressBar shoulderR = ShoulderR;
		System.Windows.Controls.ProgressBar gripL = GripL;
		System.Windows.Controls.ProgressBar gripR = GripR;
		System.Windows.Controls.ProgressBar triggerL = TriggerL;
		double num = (TriggerR.Value = 0.0);
		double num3 = (triggerL.Value = num);
		double num5 = (gripR.Value = num3);
		double num7 = (gripL.Value = num5);
		double num9 = (shoulderR.Value = num7);
		double value = (shoulderL.Value = num9);
		inputMeter.Value = value;
		waitingForRelease?.TrySetResult(clean);
	}

	private void SetPlaybackCalibration(int generation = 0, string id = "", string name = "")
	{
		playbackGeneration = generation;
		playbackId = id;
		loadingPlaybackGain = true;
		PlaybackGain.Value = playbackGains.GetValueOrDefault(id);
		PlaybackGain.IsEnabled = generation > 0 && id.Length > 0;
		PlaybackName.Text = string.IsNullOrWhiteSpace(name) ? "启动后识别播放设备" : name;
		loadingPlaybackGain = false;
		if (generation > 0)
		{
			WriteSettings();
		}
	}

	private void PlaybackGainChanged(object sender, RoutedPropertyChangedEventArgs<double> args)
	{
		if (!loadingPlaybackGain && playbackGeneration != 0 && playbackId.Length != 0)
		{
			int num = (int)args.NewValue;
			if (num == 0)
			{
				playbackGains.Remove(playbackId);
			}
			else
			{
				playbackGains[playbackId] = num;
			}
			WriteSettings();
			SaveAppOptions();
		}
	}
}
