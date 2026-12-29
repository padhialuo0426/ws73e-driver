# Rust 核心与驱动架构

共同入口位于 [cli-tool](../cli-tool/)。同一个 Cargo 包生成 `ws73e` 可执行文件和 `ws73e_core` 库。部署 CLI 无需运行 GUI。CLI 和 [Bridge](bridge.md) 都调用本地库，互不解析对方的屏幕文本。

```text
终端或自动化脚本                  Debugger
  │                                │
  cli → commands → terminal        bridge
       │             └─ session ────┘
       ├─ device          ├─ message / attributes
       └─ testsuite ──────┴─ link
                             │
                         radio + flow
                             │
                   platform::Transport
                 ┌───────────┴───────────┐
           nusb + HCC              可选 Linux 内核版
    WinUSB / IOKit / usbfs       HCI 用户通道 + hwsleN
                 │                       │
               WS73E                ws73e.ko → WS73E
```

新版 Debugger 和 CLI 在三个平台默认使用同一套 nusb 通信代码。Windows 由 WinUSB 提供系统接口，安装器和后台热插拔程序仍负责绑定和固件恢复。旧版 Windows GUI 的 C# 桥接仅供开发对照。

## 设备从插入到通信

1. [device.rs](../cli-tool/src/device.rs) 把同一次枚举结果映射到编号、完整序列号和本机端口。相同序列号有多个匹配时必须按端口区分。无法确定唯一设备就退出。
2. [三端默认 USB 后端](../cli-tool/src/platform/usb.rs) 检查接口 0、类别、协议、版本和端点。ROM 使用一对批量端点，运行态还需要寄存器端点和中断端点。应用不会接管另一种接口。
3. [boot.rs](../cli-tool/src/platform/boot.rs) 校验镜像，按 USB E 配置把三个文件的有效载荷送入 RAM，再等待原设备重新枚举。已安装的 Windows 热插拔任务负责上传时 CLI 等待。Linux 默认版和 macOS 在应用内完成加载。选用 Linux 内核版时由内核负责。
4. [hcc.rs](../cli-tool/src/platform/hcc.rs) 等待平台就绪，选择队列、清理聚合状态、发送平台配置和 BSLE 配置。平台首个队列选择超时时才尝试一次 `HOST_WORK`。配置确认超时可重发一次固定配置。初始化重试不重放用户消息。
5. [radio.rs](../cli-tool/src/radio.rs) 处理 BLE HCI 与 SLE DLI 的命令、应答和异步事件。[link.rs](../cli-tool/src/link.rs) 管理扫描、广播、连接、属性交互和数据包。断开或拔出后释放当前句柄，重新枚举再建链。

## Linux 的两种路径

默认构建通过 nusb 访问 Linux usbfs，不需要 libusb 或 DKMS。设备重新枚举时等待原序列号和端口，遇到尚未生效的 udev 权限时短暂重试打开接口。遇到已绑定的接口，CLI 不主动解绑。只有默认版支持 USB 心跳软复位。

[内核模块](../linux/driver/ws73e-main.c) 根据 USB 端点区分启动和运行阶段。[启动代码](../linux/driver/ws73e-boot.c) 调用 `request_firmware` 取得文件，检查长度并分段传输。运行阶段使用 USB 接收请求和读取线程分派数据，BLE 交给内核 HCI 设备，SLE 暴露为独立的 misc 字符设备。拔出时撤销对应模组的注册并结束 I/O。

[可选 linux-kernel 后端](../cli-tool/src/platform/linux.rs) 以同一个 USB 接口下的 sysfs 子节点匹配 `hciX` 与 `hwsleN`，分别持有两个文件描述符并轮流读取。控制器编号和星闪节点编号不要求相同。此模式的用户态不再重复封装 USB HCC 帧，也不能通过此后端直接软复位固件。

[两种后端的构建和切换](linux.md) · [跨系统实测](virtualization.md)

## 链路、消息和流控

[session.rs](../cli-tool/src/session.rs) 在打开设备前检查目标。逐个建立从设备连接，每条连接保留独立句柄。一主多从的群发按目标依次等待确认。某个目标失败时记录失败对象与已确认数，避免自动重播。

[调试消息](../cli-tool/src/message.rs) 每条为 1 至 65,535 字节。每个分片含 4 字节消息 ID、小端 16 位总长度、小端 16 位偏移和最多 8 字节有效数据。确认帧只有头部，偏移表示下一个期望字节。双方收发状态独立。第三方设备走[原始属性路径](../cli-tool/src/session/attributes.rs)，不插入调试消息头。

[flow.rs](../cli-tool/src/flow.rs) 按协议和连接句柄追踪本机控制器缓冲额度。只有控制器完成事件可以归还额度。应用层接收确认、USB 写入完成和控制器额度归还是三个独立信号。

[testsuite.rs](../cli-tool/src/testsuite.rs) 在同一对物理设备上保持两条协议链路。压测每方向独立编号，使用 16 字节测试值。先停止提交，再排空 3 秒。中间的未确认数量与最终的应用层丢失分开统计。Linux 无法从用户通道获取的 USB 计数不会用零冒充。

[构建和检查](development.md) · [CLI 接口](cli-design.md) · [硬件验证](testing.md)
