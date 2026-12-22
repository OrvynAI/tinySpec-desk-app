# 新版 BLE Runtime 与 App 高速升级

2026-12-21。协议来源：固件项目的 `Docs/IAP_BLE_TRANSPORT.md`、`Docs/WIRELESS_APP_UPDATE.md`、IAP `0.3.1+ble512.r2m`、Runtime r90/API1.56 及完整 hello v162。来源为当日工作树构建，非公开 SDK 新版本；软件不引用相邻 checkout、机器路径或固件 Python 模块，仍独立构建。

## 通道选择与兼容

复用桌面现有更新页、布局选择、下载/本地导入、包哈希与头部/RAM预检、进度事件及独占升级锁。不新增第二套升级入口，不修改仪器布局、IAP或Runtime固件版本。

| 目标 | 能力发现 | 数据及结果 |
| --- | --- | --- |
| 新版 IAP Runtime | 专用IAP服务的RESULT特征 `c0ffee54-494e-5953-5045-434941500003`、NOTIFY | 1024 B块，原VALUE按MTU分片；仅WRITE(0x12)可无应答，结果通知 |
| 原版 IAP Runtime | 没有RESULT特征 | 带应答分片与原READ结果查询 |
| r90 ble-v2 Runtime App | 原tinySpec服务的 `c0ffee00-0054-494e-5953-504554530005`，WRITE/NOTIFY | 1024 B块、OIAP帧及结果通知，仅WRITE(4)可无应答 |
| 旧Runtime/legacy App | 没有高速特征 | 原`...0004`入口、236 B块、带应答写入和READ结果查询 |

选择在打开连接和发现服务时确定。无应答属性不可用时保留带应答分片；片长为实际MTU减3且最多244 B，MTU23时20 B。旧App入口的236 B数据包仍依赖足够的MTU，不能把新特征的小MTU支持扩展为旧固件已支持。

新路径先打开通知流，再订阅特征，完整命令按序发送。每次只允许一条完整命令在途，App通道用异步锁串行化从发送到实际设备回应的全过程。设备回应按服务UUID、特征UUID、帧类型、命令、序号和CRC匹配；较大回应按20 B通知累积解析，忽略其他服务/特征、旧序号和坏CRC。不靠固定延时猜测Flash是否完成，不在超时后重放变更命令或切换另一入口。

## BOOT与完成状态

IAP BOOT只接受原VALUE特征上的匹配序号、成功且空payload的indication。RESULT上的成功帧、READ结果、其他命令或旧序号都不能授权启动；RESULT可明确拒绝失败状态。

等待BOOT时不并发READ同一特征，避免CoreBluetooth把indication交给未完成的读取。收到回调后保持连接，等设备自行重启断开后才关闭会话，避免客户端主动断开早于外设收到ATT确认、取消RTC交接。失败或超时释放连接；不重复BOOT猜测结果。

App COMMIT仍使用Runtime原有校验及延迟重启，桌面收到成功结果后显示重启阶段，等待设备主动断开。重启断开与Runtime/App实际运行是不同证据；升级页继续提示重新连接核对状态，不把断开本身视作启动验收。IAP写入前新增设备描述中的型号/唯一身份检查，并在载荷加载后再次确认同一身份。

正常桌面App安装继续要求更新版本；没有为同版本重刷绕过该检查。新增的整包硬件测试是默认忽略的显式验收入口，可选择已校验本地包同版本重刷，运行前必须提供设备ID、唯一身份及USB验证端口。

## 验证结果

- r90高速适配阶段 `cargo test --workspace --locked --offline`：54项通过，15项需要设备的测试默认忽略。其中通知测试覆盖MTU23分包、长查询、错误码、其他服务、旧序号、坏CRC、BOOT假成功与超时。
- 桌面Vue/TypeScript生产构建与现有交互测试通过。既有植物记录测试的 `Buffer.slice()` 会共享并污染原夹具，改为复制到独立Uint8Array；未更改产品记录行为。
- macOS/CoreBluetooth原生Rust链路，IAP `0.3.1+ble512.r2m`、Runtime r90、完整hello v162、ble-v2：
  - App 343093 B，传输、校验提交及等待重启14.304 s；随后通过USB只读核对同一仪器，App有效、运行、自动启动均为true。
  - Runtime 1574288 B，传输、校验、BOOT indication及等待设备重启60.150 s；随后USB只读确认同一仪器已进入r90。
  - 两项写入均使用桌面实际Rust传输代码、桌面本地包解析器和哈希/布局/RAM检查，不以Python升级工具的结果代替桌面原生验证。USB只用于独立核验启动状态，未用来传输此次Runtime或App载荷。
