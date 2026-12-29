# 固件管理

WS73E 的运行程序加载到 RAM。完整断电后需要重新加载，USB 端口复位或电脑重启可能保留此前的镜像。本项目的正常加载流程不写闪存。

| 文件位置 | 用途 |
| --- | --- |
| [firmware/ws73e](../firmware/ws73e/) | 默认 USB 接收恢复修正版。主程序为 `ws73.bin`，另含 `wifi_cali.bin` 与 `btc_cali.bin` |
| [firmware/factory/ws73e](../firmware/factory/ws73e/) | SDK 1.10.113 USB E 原厂备份，两个校准文件与默认目录相同 |
| [firmware/experiments/ws73e-rx](../firmware/experiments/ws73e-rx/) | 从指定原厂镜像复现修正版的汇编和构建脚本 |

两种主程序都报告 `REV_0318`。用各自的 `SHA256SUMS` 区分磁盘文件。`ws73e info 0` 的 `embedded_sha256` 指程序附带的镜像；`firmware_sha256` 为 null 时没有当前运行镜像的证据。Windows 上传记录和 GUI 进程内的上传记录也不能证明设备 RAM 此后一直未变。

## 校验文件

在仓库根目录运行 `python3 tools/check.py`，同时验证两套清单、主程序及校准文件。只核对文件时，Linux 可使用下列命令。macOS 将 `sha256sum` 换成 `shasum -a 256`。

```sh
(cd firmware/ws73e && sha256sum -c SHA256SUMS)
(cd firmware/factory/ws73e && sha256sum -c SHA256SUMS)
```

Windows PowerShell 可检查默认主程序并和清单中同名文件比较。

```powershell
Get-FileHash .\firmware\ws73e\ws73.bin -Algorithm SHA256
Get-Content .\firmware\ws73e\SHA256SUMS
```

校验失败时停止安装，先从可信来源重新取得同一版本的完整目录。不要修改清单去适配意外变化的文件。随附的校验值用于识别内容差异，分发来源还需单独确认。

## 加载与回退

- Windows 安装版由热插拔程序和 .NET 库使用安装目录中的独立文件。库还核对编译时固定的摘要。使用与原厂镜像配套的安装版本才能回退，直接替换安装目录里的主程序会导致校验失败。[查看最近的上传记录](windows.md#当前固件与回退)。
- macOS、Linux 默认版和没有对应安装记录的 Windows Rust CLI 在构建时嵌入默认文件。更改磁盘目录不影响已生成的程序。需要比较原厂版本时，在单独源码副本中用整个原厂目录和清单替换默认目录，再单独构建 Rust CLI，保留原工作树。不要使用这份副本打包 Windows 安装程序。
- Linux 可选内核版通过 `request_firmware` 读取系统固件。按 [Linux 回退说明](linux-kernel.md#回退到原厂固件)选择完整目录。替换后要让设备完全断电并重新插入，已在 RAM 中的程序不会因文件变更自动更新。

切换版本前先退出所有会话，记录设备端口和序列号。回到 ROM 后再由选定的加载程序接管。不要让另一台主机或虚拟机抢先上传。

使用 Rust CLI 0.2.0 时，先用 `ws73e list` 核对端口和编号，再对目标执行 `ws73e probe 0`（假设编号为 0）。如需自检所有已接设备，使用 `ws73e probe --all`。有两台设备时，确认编号后用 `ws73e pair --central 0 --peripheral 1` 验证两种协议的空口通信。需要复现实验时请看[原理、边界和构建步骤](usb-rx-experiment.md)。

驱动代码的 GPL 声明不代替固件提供方的许可。
