# XANJEE TinySpec Studio 开发指南

本仓库是 TinySpec 系列仪器的软件仓库，产品暂名 XANJEE TinySpec Studio。桌面端采用 Tauri 2 + Vue 3 + TypeScript，原生侧使用 Rust。微信小程序拥有独立入口和平台适配。设备驱动按产品插件化，光学算法维护为独立 Rust 库。

硬件与固件仓库位于 `../Xanjee-tinySpec`。开发时可查阅其协议、源码和实测记录。软件构建、测试和运行须能独立完成，禁止依赖相邻 checkout、机器绝对路径或固件私有模块。跨仓修改需有明确任务授权。

## 产品目标

- 桌面目标为 Windows 10/11 和 macOS，分别规划 x64、ARM64 构建。最低系统版本、各架构上的驱动及设备兼容性以发布矩阵和真机验证为准。
- 微信小程序独立构建和发布，首选评估现有 BLE 测量链路。按机型、固件、系统和微信基础库验证权限、连接和数据吞吐。
- 桌面端和小程序的核心测量、分析与本地记录离线可用。桌面支持简体中文和英语，界面文案统一走 i18n，专业仪器界面支持浅色和深色主题。
- 设备范围为 TinySpec、TinySpec Flex 与未来 XANJEE 设备。按具体型号、固件版本和传输链路记录支持状态。
- 桌面基础版安装包目标 10 MB，完整版 20 MB。按单架构、发行构建统计，Windows 的统计口径排除 WebView2 离线运行库。记录安装器依赖与首次离线安装条件。版本的功能差异和体积以实际发布产物为准。

## 目标目录

按功能落地创建目录和清单，首个可运行模块落地时再加入相应工作区配置。下图描述目标结构。

```text
.
├── AGENTS.md
├── Cargo.toml                    # Rust 工作区
├── pnpm-workspace.yaml           # TypeScript/前端工作区
├── apps/
│   ├── desktop/
│   │   ├── src/                  # Vue 页面、状态、i18n、Tauri 客户端
│   │   └── src-tauri/            # Tauri 命令、权限、系统集成、打包
│   └── wechat-miniprogram/
│       └── src/                  # 小程序页面、本地存储、微信 API 适配
├── crates/
│   ├── optics-core/              # 独立数值算法及其输入输出类型
│   ├── device-core/              # 驱动接口、能力模型、设备会话
│   ├── transports/               # 桌面 BLE、串口等传输实现
│   ├── drivers/
│   │   ├── tinyspec/             # TinySpec 型号识别、协议和数据映射
│   │   └── tinyspec-flex/        # Flex 协议确认后创建
│   └── measurement-service/     # 采集、分析、本地记录用例
├── packages/
│   ├── contracts/               # 跨端数据 schema、TS 类型及版本说明
│   └── protocol-ts/             # 小程序所需的纯 TS 协议编解码
├── tests/
│   └── fixtures/
│       ├── protocol/            # Rust 与 TS 共用的协议样本
│       └── optics/              # 光谱、标定输入和期望结果
└── docs/
    └── compatibility/           # 固件、设备、平台和传输验收矩阵
```

## 依赖与运行边界

