# ws73e 命令行工具

Windows、macOS 和 Linux 共用 [cli-tool](../cli-tool/) 中的 Rust 源码。本文对应 CLI 0.2.0。先运行 `ws73e version` 确认手中的版本。旧 Windows v0.1.1 安装包内附 C# 工具，升级脚本时请看下方迁移表。

## 从驱动源码构建

保留 `cli-tool/` 和 `firmware/` 在同一级目录。使用当前稳定版 Rust 工具链和系统链接器，在驱动仓库根目录执行以下命令。首次构建需联网获取 Cargo.lock 中锁定的依赖，源码包没有内置工具链或第三方依赖缓存。

```sh
cargo build --locked --release --manifest-path cli-tool/Cargo.toml
cargo test --locked --manifest-path cli-tool/Cargo.toml
```

生成的程序位于 `cli-tool/target/release/ws73e`，Windows 带 `.exe` 后缀。下文写作 `ws73e`，未加入 PATH 时用程序实际路径替换。只需生成驱动源码压缩包时，在仓库根目录运行 `python3 tools/package-source.py`，产物写入 `dist/`。压缩包含 Windows 组件、Linux 内核驱动、CLI、固件及其校验清单，不含 GUI。

| 平台 | 运行条件 |
| --- | --- |
| Windows x64 | 先用[驱动安装包](windows.md)为模组绑定 WinUSB。Debugger 安装目录中的 `cli\ws73e.exe` 可单独调用。已注册热插拔任务时由任务负责加载固件。 |
| macOS | 直接运行项目下的可执行文件，或应用包内的 `Contents/MacOS/ws73e`。无需安装后台服务。 |
| Linux | [默认 nusb 直连](linux.md)，只需 USB 读写权限。需要 hciX 和 /dev/hwsleN 时选用[独立内核组件](linux-kernel.md)。 |

三端默认的 `ws73e version --json` 均报告 `data.transport = "nusb"`。旧 Linux 默认版使用内核接口，即便 CLI 版本号相同也应核对传输方式。可选内核版报告 `ws73e.ko`。

## 第一次使用

```sh
ws73e list
ws73e doctor
ws73e info 0
ws73e probe --all
ws73e scan sle 0 --duration 6
ws73e scan ble 0 --duration 6
```

前三条只读。`probe` 会复位无线控制器。进行通信、自检或复位前，先断开使用同一设备的 GUI 和其他程序。没有设备时 `list` 成功返回空列表。固件版本相同不代表镜像内容相同，`firmware_sha256` 为 null 表示版本未核实。

设备编号从 0 开始，拔插后可能改变。需要固定目标时，从 `ws73e list --json` 复制以 `serial:` 或 `port:` 开头的 `selector`，遇到特殊字符请加引号。前者指定完整序列号，后者指定本机端口。两者都不能唯一识别设备时，`selector` 会退回数字编号，请重新核对目标。只接一台时可以省略大部分单设备命令的编号。多台时请指定编号或在自检、加载时加 `--all`。

- `ws73e watch --jsonl` 输出本次发现、拔插及阶段变化，按 Ctrl+C 退出。
- `ws73e boot 0` 确保设备处于运行态。macOS 和 Linux 默认版可向 ROM 上传 RAM 固件，Linux 内核版等待系统加载。已就绪时不重复下载。诊断时可为通信命令加 `--no-boot`，禁止本次调用主动加载固件。
- `ws73e reset 0 --protocol ble` 只复位 BLE 控制器。省略协议会复位两个控制器。`reset 0 --firmware` 会中断该设备的 USB 连接，Windows 需热插拔任务正常。macOS 和 Linux 默认版由程序自行恢复。Linux 内核版不支持固件级复位。固件级复位至少需要 8 秒超时预算。

## 两台设备验证链路

```sh
ws73e pair --central 0 --peripheral 1
ws73e pair 1 0 --protocol ble
ws73e coex 0 1
ws73e coex 0 1 --ble-first
ws73e stress 0 1 --duration 30 --interval 5 --window 3 --jsonl
```

