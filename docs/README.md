# WS73E 文档

[返回仓库](../README.md) · [快速上手](quickstart.md) · [故障排查](troubleshooting.md)

## 安装与使用

| 目标 | 阅读入口 |
| --- | --- |
| 安装 Windows 驱动、检查 WinUSB 和热插拔任务、卸载 | [Windows x64](windows.md) |
| 在 Apple Silicon 上直接运行或使用应用包内的工具 | [macOS](macos.md) |
| 在 Linux 用普通用户直连、设置 udev 权限、迁移旧安装 | [Linux 默认版](linux.md) |
| 可选的系统蓝牙、HCI 与星闪字符设备、安装或移除 DKMS | [Linux 内核组件](linux-kernel.md) |
| 在 Mac 和 Linux 虚拟机之间透传一台模组、实测双向收发 | [虚拟机与 USB 直连](virtualization.md) |
| 单设备自检、扫描、双向收发、一主多从、跨电脑调试 | [CLI 操作与旧命令迁移](cli.md) |
| 查版本、验证镜像、选择默认或原厂固件 | [固件管理](firmware.md) |

## 开发与验证

| 目标 | 阅读入口 |
| --- | --- |
| 从源码构建、运行本地检查、生成源码包 | [开发和打包](development.md) |
| 了解设备生命周期、三端传输和流控 | [Rust 核心与驱动架构](rust-core.md) |
| 从脚本调用 CLI，处理 JSON、退出码和兼容变更 | [命令行接口](cli-design.md) |
| 从 GUI 或其他程序调用持久子进程 | [Bridge 协议](bridge.md) |
| 复现无线测试、确认验证范围 | [测试与验证记录](testing.md) |
| 排查 Windows 重插、重启与设备失联 | [Windows 恢复机制与历史实测](windows-recovery.md) |
| 了解重复唤醒故障、复现固件构建 | [USB 接收恢复实验](usb-rx-experiment.md) |

## 版本如何对应

| 组件 | 本仓库中的标识 | 用途 |
| --- | --- | --- |
| Rust CLI 与共享库 | [Cargo.toml](../cli-tool/Cargo.toml) 中的 `0.2.0` | 三端命令行行为和软件版本 |
| 结构化接口 | `schema_version = 1` | CLI 输出格式及 Bridge 协商 |
| Linux 内核模块 | [dkms.conf](../linux/driver/dkms.conf) 中的 `1.10.113_9` | DKMS 注册、构建和移除 |
| 设备端主程序 | SDK 1.10.113 USB E 原厂镜像或接收修正版 | 根据文件校验值区分 |
| USB 描述符 | `0100` 为 ROM，`0318` 为运行态 | 判断设备阶段，不能区分上述两个运行态镜像 |

WS73E Debugger 在独立工程中维护。旧版 Debugger v0.1.1 安装包内的 C# 工具与本仓库当前 CLI 有差异。本文档说明工作树中可构建的版本，不代表 GitHub 上已发布对应安装包。
