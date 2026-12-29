# 快速上手

一台 WS73E 可以验证 USB 和两个无线控制器。两台可以验证空口收发。没有模组时也能检查 CLI 版本、帮助和环境。

## 1. 准备工具

| 系统 | 准备步骤 |
| --- | --- |
| Windows 10/11 x64 | 按 [Windows 指南](windows.md)安装驱动并确认 WinUSB。独立安装版在 `C:\Program Files\WS73E`，Debugger 版在所选安装目录的 `cli` 子目录。 |
| macOS | 按 [macOS 指南](macos.md)构建或直接运行独立程序。不要同时把设备分配给虚拟机。 |
| Linux | [默认版](linux.md)直接使用 USB，按需安装 udev 规则。仅需 BlueZ 或星闪设备节点时再选择[内核组件](linux-kernel.md)。 |

从完整源码构建 CLI 时，可在仓库根目录运行以下命令。需要 Rust 稳定版及本机链接器，详见[开发说明](development.md)。

```sh
cargo build --release --locked --manifest-path cli-tool/Cargo.toml
```

下文用 `ws73e` 表示程序路径。若未设置 PATH，Windows PowerShell 在安装版程序目录中用 `.\ws73e.exe`。按上面的命令构建后，在仓库根目录用 `.\cli-tool\target\release\ws73e.exe`（Windows）或 `./cli-tool/target/release/ws73e`（macOS 和 Linux）。

**以下命令适用于 Rust CLI 0.2.0。** WS73E Debugger v0.1.1 的 Windows 安装包随附旧版 C# 工具，不支持 `version` 和 `doctor`。旧版 `probe 0` 会忽略编号并自检全部设备。若仍在使用旧版，请改用上面构建的程序，并核对[角色迁移表](cli.md#脚本和兼容性)。

## 2. 确认版本与设备

```sh
ws73e version
ws73e list
ws73e doctor
```

- 列表为空时先查主机是否识别 `ffff:3733`。`list` 没有发现设备也会正常退出。
- 显示 `ROM` 时，Windows 等待热插拔任务，Linux 内核版等待系统加载。macOS 和 Linux 默认版可运行 `ws73e boot 0`。然后重新运行 `list`，核对编号和端口。
- 显示 `runtime` 表示 USB 描述符处于运行态。要判断能否通信，请继续自检。

## 3. 自检并验证收发

先关闭正在使用模组的程序。Linux 默认版需要 USB 读写权限。只有[内核版](linux-kernel.md#可选的配套-cli)需要检查 HCI 适配器和星闪节点权限。`probe` 会复位相应无线控制器。下例假设目标编号为 0。

```sh
ws73e probe 0
```

看到 `SLE OK` 和 `BLE OK` 后，单设备自检完成。若有第二台设备，再核对列表中的主设备 0 和从设备 1。以下命令只操作这两台。

```sh
ws73e probe 1
ws73e pair --central 0 --peripheral 1
ws73e link 0 1 --protocol sle
```

`pair` 的 SLE 和 BLE 都应显示 PASS。`link` 会保持连接，出现已连接提示后逐行输入以下内容。

```text
你好，WS73E
/from 1
/hex 00 FF 0D 0A
/quit
```

第一条消息由主设备发送，第二条由从设备回复四个字节。`TX ✓` 表示收到交付确认。要测试 BLE，把 `--protocol sle` 换为 `--protocol ble`。调试消息未加密，只发送非敏感数据。

[更多操作](cli.md) · [两台电脑各接一台](cli.md#像串口工具一样收发) · [故障排查](troubleshooting.md)