- 桌面调用链为 Vue → 类型化 Tauri IPC → Rust 测量服务 → 设备会话及光学核心。由 Tauri 宿主组装服务、注册驱动和注入传输。Vue 通过功能级命令控制测量，避免把裸设备指令暴露给页面。Tauri 权限按窗口和功能最小化，采集流要有明确的取消和缓冲策略。
- `device-core` 定义驱动探测、能力查询、会话生命周期、采集及错误契约。驱动插件默认静态注册到桌面宿主。每个型号插件负责设备识别、版本协商、帧解析及能力映射；传输层负责连接、收发和断开。设备选择基于协议返回的身份和能力，界面按能力启用功能。动态加载和第三方驱动 ABI 需独立设计。
- `measurement-service` 依赖核心接口，负责采集、标定选择、调用算法和记录的编排。驱动与分析核心保持独立，平台存储通过宿主提供的接口接入。断连、超时和取消须释放会话及订阅，重连须重新确认设备身份和能力。
- `optics-core` 可通过 Cargo 单独构建与测试。算法接收显式的测量输入、单位和标定参数并返回数值及有效性。禁止依赖 Tauri、设备 I/O、文件系统、网络、全局可变状态或页面状态。保存和导出时区分设备上报值与主机计算值，保留算法版本及标定标识。
- 小程序调用链为微信页面 → 小程序采集逻辑 → 微信 BLE 适配与 `protocol-ts`。共享协议语义、数据契约和测试样本。小程序初期可展示经实测确认的设备上报指标，主机算法移植先评估 Rust/Wasm 在目标环境的兼容性、体积和性能，再决定接入方式。各端对同一算法结果使用共用的参考样本及误差容限。
- 跨端契约集中在 `packages/contracts`，用 schema 与样本验证 Rust 和 TypeScript 实现。明确波长、光谱量、时间、单位及缺失值语义，保留数据格式版本。读取旧记录时按版本解析，未知能力保持可诊断。

## 固件对接与验收

- BLE 优先核对固件仓库的 `Docs/BLUETOOTH.md` 及对应固件实现。串口和 OIAP 参考固件 `README.md` 的协议扩展及 `tools/device_console/`。光学指标可从 `Docs/SENSORS.md`、`Docs/COLOR_RENDERING.md` 和相应算法、数据记录追溯。移入的软件协议说明和样本须标明固件提交或发布版本、来源及适用机型。
- 对未确认的 Flex 协议、采集能力和标定格式，先记录待验证项。测量会话须将设备身份、协议版本和能力与采集数据关联。设备写入、标定写回和固件升级需分别实现显式入口及目标身份校验。
- 协议变更用共用样本覆盖正常帧、截断或坏帧、未知版本，以及必要的拆包或重组。算法变更使用可追溯参考数据和明确容差覆盖正常值与无效输入。平台交付前分别验证真机的发现、授权、采集、断开与重连，验证离线测量和无设备时的本地记录浏览。
- 文档、兼容矩阵和发布说明应区分规划、已实现及已实测状态。真实设备样本入库前移除密钥和个人信息，记录参数或参考数据的授权来源。

## 桌面界面

- 以测量任务组织页面。连接控件、当前设备与链路状态放在同一区域，主区域优先显示光谱和采集读数。宽窗口使用侧栏，窄窗口保持同样的操作顺序并允许纵向滚动。
- 保留浅色、夜间和跟随系统三种外观，主题选择本地保存。共用语义色变量表示背景、图表、交互、警告和连接状态，状态同时使用可读文本。主要文字与所在表面的对比度至少为 4.5:1；验证两套主题中的图表、键盘焦点和错误提示。
- 图表须显示单位、采样点和数据来源。设备上报、主机计算、旧帧和冻结帧分别使用明确状态。提供不依赖颜色或指针悬停的数值查看方式。记录、比较、导出等后续功能可随各自入口实现后加入界面。

## 发行版与安装包

- Windows 单独构建安装包时，默认使用 x86-64（x64）NSIS `--bundles nsis`。仅在明确要求其他格式或架构时调整。

