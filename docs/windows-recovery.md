# Windows 恢复机制与历史实测

[返回安装说明](windows.md) · [故障排查](troubleshooting.md) · [固件对照实验](usb-rx-experiment.md)

这里记录热插拔程序、.NET 驱动库与早期 C# 工具的行为。历史命令使用当时的语法。新版 CLI 的双设备参数和压测时长请按[迁移表](cli.md#脚本和兼容性)填写。

## 拔插和重启后的恢复

WS73E 的固件存放在 RAM 中。断电重插后，同一根模组会从运行态 `REV_0318` 回到 ROM `REV_0100`。Windows 可能在两次切换时都清除手动选择的 WinUSB 绑定，设备管理器显示代码 28。这时系统仍有设备记录，但应用暂时枚举不到可打开的 USB 接口。

[热插拔任务](../windows/installer/hotplug.ps1)在开机和 Windows 记录空驱动配置事件（Kernel-PnP/Configuration 400）时以 SYSTEM 身份直接启动无控制台窗口的 [Ws73eHotplug.exe](../windows/installer/Hotplug.cs)。安装和卸载使用系统自带的 64 位 Windows PowerShell 5.1，拔插时不启动 PowerShell。恢复程序直接查询 Windows 配置管理器，只为 USB ID、版本和接口匹配且没有驱动的 WS73E 绑定 WinUSB。任务按设备实例加载固件，并在运行态重新绑定。

电脑热重启或 USB 端口复位后，设备可能保留 `REV_0318`，但第一笔批量写入会超时（Win32 121）。[驱动库](../windows/driver/Radio.cs)只在初始化平台队列的第一笔选择请求报错 121 时，通过控制端点 EP0 发送 WS73 SDK 1.10.113 定义的 `H2D_MSG_HOST_WORK`（14），等待 50 毫秒后重试一次队列选择。后续平台与 BSLE 配置需收到确认。正常路径不额外发送唤醒消息，应用数据也不会自动重发。

开机后，恢复任务首次运行时会持续发现设备 12 秒，空闲时每 250 毫秒检查一次。设备一出现就可开始握手，无需等待扫描结束。恢复任务对每次新枚举的设备执行这项握手。成功后，在 `HKLM\SOFTWARE\WS73E\Hotplug` 的易失性注册表项中记录设备实例对应的本次到达时间，避免重复事件再次打开同一设备。任务不会抢占应用已打开的设备。一根握手失败时，任务仍会处理其余设备并返回非零状态。若 Windows 仅显示 `USB\DEVICE_DESCRIPTOR_FAILURE`（代码 43），无法确认硬件身份，任务不会为该端口绑定驱动。

重插后等待几秒，再运行 `list`。如果仍缺少设备，可在管理员 PowerShell 中先做只读检查。

```powershell
Get-ScheduledTaskInfo -TaskName 'WS73E Hotplug'
Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'USB\VID_FFFF&PID_3733\*'
```

只有任务存在、执行路径正确且其他应用已经释放设备时，才在管理员 PowerShell 运行 `Start-ScheduledTask -TaskName 'WS73E Hotplug'`。该操作会尝试绑定缺驱动的设备并恢复固件。

应用应释放拔出前的句柄，再次调用 `Dongle.Paths()` 并按设备路径打开，不能依赖上一次的设备编号。`list` 显示 `runtime` 只说明 USB 版本号为 0318。任务即使没有匹配到设备也可能正常退出。验证无线控制器时，先关闭占用设备的程序，再执行 `ws73e.exe probe --all`。

### Windows 11 实测

在 Windows 11 x64 26300 上，加入握手检查前，两根 WS73E 断电重插后，分别用 2.53 秒和 1.40 秒恢复。从系统首次记录该设备缺驱动的事件算起，到最后一次 USB 接口重新出现为止，每 40 毫秒检查一次。两个样本均通过 `probe` 和双棒 `pair`，时间不含插入到第一次系统事件的延迟。

在复位 USB 端口的对照试验中，旧版曾在两根设备上出现首笔 36 字节写入超时。发送 `HOST_WORK` 后，初始化和双向读写恢复。

加入配置重试前的版本在两根设备都能正常通信的状态下完成了一次 Windows 重启测试。任务于 13:03:00 启动，两根设备分别于 13:03:03.534 和 13:03:04.344 枚举，均有匹配本次到达时间的握手记录。期间无需手动运行任务或拔插。随后通过 `probe`、两个角色方向的 `pair` 和 `coex`。在 `stress --ble-first 30 0 1` 测试中，4 个方向共发送 29,036 个应用数据包，排空后全部收到，无重复或内容错误。该结果只反映本次应用层交付。

### 固件软复位

如果 `list` 能看到 `runtime`，但通信异常，请关闭占用设备的程序，执行 `ws73e probe 0`。Rust CLI 不会在自检时自行重启固件。需要固件级恢复时，先确认 `ws73e doctor` 中热插拔任务正常，再明确指定故障设备并执行 `ws73e reset 0 --firmware`。恢复后重新枚举和自检。

