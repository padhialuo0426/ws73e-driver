# WS73E USB 驱动

为 WS73E USB 模组（`ffff:3733`）提供蓝牙低功耗（BLE）和星闪低功耗（SLE）通信。Windows、macOS 与 Linux 默认使用 nusb 直连，CLI 和 Debugger 共用 [Rust 通信核心](cli-tool/)。

**[快速上手](docs/quickstart.md) · [命令行手册](docs/cli.md) · [故障排查](docs/troubleshooting.md) · [全部文档](docs/README.md)**

| 平台 | 驱动与安装 |
| --- | --- |
| [Windows x64](docs/windows.md) | WinUSB、独立安装包与热插拔恢复 |
| [macOS](docs/macos.md) | 用户态 USB，直接运行命令行工具 |
| [Linux](docs/linux.md) | 默认 USB 直连与可选 udev 规则。需 BlueZ 或星闪设备节点时使用[独立内核组件](docs/linux-kernel.md) |

当前源码中的 CLI 为 **0.2.0**。旧 Windows 工具的设备参数顺序相反，升级前请看[迁移表](docs/cli.md#脚本和兼容性)。

驱动和工具代码采用 [GPL-2.0-only](LICENSE)。[固件与原厂备份](docs/firmware.md)适用提供方的许可条款。
