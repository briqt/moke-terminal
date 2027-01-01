# 参与 Moke Terminal

[English](CONTRIBUTING.md) · **简体中文**

## 反馈

欢迎反馈问题和提出建议，每一条都会看。

本项目不接受外部 Pull Request：合入的代码需要长期维护，因此只合入我们自己编写的代码。如果你已经有了解决思路，欢迎写在 Issue 里；也可以按许可证自行 fork 和修改。

- **问题反馈**：请提供复现步骤、预期与实际表现、所用的平台及系统版本，以及相关服务器或代理的能力。
- **标签**：Issue 按 `bug`、`enhancement`、`question` 分类。改动随预览版发布后，对应 Issue 标记 `released-in-rc` 并保持开放，待正式版发布或反馈者确认后关闭；不打算实现的需求以「不打算做」（not planned）关闭。

请勿在 Issue、日志或截图中包含密码、私钥、令牌及其他敏感信息。

## 目录结构

| 路径 | 内容 |
|---|---|
| `app/` | Android 应用：Jetpack Compose 界面、会话宿主，以及文件、通知、Keystore 等系统能力（Kotlin） |
| `terminal-view/` | 终端视图：绘制、手势与文字输入，改自 Termux（Java） |
| `core/` | 共用 Rust 内核：Android 上编译为 `libmoke_core.so`，桌面平台上链接进应用 |
| `netbridge/` | 内置网络：Tailscale 节点、代理与 mosh 的 UDP 中继（Go） |
| `webviewer/` | 文件预览与文本编辑页面（JavaScript），构建产物已入库，位于 `app/src/main/assets/viewer/` |
| `windows/app/` | Windows 应用：WinUI 3 界面（C#） |
| `windows/native/` | Windows 宿主，编译为 `moke_win.dll`：终端绘制、文字输入、剪贴板，以及供应用调用的 [C 接口](windows/native/INTERFACE.md)（Rust） |
| `windows/installer/` | Windows 安装程序脚本 |
| `macos/` | macOS 应用：AppKit 界面（Swift）与打包脚本 |
| `linux/` | Linux 应用：GTK 4 与 libadwaita 界面（Rust）与打包脚本 |
| `scripts/` | 构建、校验与巡检脚本，Windows 的在 `scripts/windows/` |

`core/crates/` 中的模块：

| 模块 | 内容 |
|---|---|
| `moke-vt` | 终端状态、输入编码、滚屏历史与查找，基于 libghostty-vt |
| `moke-glyph`、`moke-text` | 框线等图形字符的形状；链接与路径识别 |
| `moke-ssh`、`moke-mosh`、`moke-telnet` | 各协议实现，SFTP 在 `moke-ssh` 中 |
| `moke-sync` | 备份加密与恢复规划 |
| `moke-domain` | 主机、路由、tmux、文件传输、网络、存储记录与检查更新的规则 |
| `moke-kernel` | 会话、端口转发、文件传输、存储与网络的运行时 |
| `moke-pty` | 桌面平台的本机伪终端 |
| `moke-app` | 已保存的主机、登录、远端会话、上传与终端查找 |
| `moke-desktop` | 桌面命令、本机 Shell、系统 SSH 配置、设置与崩溃记录 |
| `moke-ffi`、`moke-bindgen` | Kotlin 绑定及其生成器（UniFFI） |

`scripts/verify-core-layering.py` 检查这些模块之间的依赖方向。

## 各平台构建

