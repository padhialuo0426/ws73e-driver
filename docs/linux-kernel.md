# 可选组件 · WS73E Linux 内核驱动

仅当需要让 BlueZ 识别 WS73E、通过标准 HCI 接口访问 BLE，或者由现有程序打开 `/dev/hwsleN` 时才需要此组件。普通 Debugger 和 CLI 默认使用 nusb。不要让两种路径同时控制同一 USB 接口。

独立内核源码包可直接构建本模块，不依赖 Rust、GUI 或 Windows 工具。内核代码与测试脚本采用 [GPL-2.0-only](../LICENSE)，固件适用提供方许可。以下命令从仓库根目录或独立源码包的解压根目录执行。源码、Makefile 和 DKMS 配置位于 [linux/driver/](../linux/driver/)。

每插入一台设备，内核模块会为其注册一个 `hciX` 和一个 `/dev/hwsleN`。拔出时只注销对应模组。两套编号独立分配，可通过同一 USB 接口下的 sysfs 节点确认对应关系。

## 内核兼容性

| 已验证的平台 | 内核 | 源码准备 |
| --- | --- | --- |
| QEMU x86_64 | `7.0.0-56-generic` | 使用对应 Ubuntu 头文件直接构建，已验证运行态双向通信 |
| Arch Linux x86_64 | `7.3.6-arch1-1` | 直接构建 |
| 树莓派 4B，ARM64 | `6.18.50+rpt-rpi-v8` | 直接构建 |
| 香橙派 AI Pro，ARM64 | `5.10.0+` | 先应用 [5.10 补丁](../linux/patches/ws73e-linux-5.10.patch) |

在目标系统上安装 DKMS、编译工具和与目标内核匹配的头文件。Arch 使用 `linux` 内核时可执行 `sudo pacman -S --needed dkms base-devel linux-headers bluez-utils usbutils`。其他内核使用各自的头文件包。

仅在上表的 AI Pro 旧内核上，从干净的仓库根目录执行以下步骤，适配头文件及蓝牙 HCI 接口。其他厂商内核的适配情况取决于其回移补丁。

```sh
git apply --check linux/patches/ws73e-linux-5.10.patch && git apply linux/patches/ws73e-linux-5.10.patch
```

## 安装 WS73E 固件

默认使用[USB 接收恢复修正版](usb-rx-experiment.md)，基于 WS73 Linux SDK 1.10.113，两个校准文件保持原样。本轮 Linux 测试从运行态开始，尚未复测由内核从 ROM 上传这份镜像。克隆仓库后，可离线校验并安装。在仓库根目录执行以下命令，校验全部通过后才会安装。

```sh
(
    set -eu
    cd firmware/ws73e
    sha256sum -c SHA256SUMS
    sudo install -d /lib/firmware/ws73e
    sudo install -m644 ws73.bin wifi_cali.bin btc_cali.bin /lib/firmware/ws73e/
)
```

| 固件文件 | SHA-256 |
| --- | --- |
| [ws73.bin](../firmware/ws73e/ws73.bin) | `843464db4e438606f3a9ad263021a66ab53eeb14381b093d9126a59105d6bc95` |
| [wifi_cali.bin](../firmware/ws73e/wifi_cali.bin) | `c22a77c7323bea46ed8e6c10f105a3a4f3168a40888b3361324aeee3fcab73b4` |
| [btc_cali.bin](../firmware/ws73e/btc_cali.bin) | `93a2d1a944a762c47ac11932f3dc32dc3cf77959cc5e0e2038cc97b027e8cb0c` |

### 回退到原厂固件

仓库中的[原厂备份](../firmware/factory/ws73e/)含三份文件及独立校验清单。回退时，将上面安装命令的工作目录换为 `firmware/factory/ws73e`。也可从安信可下载 SDK，使用[原厂校验清单](../firmware/factory/ws73e/SHA256SUMS)校验后安装。以下命令会安装原厂版本。

```sh
(
    set -eu
    sums="$PWD/firmware/factory/ws73e/SHA256SUMS"
    sdk=ws73_sdk_linux_WS73_1.10.113.tar.gz
    if [ ! -f "$sdk" ]; then
        curl -fL -o "$sdk" "https://aithinker-static.oss-cn-shenzhen.aliyuncs.com/docs/Public%20Document%20Center/NearLink/ai-ws1/Support/$sdk"
    fi
    echo "39431718b3ab77cc26ca553acca401b97f71b47ea7c3417ebed19899f979a6d1  $sdk" | sha256sum -c -
    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' EXIT
    tar -xzf "$sdk" -C "$tmp" firmware/e/ws73.bin firmware/e/wifi_cali.bin firmware/e/btc_cali.bin
    (cd "$tmp/firmware/e" && sha256sum -c "$sums")
    sudo install -d /lib/firmware/ws73e
    sudo install -m644 "$tmp"/firmware/e/*.bin /lib/firmware/ws73e/
)
```

## 通过 DKMS 安装驱动