- 每次发布均创建一个新版本的 Release，采用 `vMAJOR.MINOR.PATCH` 标签。按语义化版本规则递增版本号（常规修复递增 PATCH），同步更新桌面端 `package.json`、Tauri 配置、应用 Cargo 清单及受影响的锁文件。仅向 GitHub 和 Gitee 推送同名发行标签，明确指定已审查的公开提交为标签目标。已发布版本不覆盖重发，修复后递增版本。
- 每次发行从已审查的公开提交（或其对应且构建输入相同的已测试源码）构建 Release 安装包。每次必发三个独立安装包：macOS Apple Silicon（ARM64）DMG、macOS Intel（x64）DMG 和 Windows x86-64（x64，64 位）NSIS 安装包。三个包均须包含本次版本的前端及原生程序，不使用历史产物、Debug 包或开发服务器。安装包保留在构建目录或发布附件区，不提交到源码仓库。

  macOS ARM64 和 Intel x64 DMG 安装包（在 macOS 构建）：

  ```sh
  pnpm install --frozen-lockfile
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  APPLE_SIGNING_IDENTITY=- pnpm --filter @xanjee/desktop tauri build --target aarch64-apple-darwin --bundles dmg
  APPLE_SIGNING_IDENTITY=- pnpm --filter @xanjee/desktop tauri build --target x86_64-apple-darwin --bundles dmg
  ```

  Windows x64 NSIS 安装包（在 Windows 构建）：

  ```sh
  pnpm install --frozen-lockfile
  pnpm --filter @xanjee/desktop tauri build --target x86_64-pc-windows-msvc --bundles nsis
  ```

  在 macOS 交叉构建 Windows 安装包时，使用 README 中的 `cargo-xwin`、LLVM 及 NSIS 环境：

  ```sh
  XWIN_ARCH=x86_64 pnpm --filter @xanjee/desktop tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc --bundles nsis
  ```

- 分别核查 `target/aarch64-apple-darwin/release/bundle/dmg/`、`target/x86_64-apple-darwin/release/bundle/dmg/` 和 `target/x86_64-pc-windows-msvc/release/bundle/nsis/` 的本次产物，确认版本、目标架构、体积及 SHA-256，生成涵盖三个安装包的 `SHA256SUMS.txt`。每个安装包需在对应系统和架构上完成安装和启动验证，记录实际签名、公证、系统兼容性及 WebView2 依赖状态；无法完成的真机或平台验收须明确记录，禁止宣称已通过。
- 使用各仓库支持的 Release API、CLI 或发布界面，仅在 GitHub 和 Gitee 创建本次版本发行记录，并将同一套 macOS ARM64 `.dmg`、macOS Intel x64 `.dmg`、Windows x64 NSIS `.exe` 和 `SHA256SUMS.txt` 上传到两个公开仓库。发行说明包含版本、变更内容、支持平台、测试结果、安装依赖、已知限制和安装包校验信息；公开说明及附件须经过隐私检查。
- 发布后核对两个公开仓库的标签与 Release、附件文件名、字节数及 SHA-256，并确认 GitHub、Gitee 发行页面及安装包可匿名访问和下载。若构建、上传、权限或发布验证失败，保留已成功的结果并排查重试；必要产物或任一公开仓库发行未完成时，明确报告剩余事项。最终报告版本号、公开提交号、测试结果、公开源码与发行状态，以及三个安装包的下载地址。

### COS 二进制同步（每次发行必做）

- 桌面安装包与 TinySpec 固件共用 COS 桶 `tinspec-1391837347`（`ap-guangzhou`），软件使用独立前缀 `software/releases/<version>/`，固定入口为 `software/latest.json`，不得修改固件前缀。完整契约与操作见 [docs/SOFTWARE_COS.md](docs/SOFTWARE_COS.md)。
- 每次正式发布，将同一冻结版本的 macOS ARM64 DMG、macOS Intel x64 DMG、Windows x64 NSIS 安装包及 `SHA256SUMS.txt` 同时发布到GitHub、Gitee 两仓 Release 和 COS。先使用 `tools/publish_software_cos.py prepare` 冻结产物，GitHub、Gitee 两仓使用该目录内的文件；GitHub、Gitee 两仓核验完成后使用 `publish` 上传 COS 并最后更新清单。
- 复用 TinySpec 服务器私有配置与官方 COS SDK，配置路径从参数提供；不得将凭据、私有服务器地址或私有路径写入仓库、客户端或公开清单。发布环境串行执行，逐文件从匿名 HTTPS 地址核验字节数和 SHA-256，再更新并读回清单及响应头。历史文件禁止覆盖，失败重试沿用原发行号和冻结目录。
- 每次新版必须在 COS JSON 的对应发行记录内嵌简体中文（`zh-CN`）和英文（`en`）双语的详细结构化 `changelog`，按上一正式版本至本次的实际差异逐项说明新增功能、改进、修复、行为变更和移除项。每项写明具体内容、使用入口、适用平台/设备/固件/链路及实际验证范围；同时列出已知问题、升级要求和兼容性影响。GitHub、Gitee 两仓发行说明与 JSON 内容保持一致，不以笼统描述或外链代替功能说明。`notes`、`validation` 及 `changelog` 的所有用户可读文本均使用 `zh-CN` / `en` 对象，两种语言内容与验证状态保持一致。`prepare --changelog` 必填，发布工具拒绝缺失语言、空译文、空变更列表或缺失字段，契约见 COS 发布文档。
- GitHub、Gitee 两仓 Release 或 COS 任一未核验完成，不得宣称整次发行完成。最终报告增加 COS 清单与三个安装包下载地址；无法完成的验收如实说明。仅同步源码时不触发 COS 发布。

