# XANJEE TinySpec Studio

TinySpec 系列仪器的配套软件。目录规划和模块边界见 [AGENTS.md](AGENTS.md)。

## 启动桌面端

macOS 开发需要 Xcode Command Line Tools、Rust stable、Node.js 22.13+ LTS 和 pnpm 11。在仓库根目录运行：

```sh
pnpm install --frozen-lockfile
pnpm --filter @xanjee/desktop tauri dev
```

## 连接仪器

1. 启动桌面端后自动扫描 USB、Bluetooth LE 和 Wi-Fi。USB 直接使用 Type-C 数据线，BLE 需进入仪器 Bluetooth 页，Wi-Fi 需电脑和仪器位于同一网络或电脑已连接仪器热点。首次使用按系统提示允许蓝牙和本地网络访问。
2. 选择对应设备并连接。实时光谱按仪器的标称通道中心显示原始计数，读数区显示设备时间、积分时间、增益和饱和状态。
3. 用「冻结曲线」检查一帧或展开通道明细。恢复实时后立即显示最近收到的新帧。「外观」提供跟随系统、浅色和夜间模式，并记住本地选择。
4. 连接后可从侧栏切换仪器页面。切换无线连接页可能使当前链路断开。点击「断开」释放连接，桌面端会继续扫描可用链路。

公共协议和三链路兼容性见 [TinySpec Runtime 1.49](docs/compatibility/tinyspec-runtime-1.49.md)。

## 构建与测试

```sh
pnpm --filter @xanjee/desktop build
cargo test -p device-core -p optics-core -p measurement-service -p tinyspec-driver -p tinyspec-transports
pnpm --filter @xanjee/desktop tauri build --debug --bundles app
```

最后一条命令生成位于 `target/debug/bundle/macos/` 的 macOS `.app`，内置前端静态资源和蓝牙用途声明，独立于 Vite 开发服务器运行。

实时测量还包括照度、相关色温、CIE x/y、Ra、紫外原始计数和频闪摘要。可按需读取设备最近一次缓存的频闪原始波形。旧固件的 BLE 管理协议仍保留兼容入口，API 1.49 则通过统一命令读取和管理设备。

连接支持管理协议的仪器后，在工作台底部打开「设备设置与自主记录」，点击「读取设备」。保存设置或记录配置后，桌面端会另发读取请求核对生效值。下载导出为 JSON。启动记录前先拔除仪器的 Type-C 线并保持开机，记录期间 BLE 会断开，按仪器按键或重新接入 Type-C 后可回连下载。

Runtime API 1.50 及以上支持最多三个保存 Wi-Fi 网络。在「设备设置与记录」中读取、添加或移除网络，并请求仪器按优先顺序连接。密码仅用于提交到仪器，不保存在 Studio 本地配置中。

### macOS 安装包

每次桌面发行提供独立的 Apple Silicon（ARM64）和 Intel（x64）DMG，以及 Windows x64 安装包。在 macOS 上从仓库根目录执行：

```sh
pnpm install --frozen-lockfile
rustup target add aarch64-apple-darwin x86_64-apple-darwin
APPLE_SIGNING_IDENTITY=- pnpm --filter @xanjee/desktop tauri build --target aarch64-apple-darwin --bundles dmg
APPLE_SIGNING_IDENTITY=- pnpm --filter @xanjee/desktop tauri build --target x86_64-apple-darwin --bundles dmg
```

两个 DMG 分别位于 `target/aarch64-apple-darwin/release/bundle/dmg/` 和 `target/x86_64-apple-darwin/release/bundle/dmg/`。签名检查、安装验收和GitHub、Gitee 两仓上传步骤见 [发行版与安装包](AGENTS.md#发行版与安装包)。

### Windows x64 安装包

在 Windows 上安装 Microsoft C++ Build Tools（含 Windows SDK）、Rust stable、Node.js 和 pnpm 后，在仓库根目录运行：

```sh
pnpm install --frozen-lockfile
pnpm --filter @xanjee/desktop tauri build --target x86_64-pc-windows-msvc --bundles nsis
```

macOS 上可以使用 `cargo-xwin`、LLVM（`clang-cl`、`lld-link` 和 `llvm-rc`）及 NSIS（`makensis`），将这些工具加入 PATH 后执行：

```sh
rustup target add x86_64-pc-windows-msvc
cargo install --locked cargo-xwin
XWIN_ARCH=x86_64 pnpm --filter @xanjee/desktop tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc --bundles nsis
```

安装包位于 `target/x86_64-pc-windows-msvc/release/bundle/nsis/`。Windows 配置使用当前用户安装和中英文安装界面。已安装 WebView2 的电脑可离线安装；缺少 WebView2 时安装器需要联网下载运行库，首次离线安装需预先准备对应架构的 WebView2 离线安装程序。

## 开源许可证

本项目采用 [MIT License](LICENSE)。第三方色度数据遵循其原有的 [BSD-3-Clause 许可证](apps/desktop/public/colour-data-license.txt)。

公开源码：[GitHub](https://github.com/OrvynAI/tinySpec-desk-app) · [Gitee](https://gitee.com/orvyn/tinyspec-desk-app)。

## 新版蓝牙高速升级

现有更新页自动适配IAP 0.3.1的Runtime高速通道和r90 ble-v2的App高速通道，保留旧固件兼容入口。macOS原生Rust实板验证：343 KB App约14.3秒、1.57 MB Runtime约60.2秒（传输、校验与等待重启），随后已核对启动状态。使用与实际布局及RAM配对的SDK/统一固件包。源码实现与实测范围见[BLE高速升级](docs/compatibility/tinyspec-ble-fast-update.md)；安装包发行独立管理。

Runtime r91 起可在更新页直接选择处于蓝牙页的仪器，自动进入IAP、重连更新并通过蓝牙核验Runtime启动，全程无需USB通信；需选择配套r91或更新的固件包。原生实板完整闭环约73.9秒（1.58 MB Runtime），详见上述兼容记录。

## 安装包 COS 管理

每次正式发行将三个桌面安装包和校验文件同时发布到GitHub、Gitee 两仓 Release 与腾讯云 COS，按版本保存并在校验后更新固定清单。工具、清单契约及操作顺序见 [COS 发布说明](docs/SOFTWARE_COS.md)。软件配置中可管理启动更新检查与固件提醒。
