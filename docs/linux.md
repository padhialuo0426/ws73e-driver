# Linux 默认使用 nusb

Windows、macOS 和 Linux 的 CLI 与 Rust Bridge 共用 nusb。Linux 默认用 usbfs 访问 `/dev/bus/usb/BBB/DDD`，程序内嵌 RAM 固件和两份校准数据。日常收发无需安装 libusb、DKMS、内核头文件或单独复制固件。

| 用途 | 选择 | `ws73e version --json` 的 `data.transport` |
| --- | --- | --- |
| Debugger、命令行自检、BLE / SLE 收发、USB 透传 | 默认构建 | `nusb` |
| BlueZ、系统 HCI 适配器、`/dev/hwsleN` | [可选内核组件](linux-kernel.md)及其配套 CLI | `ws73e.ko` |

## 安装或构建

已有对应架构的默认可执行文件时直接运行 `./ws73e version --json`。从完整仓库构建时在根目录执行以下命令。普通用户运行即可。

```sh
cargo build --manifest-path cli-tool/Cargo.toml --release --locked
tool=./cli-tool/target/release/ws73e
"$tool" version --json
"$tool" list
"$tool" doctor
```

`list` 可用于只读枚举，能列出设备不一定代表有权限打开。`doctor` 会尝试申请并立即释放接口，核对内嵌文件，既不复位也不上传。需要固定目标时从 `list --json` 复制 `serial:` 或 `port:` 选择器并加引号。

## 普通用户 USB 权限

已能执行 `doctor` 和 `probe` 的用户可跳过这一步。对于使用 systemd-logind 的本地桌面，[可选规则](../linux/udev/70-ws73e.rules)仅为 `ffff:3733` 的 `0100` 和 `0318` 两个阶段添加 `uaccess`。不创建后台进程，不运行程序，不授予全体用户写权限。安装前确认同名文件不是自己维护的规则。

```sh
sudo install -D -m 0644 linux/udev/70-ws73e.rules /etc/udev/rules.d/70-ws73e.rules
sudo udevadm control --reload-rules
```

重新插入目标设备，再用普通用户执行 `"$tool" doctor`。需要排查时可用 `lsusb -d ffff:3733` 获取总线及设备号，检查对应 USB 节点的读写权限。切换到运行态时设备号可能改变。规则匹配细节见 [udev 文档](https://www.freedesktop.org/software/systemd/man/latest/udev.html)和 [systemd 座席规则](https://github.com/systemd/systemd/blob/main/rules.d/73-seat-late.rules.in)。

SSH、容器和虚拟机可能没有活动的本地桌面会话。需要由管理员为指定用户或受控组授予目标 USB 节点读写权限，容器还需允许该设备。不要修改整个 USB 目录的权限。OrbStack 示例见[虚拟机透传](virtualization.md)。

## 典型操作与恢复

```sh
"$tool" boot 0
"$tool" list
"$tool" probe 0
"$tool" scan sle 0 --duration 6
```

1. 核实设备编号。`boot` 仅在 ROM 阶段上传，运行态不重复下载。切换时等待原端口和序列号，Linux 还为 udev 权限生效留出短暂重试时间。
2. `probe` 会复位无线控制器，执行前请退出占用同一模组的程序。`watch --jsonl` 只监视变化。普通通信命令可按需加载固件，禁止上传用 `--no-boot`。
3. 使用新版 Debugger 时，空闲的 `ws73e bridge` 会检测新插入的 ROM 模组并尝试自动加载。失败时检查权限、设备归属和端口，再手动刷新。关闭程序后没有后台加载服务。
4. 仅在初始化异常且确认目标后使用 `"$tool" reset 0 --firmware --timeout 20`。它会中断该模组的 USB 会话，要求设备处于运行态并有可核实的序列号。恢复后再次枚举和自检。不会重连旧会话或重发消息。

## 从旧内核版切换

如果 `list --json` 中 `driver` 为 `kernel-bound`，接口已有驱动或其他程序占用。先关闭对应会话。查看 `lsusb -t` 或对应接口的 sysfs 驱动符号链接；不要按编号猜测归属。默认程序不会强制解绑或自动切换后端。

- 若仍需系统蓝牙或星闪字符设备，保留模块并改用[内核后端](linux-kernel.md#可选的配套-cli)。
- 若已确定绑定的是 `ws73e` 且所有相关设备均已停止使用，可先拔下 WS73E，再执行 `sudo modprobe -r ws73e`。单次卸载不能阻止下次插入自动加载。永久切换请按[移除说明](linux-kernel.md#升级与移除)处理自己安装的 DKMS 版本。
- 其他驱动占用时先确认其用途。请勿为切换 WS73E 而整体卸载系统蓝牙驱动。

## 移除

退出会话后删除自己放置的可执行文件即可。若安装了上面的规则，确认文件仍与仓库版本一致后执行下列命令，随后重新插入设备。

```sh
cmp linux/udev/70-ws73e.rules /etc/udev/rules.d/70-ws73e.rules &&
    sudo rm /etc/udev/rules.d/70-ws73e.rules &&
    sudo udevadm control --reload-rules
```

用户态版不安装内核模块，也不会删除其他工具使用的固件文件。
