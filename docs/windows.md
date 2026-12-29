# WS73E Windows x64 用户态驱动

当前源码使用 [Rust CLI 0.2.0](cli.md)。旧 Windows 安装包的两个设备参数顺序相反。历史硬件记录保留当时的命令和数据。

## 用单个 EXE 安装

1. 插入 WS73E，关闭占用模组的程序。双击 `WS73E-Setup-x64.exe` 并确认管理员权限。如果已安装 Debugger 整合版，请使用对应的整合安装程序升级。两种安装包共用卸载注册表项与计划任务，不要并排安装。
2. 按向导安装。程序将驱动库、命令行工具和固件放到 `C:\Program Files\WS73E`，为匹配且没有驱动的设备绑定系统自带的 WinUSB，加载固件并自检。安装程序还会注册 `WS73E Hotplug` 计划任务，用于重插和[固件软复位](#固件软复位)后的恢复。未接设备时可先安装，插入后等待自动恢复。
3. 在 PowerShell 中运行以下命令。确认每根模组都显示 `runtime`。后文的测试命令使用源码构建路径，使用安装版时将 `.\bin\ws73e.exe` 换成 `.\ws73e.exe`。

```powershell
Set-Location "$env:ProgramFiles\WS73E"
.\ws73e.exe list
```

安装包本身未做代码签名。卸载时在 Windows 设置的“已安装的应用”中选择“WS73E USB 驱动 (x64)”。卸载程序会移除热插拔任务和本项目的文件，保留系统 WinUSB 及设备绑定。若要解除绑定，见下文[手动安装和验证](#手动安装和验证)。

若安装前未插设备，独立安装包会返回退出码 2，文件和热插拔任务已安装。返回 1 表示安装过程出错，请检查详情。此处的 2 与 CLI 的参数错误含义不同。独立安装包没有添加 PATH 的选项。

## 拔插和重启后的恢复

断电后模组回到 ROM，Windows 可能需要重新绑定 WinUSB。计划任务 `WS73E Hotplug` 在系统启动及匹配的 PnP 事件发生时运行无窗口程序。恢复后重新执行 `list` 并核对端口，再执行 `probe --all`。若出现代码 28、43、写入超时或任务注册失败，请先看[诊断表](troubleshooting.md#windows-任务与绑定)，再查[恢复步骤](windows-recovery.md)。

### 固件软复位

只有目标处于运行态、序列号可用且热插拔任务通过检查时，才考虑 `ws73e reset 0 --firmware`。请先核对设备 0 的身份并关闭现有会话。该操作会使指定设备暂时从 USB 消失，再等待原设备回到运行态。详情见[软复位机制](windows-recovery.md#固件软复位)。普通自检只复位无线控制器。

## 当前固件与回退

安装包默认加载 [USB 接收恢复修正版](usb-rx-experiment.md)。运行安装包时，即使已连接的设备显示 `runtime`，程序也会让它们进入 ROM，重新加载经过 SHA-256 验证的固件并握手。升级会中断连接，请先退出占用设备的应用。平时插入设备仍由热插拔任务按需处理。

原厂版本和修正版均显示 `REV_0318`。可在管理员 PowerShell 中查询最近一次由安装程序或热插拔任务确认的固件哈希。这个记录表示已完成上传和配置握手，不是对 RAM 的直接读回。

```powershell
$cache = Get-Item 'HKLM:\SOFTWARE\WS73E\Hotplug'
Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'USB\VID_FFFF&PID_3733\*' |
    ForEach-Object { $cache.GetValue('Firmware:' + $_.InstanceId) }
```

修正版哈希为 `843464db4e438606f3a9ad263021a66ab53eeb14381b093d9126a59105d6bc95`。安装目录的 `factory\` 和仓库的 [firmware/factory/ws73e/](../firmware/factory/ws73e/) 保留原厂固件与独立的校验清单。卸载时安装目录内的备份也会被移除。回退需使用与原厂哈希匹配的旧版安装包。先断开模组，安装旧版，重新接入后按该版本说明进行自检。直接覆盖新版的 `ws73.bin` 会导致校验失败。

## 从源码构建

以下命令都在仓库的 [windows/](../windows/) 目录中执行，构建时无需连接模组。需要 x64 Windows、稳定版 Rust MSVC 工具链、Visual Studio C++ Build Tools、Windows SDK 和 .NET Framework 4.x 自带的 C# 编译器。用普通权限打开 Windows PowerShell，检查编译器路径并运行 [build.cmd](../windows/build.cmd)。

```powershell
Test-Path "$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
.\build.cmd
if ($LASTEXITCODE -ne 0) { throw "WS73E build failed" }
Get-Item .\bin\Ws73eUsb.dll, .\bin\ws73e.exe, .\bin\Ws73eHotplug.exe
```

编译器路径应存在。脚本从 [driver/](../windows/driver/) 编译 `Ws73eUsb.dll` 和热插拔组件，从 [cli-tool/](../cli-tool/) 构建 `ws73e.exe`，生成 SHA-256 校验文件，输出到 `bin/`。Rust CLI 内嵌校验过的固件，安装和自动恢复组件仍使用独立固件文件。手动安装请保留源码目录结构，普通部署使用下方安装包。

### 生成安装包

在 Windows x64 上安装 NSIS 3，将 `makensis.exe` 放在默认目录或加入 PATH。在仓库的 [windows/](../windows/) 目录中运行 [package.cmd](../windows/package.cmd)，脚本会先编译驱动和工具，再按 [setup.nsi](../windows/installer/setup.nsi) 打包。

```powershell
.\package.cmd
if ($LASTEXITCODE -ne 0) { throw "WS73E packaging failed" }
Get-Item .\bin\WS73E-Setup-x64.exe
```

可在管理员 PowerShell 中运行以下预检。它会临时解包，检查原生 CLI 版本、架构与摘要、驱动程序集、固件校验值和已接设备的驱动状态，不安装文件或绑定设备。退出码 0 表示预检通过，未插设备时也可通过。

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

安装脚本仅为当前已连接、没有驱动且匹配 WS73E 标识和接口的设备选择系统的 `winusb.inf`。它随后调用 `boot --all` 并等待设备重新枚举，必要时给运行态设备绑定 WinUSB，最后执行 `probe --all --no-boot`。此过程会复位两种无线控制器，先退出使用这些棒的其他程序。若启动时 USB 被虚拟机接管，释放设备后重新执行安装脚本。

直接运行脚本不会注册热插拔任务。独立 CLI 没有安装记录时可为已经绑定 WinUSB 的 ROM 设备上传固件。切换到运行态后若绑定再次丢失，需重新运行安装脚本。如果设备管理器报告代码 28，重新运行安装脚本。要解除绑定，在设备管理器中对相应的 WS73E 选择“卸载设备”，保留系统的 WinUSB 驱动包。

接入两台模组，确认 `list` 显示编号 0 和 1。下面交换主设备和从设备角色，分别测试两种协议的属性交互和消息分片。每次应看到 `SLE  PASS` 和 `BLE  PASS`，进程返回 0。

```powershell
.\bin\ws73e.exe probe --all
.\bin\ws73e.exe pair --central 0 --peripheral 1
.\bin\ws73e.exe pair --central 1 --peripheral 0
```

[共存与压测命令](cli.md#两台设备验证链路) · [旧版 Windows 测试记录](windows-recovery.md)

## 工作方式

在 Windows 10 x64 19045 上测试过两块 USB ID 为 `FFFF:3733` 的 WS73E。微软签名的 WinUSB 负责 USB 传输，`Ws73eUsb.dll` 负责下载固件、处理 HCC 队列以及收发 SLE DLI 和 BLE HCI 帧。原 .NET 应用通过 DLL 选择并操作每根棒。新版 CLI 直接通过 nusb 使用 WinUSB。

Windows 10 原生蓝牙栈支持一个本地控制器，微软的硬件指南要求本地控制器同时支持 BR 和 LE。两根受测 WS73E 的 HCI Read Local Supported Features（`0x1003`）均返回 `00 00 00 00 60 00 00 00`，即仅支持 LE。因此本实现通过 WinUSB 使用 BLE 和星闪，系统蓝牙设置和 WinRT Bluetooth API 无法直接选择这两根棒。[微软蓝牙 FAQ](https://learn.microsoft.com/en-us/windows-hardware/drivers/bluetooth/bluetooth-faq) · [Windows 10 蓝牙硬件要求](https://learn.microsoft.com/en-us/windows-hardware/design/component-guidelines/bluetooth#hardware)

### .NET 控制器和 USB 流控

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

`Radio(false, true)` 打开 BLE。控制命令使用 `Dli` 或 `Hci`，裸帧使用 `WriteDli`、`ReadDli`、`WriteHci`、`ReadHci`。读操作接收帧匹配谓词和毫秒超时，未匹配的帧在队列中暂存。连接建立等异步操作需继续等待对应事件。应用收到拔出错误后应释放原对象并重新枚举。可参考 [Rust 链路实现](../cli-tool/src/link.rs) 中的报文。
