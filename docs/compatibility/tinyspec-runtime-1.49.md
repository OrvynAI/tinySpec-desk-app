# TinySpec 三链路兼容性

协议来源为固件仓库提交 `2ba237d`（2026-12-18），Runtime r24 / API 1.49，hello v126，目标 tinyspec-c3。依据 `Docs/SDK_API.md`、`Docs/HOST_SDK.md`、`runtime/main/runtime_main.c`、`runtime/main/wifi_discovery.c` 和 `include/runtime_api.h`。旧版本协议记录保留在此前的 BLE 和公共查询兼容文档。

## 发现及连接

| 链路 | 发现机制 | 身份验证 |
| --- | --- | --- |
| USB | 枚举 ESP32-C3 原生 USB Serial/JTAG VID 303A / PID 1001 | OIAP v1 读取 0x04 产品描述和 0x01 Runtime 信息，连接时重新核对序列号 |
| Bluetooth LE | tinySpec 广播名称或服务 UUID | 公共 Runtime v3 查询 0x04、0x01 和 0x66，较旧 GATT 使用原有探测流程 |
| Wi-Fi STA | DNS-SD `_tinyspec._tcp.local.`（TXT serial、SRV 地址和端口） | HTTP 0x04、0x01，核对 TXT 序列号 |
| Wi-Fi AP | 本机已连接 192.168.4.0/24 时探测 192.168.4.1 | 同 STA |

桌面启动即并行扫描，断开时周期刷新，每 15 秒检查。扫描结果按链路显示，同一台物理仪器可以有多个连接入口。选择后只创建一个独占测量会话。仪器必须启用对应无线服务，Wi-Fi 和 BLE 服务的切换仍由仪器 App 管理。

## 共享命令

- USB OIAP v1、BLE v3 和 Wi-Fi 二进制 HTTP 共用 0x5E 六类 96 字节缓存读数，0x66 进行能力协商。已连接仪器通过同一驱动解析光谱、颜色、照度、UV、ALS、频闪。
- 0x65 读取电源，0x67 / 0x81 读取和提交全量版本化设置，0x82 管理自主记录，0x84 分段读取频闪波形。记录游标、设置中未修改的字段和波形快照标识保持原设备语义。
- 0x68 参数为固定页面 ID 0–12，成功响应为空，表示请求排队。切换无线页面时当前链路可能在回复前关闭；根据新链路扫描结果判断切换状态。
- 较旧 BLE 固件继续使用原 GATT 采集、管理协议。旧 Wi-Fi 固件可使用 `/api/live` 测量缓存，旧 USB 的可用指标由实际查询响应决定。

## 验证记录（2026-12-18）

测试仪器，Runtime r24，API 0x10031，hello v126。确认三个链路均连接到同一序列号。

| 验证项 | 结果 |
| --- | --- |
| macOS ARM64 USB 自动枚举、身份校验、六类测量 | 通过 |
| macOS ARM64 BLE 自动发现、公共 v3 身份、六类测量、管理读取与切页 | 通过 |
| USB 与 BLE 并行自动扫描 | 通过 |
| USB 0x68 切 Wi-Fi 页面 | 通过 |
| 手机 Redmi 8A 连接仪器 AP、ADB 直接 HTTP 查询、六类缓存与管理读取 | 通过 |
| Studio Rust Wi-Fi 会话（通过手机 ADB HTTP 转发）读取六类数据、电源和设置 | 通过 |
| Wi-Fi 0x68 切回 BLE | 页面实际切换并被 BLE 扫描确认；原 HTTP 响应随链路断开 |
| 真实 STA DNS-SD 扫描 | r24 旧路由器不可达，r32 配置当前网络后实机通过 |
| Windows x64 / ARM64 传输和驱动 Cargo 交叉检查 | 通过，Windows 真机验收待完成 |
| Windows x64 NSIS 安装与启动 | Windows 10、Windows 11 虚拟机通过，见 [Windows 桌面验收](windows-desktop-0.1.0.md) |
| macOS 桌面 Rust 工作区单元测试、Vue/TypeScript 发行前端构建 | 通过 |

未进行设备标定写入、设置持久修改、固件升级或记录启动。真机已经是 API 1.49，无需重新烧录。

## 硬件测试入口

```sh
cargo test -p tinyspec-transports --test hardware usb_discover_and_measure -- --ignored --nocapture
cargo test -p tinyspec-transports --test hardware ble_discover_and_measure -- --ignored --nocapture
cargo test -p tinyspec-transports --test hardware wifi_discover_lan -- --ignored --nocapture
TINYSPEC_TEST_IP=192.168.4.1 cargo test -p tinyspec-transports --test hardware wifi_measure -- --ignored --nocapture
cargo test -p tinyspec-studio auto_scan_usb_and_ble_together -- --ignored --nocapture
```

Wi-Fi AP 硬件测试也可用 `TINYSPEC_TEST_ENDPOINT` 指向本地转发端口，由连接仪器热点的 Android 手机传输 HTTP。

## Runtime 1.50 多 Wi-Fi 配置

2026-12-18 测试仪器已安装 r32 / API 1.50（0x00010032）、hello v127。设备设置页可通过 USB、BLE 或 Wi-Fi 添加、列出、删除最多三个保存网络，并请求自动连接。固件从旧的单网络 NVS 记录迁移，连接成功的网络优先尝试，连接失败时自动尝试下一配置。密码不进入列表响应或 Studio 本地配置。

本次用已有网络和新配置迁移验证，仪器成功连接当前局域网。Studio 的 DNS-SD 扫描发现该地址并通过 0x04 核对同一序列号，随后直接通过 Wi-Fi 读取六类测量、电源及设置，前述 STA 待验收项已通过。

现场验证自动回退：临时保存不存在的开放 SSID 作为首位（共三项），触发恢复后约 5.6 秒成功连接有效的已保存网络，该网络自动升为第一优先项。测试后立即按 SSID 删除临时配置，原有两条配置保留。由 BLE 返回 Wi-Fi 页后，仪器也会自动连接该网络。
