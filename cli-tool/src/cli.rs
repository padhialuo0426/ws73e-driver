// SPDX-License-Identifier: GPL-2.0-only
use clap::{Args, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;
use std::time::Duration;

const ROLES: &str =
    "顺序为主设备、从设备（与旧 Windows C# 版相反）。支持编号、serial:完整序列号、port:物理端口。";
const EXAMPLES: &str = "示例：\n  ws73e list --json\n  ws73e probe --all\n  ws73e scan sle 0 --duration 6\n  ws73e pair --central 0 --peripheral 1\n  ws73e stress 0 1 --duration 60 --jsonl\n  ws73e help link\n\n选择器：编号、serial:完整序列号或 port:物理端口。使用时用引号包住含特殊字符的选择器。";
const TERMINAL: &str = "每行一条 UTF-8 消息，/hex 00ff 发送二进制，/quit 断开。link 还支持 /to 1、/from 1、/all，目标为本次枚举编号。默认只发给首个从设备。未加密，仅限可信环境。";

#[derive(Debug, Parser)]
#[command(name="ws73e",bin_name="ws73e",version,color=clap::ColorChoice::Never,about="WS73E 蓝牙低功耗与星闪调试工具",after_help=EXAMPLES,disable_version_flag=true)]
pub struct Cli {
    /// 输出单个 JSON 对象
    #[arg(long, global = true, conflicts_with = "jsonl")]
    pub json: bool,
    /// 以 JSON Lines 输出事件和最终汇总
    #[arg(long, global = true)]
    pub jsonl: bool,
    /// 隐藏非必要提示
    #[arg(short, long, global = true, conflicts_with = "verbose")]
    pub quiet: bool,
    /// 在标准错误中附加诊断信息
    #[arg(short, long, global = true)]
    pub verbose: bool,
    /// 禁用颜色
    #[arg(long, global = true)]
    pub no_color: bool,
    /// 等待设备或建链超时（秒）。默认 15，listen 默认 120
    #[arg(long,global=true,value_parser=clap::value_parser!(u64).range(1..=86400))]
    pub timeout: Option<u64>,
    /// 禁止本次命令向 ROM 上传固件
    #[arg(long, global = true)]
    pub no_boot: bool,
    /// 打印版本
    #[arg(short = 'V', long)]
    pub version: bool,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Protocol {
    Ble,
    Sle,
}
impl Protocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ble => "ble",
            Self::Sle => "sle",
        }
    }
    pub fn sle(self) -> bool {
        self == Self::Sle
    }
    pub fn requested(p: Option<Self>) -> impl Iterator<Item = Self> {
        [Self::Sle, Self::Ble]
            .into_iter()
            .filter(move |s| p.is_none_or(|a| a == *s))
    }
}

