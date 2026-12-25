# 桌面安装包 COS 发布

桌面软件与 TinySpec 固件共用腾讯云 COS 桶 `tinspec-1391837347`（`ap-guangzhou`），使用独立的 `software/` 前缀，不修改 `firmware/`。每次正式软件发行同时发布到GitHub、Gitee 两仓 Release 和 COS；任一渠道未核验完成，整次发行仍未完成。单独同步源码不触发二进制发布。

固定入口：<https://tinspec-1391837347.cos.ap-guangzhou.myqcloud.com/software/latest.json>。

桌面软件更新优先查询此入口。仅 GitHub 和 Gitee 的发行版及附件核验完成后才能更新清单。

## 发布内容和契约

每版在 `software/releases/vMAJOR.MINOR.PATCH/` 保存三个独立安装包及同一份 `SHA256SUMS.txt`，与GitHub、Gitee 两仓附件逐字节一致：

- `macos-arm64/<原始文件名>.dmg`
- `macos-x64/<原始文件名>.dmg`
- `windows-x64/<原始文件名>.exe`（NSIS）
- `checksums/SHA256SUMS.txt`

版本目录不可覆盖；失败重试复用同一个冻结目录、发行号和文件，不重新构建替代已发布文件。内容发生变化时使用新版本。客户端、源码和公开清单中不保存 COS 凭据。

`latest.json` 包含 `schema: tinyspec.software-index.v1`、`product: XANJEE TinySpec Studio`、`channel: stable`、`latest` 和 `releases`。`latest` 指向正式版本 `id`；尚无发布时可为 `null` 且 `releases` 为空。未知 schema 应拒绝解析。每条发行记录包含：

| 字段 | 含义 |
| --- | --- |
| `id` | 与GitHub、Gitee 两仓相同的 `vMAJOR.MINOR.PATCH` |
| `public_commit` | 已审查公开源码完整提交号，不填写内部提交号 |
| `published_at` | UTC ISO 8601 冻结时间 |
| `notes` | 完整公开发行说明，含详细功能变更及中英安装、签名、公证说明 |
| `changelog` | 必填结构化详细更新说明，见下文；直接嵌入每条发行记录 |
| `validation` | 各平台实际验证结果、依赖、未完成验收与限制 |
| `artifacts` | `macos-arm64`、`macos-x64`、`windows-x64` 三个对象 |
| `checksums` | 校验文件对象 |

每个文件对象包含 `filename`、`key`、`url`（匿名 HTTPS）、`size`（字节）和 `sha256`（小写十六进制）。清单保留历史记录。macOS 当前使用 ad-hoc 签名、未经 Apple 公证；不能把哈希下载校验视为签名或安装验收。

## 中英文详细更新说明（每次发行必填）

每个版本的 `releases[]` 必须内嵌简体中文（`zh-CN`）和英文（`en`）两套完整说明，包括 `notes`、`validation` 和 `changelog`，不能只写“优化体验”“修复问题”或仅给外部链接。根据上一正式发行到本次已测试源码的实际差异逐项整理，覆盖所有用户可见功能、行为变化和重要修复。安装说明不能代替功能更新说明；GitHub、Gitee 两仓 Release 与 JSON 的变更内容须一致。

`changelog` 从 UTF-8 JSON 文件通过 `prepare --changelog` 读入，冻结到 `release.json`，发布时原样进入 `software/latest.json` 的对应历史记录：

- 所有用户可读文本使用 `{"zh-CN": "中文说明", "en": "English description"}`，两种语言都必须非空且含义、细节与验证状态一致。版本号、分类枚举、平台标识及下载元数据保持语言无关。
- `summary`：本版目的和主要变化，使用上述双语对象。
- `changes`：非空数组。每项必须有 `category`（`added` 新增、`improved` 改进、`fixed` 修复、`changed` 行为变更、`removed` 移除）、`title`、`details`、`scope`、`validation`。
- `details`：具体更新了什么、入口和操作方式、与旧版相比的变化、用户获得的结果；修复项说明触发条件及修复后的行为。
- `scope`：适用页面、平台、设备型号、固件版本和传输链路；无设备要求时明确写出。
- `validation`：该项实际通过的测试及未验证范围，区分已实现、已测试和待真机验证。
- `known_issues`：已知问题、影响和可用规避方法；无已知问题可为空数组，不代表全部平台均已验收。
- `upgrade_notes`：升级要求、权限、依赖、数据兼容性、设置迁移和需用户执行的操作；无额外操作可为空数组。

`known_issues`、`upgrade_notes` 均为双语文本对象数组；没有对应事项时使用空数组。每项变更共用一个 `category`，其余文本逐字段提供双语，确保同一项变化的两种语言始终配对。

以下仅为说明字段的示例，不代表该版本已发布或线上验证通过：

