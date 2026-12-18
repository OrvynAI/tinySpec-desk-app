# Windows x64 桌面验收

2026-12-18 在 macOS ARM64 交叉构建 XANJEE TinySpec Studio 0.1.0 Release，目标 `x86_64-pc-windows-msvc`，使用 Rust、cargo-xwin 0.25.0、LLVM/LLD 21.1.8、Windows SDK 10.0.26100 和 NSIS 3.13。

## 安装包

- `XANJEE TinySpec Studio_0.1.0_x64-setup.exe`，3,373,533 字节（3.22 MiB），安装程序包含 x64 应用。
- SHA-256 `bed6cc9272908041b3a1b42867edb04550c37874149eea35f34c77d419a4151d`。
- 当前用户安装，中英文安装界面；运行依赖 WebView2。缺少运行库时安装器联网下载，首次离线安装需预先安装 WebView2。
- 此次安装包未进行 Authenticode 签名。

## 虚拟机测试

在 QEMU/KVM x64 虚拟机中使用同一份安装包，通过只读 ISO 传入并在 Windows 内核对 SHA-256。两台 VM 均已经登录本地测试账户。

| 验证项 | Windows 10 企业评估版 LTSC（19044） | Windows 11 企业评估版（26300） |
| --- | --- | --- |
| 安装包 SHA-256 | 一致 | 一致 |
| NSIS 静默安装 `/S` | 退出码 0 | 退出码 0 |
| 安装版本 | 0.1.0 | 0.1.0 |
| 应用启动、WebView2 工作台显示 | 通过 | 通过 |
| 无设备状态实时光谱页面 | 通过 | 通过 |
| 英文切换、CIE 1931 页面、深色主题 | 通过 | 通过 |

首次启动均出现 Windows Defender 防火墙网络访问提示，本次关闭提示，保留现有网络权限。Windows 10 VM 的系统评估许可证已过期；Windows 11 完成首次系统配置后进入桌面。

虚拟机没有连接真实仪器。Windows USB、BLE、Wi-Fi 真机发现、测量、断连与重连，ARM64 安装包，以及缺少 WebView2 时的首次离线安装仍待验收。

验收日志与截图保存在本次构建目录 `target/windows-validation/`，包括 `win10-smoke.json`、`win11-smoke.json`、`win10-workbench.png`、`win11-running.png` 以及两台系统的 `*-theme.png`。