首次安装前运行 `dkms status -m ws73e`。若同版本已经注册，请参阅[升级与移除](#升级与移除)。首次安装时，从已为目标内核准备好的仓库根目录执行以下命令。

```sh
(
    set -eu
    cd linux/driver
    version=1.10.113_9
    sudo install -d "/usr/src/ws73e-$version"
    sudo install -m644 Makefile build.sh dkms.conf ws73e.h ws73e-main.c ws73e-boot.c "/usr/src/ws73e-$version/"
    sudo dkms add -m ws73e -v "$version"
    sudo dkms install -m ws73e -v "$version" -k "$(uname -r)"
    sudo modprobe ws73e
    dkms status -m ws73e
)
```

启用了强制模块签名的内核需要信任 DKMS 使用的签名密钥。仅编译模块时，在仓库根目录执行 `make -C "/lib/modules/$(uname -r)/build" M="$PWD/linux/driver" modules`，输出文件为 `linux/driver/ws73e.ko`。

插入模组后，可用 `lsusb -d ffff:3733` 查看 USB 枚举，用 `bluetoothctl list` 查看蓝牙控制器。以下命令按 USB 接口列出对应的 BLE 和 SLE 设备名。

```sh
for iface in /sys/bus/usb/drivers/ws73e/*:1.0; do
    [ -d "$iface" ] || continue
    printf '%s\n' "${iface##*/}"
    ls -1 "$iface/bluetooth" "$iface/misc"
done
```

同一接口下的 `hciX` 和 `hwsleN` 属于同一块模组，X 与 N 可能不同。BlueZ 可使用内核注册的 HCI 适配器。下方独立脚本用于验证内核接口。

### 可选的配套 CLI

独立内核包不包含 CLI。如果手边有完整驱动仓库且需要通过 CLI 验证系统接口，请在完整仓库根目录单独构建内核后端。单独的目标目录能避免覆盖默认的 USB 直连版。

```sh
cargo build --manifest-path cli-tool/Cargo.toml --release --locked --no-default-features --features linux-kernel --target-dir cli-tool/target/kernel
tool=./cli-tool/target/kernel/release/ws73e
"$tool" version --json
"$tool" list
"$tool" doctor
```

`data.transport` 应为 `ws73e.ko`。`doctor` 检查星闪设备的读写权限，不占用 HCI 用户通道。自检前请结束对应设备的蓝牙会话，确认该 HCI 适配器已关闭且未被占用。不要关闭系统内置蓝牙。以具备 HCI 用户通道和字符设备权限的身份执行 `"$tool" probe 0`，将编号换成实际目标。此后端的 `boot` 只等待内核完成加载，不支持 `reset --firmware`。

## 升级与移除

- 仅更新内核时，确认新内核头文件已安装。检查 `dkms status -m ws73e` 是否包含该内核。若已注册源码但没有为当前运行的内核构建，执行 `sudo dkms install -m ws73e -v 1.10.113_9 -k "$(uname -r)"`，再运行 `sudo modprobe ws73e`。
- 替换同版本的手动安装源码时，先记录 `dkms status -m ws73e` 中需要保留的内核版本，按下方步骤移除旧版，再按[首次安装步骤](#通过-dkms-安装驱动)复制并注册新源码。首次安装命令只为当前内核构建，其他内核需分别用对应版本号替换 `-k` 的参数。
- 仅更新固件时，无需重复执行 `dkms add`。先保留原文件，校验后安装新文件，完全断电重插再自检。
- 移除当前版本前请停止相关程序，拔下所有 WS73E，确认没有其他应用依赖该模块。以下命令会从所有已注册的内核中移除此版本。模块未加载时可跳过第一条。

```sh
sudo modprobe -r ws73e
sudo dkms remove -m ws73e -v 1.10.113_9 --all
dkms status -m ws73e
```

若当初按本页手动复制到 `/usr/src/ws73e-1.10.113_9/`，移除 DKMS 记录后核对该目录与 `/lib/firmware/ws73e/` 的残留。只移除自己复制且没有其他驱动使用的文件。由包管理器安装的版本请使用相应的卸载流程。

## 硬件测试

测试脚本位于 [linux/tests/](../linux/tests/)。从仓库根目录执行以下命令。

| 设备条件 | 命令 | 检查内容 |
| --- | --- | --- |
| 至少两块 WS73E | `sudo bash linux/tests/test-dynamic.sh` | 识别每块的 HCI 和 SLE 接口，按相邻两块分组测试空口广播和扫描 |
| 四块 WS73E | `sudo bash linux/tests/test-ws73e-connected-matrix.sh` | 遍历六种配对，分别建立 BLE GATT 和星闪 SSAP 连接，校验双向应用数据 |
| 至少四块 WS73E | `sudo python3 -u linux/tests/test-dynamic-hotplug.py` | 按提示拔出并重新插入一块，检查设备节点、已打开的描述符以及其余模组的通信 |

四设备连接测试的成功标记为 `MATRIX_EXIT SSAP=0 GATT=0`。要保留日志，可把标准输出和错误输出一起写入本地 `logs/` 目录。

```sh
mkdir -p logs
sudo bash linux/tests/test-ws73e-connected-matrix.sh >"logs/matrix-$(date +%Y%m%d-%H%M%S).log" 2>&1
```
