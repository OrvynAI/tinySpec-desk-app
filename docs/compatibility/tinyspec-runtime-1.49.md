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


### 2026-12-18 按页面采集与频闪 BLE 验收

- 频闪页只续订 `0x63` 的 `0x08`（FD）掩码、读取频闪指标及手动/首次进入的波形快照。退出测量页后的旧窗口不再续订，窗口期限为 2 秒，刷新目标间隔 750 ms。光谱总览保留本页显示的指标卡片。色度、显色、紫外、植物、玻璃、蓝光、闪光、红外及管理页面根据实际功能申请采样。
- `pnpm --filter @xanjee/desktop test:sampling` 覆盖 13 个页面、光谱读数等待中切页、已停用页面的后台续订以及返回光谱页。前端 TypeScript/Vite 构建与 Rust workspace 测试通过。macOS ARM64 本地 Debug App 构建通过。
- Runtime r42 / hello v137 实板，通过 Studio 原生 Rust BLE 驱动执行 `ble_page_sampling_flicker` 验收。由光谱页切至频闪页后 28 次调度状态采样覆盖 11.25 秒，远程掩码均为 8、光谱缓存时间戳始终为同一值，频闪缓存时间戳更新 28 次，读取完整 512 点波形。返回光谱页恢复采集。设备本地掩码为 12（FD 与自动背光 ALS）。当时光源上报低信号，实际有效频率与调制深度未验收。桌面原生 UI 自动化读取超时，真机记录由同一 Rust BLE 驱动完成。

## Runtime 1.52 设备设置核对

依据固件工作树基线提交 `e77e32f` 及其本地 Runtime r42 / API 1.52 配套源码，核对了 `include/runtime_settings.h`、`include/runtime_ir.h`、`runtime/main/runtime_main.c`、`apps/hello/src/main.c` 和热点设置页。以下为桌面实现状态，真机回归待验证。

| 设置 | 设备同步方式 |
| --- | --- |
| 电量数字、蓝光比例、自动及手动背光、待机、启动页、双击记录、HOLD 窗口、Ra 来源、界面语言和电池开机确认 | Runtime 设置 v7，写入后独立读取核对。启动值 8 表示恢复上次页面，固定启动页使用基础页面 ID。 |
| 循环页可见性与顺序 | 色度和色温／显色各有开关，其他可隐藏的基础页使用固件允许的掩码，USB、BLE 和 Wi-Fi 共用。蓝牙是连接页内的标签。 |
| 光谱峰值、红外页可见性与位置 | 使用 0x88。红外页位置独立于基础页面排列，显示开关与插入位置共用一字节。 |
| 蓝光筛查与闪光测量页 | 更新后的 Runtime 以 0x88 类别 2 和 3 提供三链路读写。蓝光默认可见，闪光保留原有设备偏好。旧 Runtime 的闪光页可继续经 HTTP 设置。仪器端长按翻页独立应用两项偏好，两页仍位于玻璃页对应的顺序位置。 |
| Wi-Fi 扫描 | 通过 0x86 由仪器启动扫描，轮询首条结果，再读取最多 16 个接入点。桌面可选列表显示 SSID、信号强度、信道及加密状态。 |

### 高速红外波形查询扩展（开发中）

- 配套固件通过 Runtime `0x69` 提供完整的 64 点 FIFO 检测波形，按设备 `RuntimeIrReading` 定义解析，采样周期 2002 μs。主机每约 80 ms 请求一次（实际间隔取决于链路），无后台光谱轮询。仪器端与桌面端显示同一检测器的波形、峰值和背景；主机冻结波形时仍续订采集。
- 请求续订 1 秒采集窗口，退出页面或断连后自动到期。仪器 IR 页的独立需求仍然有效。启用仪器页面自动同步时，确认高速协议后切到仪器 IR 页。旧固件在能力检查失败后沿用普通光谱监测。
- 新协议源码位于固件仓库 `include/runtime_api.h`、`runtime/main/runtime_main.c`、`runtime/main/board_sensor.c`，数据布局沿用 `include/runtime_ir.h`，详见固件 `Docs/SDK_API.md`。尚待真实 USB、BLE 和 Wi-Fi 连接下验证刷新速率、两端同时显示及退出恢复。

### 测量页面数据一致性核对

依据固件提交 `e064df8` 的 `include/runtime_sensor.h`、`runtime/main/runtime_main.c`、`apps/hello/src/spectrum_display.c` 及对应页面算法源码。

