# TinySpec 公共查询与 SDK 发布源

Runtime API 1.42、profile 1414742889 新增公共查询回调。设备的 USB、Wi-Fi 和 BLE 复用同一 Runtime 分发及原有缓存。桌面保持现有 BLE 采集协议 v1、设备管理协议 v2，另在「仪器查询」读取协议 v3。旧 Runtime/App 不支持 v3 时，原有采集仍然可用。

## 查询范围

| 操作码 | 数据 |
| --- | --- |
| 01–04、40 | Runtime、芯片与 RAM 身份、启动信息、设备描述、App 状态 |
| 50、51、53 | 板级诊断、运行统计、当前背光 |
| 55–58 | 同帧原始/重建光谱、完整光质、模型诊断、独立植物光缓存 |
| 5B、5E–61 | 显示设置、传感器缓存、按键、电源采样信息、标定系数 |

操作码均为十六进制。支持带一个参数的 5E，其余无线查询需要空参数。固定曝光、主动无线扫描、植物光模式切换、设置写入以及刷写操作是独立入口。USB 的固定曝光由公共分发执行，BLE 保留原有固定曝光协议。植物光缓存需要仪器进入植物光测量模式。玻璃对比是仪器 App 的内部状态，当前协议没有定义读取。

- Wi-Fi 使用 `POST /api/query`，二进制 body 为操作码和可选参数。响应采用 `[3, op, status, 0]` 加 USB 查询载荷。
- BLE 使用现有测量特征 `…0002`。请求为 `[3, sequence, op, offsetLE16, token, args...]`，首包 offset 为 0，token 等于首包 sequence，后续包复用 token。回复回显前六个字节，追加状态、保留零字节、总长度（u16 LE）和两个保留零字节，再跟最多 200 字节。请求新快照或读取波形会替换先前快照。
- 数据结构依据相邻固件仓库中 `include/runtime_sensor.h`、`runtime/main/runtime_main.c`、`apps/hello/src/{ble_console,wifi_setup}.c`。光谱及光质独立读取时可按设备时间戳和标定 ID 对齐。

## SDK 发布与 App 安装

桌面分别查询官方 GitHub `OrvynAI/tinySpec`、Gitee `orvyn/tinySpec` 的稳定 Release，以及标签中 `firmware/runtime-build.json`、`firmware/app-package.json`。SDK 标签、Runtime 和 App 版本分别显示。Wi-Fi 安装从选定 SDK 标签下载 `firmware/hello.xapp`，核对 SHA-256、设备版本、App ID、RAM 和能力，再通过仪器 Runtime 的无线 App 升级入口发送。仅支持更新 App，Runtime 和 IAP 保持既有专用安装流程。

2026-12-15 查询时两个发布源均为 `v1.0`，GitHub 标签清单为 Runtime r6、App v94。已连接测试仪器此前 USB 实测为 Runtime r14、App v106。这个 SDK App 对该机属于降级，桌面拒绝安装。
