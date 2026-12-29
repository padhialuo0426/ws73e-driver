# Rust Bridge 协议

`ws73e bridge` 是为 Debugger 提供的持久子进程接口。调用方通过 stdin 逐行写入 UTF-8 JSON 对象并刷新，通过 stdout 逐行读取事件。请单独读取 stderr。命令字段为 `cmd`，事件字段为 `kind`。请直接使用 Bridge 的事件格式，无需传入 CLI 的 `--json` 或 `--jsonl`。

macOS 和 Linux 默认版会在空闲时约每 850 毫秒刷新列表，并可自动向所有新发现的 ROM 设备上传固件。需要禁止本进程上传时，用 `ws73e bridge --no-boot` 启动。该选项对空闲刷新和所有请求生效，请求中的 `"no_boot":false` 无法覆盖。它不阻止系统驱动或热插拔任务加载固件。只需查看设备时，使用 CLI 的 `list` 或 `watch`。

## 握手和选择设备

先启动进程并保持输入管道打开，发送以下请求。

```json
{"cmd":"hello"}
```

检查响应中的 `kind = hello`、`schema_version = 1`、`version`、`transport` 和 `capabilities`。按所需功能判断是否启用控件。若缺少对应能力，不要提交该操作。

```json
{"cmd":"list","no_boot":true}
```

读取 `kind = devices` 中的 `devices[]`，从当前列表复制原样的 `path`。下文的 `A` 和 `B` 是路径占位符，不能替换成数字编号。JSON 中的 `"no_boot":true` 只禁止本次请求上传固件，不能禁止之后的空闲刷新加载固件。

## 操作与结束

| 请求 | 参数 | 主要事件 |
| --- | --- | --- |
| `probe` | `local` | `probe` 分别报告两种协议的结果 |
| `scan` | `local`、`sle`、可选 `duration` | `found`，含 `address`、`addressType`、`debugger` |
| `test`、`coex` | `local`、`peers` 只含一个路径、`sle` | `done`。test 测选定协议，coex 先建立选定协议 |
| `connect` | `local`、`peers`、`sle` | 每个从设备的 `joined`，全部就绪后 `connected` |
| `listen` | `local`、`sle` | `listening` 含临时名称和地址，成功后 `connected` |
| `remote` | `local`、`sle`、`address`、`addressType`、`debugger` | 按扫描信息连接，成功后 `connected` |
| `send` | `seq`、`hex` 和目标参数 | `delivered`、`target_error`、`fanout` 或原始属性的 `written` |
| `close` | 无 | 取消当前操作，等待 `done` 中的 `cmd = close` |
| `quit` | 无 | 进程退出，调用方回收子进程 |

`sle=true` 表示星闪，`false` 表示 BLE。请显式提供协议。一次只运行一个主要操作。`hello` 和 `list` 直接返回各自事件。连接、扫描、自检等操作结束时读取 `done.cmd`、`ok` 及可选的 `cancelled`。连接存续期间的发送采用 `seq` 匹配结果，不会每次触发独立的 `done`。错误事件可能先于结束事件到达。不要把取消时的 `done` 误解为交付成功。

## 本机双设备示例

将 `A` 和 `B` 替换成所选设备的完整路径。发送第一行请求后等待 `connected`，再发送第二行并等待 `delivered`。最后一行关闭会话，待关闭完成后才能安全开始下一轮。

```jsonl
{"cmd":"connect","local":"A","peers":["B"],"sle":true}
{"cmd":"send","seq":1,"target":"B","hex":"48656C6C6F"}
{"cmd":"close"}
```

`reverse=true` 表示由选定从设备回复。连接多个从设备时，群发需设置 `broadcast=true`，省略 `target` 且保持 `reverse=false`。主设备按连接顺序逐个等待确认。`fanout.count` 是尝试的总目标数，`failed` 是失败数。对端主动发来的数据通过 `received.hex` 提供。调试链路没有认证和加密。

## 第三方属性访问

对自有的普通外设使用 `remote` 且 `debugger=false`。不要把它当作支持 Debugger 分片协议的设备。BLE 连接会报告 `attribute`，选择具有相应属性的值句柄。SLE 需已知有效句柄。

- `read` 指定非零的 `handle`。读取结果和异步通知都使用 `received`，仅有 `handle` 和 `hex`，没有 `seq`。在同一句柄上无法区分这两种事件。需要确认读取结果时请先读取再订阅，已订阅时不要把首条 `received` 视为读取结果。
- `send` 附加 `handle`、`hex`、`seq`。单次原始写入 BLE 最多 20 字节，SLE 最多 16 字节。BLE 可用 `reverse=true` 选择无响应写入，此时 `written.unconfirmed=true` 不能作为交付确认。
- `subscribe` 仅用于 BLE。指定 `handle`，按特征属性以 `reverse=false` 选择通知或 `reverse=true` 选择指示。成功后收到 `subscribed` 和对应句柄。
- 遇到 `operation_error` 检查操作与属性权限。若出现 `error` 和结束事件，重新枚举后再建立会话。

实现见 [bridge.rs](../cli-tool/src/bridge.rs)、[session.rs](../cli-tool/src/session.rs) 和 [attributes.rs](../cli-tool/src/session/attributes.rs)。可运行[双设备回归脚本](../cli-tool/tests/two_devices.py)查看等待事件和双向发送的完整示例。
