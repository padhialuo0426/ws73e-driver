# Mac 与 Linux 虚拟机双向通信

目标是把两台真实 WS73E 分给两个系统，每边控制一台，消息走无线链路。以下示例使用 macOS、OrbStack 和 Ubuntu，模组已经处于运行态。请先结束 GUI 和其他通信程序。

## 选择 Linux 传输方式

| Linux 条件 | 使用的程序 | 如何确认 |
| --- | --- | --- |
| 可读写透传的 USB 接口 | [默认 CLI](linux.md) | `nusb`，未绑定时设备 `driver` 为 `usbfs` |
| 独立内核、有蓝牙用户通道与星闪节点，需验证内核接口 | [可选内核组件和配套 CLI](linux-kernel.md#可选的配套-cli) | `ws73e.ko` |

Linux 默认构建直接访问 USB 接口。已经绑定内核驱动时会报告占用，不会强制分离。以下操作使用默认版，在 Linux 的仓库根目录运行。

```sh
cargo build --manifest-path cli-tool/Cargo.toml --release --locked
tool=./cli-tool/target/release/ws73e
"$tool" version --json
```

## 按物理端口透传一台设备

在 Mac 上执行 `orb list` 和 `orb usb list`。确认目标 USB ID 是 `ffff:3733`。两台设备的产品名称可能相同，先按 `orb usb info` 的序列号与 CLI 输出交叉核对。以下变量为示例，必须替换成实际虚拟机名和待透传的物理端口。

```sh
vm=nearlink
port=01130000
orb usb info "$port"
orb usb attach -m "$vm" "$port"
orb usb info "$port"
```

验证 Machine 指向目标实例。已透传的设备可能仍在 Mac 的 USB 列表中，所以 Mac 端务必显式选择留下的另一台。不要在宿主机执行 `probe --all`。同一设备在两个系统中的端口、路径和编号不同。

在 Linux 中检查透传结果和设备访问权限。

```sh
"$tool" list --json
"$tool" doctor
"$tool" probe port:1-1 --no-boot
```

`port:1-1` 只是来宾系统端口示例。若设备仍处于 ROM，先确认由谁负责固件加载。更简单的方式是在 Mac 上用 `boot` 让设备进入运行态后再透传。ROM 切换到运行态可能引起虚拟机失去 USB 归属，需要再次检查。

## 验证两个方向

1. 在 Linux 运行 `"$tool" listen sle port:1-1 --no-boot`，记下临时广播名称和地址。
2. 在 Mac 用留下的端口运行 `ws73e scan sle port:01120000 --no-boot`，找到同一设备。复制对端选择器后执行 `ws73e chat sle port:01120000 --peer 'sle:0:AA:BB:CC:DD:EE:FF' --no-boot`。不要照抄示例地址。
3. 一端输入 `你好，WS73E`，另一端输入 `/hex 00 FF 01 0D 0A`。核对发送端确认和接收端实际内容。使用 `--jsonl` 时比较 `delivered` 与 `received` 的 `data.hex`。调试通道未加密。
4. 输入 `/quit` 结束，交换 `listen` 和 `chat` 的执行端。再将两端协议切换到 `ble`，重新扫描并重复验证。每轮地址可能变化。
5. 两边都关闭通信程序后，在 Mac 运行 `orb usb detach "$port"`。确认归属已释放，重新执行 `ws73e list` 和 `ws73e probe --all --no-boot`。

## 默认 nusb 版回归

在 OrbStack 的 Ubuntu x86_64 中使用默认命令构建，`version --json` 报告 `nusb`。本轮以普通用户使用既有 USB 节点权限，未安装额外 udev 规则和内核模块。

- 一次 `reset --firmware` 在设备回到 ROM 时失去透传，重新分配同一模组后完成。另一次在透传保持时自动经历 `0318 → 0100 → 0318`，无需手动操作。
- 故意撤销透传后，测试命令超时并返回 7，没有改用另一台设备。另一次在重新枚举期间暂停测试进程，使模组停在 ROM。`bridge --no-boot` 保持 ROM，随后默认 Bridge 自动上传固件、核对原序列号并恢复运行态。SLE 和 BLE 自检通过。
- 软复位后在 Linux 和 Mac 之间用默认 CLI 跑两种协议，分别交换广播端和连接端。每种组合双向各 3 条，覆盖中文、表情、二进制和 256 字节分片，24 条均收到并逐字节核对。完整断电、物理重插和虚拟机重启需另行验证。

## 双路径通信实测

测试使用两台物理模组，Mac 保留一台，另一台通过 USB 透传。两台都从运行态开始。每条消息都检查发送确认和对端收到的字节，分别验证 Linux 广播和 Mac 广播两个角色方向。

| Linux 路径 | 星闪 | BLE | 测试内容 |
| --- | ---: | ---: | --- |
| OrbStack Ubuntu 24.04.5 x86_64，用户态 USB 直连 | 12/12 | 12/12 | `listen` 与 `chat`，中文、表情、二进制、256 字节分片 |
| 临时 QEMU x86_64，Ubuntu 内核 `7.0.0-56-generic`，`ws73e.ko` | 12/12 | 12/12 | Rust Bridge，发现、连接、中文、表情、二进制、33 字节分片 |

此前两轮各 24 条，共计 48 条消息。每个协议、每个主从组合都是双向各 3 条。这里统计的是完成验证的消息，不代表射频丢包率。验证未覆盖断电后的 ROM 自动加载、虚拟机重启和长期压力测试。

### 为什么还需要临时 QEMU

OrbStack 2.3.2 的 Ubuntu 实例使用 x86_64 用户态，但共享内核是 `7.3.7-orbstack` ARM64。使用其导出的头文件、Linux 7.3.7 构建脚本和匹配的 Clang 22.1.3 临时构建了 ARM64 模块，正常加载后内核注册了 `hci0` 和 `hwsle0`。该环境没有完整的 Module.symvers，需手动准备蓝牙依赖，未使用强制加载。实例中创建 HCI 套接字返回错误 97，访问星闪字符设备返回错误 1。单凭内核的注册日志无法证明用户态可以使用它们。

为分别验证两条路径，先卸载临时模块，用 USB 直连版完成第一轮。之后在该实例内运行独立 QEMU 客户机，把同一 USB 接口交给它，加载匹配的 x86_64 内核模块。通过 HCI 用户通道和星闪字符设备完成第二轮。测试用模块未签名，未调整系统签名策略。OrbStack 的自定义模块构建不属于其正式支持的功能，详见 [Linux machines 文档](https://docs.orbstack.dev/machines/)。
