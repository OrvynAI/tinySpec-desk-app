# TinySpec macOS BLE

## 协议来源

对照固件仓库提交 `dad802b1e2f09a90ac7d0bd79add99724e3b834b` 的 `Docs/BLUETOOTH.md`、`apps/hello/src/ble_console.c`、`runtime/main/wireless_ble.c`、`include/runtime_sensor.h`、`apps/hello/src/spectrum_display.c` 和 `tools/tinyspec.py`。

- 固件的采集广播可只包含名称 `tinySpec`。macOS 扫描接受该名称或协议服务 UUID，连接后要求服务内具有可读且支持响应写入的采集特征，再以成功匹配的 v1 请求响应确认协议身份。
- 服务 UUID 为 `c0ffee00-0054-494e-5953-504554530001`，特征 UUID 为 `c0ffee00-0054-494e-5953-504554530002`。
- 只使用 kind 1、offset 0 读取最新完整缓存。先写 5 字节，再轮询长读，匹配请求回显。成功响应 104 字节，未就绪返回 `-6`。GATT 长读由 macOS 处理。协议不要求通知。
- 驱动解码设备时间戳、曝光、标志、增益及原始通道。界面采用与设备 RAW 模式相同的 12 个标称波长位置。数据单位为 counts，连接线用于显示采样点的相邻关系。设备重建的 SPD 和辐射单位目前不经此 BLE 接口传输。
- 主机每约 250 ms 轮询，并按会话内设备时间戳去重。断线后释放会话、清空曲线。重连按本机 CoreBluetooth UUID 重新扫描并校验，旧响应的序号用于初始化新请求序号。

协议 fixture 为按上述帧布局生成的合成 104 字节样本（`tests/fixtures/protocol/tinyspec-ble-spectrum-v1.bin`）。用它验证小端序、请求回显、帧长、错误码和通道映射。会话模拟测试覆盖主动断开、掉线、缓存去重、32 位时间戳回绕以及重连复位。

## 桌面布局

