# 开发、检查与打包

从驱动仓库根目录执行下列命令。三个系统默认使用 nusb。只构建 CLI 无需先编译 Linux 内核模块或 Windows DLL。使用完整仓库或由本仓库打包的源码 ZIP，不能只拷贝 `cli-tool`，因为构建过程需要同级固件文件。

## 目录与依赖

| 路径 | 维护内容 |
| --- | --- |
| [cli-tool](../cli-tool/) | Rust 2024 包、锁定依赖、跨平台 CLI、Bridge 与自动化测试 |
| [linux/udev](../linux/udev/) | 默认 USB 直连版可选的桌面访问规则 |
| [linux/driver](../linux/driver/) | DKMS 模块与内核构建入口，旧版适配补丁在 [patches](../linux/patches/) |
| [linux/tests](../linux/tests/) | 独立硬件测试脚本，部分需要管理员权限 |
| [windows](../windows/) | WinUSB 用户态库、热插拔程序、NSIS 安装器与模拟测试 |
| [firmware](../firmware/) | 主程序、校准文件、原厂备份、接收修正复现材料 |
| [tools](../tools/) | 不依赖第三方 Python 库的离线检查和打包脚本 |
| [docs](README.md) | 使用、开发与验证文档 |

使用当前稳定版 Rust，安装 rustfmt 与 Clippy。首次构建需获取 Cargo.lock 指定的依赖。macOS 需要 Xcode 命令行工具，Linux 需要 C 链接器和系统开发环境，Windows 原生构建使用 x64 MSVC、C++ Build Tools 和 Windows SDK。检查与打包需要 Python 3.9 或更高版本。在 Windows 上可用 `py -3` 代替 `python3`。

## 无需硬件的检查

```sh
python3 tools/check.py
cargo fmt --manifest-path cli-tool/Cargo.toml --check
cargo clippy --manifest-path cli-tool/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path cli-tool/Cargo.toml --locked
cargo build --manifest-path cli-tool/Cargo.toml --release --locked
```

`tools/check.py` 核对分发清单、两套固件与 Windows 加载器摘要、CLI 与 DKMS 版本、Python 语法、Markdown 相对链接和 JSON 示例。它不会联网、注册任务或访问 USB。Git 工作树中还会检查是否漏掉现有的受跟踪文件。解压源码包后同样可运行。若有 Git，另运行 `git diff --check`。

[GitHub Actions 配置](../.github/workflows/check.yml)在 push、pull request 和手动触发时做三端软件检查。Windows 还编译 DLL、热插拔程序和 Rust CLI，执行配置模拟测试。Linux 同时测试内核和 USB 直连两种 CLI 构建，检查补丁与 shell 语法并从源码 ZIP 重建。工作流不安装驱动、不绑定 USB、不发布 Release。参考 [GitHub 工作流语法](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax) 与 [checkout 版本记录](https://github.com/actions/checkout/releases)。

## 默认传输与可选内核后端

`cargo build --release --locked --manifest-path cli-tool/Cargo.toml` 在三个平台均生成使用 nusb 的程序。通过 `version --json` 查看 `data.transport`。默认 Linux 构建保留了 `linux-usb` 功能名，旧脚本无需再显式打开它。Windows、macOS 不受 Linux 功能选择影响。

Linux 若需验证系统 HCI 和星闪字符设备，使用以下独立输出目录。启用 `linux-kernel` 时优先使用内核后端。加上 `--no-default-features` 可省去 nusb 和 sha2 依赖，不在二进制内嵌固件。不要用 `--all-features` 生成默认分发版。

```sh
cargo build --manifest-path cli-tool/Cargo.toml --locked --release --no-default-features --features linux-kernel --target-dir cli-tool/target/kernel
cargo test --manifest-path cli-tool/Cargo.toml --locked --no-default-features --features linux-kernel --target-dir cli-tool/target/kernel
./cli-tool/target/kernel/release/ws73e version --json
```

## 各平台额外检查

- Windows 在普通 x64 开发环境运行 `windows\tests\configuration.cmd` 检查模拟配置重试，运行 `windows\build.cmd` 构建完整组件。安装包生成和只读预检见 [Windows](windows.md#生成安装包)。预检使用管理员 PowerShell，不能替代实际安装。
- Linux 用 `git apply --check linux/patches/ws73e-linux-5.10.patch` 验证旧内核补丁可应用。正常内核构建前不应用该补丁。使用目标内核头文件时运行 `bash linux/driver/build.sh "/lib/modules/$(uname -r)/build" 2`，仅生成模块，不自动加载。
- macOS 从 `cli-tool/target/release/ws73e` 运行。用 `--target x86_64-pc-windows-gnu` 交叉构建 Windows CLI 时需安装对应的 Rust target 和 MinGW 链接器。产物在 `cli-tool/target/x86_64-pc-windows-gnu/release/`，不是完整 Windows 安装器。
- 实物测试会开关控制器。先看[测试条件](testing.md)，无设备环境只做软件检查。

## 产物目录

本地构建的默认程序分别放在 `dist/windows-x64/`、`dist/macos-arm64/` 和 `dist/linux-x64/`。Linux 默认版由原 `linux-x64-usb` 迁入 `linux-x64`，配套内核 CLI 独立放到 `dist/linux-x64-kernel/`。这些是本地整理的分发目录，Cargo 本身仍输出到 target。不要只按版本号判断旧版和新版的 Linux 传输方式。

## 分发源码

```sh
python3 tools/package-source.py
```

脚本先执行离线检查，再将 [source-files.txt](../tools/source-files.txt) 中的文件写入 ZIP 并校验，最后替换 `dist/ws73e-driver-0.2.0-source.zip`，输出其 SHA-256。每个归档都有唯一顶层目录，包含构建脚本、Cargo.lock、两份固件、文档和许可证。工具链、第三方依赖缓存、GUI、日志和编译目录不随包分发。

增加、移除或重命名文件时同步维护清单，每行写一个相对仓库根目录的路径，使用正斜杠。新文件也需纳入 Git。打包器只按清单读取本地内容，发布前检查工作树差异、版本号和固件来源。若 `dist/SHA256SUMS` 已有同名源码包条目，重打包会仅刷新该条目。新增条目和二进制校验值需单独维护。发布前请在 dist 目录内用 `sha256sum -c SHA256SUMS` 或 `shasum -a 256 -c SHA256SUMS` 复验。

### 单独分发可选 Linux 内核组件

```sh
python3 tools/package-source.py --linux-kernel
```

生成 `dist/ws73e-linux-kernel-1.10.113_9-source.zip`。版本号来自 `linux/driver/dkms.conf`。只包含模块、兼容补丁、独立 Linux 测试、两套固件及复现实验材料、许可证和[安装文档](linux-kernel.md)。解压后按 `docs/linux-kernel.md` 构建，无需 Cargo。内核模块必须针对目标内核构建。单独发布的内核后端 CLI 仍需对应的模块，它本身不安装模块。

## 发布核对

1. CLI 版本同时核对 `Cargo.toml`、`Cargo.lock`、Windows 安装器预检和迁移说明。DKMS 和固件版本独立维护。
2. 从空目录解压并重新运行检查和构建。验证文档示例、CLI 版本、错误码与 [Bridge 协议](bridge.md)。
3. 对外说明实际测试的平台、设备数量和未完成项。涉及驱动或固件更改时验证安装、升级、卸载、热插拔、重启、断开和恢复。
4. 驱动版本在远程仓库可获取后，独立 GUI 工程才能更新其子模块引用。不要让发布包依赖开发电脑上的绝对路径。