### macOS 临时签名与首次安装

- 当前 macOS ARM64 和 Intel x64 发行版统一使用临时签名（ad-hoc signing）。通过 `APPLE_SIGNING_IDENTITY=-` 让 Tauri 在制作 DMG 前完成应用签名；无需 Apple Developer ID 证书或 Apple 公证。临时签名满足 Apple Silicon 的代码签名要求，但没有 Apple 认证的开发者身份，Gatekeeper 仍可能阻止首次打开。参考 [Tauri macOS 签名文档](https://v2.tauri.app/distribute/sign/macos/#ad-hoc-signing)。
- 每次发布前分别只读挂载两个最终 DMG，对包内实际分发的 `XANJEE TinySpec Studio.app` 执行签名检查，并用 `lipo -archs` 确认主程序架构分别为 `arm64` 和 `x86_64`。两个应用的签名验证均须成功且显示 `Signature=adhoc`。签名后不得修改应用内容，若需要修改，须重新构建签名并生成 DMG，再计算最终文件的 SHA-256。

  ```sh
  codesign --verify --deep --strict --verbose=2 "$app_path"
  codesign --display --verbose=4 "$app_path"
  ```

  `app_path` 为从最终 DMG 挂载卷中取得的实际 `.app` 路径。

- 每次更新两个公开仓库的 Release 说明时，均须包含当前签名及公证状态、SHA-256 校验方式与以下首次安装说明，简体中文和英语均提供。若未来切换 Developer ID 签名及公证，须同步更新对应说明和构建验收要求。

  1. 从项目官方发行页面下载与 Mac 匹配的 DMG（Apple Silicon 选 ARM64，Intel 选 x64），并与本次 `SHA256SUMS.txt` 中的对应 SHA-256 比较（终端可运行 `shasum -a 256 "安装包文件名.dmg"`）。校验不一致时停止安装并重新下载。
  2. 双击 DMG，将 `XANJEE TinySpec Studio.app` 拖入「应用程序」（Applications），再从应用程序文件夹打开。
  3. 本版本采用临时签名且未经 Apple 公证。如果 macOS 因无法验证开发者而阻止打开，确认来源和校验和后，可进入「系统设置 → 隐私与安全性」（System Settings → Privacy & Security），找到刚才被阻止的应用，选择「仍要打开」（Open Anyway），并按系统提示确认。受组织管理的 Mac 可能限制此操作。若出现签名校验失败、应用已损坏或恶意软件警告，应停止安装并反馈问题。
  4. 按测量所需的功能授予蓝牙、局域网访问权限。更新应用后系统可能要求再次确认权限。参考 [Apple 安全打开应用说明](https://support.apple.com/zh-cn/102445)。

- 安装及发行说明不得要求关闭 Gatekeeper、SIP，或全局放宽 macOS 安全设置。发行包的用户首次打开体验须按实际 macOS 版本验证并记录。