```json
{
  "summary": {
    "zh-CN": "增加桌面安装包 COS 分发，统一管理各平台下载与版本校验。",
    "en": "Add COS distribution for desktop installers with versioned downloads and checksum verification."
  },
  "changes": [
    {
      "category": "added",
      "title": {
        "zh-CN": "桌面安装包 COS 版本管理",
        "en": "Versioned desktop installer distribution on COS"
      },
      "details": {
        "zh-CN": "正式发行同时分发 macOS ARM64、macOS Intel x64 和 Windows x64 NSIS 安装包及校验文件。用户可通过版本清单获取下载地址、字节数和 SHA-256。上传工具逐文件匿名下载校验成功后才更新最新版本入口，保留历史版本。",
        "en": "Each release distributes macOS ARM64, macOS Intel x64 and Windows x64 NSIS installers with a checksum file. The version index provides download URLs, byte sizes and SHA-256 hashes. The publisher verifies every anonymous download before updating the latest index and retains historical releases."
      },
      "scope": {
        "zh-CN": "桌面发行流程；不依赖仪器型号、固件或连接方式。",
        "en": "Desktop release workflow; independent of instrument model, firmware and transport."
      },
      "validation": {
        "zh-CN": "本地模拟测试覆盖上传顺序、失败重试、历史文件保护和清单校验；真实 COS 权限、线上下载和平台安装尚未验证。",
        "en": "Local simulated tests cover upload ordering, retries, historical file protection and index validation. Live COS permissions, public downloads and platform installation remain unverified."
      }
    }
  ],
  "known_issues": [
    {
      "zh-CN": "尚未提供客户端自动更新入口。",
      "en": "An in-app automatic update interface is not yet available."
    }
  ],
  "upgrade_notes": [
    {
      "zh-CN": "下载后与 SHA256SUMS.txt 核对，macOS 首次安装方式见本版本完整发行说明。",
      "en": "Verify the download against SHA256SUMS.txt. See the full release notes for first-time macOS installation instructions."
    }
  ]
}
```

工具拒绝缺失任一语言、空译文、空变更列表或字段不完整的发行记录。字段检查不能判断说明是否完整准确，发布前仍须按实际源码差异审阅，不把计划功能或未通过的实测写成已完成。

## 操作顺序

1. 按 [AGENTS.md](../AGENTS.md#发行版与安装包) 完成版本、构建、最终 DMG 签名与架构检查和平台验收。审查公开说明与验证记录，禁止包含凭据、内部地址和个人信息。
2. 使用 Python 3 冻结三个最终文件及清单（以下路径均为示例，换成实际已验收产物；`PUBLIC_COMMIT` 为已审查公开提交）：

   ```sh
   python3 tools/publish_software_cos.py prepare \
     --version v1.2.3 --public-commit "$PUBLIC_COMMIT" \
     --macos-arm64 '/release/XANJEE_1.2.3_aarch64.dmg' \
     --macos-x64 '/release/XANJEE_1.2.3_x64.dmg' \
     --windows-x64 '/release/XANJEE_1.2.3_x64-setup.exe' \
     --notes /release/notes.json --validation /release/validation.json \
     --changelog /release/changelog.json \
     --output /release/cos-stage-v1.2.3
   ```

   `notes.json` 和 `validation.json` 各自是包含 `zh-CN`、`en` 的双语文本对象，内容可包含 Markdown 和换行；`notes` 中两种语言都须包含完整更新与安装说明。`changelog.json` 使用上述结构。GitHub、Gitee 两仓发行说明从相同双语内容整理。

   输出目录必须不存在。工具生成 `release.json` 和 `SHA256SUMS.txt` 并复制安装包。工具检查版本文件名、目标集合及哈希，二进制内部版本、架构和签名仍由前述发行验收负责。
3. 将冻结目录中的三个安装包及 `SHA256SUMS.txt` 上传到GitHub、Gitee 两仓 Release，核对标签、提交、附件大小及 SHA-256，并确认公开附件匿名下载。该阶段失败时保留目录，修复后继续同版发布。
4. 在 TinySpec 已有的私有 COS 工具环境中执行上传，复用其服务器私有配置与官方 `cos-python-sdk-v5`。将本工具及冻结目录传入该环境；配置路径通过参数提供，不写入仓库。`COS_CONFIG` 指向已有私有配置（含 `secret_id`、`secret_key`、`region`、`bucket`），不得输出其内容。

   ```sh
   python3 publish_software_cos.py publish \
     --stage /release/cos-stage-v1.2.3 --config "$COS_CONFIG" \
     --repositories-verified
   ```

   `--repositories-verified` 是操作者对第三步已完成的声明，工具不自动查询GitHub、Gitee 两仓 API。每次仅允许一个发布任务操作此入口，由发布环境串行执行；工具在提交前检查清单是否变化，但不提供分布式锁。服务器地址和凭据路径沿用私有运维配置，不公开。
5. 工具先检查冻结文件，上传不存在的对象（禁止覆盖），逐个匿名流式下载核验大小与 SHA-256，最后追加历史并更新 `latest.json`，匿名核验清单内容与响应头。已有对象仅在哈希一致时复用；拒绝改写已记录版本或将 latest 降级。退出非零时发行未完成，使用原冻结目录排查重试。
6. 最终报告同时列出GitHub、Gitee 两仓 Release 状态、COS 清单、三个安装包的 COS 下载地址、大小和 SHA-256，以及未完成的真机验收。

清单响应使用 `Content-Type: application/json; charset=utf-8`、`Cache-Control: no-cache, max-age=0, must-revalidate`。版本文件使用长期不可变缓存。只对所需对象开放匿名读取，写入保持鉴权，不要求开放整个桶。首次上传若匿名访问失败，先修复对应前缀读取策略，再重试；不得绕过校验更新清单。若未来网页或小程序直接访问，另行验证 CORS 和合法域名。

## 本地验证

```sh
python3 -m unittest discover -s tests/release -v
python3 tools/publish_software_cos.py --help
```

本地测试不访问真实 COS，也不代表线上权限、下载或安装通过。此工具只依赖 Python 标准库进行冻结；上传额外依赖发布服务器已配置的官方 COS SDK。软件构建和测试不依赖相邻硬件 checkout 或该私有服务器。