以下自动恢复逻辑属于 .NET 驱动库和原 C# 工具，表中输出为旧版记录。

| 初始化时的现象 | 处理方式 |
| --- | --- |
| 首个配置确认丢失 | 通过控制端点查询 BSP 状态，重新选择 BSLE 队列、重置聚合状态，只重发一次固定配置。 |
| 配置重试成功 | `probe` 显示 `BSLE configuration acknowledged on retry`，继续自检。 |
| BSP 没有确认就绪，或收到过批量数据但没有匹配的确认 | 报告超时，保留设备状态。 |
| 两次配置均超时，BSP 就绪且批量输入包数为零 | 对已支持的 `FFFF:3733 REV_0318` 尝试一次心跳超时软复位。 |

[恢复代码](../windows/driver/Recovery.cs)先检查设备描述符和固件校验值。设备收到心跳启用消息后，主机每隔约 900 毫秒发一次心跳，连续确认三次后停止发送。受测固件随后自行复位。这个过程不要求拔插，不切换 USB 端口供电，但会中断该模组的 USB 连接。Windows 会先枚举 ROM，再由热插拔任务绑定 WinUSB、加载 RAM 固件并验证运行态配置。

使用安装版的 `Dongle.Open` 时，首次调用 `Start()` 或 `Radio(...)` 可以自动恢复。程序只等待原设备实例的新握手记录，重新打开后再次核对配置，不按照列表编号选择替代设备。成功后 `FirmwareRecovered` 为 `true`，`probe` 显示 `WS73E firmware restarted and verified on the same USB instance`。手动构造的原始 `Dongle` 不会自行复位。热插拔任务在自己的握手流程中独立处理复位，刚装入固件的设备有 60 秒保护期。

该机制只覆盖初始化阶段。它不重放业务数据，不恢复已建立的无线连接，也不能处理 Windows 无法读取设备描述符的代码 43。若心跳未确认、设备没有重新枚举或任务未完成验证，检查会报错。先检查计划任务和 USB 连接，必要时再对故障模组断电重插。

#### 验证记录

- 同一根设备在两组连续端口复位实验的第 13、18 轮分别停止回复配置。第二次故障保留至心跳试验，能够回复 BSP 就绪查询，但没有批量回包。SDK 的寄存器读取请求在此状态下报 Win32 121。
- 在真实故障设备上，停止心跳约 2.1 秒后 USB 接口消失，随后记录到 `REV_0100`、`REV_0318`。热插拔任务恢复了原设备，另一根的到达时间不变。无需拔插或重启电脑，两个角色方向的 BLE 和星闪通信均通过。
- 在独立测试程序中模拟丢失两次配置确认，验证自动触发路径。真实设备完成复位、重新枚举、握手和两种无线自检，全程约 13.6 秒。对照测试保留接收计数，只丢弃解析出的确认，未触发复位。安装包不含故障注入逻辑。
- 恢复后交换角色测试 BLE 和星闪双向收发，运行 `coex --ble-first 1 0` 和 `stress 30 0 1`。30 秒内四个方向共发送 21,649 个应用数据包，排空后全部收到，无重复或内容错误。
- 从 `windows/` 运行 [tests/configuration.cmd](../windows/tests/configuration.cmd) 可离线检查配置重试、BSP 条件、恢复后确认和禁止循环复位。此测试不访问硬件。

连续唤醒导致的周期性超时另见[USB 接收恢复对照实验](usb-rx-experiment.md)。修正版已纳入默认安装包。

### 与 Windows 即插即用的关系

本项目使用系统自带的 WinUSB。计划任务用于恢复这批硬件在切换版本时丢失的绑定，依赖系统事件和管理员安装。正式分发时，优先让 ROM 和运行态通过 [Microsoft OS 描述符报告 WINUSB 兼容 ID](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/automatic-installation-of-winusb)。无法修改设备描述符时，可以制作匹配硬件 ID 的 [WinUSB INF](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/winusb-installation)，将带有[可信目录签名的驱动包](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/driver-store)预装进 Driver Store。自动绑定后，仍需由用户态程序加载 RAM 固件。

## 历史共存测试

BLE 先连接时，测试程序在 DLI `0x0C02` 中把星闪广播间隔的最小值和最大值都设为 211 个 125 µs 时隙（26.375 ms）。本机实测 BLE 连接间隔为 50 ms。旧广播间隔为 25 ms，容易反复落在 BLE 周期的相同位置。调整后广播时机随周期移动。直接通过 DLL 发送 DLI 的应用需自行设置该参数。星闪先连接和单独星闪测试沿用 200 个时隙。

旧 C# 工具在 Windows 10 19045 上使用两根 WS73E 实测，两种角色方向及两种顺序各运行 10 次，共 40 次全部通过。每次建链等待上限仍为 12 秒，测试程序不自动重连。