设备连接区和测量图分开，图表保留带单位的轴、原始样点和可展开明细。外观可覆盖系统偏好，浅色和夜间主题采用独立的对比度与图表配色。布局取法参考 [OceanView 光谱采集](https://www.oceanoptics.com/software/oceanview/)、[Grafana 曲线视图](https://grafana.com/docs/grafana/latest/visualizations/panels-visualizations/visualizations/time-series/) 和 [Apple 深色模式](https://developer.apple.com/design/human-interface-guidelines/dark-mode)。

## 平台范围

macOS Apple Silicon 构建、应用启动和 CoreBluetooth 扫描已验证。Windows、TinySpec Flex 和微信端 BLE 尚未验收。

## 2026-12-15 真机验收

在 macOS 15.3.1（Apple Silicon）使用打包后的 Tauri 应用测试。仪器 Runtime API 1.36，原 App 为 hello v97。通过 USB 双读备份原 App 尾槽，临时 App 基于固件提交 `b39ea54`，启动直接进入原有 Bluetooth 页，BLE 采集实现沿用该固件。真机观察到：

- CoreBluetooth 发现 `tinySpec` 并连接，桌面时间戳持续推进，曲线、曝光和增益来自设备采集帧。
- 冻结时保留当前设备时间和曲线，恢复后立即读取近期新帧。主动断开清除曲线与读数，重新连接同一台设备后又收到新帧。
- 通过 USB 恢复 App 时，桌面端检测到非主动断线、清除读数并显示可重连。原 App 包重新安装，USB 回读确认 v97 有效、运行中且允许自动启动。测试和恢复均通过 App 尾槽安装，未更新 Runtime、IAP 或校准参数。

## 实时指标扩展

桌面在光谱采集间隙轮询 kind 5（颜色）、kind 6（照度）、kind 2（紫外）和 kind 4（频闪摘要），每项独立处理时间戳、错误和过期状态。优先采用颜色帧内有效、带标定 ID 的 TCS3448 millilux；无有效 TCS 值时显示有效的 LTR390 照度并标明来源。紫外保留原始计数、曝光及饱和状态。Ra 解码保留有符号值、重建/直出标志和诊断标记。

频闪 kind 4 显示主频、调制深度和固件分析状态。旧 FD_STATUS 按位值显示。按钮通过 kind 7 分块读取并核对同一时间戳及总样本数，波形横轴使用样本序号，避免将独立获取的摘要采样率套到另一帧。在本机 API 1.36 及核对的固件源码中，频闪采集由仪器开启频闪优先模式才会刷新。正常使用时保持 BLE 已连接，再切到仪器的频闪页；该模式与光谱采集共用传感器，可能暂停光谱和颜色更新。

真机复验使用同一台 USB 连接的 TinySpec（Runtime API 1.36），测量数据走 macOS BLE。官方 CLI 与桌面均读到了颜色帧、TCS3448 照度以及 UV/LTR390 返回的不可用状态。示例桌面读数为 29.05 lx、7463 K、CIE x/y 0.3024 / 0.3102、Ra 97.78，数值用于确认显示路径。频闪通过临时 App 交替启用既有两种 Runtime 采集模式，BLE 命令和响应格式沿用量产实现。当前光源被判定为信号不足，界面不显示无效频率，并成功读取了同一快照的 512 个波形样本。UV 正常正值及 LTR390 照度回退仍待带该传感器的设备实测。设备设置与自主记录待补接口见 [BLE 管理接口](tinyspec-ble-management.md)。

## 桌面相对光谱估算

BLE GATT v1 提供原始计数。桌面同时显示原始通道柱状图，并使用独立 Rust 光学核心估算相对谱。算法 `tinyspec-nominal-bandwidth-pchip-v1` 使用固件提交 `dad802b1e2f09a90ac7d0bd79add99724e3b834b` 中 `runtime/main/color_rendering.c` 的十个可见通道有效带宽和低信号阈值。按带宽修正后做保形三次插值及峰值归一化，范围 407–748 nm，网格 1 nm。该网格仅用于绘图，不代表光学分辨率。主机估算未应用仪器逐台标定，也不使用仪器内置 CNN 重建谱。饱和、截幅、弱信号或数据缺失时，仍可查看原始通道而不显示估算曲线。

## 仪器页面在桌面端的读数

以固件提交 `dad802b1e2f09a90ac7d0bd79add99724e3b834b` 的 `include/runtime_settings.h`、`include/runtime_sensor.h` 和 `apps/hello/src/spectrum_display.c` 为依据。桌面将 Wi-Fi 与 Bluetooth 仪器连接页合并为蓝牙连接区，色度和诊断入口独立于仪器本身的隐藏设定。色度图的边界数据源自同一提交的 CIE 1931 2° 色匹配数据，数据许可随桌面应用打包。

| 页面 | 桌面数据来源 |
| --- | --- |
| 光质 | 颜色帧上报的 Ra 与来源标记、色温及 TCS3448 照度。R1–R14、EML、CS、Duv 和 PAR 来自独立光质缓存，当前 BLE 采集接口未暴露。 |
| CIE 1931 色度、采集诊断 | 颜色帧中有效的 x/y、白点距离、显色参考温度、所选通道计数、诊断状态及时间戳。旧帧缺少扩展字段时留空。 |
| 频闪 | 频闪摘要及独立快照波形，包括有效频率、调制深度、标称采样率、采样量、窗口和峰带能量。旧 FD_STATUS 仍按原语义显示。 |
| 紫外 | BLE 原始计数、增益及积分时间。主机按固件 `shse_uv_calibration.h` 计算等效计数及日光 UVI 估算，只在模型的实测等效计数区间报告 UVI。 |
| 植物光、玻璃对比 | 页面列出仪器字段。植物光模型结果和玻璃对比结果尚未接入当前 BLE 链路。 |