| 平台 | 构建环境 | 文档 |
|---|---|---|
| Android | macOS 或 Linux | 下文[构建条件](#构建条件)至[Release 构建](#release-构建) |
| Windows | Windows x64 或 arm64 | [windows/README.md](windows/README.md)（英文） |
| macOS | Apple 芯片的 macOS | [macos/README.md](macos/README.md#build)（英文） |
| Linux | Linux x64 或 arm64 | [linux/README.md](linux/README.md)（英文） |

## 构建条件

本节与随后三节构建 Android 应用。以下命令在仓库根目录执行，需要 Bash 4 及以上、GNU coreutils、Python 3.11 及以上、Git、curl、支持 xz 的 tar 与 unzip。macOS 自带 Bash 3.2，须另装新版，并在 `PATH` 中排在 `/bin` 之前。

- 使用 `.java-version` 指定的 **JDK** 和仓库自带的 Gradle wrapper。Gradle、Android Gradle Plugin 与 Kotlin 版本锁定在 `gradle/wrapper/gradle-wrapper.properties` 和 `gradle/libs.versions.toml`。
- **Android SDK 平台 37.2**、锁定的 Android Gradle Plugin 所需的 Build-Tools，以及 `scripts/ndk-version` 指定的 **NDK**。应用支持 Android 11 及以上，仅打包 `arm64-v8a`。
- **Rust**：安装 `core/rust-toolchain.toml` 指定的准确版本并添加 `aarch64-linux-android` 目标；Rust 依赖由 `core/Cargo.toml`、`core/Cargo.lock` 锁定。
- **Go**：安装 `netbridge/go.mod` 指定的准确版本：优先 `toolchain`，未声明时使用 `go` 行。网络构建脚本发现本机版本不符会报错，不会自动下载工具链。Go 依赖与 gomobile/gobind 由 `netbridge/go.mod`、`netbridge/go.sum` 锁定。
- **Node.js 与 npm**：仅修改 `webviewer/` 时需要。

设置 SDK、NDK 路径；若尚无 `local.properties`，创建并填写 SDK 路径：

```bash
export ANDROID_HOME=/path/to/Android/sdk
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/$(cat scripts/ndk-version)"
# local.properties: sdk.dir=/path/to/Android/sdk
```

两个 native 构建脚本均接受 `ANDROID_NDK_HOME` 或 `ANDROID_NDK`，前者优先。

## 终端引擎构建输入

宿主支持安装 Xcode 命令行工具的 Apple 芯片 Mac，以及安装 C 编译器的 x86_64 GNU/Linux。Android 目标为 arm64、API 30。Rust 默认启用 `vt`，将 libghostty-vt 静态链入内核库。宿主测试也需要相应的头文件与宿主静态库。

```bash
python3 scripts/vt/native.py fetch
(cd core && cargo fetch --locked)
```

获取脚本只下载缺失文件，默认缓存到 `build/vt-inputs`。将 `MOKE_VT_ROOT` 设置为绝对路径可在多个工作区共享缓存。[输入锁](scripts/vt/inputs.lock.json) 固定 Minisign 2.0.1、Zig 0.17.1、libghostty-vt 1.1.0、依赖包、许可来源与补丁。获取和构建时均先核对 SHA-256，再用锁定的 Minisign 验证 Zig、libghostty-vt 归档与上游校验清单的签名。构建时重新解压，核对 Zig 包哈希和许可元数据，应用补丁后核对修改文件与声明摘要。校验失败时删除受影响的缓存文件和对应签名，再重新获取。更新锁之前须核对上游来源。

构建使用 [simdutf 官方 9.2.1 发布包](https://github.com/simdutf/simdutf/releases/tag/v9.2.1) 覆盖内嵌源码，修复 GHSA-pw55-7mm7-cvhh 和 GHSA-2hcf-vh97-g9vq。该标签和提交未签名，输入锁固定 GitHub 发布页提供的 `singleheader.zip`、`simdutf.cpp`、`simdutf.h` 三项 SHA-256。待 libghostty-vt 内置这两项修复后移除覆盖。

离线复建时保留上述下载文件和 Cargo 缓存。第二条命令使用新项目目录和独立编译目录，逐字节比较 Android 内核库、Kotlin 绑定与声明。

```bash
CARGO_NET_OFFLINE=true bash scripts/build-rust-core.sh
bash scripts/verify-core-distribution.sh rebuild
```

Zig 通过 `--system` 从本机目录解析依赖。macOS 使用 `sandbox-exec` 禁止联网。Linux 允许非特权用户命名空间时使用独立网络命名空间。若系统禁用此功能，脚本会告警，此时只保证离线解析依赖。如需强制断网，请在禁用网络的容器中构建。

## 内核、内置网络与 Debug 构建

每次应用构建都需要 Rust 内核与 Go 内置网络的产物。先按[上文](#终端引擎构建输入)获取终端引擎输入，再执行：

```bash
bash scripts/build-rust-core.sh
bash scripts/verify-rust-core.sh check
(cd netbridge && go mod download)
bash scripts/build-netbridge.sh
bash scripts/verify-netbridge.sh check
./gradlew assembleDebug
```

上述脚本分别生成 `app/libs/rust-core` 与 `app/libs/netbridge.aar` 及其内容指纹。已验证且与当前输入一致的产物会直接复用，否则按锁定输入重新构建。Gradle 构建前核对生产源码、依赖锁、构建参数与产物摘要；产物缺失、陈旧或损坏时，须重新运行对应构建脚本，Gradle 不会自动重建。不要只复制产物而遗漏生成的指纹，也不要手工修改指纹。

修改 `webviewer/` 后，须重新构建已入库的产物，并与源码一同提交。产物与源码不符时，Gradle 会拒绝构建。

```bash
bash scripts/build-webviewer.sh
```

Debug APK 位于 `app/build/outputs/apk/debug/`。主字体与符号兜底资源已入库；中文默认使用系统字体，也可在字体管理中下载或导入其他字体。

## Release 构建

默认构建新版应用（`com.mokelabs.terminal`）。测试迁移时可加 `-Pmoke.edition=legacy` 构建旧版应用。两种构建共用输出目录，请依次运行，并在切换前复制需要保留的 APK。

```bash
./gradlew assembleRelease
bash scripts/verify-bundled-fonts.sh apk app/build/outputs/apk/release/app-release.apk
bash scripts/verify-core-distribution.sh apk app/build/outputs/apk/release/app-release.apk
bash scripts/verify-elf-alignment.sh apk app/build/outputs/apk/release/app-release.apk
```

APK 字体校验按内容核对随包资源，拒绝缺失、额外或内容不符的字体。另两项分别校验内核库与许可文本，以及全部原生库的 16 KB 对齐。Release APK 位于 `app/build/outputs/apk/release/`。发布签名通过 `MOKE_KEYSTORE`、`MOKE_KEYSTORE_PASSWORD`、`MOKE_KEY_ALIAS`、`MOKE_KEY_PASSWORD` 配置；本机未配置签名时会使用 debug 密钥，不能替代固定签名的公开发布包。

分发时须遵守 [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.zh-CN.md#分发义务) 中的许可与对应源码义务，包括 native 组件及其链接依赖。

## 测试与检查

```bash
./gradlew testDebugUnitTest lintDebug
./gradlew -Pmoke.edition=legacy lintDebug
(cd core && cargo test --workspace --locked)
(cd core && cargo clippy --workspace --all-targets --locked -- -D warnings)
python3 -I scripts/verify-core-layering.py
(cd netbridge && go test -race -count=1 ./...)
bash scripts/test-verify-rust-core.sh
bash scripts/test-verify-netbridge.sh
python3 -I scripts/test-ci-plan.py
python3 -I scripts/test-release-metadata.py
python3 -I scripts/test-release-assets.py
```

以上是 Android 与共用内核的检查，桌面应用的检查见 [windows/README.md](windows/README.md#checks)、[macos/README.md](macos/README.md#build) 与 [linux/README.md](linux/README.md#checks)。不带模块前缀的 Gradle 任务覆盖全部模块。Rust 测试链接 `scripts/build-rust-core.sh` 构建的宿主库，请先运行该脚本。Clippy 需在 `core/` 中执行 `rustup component add clippy` 安装。Go race 测试需要主机 C 编译器。

CI 根据拉取请求的改动选择平台。仅改动某个桌面应用时，CI 运行该平台的构建和共用检查。仅改动 Android 应用时，CI 省略桌面构建。仅改动文档和更新日志时，CI 只校验更新说明和版本。改动 Android 应用构建脚本或 Windows 应用项目文件时，CI 运行全部检查。文档与其他文件一起改动时，CI 按其他改动选择平台。文档包括各级目录下的 `README*.md`、`CONTRIBUTING*.md`、`SECURITY.md` 和 `docs/` 里的文件。许可文件、版权声明、更新日志和构建输入仍按各自规则检查。改动工作流、依赖锁文件或未识别的路径时，CI 运行全部检查。

在完整检查中，CI 并行构建 Rust 内核和 Go 内置网络，同时执行 Rust 测试、Clippy 与模块依赖方向检查。内置网络任务包含 Go race 测试。两项构建完成后，CI 组装 Debug APK，执行 JVM 测试与 Android Lint，再校验 APK 的随包字体、16 KB 对齐、内核库和声明文件。CI 还会以调试签名构建 Release APK 并执行同样的校验，旧版应用另跑一次 Android Lint。Windows 在 x64 与 arm64 上分别并行执行 Rust 和 C# 测试与安装包构建。构建完成后，各自安装、启动、覆盖安装并卸载应用。macOS 与 Linux 任务运行 `scripts/build-unix.sh`：测试桌面共用层与应用，在无屏幕环境下检查窗口，再构建、安装并启动安装包。Linux 安装包分 x64 与 arm64，在 Ubuntu、Debian 与 Fedora 上安装。推送到 `main` 时，还会在支持的最低版本 macOS 15 上安装 macOS 安装包。

`main` 快进时，CI 比较推送前后的两份代码。若头提交、基线、文件树和工作流相同，可沿用已通过的拉取请求检查。未受影响的检查可沿用推送前 `main` 的结果。每项沿用的检查均附原运行链接。依据不足时运行全部检查。只有 `main` 的构建写入共享缓存。独立重建在 `main` 上进行，覆盖 Android 内核库、Kotlin 绑定和声明文件。

Android 仪器测试工作流每周在模拟器上运行一次，也可手动启动。

安全巡检工作流每周检查 Rust、Go 和文件预览模块的依赖漏洞。推送到 `main` 的改动涉及受监测的依赖文件或巡检工作流本身时，也会触发检查。

联网执行 `python3 scripts/audit-vt.py` 可核对原生依赖的上游通告，覆盖 Zig 包和内嵌 C/C++。安全巡检也会执行该命令。遇到新增或修订的通告，请按锁定版本和目标架构评估后再更新 `scripts/vt-advisories.json`。公开通告源可能不完整。

`python3 -I scripts/bench-parser.py` 测量内核单线程解析终端输出的速度，不含绘制。输入为四类各 1 MiB 的生成数据，分别是纯文本、彩色文本、中文与整屏重绘，输出三轮的中位数。

发布要求 tag 指向的提交在 `main` 上通过完整的 CI 检查，能取到该轮构建摘要，且版本尚未发布过并高于所有已发布的正式版。同一 X.Y.Z 的预发布序号只能递增。更高版本的预发布不影响当前版本继续预发布或转为正式版。发布工作流要求 Rust 检查通过，比对安装包内核与独立构建的摘要，检查包名、正式签名、原生库和字体，并下载校验迁移所需的 v0.3.0 安装包。各桌面平台的任务从同一个 tag 构建并检查安装包，无法读取任何密钥。macOS 应用使用临时签名，其他桌面安装包未签名。全部文件先上传到草稿，文件齐全且 tag 仍指向所构建的提交时才公开。已公开的版本不会再改动：

| 平台 | 文件，均以 `moke-terminal-<tag>` 开头 |
|---|---|
| Android | `.apk` |
| Windows | `-windows-x64-setup.exe`、`-windows-arm64-setup.exe` |
| macOS | `-macos-arm64.dmg` |
| Linux | `-linux-x64.deb`、`-linux-arm64.deb`、`-linux-x64.rpm`、`-linux-arm64.rpm` |

此外还有 `release-notes.json` 与 `SHA256SUMS.txt`，每个文件都附构建来源证明。

## 代码约定

- 协议、连接规则、传输与存储数据放在 `core/`，各平台遵循同一套规则。`app/` 负责界面与 Android 系统能力，并实现 `terminal-view/` 的 `TerminalSession`、`TerminalEngine` 与 `DrawSource` 接口。`windows/` 负责 Windows 的界面、绘制与系统能力。
- 尽量减少对内置 Apache-2.0 模块 `terminal-view/` 的修改，必要改动在模块 README 中说明。
- 构建时会拒绝 `core/` 与 `netbridge/` 引入 GPL、AGPL 或 LGPL 依赖，可选用宽松许可的 Rust crate 除外。改动涉及 [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.zh-CN.md) 所列组件时，同步更新中英两版。
- 随 APK 提供的许可文本由构建脚本从 Rust、Go 与文件查看器依赖的锁定源码中收集。Android 库、字体与 `terminal-view/` 的文本在 `app/src/main/assets/notices/app.txt` 中维护，修改后须对照上游许可核对，并更新 `scripts/app-notices.sha256`。以下情况构建会失败：找不到组件自身的许可；组件没有版权行且未在 `scripts/notices.py` 中注明；其中登记的文件或版权行不见了；没有列出某个 Android 库的组名。这些检查不能发现缺少的每一份文件和上游的全部署名，也看不出已列出的组中新增组件的许可是否不同，新增和升级依赖时须人工核对源码。
- 提交标题用一句简短的英文祈使句说明改动，正文写原因。发版与文档可用 `chore:`、`docs:` 前缀。
- Kotlin 遵循官方代码风格（`kotlin.code.style=official`）。
- Android 的界面文字一律放进 `res/values` 与其他各 `res/values-*`，同一次改动中补齐。不熟悉的语言可用机器翻译。用简短的书面语说明发生了什么、接下来怎么做，不写内部机制和实现限制。

## 翻译

Android 界面文案的英文在 `app/src/main/res/values/`，其他语言各有一个 `values-*` 目录，文件与条目名相同。译文有误请提 Issue，写明语言、现在的文字和建议的改法。

Windows 应用有简体中文和英语，两种文字并排写在 `windows/app/` 的 `Strings.cs`、`HostStrings.cs` 与 `AboutStrings.cs` 中。

Android 新增语言还需加入 `LocaleManager.kt` 的 `Language`、`languages.xml` 和 `ResourceConsistencyTest`，后者会检查有无遗漏，以及参数和复数形式是否正确。

- `%1$s` 这类占位符原样保留，可按句子需要调整顺序。
- 协议与产品名称不翻译。
- 同一个词只用一种译法，如主机、会话。

## 发布规范

- 正式版 tag 使用 `vX.Y.Z`，预发布使用 `vX.Y.Z-rc.N`。各段均为十进制数，不加前导零。X 为 0 至 2099，Y 和 Z 为 0 至 99，N 为 1 至 98。
- 可以在 `main` 的同一个提交上先打预发布 tag，再打正式版 tag。每个 tag 都构建四个平台。快进中间的提交须有自己通过的主干检查，后续提交的检查结果不能代替。
- `scripts/version.py` 去掉 tag 开头的 `v` 得到应用版本。Android 的 `versionCode` 与 macOS 的 `CFBundleVersion` 均为 `X × 1000000 + Y × 10000 + Z × 100 + T`。预发布的 T 取 N，正式版取 99。新编号必须大于 101，已发布的包保留原编号。
- 预发布 tag 发布为 GitHub Pre-release，不占用 Latest。应用内检查更新时，已安装预览版的默认包含预览版，已安装正式版的默认只检查正式版，用户可在设置中更改。
- 打 tag 前将双语更新日志合入 `main`，两份条目与次序相同。发布启动时记录 `main` 的最新提交，只从该提交读取 `CHANGELOG.md` 和 `CHANGELOG.zh-CN.md`。tag 可以指向更早的提交。任一语言缺少该版本的条目就停止发布。两份都遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)。每个版本写作 `## [X.Y.Z] - YYYY-MM-DD`，并在文件末尾链接到对应的发布页。其下为每个有改动的平台写 `### Android`、`### Windows`、`### macOS` 或 `### Linux`，先用一至三条概括这一版，再在 `#### 新增`、`变更`、`弃用`、`移除`、`修复`、`安全`、`已知问题` 下列出全部改动，按此次序，没有内容的不写。四个平台都有的改动只写一次，放在最前面的 `### 全平台` 下；Windows、macOS、Linux 都有的放在 `### 桌面版` 下；各平台只写自己独有的。每个平台连同共用部分，总结仍为一至三条。每条一行，以 `- ` 开头，其中只有 `代码`、`**粗体**` 与 `[链接](https://…)` 是标记。发布页与 `release-notes.json` 从同一节生成。

### 重建指定版本

检出对应 tag，按上文及各平台指南准备工具链和原生库，构建时传入同一个 tag。省略 tag 时应用显示 `0.0.0-dev`，不检查更新。

| 平台 | 在仓库根目录运行的命令 |
|---|---|
| Android | `./gradlew --no-build-cache "-Pmoke.tag=$tag" assembleRelease` |
| Windows | `pwsh -File scripts/windows/build.ps1 -Arch x64 -Tag $tag`（也可用 `arm64`） |
| macOS | `bash macos/build.sh release "$tag"` |
| Linux | `bash linux/build.sh release "$tag"` |

macOS 和 Linux 打包时也传入同一个 tag。重建更新说明时，将 `sha` 设为发布日志记录的更新日志提交完整编号，运行 `python3 -I scripts/release-metadata.py --source "$sha" "$tag"`，加 `--json` 生成应用读取的数据。独立构建逐字节比对 Android 内核、绑定与声明文件。签名、时间戳和打包过程会影响最终文件的摘要。

## 许可

Moke Terminal 采用 **GPL-3.0-or-later**，见 [LICENSE](LICENSE)。`terminal-view/` 模块采用 **Apache-2.0**，见 [LICENSE-APACHE-2.0.txt](LICENSE-APACHE-2.0.txt)。第三方组件保留各自许可。
