# WS73E Windows x64 用户态驱动

## 用单个 EXE 安装

1. 插入 WS73E，关闭占用模组的程序。双击 `WS73E-Setup-x64.exe` 并确认管理员权限。只需这一个文件，安装时无需联网。
2. 按向导安装。程序将驱动库、命令行工具和固件放到 `C:\Program Files\WS73E`，为匹配且没有驱动的设备绑定系统自带的 WinUSB，加载固件并自检。安装程序还会注册 `WS73E Hotplug` 计划任务，用于重插和[固件软复位](#固件软复位)后的恢复。未接设备时可先安装，插入后等待自动恢复。
3. 在 PowerShell 中运行以下命令。确认每根模组都显示 `runtime`。后文的测试命令使用源码构建路径，使用安装版时将 `.\bin\ws73e.exe` 换成 `.\ws73e.exe`。

```powershell
Set-Location "$env:ProgramFiles\WS73E"
.\ws73e.exe list
```

安装包本身未做代码签名。卸载时在 Windows 设置的“已安装的应用”中选择“WS73E USB 驱动 (x64)”。卸载程序会移除热插拔任务和本项目的文件，保留系统 WinUSB 及设备绑定。若要解除绑定，见下文[手动安装和验证](#手动安装和验证)。

### 当前固件与回退

安装包默认加载 [USB 接收恢复修正版](usb-rx-experiment.md)。运行安装包时，即使已连接的设备显示 `runtime`，程序也会让它们进入 ROM，重新加载经过 SHA-256 验证的固件并握手。升级会中断连接，请先退出占用设备的应用。平时插入设备仍由热插拔任务按需处理。

原厂版本和修正版均显示 `REV_0318`。可在管理员 PowerShell 中查询最近一次由安装程序或热插拔任务确认的固件哈希。这个记录表示已完成上传和配置握手，不是对 RAM 的直接读回。

```powershell
$cache = Get-Item 'HKLM:\SOFTWARE\WS73E\Hotplug'
Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'USB\VID_FFFF&PID_3733\*' |
    ForEach-Object { $cache.GetValue('Firmware:' + $_.InstanceId) }
```

修正版哈希为 `843464db4e438606f3a9ad263021a66ab53eeb14381b093d9126a59105d6bc95`。安装目录的 `factory\` 和仓库的 [firmware/factory/ws73e/](../firmware/factory/ws73e/) 保留原厂固件与独立的校验清单。卸载时安装目录内的备份也会被移除。回退需使用与原厂哈希匹配的旧版安装包。先断开模组，安装旧版，重新接入后执行 `probe`。直接覆盖新版的 `ws73.bin` 会导致校验失败。

## 拔插和重启后的恢复

WS73E 的固件存放在 RAM 中。断电重插后，同一根模组会从运行态 `REV_0318` 回到 ROM `REV_0100`。Windows 可能在两次切换时都清除手动选择的 WinUSB 绑定，设备管理器显示代码 28。这时系统仍有设备记录，但应用暂时枚举不到可打开的 USB 接口。

[热插拔任务](../windows/installer/hotplug.ps1)在开机和 Windows 记录空驱动配置事件（Kernel-PnP/Configuration 400）时以 SYSTEM 身份直接启动无控制台窗口的 [Ws73eHotplug.exe](../windows/installer/Hotplug.cs)。安装和卸载使用系统自带的 64 位 Windows PowerShell 5.1，拔插时不启动 PowerShell。恢复程序直接查询 Windows 配置管理器，只为 USB ID、版本和接口匹配且没有驱动的 WS73E 绑定 WinUSB。任务按设备实例加载固件，并在运行态重新绑定。

电脑热重启或 USB 端口复位后，设备可能保留 `REV_0318`，但第一笔批量写入会超时（Win32 121）。[驱动库](../windows/driver/Radio.cs)只在初始化平台队列的第一笔选择请求报错 121 时，通过控制端点 EP0 发送 WS73 SDK 1.10.113 定义的 `H2D_MSG_HOST_WORK`（14），等待 50 毫秒后重试一次队列选择。后续平台与 BSLE 配置需收到确认。正常路径不额外发送唤醒消息，应用数据也不会自动重发。

开机后，恢复任务首次运行时会持续发现设备 12 秒，空闲时每 250 毫秒检查一次。设备一出现就可开始握手，无需等待扫描结束。恢复任务对每次新枚举的设备执行这项握手。成功后，在 `HKLM\SOFTWARE\WS73E\Hotplug` 的易失性注册表项中记录设备实例对应的本次到达时间，避免重复事件再次打开同一设备。任务不会抢占应用已打开的设备。一根握手失败时，任务仍会处理其余设备并返回非零状态。若 Windows 仅显示 `USB\DEVICE_DESCRIPTOR_FAILURE`（代码 43），无法确认硬件身份，任务不会为该端口绑定驱动。

重插后等待几秒，再运行 `list`。如果仍缺少设备，可在管理员 PowerShell 中检查任务和系统设备状态，必要时手动触发一次恢复。

```powershell
Get-ScheduledTaskInfo -TaskName 'WS73E Hotplug'
Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'USB\VID_FFFF&PID_3733\*'
Start-ScheduledTask -TaskName 'WS73E Hotplug'
```

应用应释放拔出前的句柄，再次调用 `Dongle.Paths()` 并按设备路径打开，不能依赖上一次的设备编号。`list` 显示 `runtime` 仅说明接口可以打开。任务只验证配置握手，可能没有匹配到任何设备。验证无线控制器时，先关闭占用设备的程序，再执行 `ws73e.exe probe`。

### Windows 11 实测

在 Windows 11 x64 26300 上，加入握手检查前，两根 WS73E 断电重插后，分别用 2.53 秒和 1.40 秒恢复。从系统首次记录该设备缺驱动的事件算起，到最后一次 USB 接口重新出现为止，每 40 毫秒检查一次。两个样本均通过 `probe` 和双棒 `pair`，时间不含插入到第一次系统事件的延迟。

在复位 USB 端口的对照试验中，旧版曾在两根设备上出现首笔 36 字节写入超时。发送 `HOST_WORK` 后，初始化和双向读写恢复。

加入配置重试前的版本在两根设备都能正常通信的状态下完成了一次 Windows 重启测试。任务于 13:03:00 启动，两根设备分别于 13:03:03.534 和 13:03:04.344 枚举，均有匹配本次到达时间的握手记录。期间无需手动运行任务或拔插。随后通过 `probe`、两个角色方向的 `pair` 和 `coex`。在 `stress --ble-first 30 0 1` 测试中，4 个方向共发送 29,036 个应用数据包，排空后全部收到，无重复或内容错误。该结果只反映本次应用层交付。

### 固件软复位

如果 `list` 能看到 `runtime`，但通信异常，请先关闭占用设备的程序。在安装目录执行 `.\ws73e.exe probe`，等待检查完成。这个命令会分别检查所有设备，只有符合下表最后一行条件的故障设备才可能重启固件。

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

## 工作方式

在 Windows 10 x64 19045 上测试过两块 USB ID 为 `FFFF:3733` 的 WS73E。微软签名的 WinUSB 负责 USB 传输，`Ws73eUsb.dll` 负责下载固件、处理 HCC 队列以及收发 SLE DLI 和 BLE HCI 帧。应用通过 DLL 选择并操作每根棒。

Windows 10 原生蓝牙栈支持一个本地控制器，微软的硬件指南要求本地控制器同时支持 BR 和 LE。两根受测 WS73E 的 HCI Read Local Supported Features（`0x1003`）均返回 `00 00 00 00 60 00 00 00`，即仅支持 LE。因此本实现通过 WinUSB 使用 BLE 和星闪，系统蓝牙设置和 WinRT Bluetooth API 无法直接选择这两根棒。[微软蓝牙 FAQ](https://learn.microsoft.com/en-us/windows-hardware/drivers/bluetooth/bluetooth-faq) · [Windows 10 蓝牙硬件要求](https://learn.microsoft.com/en-us/windows-hardware/design/component-guidelines/bluetooth#hardware)

## 从源码构建

以下命令都在仓库的 [windows/](../windows/) 目录中执行，构建时无需连接模组。构建只需要 64 位 Windows 和 .NET Framework 4.x 自带的 C# 编译器。用普通权限打开 Windows PowerShell，检查编译器路径并运行 [build.cmd](../windows/build.cmd)。

```powershell
Test-Path "$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
.\build.cmd
if ($LASTEXITCODE -ne 0) { throw "WS73E build failed" }
Get-Item .\bin\Ws73eUsb.dll, .\bin\ws73e.exe, .\bin\Ws73eHotplug.exe
```

`Test-Path` 应返回 `True`。若返回 `False`，请检查 64 位 .NET Framework 4.x 安装。脚本先将 [driver/](../windows/driver/) 中的源码编译成 `Ws73eUsb.dll`，再用 [cli/](../windows/cli/) 中的源码生成 `ws73e.exe`。脚本还会编译 `Ws73eHotplug.exe`。三个 x64 文件都输出到 `bin/`，运行时放在同一目录。

如果保留仓库目录结构，程序从 [../firmware/ws73e/](../firmware/ws73e/) 加载固件。单独部署时，将 `ws73.bin`、`wifi_cali.bin`、`btc_cali.bin` 一起复制到 EXE 所在目录。首次安装时，还需将 [install.ps1](../windows/installer/install.ps1) 和 [Bind.cs](../windows/installer/Bind.cs) 复制到 EXE 所在目录，再从该目录运行 `.\install.ps1`。

### 生成安装包

在 Windows x64 上安装 NSIS 3，将 `makensis.exe` 放在默认目录或加入 PATH。在仓库的 [windows/](../windows/) 目录中运行 [package.cmd](../windows/package.cmd)，脚本会先编译驱动和工具，再按 [setup.nsi](../windows/installer/setup.nsi) 打包。

```powershell
.\package.cmd
if ($LASTEXITCODE -ne 0) { throw "WS73E packaging failed" }
Get-Item .\bin\WS73E-Setup-x64.exe
```

可在管理员 PowerShell 中运行以下预检。它会临时解包，检查程序集、固件校验值和已接设备的驱动状态，不安装文件或绑定设备。退出码 0 表示预检通过，未插设备时也可通过。

```powershell
(Start-Process .\bin\WS73E-Setup-x64.exe -ArgumentList '/CHECKONLY' -Wait -PassThru).ExitCode
```

## 手动安装和验证

插入至少一根 WS73E，以管理员身份打开 **64 位 Windows PowerShell**，进入仓库的 `windows` 目录。若 VMware 询问 USB 归属，ROM 和固件启动后的设备都要连接到 Windows 主机。

```powershell
.\installer\install.ps1
.\bin\ws73e.exe list
```

确认每根棒都显示 `runtime`。若显示 `WS73E count: 0`，请检查设备是否已插入并由 Windows 主机接管。

安装脚本仅为当前已连接、没有驱动且匹配 WS73E 标识和接口的设备选择系统的 `winusb.inf`。它随后调用 `boot` 并等待设备重新枚举，必要时给运行态设备绑定 WinUSB，最后执行 `probe`。此过程会复位两种无线控制器，先退出使用这些棒的其他程序。若启动时 USB 被虚拟机接管，释放设备后重新执行安装脚本。

直接运行脚本不会注册热插拔任务。已绑定驱动的设备断电重插后，`probe`、`pair` 或 `Dongle.Open` 会根据端点数量决定是否重新下载。如果设备管理器报告代码 28，重新运行安装脚本。要解除绑定，在设备管理器中对相应的 WS73E 选择“卸载设备”，保留系统的 WinUSB 驱动包。

| 命令 | 用途 |
| --- | --- |
| `list` | 枚举设备并报告 ROM 或运行态。编号按当前设备路径排序，重新插拔后可能变化 |
| `boot` | 验证固件 SHA-256，向 ROM 设备下载并等待运行态接口 |
| `probe` | 检查每块棒的 SLE 和 BLE 控制器，显示 HCI 报告的 LE 与 BR/EDR 能力 |
| `pair [服务端编号 客户端编号]` | 依次运行星闪和 BLE 双棒建链、写入和读取测试，默认用 0 和 1 |
| `sle` 或 `ble` | 只测试指定协议，编号参数同上 |
| `coex [--ble-first] [服务端编号 客户端编号]` | 默认先建立星闪连接。加 `--ble-first` 先建立 BLE 连接。两条连接保持期间交替校验双向数据 |

接入两根棒且 `list` 显示编号 0 和 1 后，运行以下命令，交换客户端和服务端角色。每次应看到 `SLE SSAP PASS` 和 `BLE GATT PASS`。

```powershell
.\bin\ws73e.exe pair 0 1
.\bin\ws73e.exe pair 1 0
```

`pair` 使用未加密的测试连接。SLE 交换 SSAP 信息、写入和读回两个独立的 16 字节随机值。BLE 使用临时静态随机地址，通过 ATT 进行 GATT 服务及特征发现，双向各校验 18 字节。测试完成后复位并关闭控制器。命令成功返回 0。

## 双协议共存

在同一对棒上测试两种建链顺序和两个角色方向。第一列编号为服务端，第二列为客户端。

```powershell
.\bin\ws73e.exe coex 0 1
.\bin\ws73e.exe coex 1 0
.\bin\ws73e.exe coex --ble-first 0 1
.\bin\ws73e.exe coex --ble-first 1 0
```

每次先在第一条链路上执行双向读写。保持这条连接并建立第二条链路，交替完成三轮 SSAP 和 GATT 双向读写，每次都逐字节比较随机载荷。关闭第二条链路后，再次通过第一条原有连接读写。成功标记为 `COEX PASS`。

BLE 先连接时，测试程序在 DLI `0x0C02` 中把星闪广播间隔的最小值和最大值都设为 211 个 125 µs 时隙（26.375 ms）。本机实测 BLE 连接间隔为 50 ms。旧广播间隔为 25 ms，容易反复落在 BLE 周期的相同位置。调整后广播时机随周期移动。直接通过 DLL 发送 DLI 的应用需自行设置该参数。星闪先连接和单独星闪测试沿用 200 个时隙。

在 Windows 10 19045 上使用两根 WS73E 实测，上述四条命令各运行 10 次，共 40 次全部通过。每次建链等待上限仍为 12 秒，测试程序不自动重连。

## 双协议持续压力测试

在两根棒上保持相同的服务端和客户端，用下列命令分别持续发送 900 秒。程序会先完成服务发现和连接检查。将 `900` 替换成 1 至 86400 之间的整数即可调整时长。

```powershell
.\bin\ws73e.exe stress --ble-first 900 0 1
.\bin\ws73e.exe stress 900 0 1
```

每块棒由一个工作线程独占。两个线程同时收发，四个方向各自维护序号和发送窗口，默认窗口为 3 包。客户端向服务端发送 Write Command，反向发送 Notification。可在秒数前加 `--window 6` 复测更高负载，支持 1 至 6 包。每个应用值长 16 字节，含 4 字节序号和 12 字节本轮该方向的随机标记。接收端校验连接句柄、协议字段、长度、序号和标记。窗口满时继续处理 USB 输入和另一协议的发送。若窗口持续满 5 秒，程序报告控制器流控超时并终止本轮。整个测试不做应用层重发或自动重连。

- `SAMPLE` 每 30 秒输出一次累计计数。短时测试按测试时长采样。C2S 表示客户端到服务端，S2C 表示服务端到客户端。采样时仍有在途包。
- `FINAL` 在停止提交后再接收 3 秒。每行依次记录阶段、已用毫秒、方向、发送数、有效去重接收数、异常包数、重复数、乱序补回数和最长有效接收间隔（毫秒）。
- `USB` 按设备报告运行态接收次数、异常 HCC 帧和待分发队列峰值。`ACL` 按协议和方向报告控制器容量、在途峰值、提交数、完成数、未完成数、溢出事件和多余完成计数。ACL 计数包含建链后的服务发现与压力测试前的检查数据，`FINAL` 仅统计压力测试载荷。
- `RESULT` 列出最终未交付数、应用层丢包百分比和有效吞吐量。吞吐量按有效去重接收数乘以 128 位、除以发送时长计算，包含测试序号。空口重传数及射频误包率需要独立测量。
- 关闭后建的链路后，程序会再检查先建的连接。若数据丢失、内容异常、出现重复或连接失败，命令返回非零。异常退出时的 `FINAL` 可能包含尚未排空的在途包。

### 控制器和 USB 流控

`GetAclFlow(true)` 从星闪 DLI `0x0402` 读取 ACB 缓冲区信息，`GetAclFlow(false)` 从 BLE HCI `0x2002` 读取 LE ACL 缓冲区信息。两根实测棒每个协议均报告 6 个发送缓冲位。每次 USB 提交成功后占用一位。星闪 `0x0009` 和 BLE `0x13` 完成事件按连接句柄归还对应数量。接收端的应用序号只用于核对交付。压力测试以配置窗口和控制器容量中的较小值限制在途数。

每个设备独立复用 20 KiB USB 接收缓冲区和小包发送缓冲区。DLL 在 HCC 解包时记账，应用从队列取走同一事件时不会重复归还额度。持续双协议收发时，先检查 `InFlight < Capacity` 再提交，并定期用 `Pump` 取出两个协议的事件和数据。同步写入遇到额度耗尽时会继续读取 USB，约 3 秒未获得额度则超时。每个设备的调用方应串行操作并处理好两个协议的回调。

## 应用接口

在 x64 .NET Framework 项目引用 `Ws73eUsb.dll`。每个设备路径由一个同步调用方独占，两个控制器共用该设备的 USB 接收队列。以下示例只检查地址返回长度。

```csharp
using (var device = WS73E.Dongle.Open(WS73E.Dongle.Paths()[0], firmwareDirectory))
{
    device.Radio(true, true); // SLE, enable
    try
    {
        byte[] address = device.Dli(0x0406, new byte[0]);
        Console.WriteLine(address.Length);
    }
    finally
    {
        try { device.Dli(0x0408, new byte[0]); }
        finally { device.Radio(true, false); }
    }
}
```

`Radio(false, true)` 打开 BLE。控制命令使用 `Dli` 或 `Hci`，裸帧使用 `WriteDli`、`ReadDli`、`WriteHci`、`ReadHci`。读操作接收帧匹配谓词和毫秒超时，未匹配的帧在队列中暂存。连接建立等异步操作需继续等待对应事件。应用收到拔出错误后应释放原对象并重新枚举。具体报文见 [PairTest.cs](../windows/cli/PairTest.cs)。
