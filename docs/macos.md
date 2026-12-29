# macOS

Apple Silicon 上的 CLI 直接访问 WS73E 的 USB 接口。无需安装内核扩展、后台服务或修改 PATH。系统蓝牙设置不会增加可选的 WS73E 控制器。

## 直接运行

下文用 shell 变量 `tool` 指向 Rust CLI 0.2.0。已有 macOS ARM64 可执行文件时，进入它所在的目录，执行 `tool=./ws73e`。从源码构建时，准备 Xcode 命令行工具和稳定版 Rust，保持驱动与固件的目录结构不变。从仓库根目录运行以下命令。

```sh
cargo build --manifest-path cli-tool/Cargo.toml --locked --release
tool=./cli-tool/target/release/ws73e
```

若使用已经附带 Rust 工具的 Debugger 应用包，可直接引用包内程序。以下以应用放在桌面为例，可替换为自己的路径。

```sh
tool="$HOME/Desktop/WS73E Debugger.app/Contents/MacOS/ws73e"
```

选定路径后，在同一终端运行 `"$tool" version`。若包内没有该工具、不支持 `version` 或版本早于 0.2.0，请改用上方源码构建的程序。

## 加载和自检

先退出正在使用设备的程序，再检查枚举和接口。下例假设目标编号为 0。

```sh
"$tool" list
"$tool" doctor
"$tool" boot 0
"$tool" list
```

`boot` 在 ROM 阶段校验并上传内嵌的 RAM 固件。运行态设备不会重复下载。USB 重新枚举后程序会核对端口及序列号。核实目标仍为编号 0 后执行 `"$tool" probe 0`。若编号有变化，请按端口和序列号重新选择。

独立 CLI 的 `list`、`info`、`watch` 和 `doctor` 都不加载固件。普通通信命令在需要时可以加载，禁止本次加载请加 `--no-boot`。若自检异常，先退出占用程序，再查看[故障排查](troubleshooting.md)。

## 与 Debugger 配合

使用 Rust Bridge 的 Debugger 在空闲时轮询 USB，可自动为新发现的 ROM 设备加载固件。应用退出后不会继续监控。没有本次上传记录时，显示“版本未核实”是正常情况。

- 同机多设备可在「无线调试 → 模组互连」选择主设备和从设备。要换用 CLI，先断开连接并退出 GUI。
- 跨电脑可在「附近设备」选同一协议，一端允许被发现，另一端扫描后核对临时名称。也可使用 [listen 与 chat](cli.md#像串口工具一样收发)。
- 重插后重新选择设备并建链。未确认的消息不会自动重发。

## 移除

退出程序即可停止使用。独立 CLI 可移除自己保存的可执行文件，源码构建产物可用 `cargo clean --manifest-path cli-tool/Cargo.toml` 清理。设备持续供电时可能仍保留运行态，完全断电后回到 ROM。