主设备主动连接，从设备广播。双设备测试只有恰好枚举到两台时才允许同时省略两端。位置参数和显式角色参数不能混用。`pair` 默认先测星闪，再单独测 BLE，测试完成即释放连接。`coex` 同时保持两条链路，交替通信三轮，再检查先建的连接。`stress` 同时测 BLE、SLE 的两个方向，停止发送后再接收 3 秒，最终逐方向核对唯一交付、丢失、重复、坏包及控制器额度。中间采样的在途包不计作最终丢失。时长单位为秒，窗口可选 1 至 6。连接及等待就绪的 `--timeout` 默认 15 秒，独立于测量时长。

## 像串口工具一样收发

在同一台电脑上执行 `ws73e link 0 1 --protocol sle`。有多个从设备时，例如 `ws73e link 0 1 2 3 --protocol ble`。连接成功后每行一条 UTF-8 消息，按回车发送。每条消息为 1 至 65,535 字节，空行跳过。默认从主设备发往首个从设备。消息按确认结果显示，未加密，只用于可信环境下的非敏感数据。

| 输入 | 动作 |
| --- | --- |
| `你好，WS73E` | 发送文本，不附加行尾换行符 |
| `/hex 00 FF 0D 0A` | 按字节发送，适合二进制和指定行尾 |
| `/to 2`、`/from 2` | 切换到向从设备 2 发送、由从设备 2 回复，数字是本机设备编号 |
| `/all` | 后续消息依次发送到多个从设备，逐个确认。用 `/to N` 切回单发 |
| `//help` | 发送字面文本 `/help` |
| `/quit` | 断开并退出 |

跨电脑使用时，第一台运行 `ws73e listen sle 0`，默认广播等待 120 秒。第二台运行 `ws73e scan sle 0`，确认名称及地址，复制标有 Debugger 的对端选择器，执行 `ws73e chat sle 0 --peer 'sle:0:AA:BB:CC:DD:EE:FF'`。示例地址须替换，连接前会再次扫描。BLE 两端都改用 `ble`。两端均可输入文本、HEX 或 `/quit`。对端标识只用于发现，不提供身份认证。

也可以从文件或管道逐行发送。读取到文件结束时会在处理已提交消息后关闭会话。Windows PowerShell 5.1 的原生程序管道编码可能影响非 ASCII 文本，二进制或要求逐字节一致时使用 `/hex`。

```sh
printf '%s\n' 'hello' '/from 1' '/hex 00 FF' '/quit' | ws73e link 0 1 --protocol sle --jsonl
```

## 脚本和兼容性

`--json` 返回一个含 `schema_version`、`command`、`ok`、`data`、`error` 的对象。`--jsonl` 每行一个事件，以 `summary` 收尾。持续会话和 watch 请用 `--jsonl`。诊断提示走 stderr。退出码与字段见[接口说明](cli-design.md#退出码)。`ws73e help`、`ws73e pair --help` 可离线查阅。`ws73e completion powershell` 输出补全脚本，也支持 bash、zsh、fish，不改 shell 配置。

| 旧 Windows 用法 | 0.2.0 推荐写法（保留原设备角色） |
| --- | --- |
| `probe` 检查所有设备 | `probe --all`，单台用 `probe 0` |
| `boot` 加载所有设备 | `boot --all` |
| `pair 0 1` | `pair --central 1 --peripheral 0` |
| `ble 0 1`、`sle 0 1` | `pair 1 0 --protocol ble` 或 `pair 1 0 --protocol sle` |
| `coex 0 1` | `coex 1 0` |
| `stress 60 0 1` | `stress 1 0 --duration 60` |

旧名称 `ble`、`sle`、`scan-ble`、`scan-sle` 为过渡别名，设备顺序仍遵循新版规则。旧版压测的三个位置参数会被拒绝。自动化脚本请检查退出码和 JSON 字段，避免解析屏幕文案。