#[derive(Debug, Args)]
pub struct Batch {
    /// 编号或 serial:... / port:...
    pub device: Option<String>,
    /// 显式操作全部匹配设备
    #[arg(long, conflicts_with = "device")]
    pub all: bool,
}
#[derive(Debug, Args)]
pub struct Roles {
    /// 主设备和从设备，必须同时指定。恰好两台时可同时省略
    #[arg(num_args=2,value_names=["CENTRAL","PERIPHERAL"],conflicts_with_all=["central","peripheral"])]
    pub devices: Vec<String>,
    /// 指定主动连接的主设备
    #[arg(long, requires = "peripheral")]
    pub central: Option<String>,
    /// 指定广播的从设备
    #[arg(long, requires = "central")]
    pub peripheral: Option<String>,
}
#[derive(Debug, Args)]
pub struct ScanArgs {
    pub device: Option<String>,
    /// 扫描时长（秒）
    #[arg(long,default_value_t=6,value_parser=clap::value_parser!(u64).range(1..=86400))]
    pub duration: u64,
}
#[derive(Debug, Subcommand)]
pub enum Command {
    /// 只读枚举本机设备（默认命令）
    List,
    /// 查看设备身份、状态及可用能力
    Info { device: Option<String> },
    /// 只读检查驱动、权限和设备状态
    Doctor,
    /// 确保设备进入运行态，已就绪时不重复下载
    Boot(Batch),
    /// 检查控制器并复位，默认依次检查 SLE、BLE
    Probe {
        #[command(flatten)]
        selection: Batch,
        #[arg(long, short)]
        protocol: Option<Protocol>,
    },
    /// 扫描指定协议的附近广播
    Scan {
        protocol: Protocol,
        #[command(flatten)]
        scan: ScanArgs,
    },
    /// 测试双向通信，无持久配对。依次测试 SLE 和 BLE
    #[command(after_help=ROLES)]
    Pair {
        #[command(flatten)]
        roles: Roles,
        #[arg(long, short)]
        protocol: Option<Protocol>,
    },
    /// 同时保持两条协议链路，验证共存
    #[command(after_help=ROLES)]
    Coex {
        #[command(flatten)]
        roles: Roles,
        #[arg(long)]
        ble_first: bool,
    },
    /// 双协议四方向压测。例：stress 0 1 --duration 60
    #[command(after_help=ROLES)]
    Stress {
        #[command(flatten)]
        roles: Roles,
        /// 必填，测量时间（秒）
        #[arg(long,short,value_parser=clap::value_parser!(u64).range(1..=86400))]
        duration: u64,
        /// 每方向窗口，实际受控制器额度限制
        #[arg(long,default_value_t=3,value_parser=clap::value_parser!(u8).range(1..=6))]
        window: u8,
        /// 周期报告间隔（秒）
        #[arg(long,default_value_t=5,value_parser=clap::value_parser!(u64).range(1..=86400))]
        interval: u64,
        #[arg(long)]
        ble_first: bool,
    },
    /// 复位指定设备的无线控制器。仅 --firmware 会请求固件软复位
    Reset {
        device: String,
        #[arg(long, short, conflicts_with = "firmware")]
        protocol: Option<Protocol>,
        #[arg(long)]
        firmware: bool,
    },
    /// 只读监听本机 USB 设备增减或阶段变化，Ctrl+C 退出
    Watch,
    /// 本机一主多从会话，输入 /quit 结束
    #[command(after_help=TERMINAL)]
    Link {
        #[arg(num_args=2..=21,value_name="DEVICE")]
        devices: Vec<String>,
        #[arg(long, short, default_value = "sle")]
        protocol: Protocol,
    },
    /// 开启限时广播并等待另一台 Debugger 连接
    #[command(after_help=TERMINAL)]
    Listen {
        protocol: Protocol,
        device: Option<String>,
    },
    /// 扫描并连接指定的 Debugger 对端
    #[command(after_help=TERMINAL)]
    Chat {
        protocol: Protocol,
        device: Option<String>,
        #[arg(long)]
        peer: String,
    },
    /// 显示版本
    Version,
    /// 向标准输出生成 Bash、Zsh、Fish 或 PowerShell 补全脚本
    Completion { shell: Shell },
    #[command(hide = true)]
    Bridge,
    #[command(hide = true)]
    Ble(Roles),
    #[command(hide = true)]
    Sle(Roles),
    #[command(hide = true)]
    ScanBle(ScanArgs),
    #[command(hide = true)]
    ScanSle(ScanArgs),
}
impl Cli {
    pub fn limit(&self) -> Duration {
        Duration::from_secs(self.timeout.unwrap_or(15))
    }
    pub fn normalize(&mut self) -> Option<&'static str> {
        let mut hint = None;
        self.command = Some(if self.version {
            Command::Version
        } else {
            match self.command.take().unwrap_or(Command::List) {
                Command::Ble(roles) => {
                    hint = Some("pair --protocol ble");
                    Command::Pair {
                        roles,
                        protocol: Some(Protocol::Ble),
                    }
                }
                Command::Sle(roles) => {
                    hint = Some("pair --protocol sle");
                    Command::Pair {
                        roles,
                        protocol: Some(Protocol::Sle),
                    }
                }
                Command::ScanBle(scan) => {
                    hint = Some("scan ble");
                    Command::Scan {
                        protocol: Protocol::Ble,
                        scan,
                    }
                }
                Command::ScanSle(scan) => {
                    hint = Some("scan sle");
                    Command::Scan {
                        protocol: Protocol::Sle,
                        scan,
                    }
                }
                c => c,
            }
        });
        hint
    }
}
impl Command {
    pub fn name(&self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Info { .. } => "info",
            Self::Doctor => "doctor",
            Self::Boot(_) => "boot",
            Self::Probe { .. } => "probe",
            Self::Scan { .. } | Self::ScanBle(_) | Self::ScanSle(_) => "scan",
            Self::Pair { .. } | Self::Ble(_) | Self::Sle(_) => "pair",
            Self::Coex { .. } => "coex",
            Self::Stress { .. } => "stress",
            Self::Reset { .. } => "reset",
            Self::Watch => "watch",
            Self::Link { .. } => "link",
            Self::Listen { .. } => "listen",
            Self::Chat { .. } => "chat",
            Self::Version => "version",
            Self::Completion { .. } => "completion",
            Self::Bridge => "bridge",
        }
    }
}
