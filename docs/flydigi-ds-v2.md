# 飞智 APEX 5 DS V2 raw 纯离线解析

`engine/src/flydigi_ds.rs` 是 engine 与 PadLink 共同编译的纯数据模块，只接受完整的 32 字节 V2 raw state 帧：

```text
04 5A A5 EF ...（共 32 字节）
```

它不打开设备、不发送 `0x10`/`0x11`/`0x1C` 或任何 raw enable/takeover 命令，也不改变控制器状态。下一步接入 engine/PadLink 前，任何真实输入流仍由现有显式授权路径管理。

## 来源与许可

独立实现仅依据以下公开协议事实，不复制厂商私有 APEXtoDS 源码：

- [SDL release-3.4.0 SDL_hidapi_flydigi.c](https://github.com/libsdl-org/SDL/blob/release-3.4.0/src/joystick/hidapi/SDL_hidapi_flydigi.c)（zlib）：剥 report ID 后的 `5A A5 EF` 帧、`HandleStatePacketV2` 的按钮/方向/轴/扳机/IMU 字段偏移与 Y 轴方向。
- [OpenFlydigi motion.py](https://github.com/mkaliaha/openflydigi/blob/94cb58e984a0718632a04d5b818b7b251edb47ca/flydigi/motion.py)（MIT）：实测 32 字节 raw `04 5A A5 EF` 与原始 IMU 字段位置。

## 字段语义

- `axes_raw`：完整帧偏移 4/6/8/10 的 i16 LE 原值，保持 `i16::MIN` 不变。
- `xinput_axes()`：仅作为派生 i32 视图按 SDL/XInput 方向取反 Y/RY；不覆写原始 `axes_raw`，因此 `i16::MIN` 仍保留，派生值为 `+32768`。
- `raw12`：低 4 位方向；bit4 A、bit5 B、bit6 View、bit7 X。
- `raw13`：bit0 Y、bit1 Menu、bit2 LB、bit3 RB、bit6 LS、bit7 RS。
- `raw14`：bit2–5 M1–M4；bit6/7 仅暴露为 `m5_m6_unverified`，原始模型对应 M5/M6 的语义待真机确认，不自动映射为已验证按键。
- `raw15`：bit3 Home。
- `left_trigger`/`right_trigger`：偏移 16/17 的独立 u8 原值，不从 IG 组合 Z 推导。
- `gyro_raw`/`accel_raw`：偏移 18/20/22 与 24/26/28 的原始 i16 LE；不宣称校准、物理单位或坐标重排。
- 方向低 4 位仅接受 SDL 的 8 个合法方向；多互斥位或未知组合按 Centered（中性）处理。`decode_v2_fresh(frame, false)` 对合法但 stale 的帧返回全中性样本，避免旧按键/摇杆残留。
- 短帧、超长帧、31 字节剥 ID 帧、错误 report ID、错误 magic、ACK/其他 command 或非 `04 5A A5 EF` 帧返回 `None`。

## 暂未实现

- `0x10` transport flags/DTO 解析仅为后续候选，本轮未接入。
- 机械 `0x51` 的 Normal0/Race1 typed encoder/单侧归零仅列为后续计划；效果具有持久性，不接真实路由、不写 profile/NVM。
- 不发送 raw enable/takeover，不尝试 mode 4/5 或 `0x52`，不启用 DS 兼容、机械扳机或任何真实输入/输出。