- 初次硬件测试因CoreBluetooth UUID大小写未打开目标，写入前停止，已统一匹配；初次App传输已通过，但辅助USB读在重启枚举期间超时，改为有限的只读等待后重新完整测试通过。这些失败不计作最终成功。
- 首次前端构建使用宿主内置Node时因原生模块Team ID限制失败，改用独立标准Node构建通过；未修改系统安全设置或依赖原生模块签名。

本次为USB供电、当前未标定设备的一次桌面原生整包验收。GUI按钮到IPC的完整交互、Windows真机、实际MTU23全程、无应答能力缺失的实板、断线/掉电恢复、已标定保护边界及功耗仍待验证。没有制作或发布安装包，不将源码测试称为已分发桌面版本。原始日志保存在被Git排除的本机输出目录，不纳入公开源码。

## 显式实板复测

先用桌面可导入的统一固件包或SDK包准备匹配载荷。以下环境变量由本机操作者填写，不在源码中保存真实设备标识：

```sh
export TINYSPEC_TEST_FIRMWARE=/path/to/verified-firmware.zip
export TINYSPEC_TEST_BLE=SELECTED_NATIVE_BLE_ID
export TINYSPEC_TEST_SERIAL=SELECTED_DEVICE_SERIAL
export TINYSPEC_TEST_PORT=SELECTED_USB_PORT
cargo test -p tinyspec-studio --locked hardware_ble_fast_app_reflash -- --ignored --nocapture
# 先使仪器进入IAP恢复驻留，再单独运行：
cargo test -p tinyspec-studio --locked hardware_ble_fast_runtime_reflash -- --ignored --nocapture
```

测试不会替用户选择另一台仪器，也不自动切换USB重刷。正常离线工作区测试不会执行这两项Flash写入。


## 后续：r91全蓝牙自动切换及启动核验

当前实现已进一步接通全BLE闭环。固件来源为2026-12-21工作树r91/API1.56、IAP0.3.1+ble512.r2m、完整hello v162；仍为ble-v2 profile/boot1414742917。旧段落描述原先的IAP驻留入口，新增流程如下：

1. 更新页扫描可同时选择Runtime蓝牙或已驻留IAP设备。Runtime模式先从只读BLE快照或既有v3接口核对型号、唯一身份、启动布局、API/RAM，完整校验所选Runtime载荷。目标必须r91+，否则在模式切换前拒绝，避免写入不能自动返回BLE的旧Runtime。
2. BLE高速特征命令12获取版本1和10秒有效的临时票据，绑定当前连接代际；命令13确认。Runtime协作停止App后保存一次性BLE返回标记，走原RTC维护契约重启进IAP。只准备/取消不失效或擦除任何镜像。
3. 桌面等待设备自行断开，扫描IAP候选，连接后重新读取唯一身份及启动契约；只有同一仪器才继续。CoreBluetooth UUID大小写不影响匹配；若平台ID变化，也必须凭协议身份匹配，不能只按名称选择。失联/超时不重放切换指令、不使用USB回退。
4. 在原IAP保护预检、前缀边界、CRC/镜像校验和BOOT indication流程完成后，等待设备主动断连。r91依一次性标记回到蓝牙；App不兼容时保留Runtime独立恢复服务。
5. 桌面经BLE命令14取得192 B快照（info60+identity44+description60+app28），校验同一UID、实际Runtime版本、API、RAM、布局及App状态，成功才返回runtimeStarted。App无效或未运行时明确提示继续装配套App，不伪报App已启动。高速App安装也优先使用该独立快照，避免空App恢复时依赖App查询回调。

实板采用桌面与硬件测试共用的**同一个生产编排函数**。根据用户授权，先经USB一次性引导安装r91和配对完整App；正式测试不提供USB端口，从Runtime蓝牙开始，自动进入IAP、重连、更新1575936 B Runtime并经BLE验证启动，**73.903秒**。最终r91、App valid/running均为true。USB线仅保留供电，没有做拔线电池测试。首次快照容量/对齐预检错误在模式切换前停止，修复并以纯BLE完成最终安装，不将失败算作成功。

最新工作区回归为56项通过、16硬件项默认忽略；另外显式全BLE闭环实板1项通过，前端生产构建和交互回归通过。未做Windows真机、GUI按钮至IPC的自动化验收、实际MTU23全程、掉电或睡眠功耗测试。没有制作桌面安装包，公开SDK仍需按独立发布流程维护；本次使用可导入的配套r91本地统一包。

全BLE复测不设置USB环境变量：

```sh
export TINYSPEC_TEST_FIRMWARE=/path/to/verified-r91-or-newer.zip
export TINYSPEC_TEST_BLE=SELECTED_NATIVE_BLE_ID
cargo test -p tinyspec-studio --locked hardware_ble_only_runtime_chain -- --ignored --nocapture
```

此入口会实际写入显式选择的仪器，正常离线测试不会执行。原始日志在本机Git排除目录，公开文档不保存实际设备标识。
