// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
namespace KP70Studio.Core;

internal sealed record DeviceModel(string? Code, string Name, string? Art, IReadOnlyList<string> ProductIds)
{
    internal bool Kunpeng => Code?.StartsWith("KP", StringComparison.Ordinal) == true;
    internal bool SixChannel => Code?.StartsWith("KP70C", StringComparison.Ordinal) == true;
}

internal static class DeviceCatalog
{
    // One source of model identity and its USB product variants. Transport handling
    // and configuration inheritance both derive from this existing model catalog.
    internal static readonly IReadOnlyList<DeviceModel> Models =
    [
        new("KP20A", "北通鲲鹏20 智控游戏手柄", "kp20eb.jpg", ["5126", "5128"]),
        new("KP20D", "北通鲲鹏20 绝尘白", "kp20jcb.jpg", ["5158", "5159"]),
        new("KP20DL", "北通鲲鹏20 战双帕弥什联名款", "kp20jcb.jpg", ["516F", "5170"]),
        new("KP20EB", "北通鲲鹏20 精英版 · 丁未", "kp20eb.jpg", ["5190", "5191"]),
        new("KP40A", "北通鲲鹏40 智控游戏手柄", "kp40.jpg", ["5125", "5127"]),
        new("KP40", "北通鲲鹏40", "kp40.jpg", ["5146", "5145"]),
        new("KP40D", "北通鲲鹏40 明末联动款", "kp40.jpg", ["5155", "5154"]),
        new("KP40D", "北通鲲鹏40 御铠白", "kp40.jpg", ["515B", "515C"]),
        new("KP40F", "北通鲲鹏40 风驰白", "kp40.jpg", ["515D", "515E"]),
        new("KP40F", "北通鲲鹏40 电掣黑", "kp40.jpg", ["5169", "516A"]),
        new("KP40MCK", "北通鲲鹏40 鸣潮联名款", "kp40.jpg", ["5164", "5163"]),
        new("KP40MCF", "北通鲲鹏40 鸣潮联名款", "kp40.jpg", ["5166", "5165"]),
        new("KP40E", "北通鲲鹏40 精英版", "kp40e.jpg", ["5195", "5194"]),
        new("KP50B", "北通鲲鹏50 云翼白", "kp50b.jpg", ["5134", "5133"]),
        new("KP50C", "北通鲲鹏50 星穹紫", "kp50c.jpg", ["5149", "514A"]),
        new("KP50D", "北通鲲鹏50 解限机联名款", "kp50c.jpg", ["5150", "5151"]),
        new("KP50E", "北通鲲鹏50 解限机联名款", "kp50c.jpg", ["5153", "5152"]),
        new("KP70A", "北通鲲鹏70 4D", "kp70c.jpg", ["512F", "5130"]),
        new("KP70A1", "北通鲲鹏70 午马限定款", "kp70c.jpg", ["516D", "516E"]),
        new("KP70B", "北通鲲鹏70 精英版 · 4D", "kp70c.jpg", ["515F", "5160"]),
        new("KP70C", "北通鲲鹏70 6D升级款", "kp70c.jpg", ["5174", "5173"]),
        new("KP70C1", "北通鲲鹏70 异环联名款 · 薄荷", "kp70c.jpg", ["518B", "518A"]),
        new("KP70C2", "北通鲲鹏70 异环联名款 · 安魂曲", "kp70c.jpg", ["518C", "518D"]),
        new("KP70C3", "北通鲲鹏70 异环联名款 · 娜娜莉", "kp70c.jpg", ["519B", "519C"]),
        new("KP70C4", "北通鲲鹏70 异环联名款 · 小吱", "kp70c.jpg", ["519D", "519E"]),
        new("PG01A", "北通盘古 智控游戏手柄", "pangu.jpg", ["5196", "5161", "5177", "5197", "519A", "5162"]),
    ];

    private static readonly IReadOnlyDictionary<string, DeviceModel> ByProduct = Models
        .SelectMany(model => model.ProductIds.Select(pid => (Pid: pid, Model: model)))
        .ToDictionary(entry => entry.Pid, entry => entry.Model, StringComparer.OrdinalIgnoreCase);
    private static readonly DeviceModel Unknown = new(null, "北通手柄", null, []);

    internal static DeviceModel Find(string pid) => ByProduct.GetValueOrDefault(pid) ?? Unknown;
}
