# 故障排查

先保存未导出的调试记录。确认正在运行 [CLI 0.2.0](cli.md)，避免混用两套命令。Windows 用 `Get-Command ws73e -All`，macOS 或 Linux 用 `type -a ws73e` 检查 PATH 中的同名程序。

## 按故障发生的位置检查

| 现象 | 检查与处理 |
| --- | --- |
| `list` 为空 | 在 Windows 设备管理器、macOS 系统信息的 USB 页面或 Linux 的 `lsusb -d ffff:3733` 中确认 USB 设备。虚拟机和宿主机只能由一方接管该接口。 |
| `list` 显示 ROM 或 unknown | ROM 等待加载，按[平台说明](quickstart.md)处理。未知版本先核对型号和 USB 描述符，不要强行上传。 |
| `runtime` 但自检失败 | 先退出占用程序，运行 `ws73e doctor --json`。核对端口，再用 `ws73e probe 0 --protocol sle --no-boot` 和 `ws73e probe 0 --protocol ble --no-boot` 分别检查。 |
| `DEVICE_BUSY` 或 `PERMISSION_DENIED` | 关闭对应会话，确认 Windows 绑定、Linux USB 权限或内核版的 HCI 通道和 SLE 节点权限。`doctor` 发现检查项失败时整体返回 6，具体原因在 `data.checks`。 |
| 能扫描，无法建立连接 | 确认协议一致，广播仍在有效期内，且选中本次扫描带 Debugger 标识的目标。使用完整 `protocol:type:address`，不要凭名称或上次地址连接。 |
| 一对多只收到部分消息 | 使用 `--jsonl` 时，按 `data.seq` 对照 `delivered` 和 `target_error` 事件，查看 `fanout` 事件的 `data.failed` 与最终错误。先确认每个目标是否已收到，避免重发已确认的消息。只接两台时使用单发。 |
| 压测异常 | 保存 `--jsonl` 的最终 `summary`。检查 `data.flows` 中各方向的 `lost`、`bad`、`duplicate` 和 `acl.pending`，中间采样的未确认数可能包含在途包。 |
| 看不到设备或命令的旧编号变了 | USB 重插后运行 `ws73e list --json`，核对序列号和端口。重连时不要复用旧连接句柄。 |

## Windows 任务与绑定

管理员打开 64 位 Windows PowerShell 5.1。下列命令只读，能在 CLI 缺失时检查安装位置、系统任务和设备绑定。

```powershell
$key = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WS73E'
Get-ItemProperty -LiteralPath $key | Format-List AppRoot,InstallLocation,DisplayVersion,HeartbeatRecovery
Get-Service -Name Schedule
$task = Get-ScheduledTask -TaskPath '\' -TaskName 'WS73E Hotplug'
$task | Format-List State,Description
$task.Principal | Format-List UserId,RunLevel
$task.Actions | Format-List Execute,WorkingDirectory
$task.Triggers | Format-List Enabled,CimClass,Subscription
Get-PnpDevice -PresentOnly |
    Where-Object InstanceId -like 'USB\VID_FFFF&PID_3733\*' |
    Format-Table Status,Service,Problem,InstanceId
```

- **任务不存在或无法注册**。只手动执行安装脚本或只复制 CLI 不会创建任务。若通过安装包安装，请核对服务状态、安装目录中的 `Ws73eHotplug.exe` 和是否存在同名任务。任务应由 SYSTEM 运行，含启动和设备事件两个触发器。若有同名无关任务，先查清归属，避免覆盖。保存安装详情和任务计划程序事件，再用同一类型的安装包修复。无需更改全局 PowerShell 执行策略。
- **代码 28**。检查缺驱动实例的硬件标识和兼容接口。安装程序只为匹配的未绑定设备配置 WinUSB。已绑定其他驱动时先确认用途。[任务检查和手动触发](windows-recovery.md#拔插和重启后的恢复)。
- **代码 43 且设备描述符读取失败**。上述按 VID/PID 筛选的列表可能没有这台设备。查看设备管理器中的未知 USB 设备，检查供电、集线器和直连端口。此时程序无法确认目标身份，固件软复位不可用。
- **写入错误 121 或配置不回包**。先退出占用程序，再单独自检。若满足条件，参考[固件软复位](windows.md#固件软复位)。不要循环发送唤醒或休眠指令。

## Linux 和 macOS

Linux 默认版先通过 `version --json` 确认 `nusb`。若设备显示 `kernel-bound`，检查接口归属和其他进程。无权访问 `/dev/bus/usb` 时，按 [USB 权限说明](linux.md#普通用户-usb-权限)处理，确认 ROM 和运行态都能打开。

仅在使用 Linux 内核版时运行 `dkms status -m ws73e`、`lsmod | grep ws73e`，再检查 `journalctl -k -b | grep -i ws73e`。`doctor` 的 `hci_access = unknown` 表示只读诊断未尝试占用 HCI 通道。按照 [Linux 映射步骤](linux-kernel.md#通过-dkms-安装驱动)核实具体设备，避免误关系统蓝牙。

若透传后能看到 USB 和内核注册日志，但 HCI 返回错误 97 或星闪节点访问返回错误 1，先确认虚拟机是否共享宿主内核、设备权限和套接字支持。请看[虚拟机说明](virtualization.md)。

macOS 上先退出 Debugger，检查虚拟机 USB 转接。ROM 重新枚举后要归同一台主机管理。`boot` 等待超时时重新运行 `list`，根据相同端口和序列号查找。Debugger 退出后没有后台监控，仍可使用 [CLI 按需加载固件](macos.md#加载和自检)。

## 报告问题

附上操作系统与架构、CLI 版本、设备数量、供电方式、可复现命令、退出码及相关错误。注明是安装、重插、重启、唤醒还是通信中断。公开日志前请遮盖序列号、无线地址、用户名、周边设备名称和业务数据。
