# 产品图来源

WebUI 不使用旧版 460×342 的 `DeviceArt` 缩略图，改为内嵌北通官网产品详情中的官方图片。

> 本项目为非官方开源社区项目。产品图片仅用于兼容设备型号识别，相关商标、产品图和版权归北通及原权利方所有；项目不使用北通官方 Logo 或标语作为自身品牌标识。

| 设备系列 | 官网产品 ID | 使用图片 | 本地文件 |
| --- | ---: | --- | --- |
| 鲲鹏70 / KP70C 系列 | 64 | 产品详情第 2 张 | `device-kp70c.jpg` |
| 盘古 / PG01A | 61 | 产品详情第 2 张 | `device-pangu.jpg` |
| 鲲鹏20 精英版 / KP20EB | 65 | 产品详情第 4 张 | `device-kp20eb.jpg` |
| 鲲鹏20 绝尘白 / KP20D | 50 | 产品详情第 2 张 | `device-kp20jcb.jpg` |
| 鲲鹏40 标准 / KP40A | 57 | 产品详情第 3 张 | `device-kp40.jpg` |
| 鲲鹏40 精英版 / KP40E | 66 | 官网产品列表横幅 | `device-kp40e.jpg` |
| 鲲鹏50 云翼白 / KP50B | 45 | 产品详情第 8 张 | `device-kp50b.jpg` |
| 鲲鹏50 星穹紫 / KP50C | 41 | 产品详情第 8 张 | `device-kp50c.jpg` |

来源接口：

```text
https://api.betopfun.com/betop.php?act=productList&lang=cn
https://api.betopfun.com/betop.php?act=productDetail&token=<产品ID>&lang=cn
```

离线演示使用鲲鹏 70 6D 升级款的 790 × 684 产品照片，图下注明演示机型。已连接设备按扫描到的型号显示产品图。官网缺少独立图片的联名或限定款使用对应系列图，未知型号显示通用线框。
