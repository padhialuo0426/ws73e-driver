# 测试与验证记录

本页区分编译、软件测试和实物测试。运行软件测试参见[开发说明](development.md)。无线测试会使用真实控制器并产生短时广播，请先退出占用程序，核对目标设备，只在可控环境使用非敏感测试数据。

## 当前覆盖范围

| 环境 | 已有结果 | 仍需验证 |
| --- | --- | --- |
| macOS Apple Silicon | 32 项 Rust 测试，两台 WS73E，独立进程发现、双向收发、两种顺序共存和 30 秒四方向压测 | 四台设备、900 秒压测和 Windows 跨系统互通 |
| Windows 10 和 11 x64 | 两机各通过 32 项 Rust 测试，确认默认传输为 nusb。此前两类安装包的 `/CHECKONLY` 通过，切换 GUI 默认桥接后未重测安装包 | 新版 Rust CLI 的实物收发、完整安装升级卸载和热插拔回归 |
| Linux 内核版 | 30 项 Rust 测试。此前在独立 QEMU 内核 `7.0.0-56-generic` 加载模块，使用 Rust Bridge 与 Mac 收发 24 条消息 | 原生主机、冷启动和持续压测 |
| Linux 默认 nusb 版 | 32 项 Rust 测试，[软复位、ROM 重新加载和跨系统双向收发 24 条](virtualization.md#默认-nusb-版回归) | 完全断电重插、桌面 udev 授权和虚拟机重启 |

Windows 实测的 CLI 为 GNU 交叉编译版。原生 MSVC 全流程仍需单独验证。Linux 模块构建时无对应 vmlinux，跳过 BTF 生成。两种 Linux 路径的差异、OrbStack 限制与复现步骤见[虚拟机实测](virtualization.md#双路径通信实测)。历次内核和旧 Windows 测试分别见 [Linux 内核组件](linux-kernel.md)、[Windows 恢复记录](windows-recovery.md)和[固件实验](usb-rx-experiment.md)。

## 双设备测试

示例假设 `ws73e list` 恰好列出编号 0 和 1 的两台设备。用 `--central` 和 `--peripheral` 明确本轮角色。

```sh
ws73e probe --all
ws73e pair --central 0 --peripheral 1
ws73e pair --central 1 --peripheral 0
ws73e coex --central 0 --peripheral 1
ws73e coex --central 1 --peripheral 0 --ble-first
ws73e stress --central 0 --peripheral 1 --duration 30 --jsonl
ws73e stress --central 1 --peripheral 0 --ble-first --duration 30 --jsonl
```

共存验证第一条连接能在第二条建立前、同时存续期间及第二条关闭后收发。完整矩阵还要在另一种主从方向重复两种顺序。短测通过后可把 `--duration` 改成 `900` 做长测。

双设备独立进程回归脚本要求恰好两台运行态模组。在仓库根目录运行以下命令，Windows 请改用实际的 `ws73e.exe` 路径。不要用 Python 优化模式，脚本使用断言验证结果。

```sh
python3 cli-tool/tests/two_devices.py cli-tool/target/release/ws73e
```

脚本分别在两种协议下交换广播端，核对发现的名称和地址，再做双向分片、中文、表情和二进制验证。还会运行独立的 `listen` 和 `chat` 进程。这属于两台模组在同一台主机上的实测。

## 30 秒压测记录

Apple Silicon 主机，两台运行态 WS73E，默认每方向窗口为 3。表中每格为最终去重交付的应用包数量。两轮分别是独立样本，不能据此比较两种建链顺序的性能优劣。

| 先建立的链路 | 星闪主到从 | 星闪从到主 | BLE 主到从 | BLE 从到主 | 总发送 / 总交付 |
| --- | ---: | ---: | ---: | ---: | ---: |
| SLE | 2,219 | 2,224 | 2,598 | 2,265 | 9,306 / 9,306 |
| BLE | 1,625 | 1,624 | 6,214 | 2,504 | 11,967 / 11,967 |

两轮完成排空后，四个方向均无应用层丢失、重复、乱序或坏包，控制器额度均已归还。此前对另外一次压测发送 Ctrl+C，退出码为 130，保留四方向统计，随后两台设备再次自检通过。

## 判读统计和扩展验证

- `SLE_C2S`、`BLE_C2S` 为主设备到从设备，`S2C` 为反向。`sent` 是成功提交数，`unique` 是接收端校验后的去重计数。`lost` 只在结束时判定。`kbit_s` 按 16 字节有效值和发送时长计算，包含测试序号。
- `duplicate`、`bad`、`reordered` 分别报告重复、损坏和迟到补回。`acl.pending` 为未完成的本地控制器额度。使用 `--jsonl` 时，检查退出码、最后一行（`event` 为 `summary`）的顶层 `ok` 和 `data.flows` 中各方向的 `ok`。该测试不测量射频误码率或底层重传。
- 四设备测试用 `ws73e link 0 1 2 3 --protocol sle --jsonl`，逐个 `/to N`、`/from N` 校验，再执行 `/all` 后输入消息。按 `data.seq` 匹配这条消息，确认有三条 `delivered` 事件，且 `fanout` 事件的 `data.count` 为 3、`data.failed` 为 0。切换 BLE 重复。Linux 上六种两两组合测试与一主三从测试各自独立。
- 跨系统测试用[两端收发流程](cli.md#像串口工具一样收发)，交换两台主机的广播和连接角色，记录操作系统、固件来源及版本。故障恢复测试要分别记录 USB 重新枚举、控制器自检、应用层交付，避免只凭 `runtime` 判断成功。
