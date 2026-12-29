# 命令行接口

三端统一默认使用 nusb，Linux 另有可选内核后端。适用于 [CLI 0.2.0](cli.md)。子命令和参数由 [cli.rs](../cli-tool/src/cli.rs) 定义，结构化输出由 [output.rs](../cli-tool/src/output.rs) 生成。使用 `ws73e help` 或 `ws73e 命令 --help` 获取对应版本的用法。需要持久的 GUI 控制通道请看 [Bridge 协议](bridge.md)。

## 调用约定

- 无子命令等价于 `list`。设备编号从 0 开始。`serial:` 使用完整序列号，`port:` 使用本机端口。应从枚举结果复制完整的 `selector`，作为一个参数传给进程。若两者均不可用或不唯一，`selector` 会退回数字编号。自动化脚本需要固定目标时应拒绝数字选择器。
- `pair`、`coex`、`stress` 的主设备在前。脚本优先指定 `--central` 和 `--peripheral`。两台设备必须不同。`link` 接受一个主设备和 1 至 20 个从设备参数。此处是输入限制，实际同时连接数需实测。
- `--timeout` 约束等待就绪或单次建链，通常默认 15 秒，`listen` 默认 120 秒。`scan --duration` 默认 6 秒。`stress --duration` 必填，`--interval` 默认 5 秒。时长参数均以整秒计，范围为 1 至 86400。扫描、等待、重试、排空等阶段耗时可能累加。
- `--no-boot` 阻止本进程触发上传，不能阻止内核或热插拔任务。不可与 `boot` 或 `reset --firmware` 同用。
- `--quiet` 和 `-v` 互斥。`--no-color` 可显式禁用颜色。诊断提示和角色迁移警告写入 stderr。请分别处理 stdout、stderr 与进程退出码。

## 单次结果

`--json` 输出一个 UTF-8 JSON 对象。列表为空或未扫描到广播均可成功。没有目标时请求 `info` 等操作会失败。不要根据是否出现 stderr 或结果数组是否为空判断成败。

```json
{"schema_version":1,"command":"list","ok":true,"data":{"devices":[]},"error":null}
```

```json
{"schema_version":1,"command":"info","ok":false,"data":null,"error":{"code":"DEVICE_NOT_FOUND","message":"no device matching \"7\"; run ws73e list: DEVICE_NOT_FOUND"}}
```

| 子命令 | 成功时读取 `data` 的位置 |
| --- | --- |
| `version` | `version`、`platform`、`arch`、`transport`（`ws73e.ko` 或 `nusb`） |
| `list`、`info` | `devices[]` 或单个设备对象。关注 `selector`、`port`、`serial`、`stage`、`revision`、`driver`、`capabilities` |
| `doctor` | `checks[]` 的 `name`、`status`、`message`。`warn` 和 `unknown` 不导致整体失败 |
| `probe`、`boot`、`reset` | `results[]` 中按设备返回 `index`、`selector`、`status`、`ok`，无线检查另有 `protocols[]` |
| `scan` | `peers[]` 的 `selector`、`address_type`、`address`、`name`、`rssi`、`debugger` |
| `pair`、`coex` | 主从设备编号和 `results[]` 或 `first`、`rounds` |
| `stress` | `elapsed_ms`、`flows[]`、`usb`，统计口径见[验证记录](testing.md) |

失败时 `error.code` 供程序判断，`message` 供人阅读。`data` 有时仍含诊断、部分结果或失败设备。保留未知字段的兼容性，不要把 null 转成 0。帮助和补全使用文本，`completion` 不接受 JSON 输出选项。

## 连续事件

`--jsonl` 和 `--json` 互斥。`watch`、`link`、`listen`、`chat` 如需机器输出必须选 `--jsonl`。每行是一条 JSON，常规事件含 `schema_version`、`command`、`event`、`data`。正常收尾有 `summary` 和最终结果。若进程被强杀、管道中断或缺少最终事件，应用不能推断为成功。

```json
{"schema_version":1,"command":"list","event":"summary","ok":true,"data":{"devices":[]},"error":null}
```

- `watch` 先输出已存在的设备，再以约 250 毫秒间隔轮询，产生 `added`、`removed`、`changed`。短于轮询间隔的变化可能被合并。
- `scan` 输出 `found`。同一地址、同一地址类型可能补充名称或服务标记，最终以 `summary.data.peers` 为准。
- `probe`、`boot`、`reset` 产生 `device`，`pair` 产生 `test`，`stress` 按间隔产生 `sample`。
- 会话输入为文本行，输出可为 JSONL。`delivered` 指已确认，`received` 指收到对端数据。本机 `link` 用 `delivered` 的 `data.target` 报告从设备编号，失败时用 `target_error` 的 `data.path` 报告设备路径。`fanout` 的 `data.count` 和 `data.failed` 汇报目标总数和失败数，包括单发。按 `data.seq` 归并同一条消息的结果。

## 退出码

| 退出码 | error.code | 含义 |
| ---: | --- | --- |
| 0 | 无 | 成功 |
| 1 | ERROR | 未归类错误。输出写入失败也可返回 1 |
| 2 | INVALID_ARGUMENT | 参数、命令组合或选择不明确 |
| 3 | DEVICE_NOT_FOUND | 目标不存在或数量不足 |
| 4 | DEVICE_BUSY | 接口被占用 |
| 5 | PERMISSION_DENIED | 权限不足 |
| 6 | INIT_FAILED | 初始配置失败或 doctor 检查失败 |
| 7 | TIMEOUT | 等待超时 |
| 8 | DISCONNECTED | 设备离线或通信中断 |
| 9 | VALIDATION_FAILED | 校验或测试未通过 |
| 10 | UNSUPPORTED | 当前设备或平台不支持 |
| 11 | PARTIAL_FAILURE | 部分设备或发送目标失败 |
| 130 | INTERRUPTED | 用户中断 |

批量检查会保留其他设备的结果。若所有设备都失败，返回首个失败的错误类别。退出码定义见 [error.rs](../cli-tool/src/error.rs)。Windows 安装器有独立的[退出约定](windows.md#用单个-exe-安装)。

## 设计参考

- [Command Line Interface Guidelines](https://clig.dev/) 参考帮助、标准流、机器输出、兼容变更和错误反馈。
- [Android Debug Bridge](https://developer.android.com/tools/adb) 参考多设备显式选择与序列号寻址。
- [BlueZ bluetoothctl](https://manpages.debian.org/testing/bluez/bluetoothctl.1.en.html) 参考无线控制器操作和限时等待。
- [iperf3](https://software.es.net/iperf/invoking.html) 参考压测时长、周期报告、汇总和流式 JSON。
- [JSON Lines](https://jsonlines.org/) 和 [Cargo 外部工具协议](https://doc.rust-lang.org/cargo/reference/external-tools.html) 参考逐行结构化事件。
- [clap derive](https://docs.rs/clap/latest/clap/_derive/_tutorial/index.html) 和 [clap_complete](https://docs.rs/clap_complete/latest/clap_complete/) 用于声明参数、帮助和补全。
