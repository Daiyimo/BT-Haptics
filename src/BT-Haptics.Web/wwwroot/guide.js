// SPDX-License-Identifier: GPL-3.0-only
import { hardwareCapabilities } from "./hardware-capabilities.js";

export const GUIDE_STEPS = 3;
export function guideContent(device, {motorAvailable = false, dsAvailable = false} = {}, step = 0) {
  const capability = hardwareCapabilities(device);
  const ready = !!device && (capability.outputEligible || motorAvailable);
  const candidate = capability.directGripEligible === true;
  const model = device?.name || "等待手柄接入";
  if (step === 0) {
    const hint = !device ? "接上USB线或接收器，唤醒手柄，并选择识别出的设备；没有设备时只能预览。"
      : ready ? capability.receiverProcessEligible ? "无线双握把日用候选；启动时请选择进程并移动左摇杆认证当前设备。暂不开放扳机和DS。"
        : candidate ? "识别到有线飞智双握把候选；启动时仍需核对固件。机械扳机及真实DS未开放。"
        : "已识别手柄。在测试页面确认按键；仅当当前设备允许时可主动测试一次震动。"
      : "当前设备仅可观察输入，或连接尚未确认；不会启动马达。确认连接、唤醒及厂商客户端占用。";
    return {title:"连接并识别",text:hint,icon:"controller",device:model,test:ready&&motorAvailable};
  }
  if (step === 1) {
    return {title:"选择声音来源",text:capability.receiverProcessEligible ? "先让游戏或播放器发声，选择对应进程，再主动启动。无线候选不会采集全电脑声音或自动切换来源。":"先让游戏或音乐播放器发声，选择对应进程。需要所有电脑声音时，明确勾选「全电脑声音」。外部源等待数据，不会改采系统混音。",icon:"play",device:"游戏或音乐播放器 · 无需预设",test:false};
  }
  const runHint = capability.receiverProcessEligible ? "启动前设置握把强度。最多15分钟/26限幅；需重新手动启动，不自动续开。关闭网页后仍可从托盘停止。" : ready ? "按启动后可直接调握把强度，0 dB 是原始输入。关闭网页后会话仍可运行；点顶部停止或从托盘退出。"
    : "请等待设备或选择可启动的设备。当前只读不等于硬件没有震动或扳机。";
  return {title:"启动并调整力度",text:runHint+(dsAvailable?" 当前设备与环境也可选择 DualSense；切换前先停止当前会话。":""),icon:"stop",device:ready?"基础配置 · 无需预设":model,test:false};
}