- 实时相对光谱优先读取 `0x55` 的 964 字节快照，同一响应内包含 96 字节原始读数和 868 字节标定光谱。核对时间戳、曝光和饱和状态，使用设备 380–780 nm 的 401 个 U16 相对强度值，除以 65535，并保留模型及标定 ID。无有效标定光谱时显示原始通道。标定光谱峰值采用设备绘图的 8 nm 波长节点。
- 蓝光筛查仅使用时间戳一致的颜色和光谱帧。紫外 UVI 使用当前固件日光模型，实测等效计数范围之外标明未经验证的外推。
- 色度读取颜色缓存，显色读取 `0x56`，植物光读取 `0x58`，玻璃读取相同的 `0x55` 光谱及颜色、UV 缓存。诊断光谱执行相同的有效性检查。频闪波形查询失败后清除旧波形。
- 红外与闪光保留各自设备查询及旧固件兼容逻辑。设备设置及升级页不涉及标定光谱计算。

此次完成前端 TypeScript/Vite 构建及 13 页面采样测试。已定位本地 Rust 工具链（见 AGENTS.md），按本次要求未继续执行新增快照回归测试及 Rust 工作区测试。三链路逐页与仪器屏幕数值的真机对照待验收。

## Runtime 1.54（r56 / hello v150）：完整页面排序与 PPFD 低功耗自主记录

依据固件工作树基线提交 `e064df8` 上的 Runtime r56 / API 1.54（`0x00010036`）/ hello v150 源码（`include/runtime_api.h`、`include/runtime_recorder.h`、`include/runtime_settings.h`、`runtime/main/recorder.c`、`runtime/main/runtime_main.c`、`runtime/main/settings_store.c` 与 `Docs/SDK_API.md`），适用机型 tinyspec-c3。

### 完整页面排序（`0x8D`）

- 公共命令 `0x8D` 通过 USB OIAP、BLE v3 与 Wi-Fi HTTP 共用，按 `0x66` 能力位图探测（管理能力标志位 6）。空参数读取全部 13 个页面 ID（0–12）；传入 13 字节完整排列写入并回读校验，保留页面可见性与启动页。
- 不支持 `0x8D` 的旧固件保持原有 10 项设置协议及红外页偏好（`0x88` 类别 1），蓝光筛查（10）与闪光测量（11）标记为由固件控制位置。

### PPFD 低功耗自主记录（`0x82` 操作 4 / 5）

- 植物光页面先校验 Runtime Identity API 版本 `>= 0x00010036` 与 `0x82` 能力位，再通过只读 `0x82 [5, 0, 0]` 探测实际 PPFD 记录支持并显示仪器 Flash 已存记录数、容量与预计留存时长。
- 启动低功耗记录发送 `0x82 [4]`（`RECORDER_PLANT_RUN`），仅在非 USB 连接且非 USB 供电时启用，执行前核对当前连接 ID 与设备序列号；仪器熄屏断无线并每 60 秒唤醒采样、按相邻有效样本梯形积分累计 64 位 DLI 并立即写入 Flash。
- 读取仪器记录分页调用 `0x82 [5, batch, row]`（`RECORDER_PLANT_READ`），校验 364 字节固定响应头（`interval_s=60`、`flush_samples=1`、`gain_milli=0`）、游标推进、总条数一致性及 64 位 `dose_micro`（`dose_micro_lo` + `dose_micro_hi`），导入本地历史会话并在图表与明细表以会话经过时间（`+Hh Mm Ss`）展示，支持 CSV 导出（附带 `elapsed_ms` 与 `source=device`）。
- 协议夹具 `tests/fixtures/protocol/tinyspec-plant-recorder-v1.bin` 为基于 Runtime r56 / API 1.54 `RuntimeRecorderResponse` + `RuntimePlantRecord`（364 字节）构建的 Rust/TypeScript 共用合成样本，覆盖 64 位 `dose_micro` 超过 `2^32` 场景（`dose_micro_lo=7`、`dose_micro_hi=1` → `4294.967303 mol/m²`）。

### 验证状态

- 已实现并通过主机测试：Rust 全工作区单元测试、前端生产构建（`vue-tsc` + `vite build`）、13 页面采样测试、RTC 测试与 PPFD 记录协议/导入/持久化/CSV 测试。
- 待真机验收：由于固件 r56 / hello v150 尚未烧录至实板，USB/BLE/Wi-Fi 三链路下的 `0x8D` 排序持久化、`0x82` PPFD 启动/低功耗采集/断电后读取及电池供电限制校验待实机验证。
