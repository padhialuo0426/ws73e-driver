// SPDX-License-Identifier: GPL-2.0-only
mod bridge;
mod cli;
mod commands;
mod output;
mod terminal;

use clap::{CommandFactory, Parser};
use cli::{Cli, Command};
use output::{Output, Report};
use serde_json::json;
use std::{
    io::{self, Write},
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
};
use ws73e_core::error::Code;

static CANCEL: AtomicBool = AtomicBool::new(false);
fn cancelled() -> bool {
    CANCEL.load(Ordering::Acquire)
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    let mut cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(e) => {
            if !e.use_stderr() {
                let _ = e.print();
                return ExitCode::SUCCESS;
            }
            let lines = args.iter().any(|a| a == "--jsonl");
            let msg = if args.iter().any(|a| a == "stress") {
                format!(
                    "{e}\nUse: ws73e stress <CENTRAL> <PERIPHERAL> --duration <SECONDS> (old Windows order changed)"
                )
            } else {
                e.to_string()
            };
            if lines || args.iter().any(|a| a == "--json") {
                let names = Cli::command();
                let cmd = args
                    .iter()
                    .skip(1)
                    .filter_map(|s| s.to_str())
                    .find(|s| names.find_subcommand(s).is_some())
                    .unwrap_or("ws73e");
                let mut event = json!({"schema_version":1,"command":cmd,"ok":false,"data":null,"error":{"code":Code::Usage.name(),"message":msg}});
                if lines {
                    event["event"] = json!("summary");
                }
                let _ = writeln!(io::stdout().lock(), "{event}");
            } else {
                eprint!("{msg}");
            }
            return ExitCode::from(Code::Usage as u8);
        }
    };
    let deprecated = cli.normalize();
    let cmd = cli.command.as_ref().unwrap();
    let out = Output {
        cli: &cli,
        command: cmd.name(),
    };
    if (cli.json && cli.jsonl) || (cli.quiet && cli.verbose) {
        return ExitCode::from(out.finish(Report::failed(
            serde_json::Value::Null,
            Code::Usage,
            "不能同时指定 --json 和 --jsonl，或 --quiet 和 --verbose",
        )));
    }
    if let Some(s) = deprecated {
        out.hint(format_args!("Deprecated alias. Use ws73e {s}"));
    }
    let result = match cmd {
        Command::Version => Ok(Report::ok(
            json!({"version":env!("CARGO_PKG_VERSION"),"platform":std::env::consts::OS,"arch":std::env::consts::ARCH,"transport":ws73e_core::platform::TRANSPORT}),
        )),
        Command::Completion { shell } if !cli.json && !cli.jsonl => {
            clap_complete::generate(*shell, &mut Cli::command(), "ws73e", &mut io::stdout());
            return ExitCode::SUCCESS;
        }
        Command::Completion { .. } => Err(anyhow::anyhow!(Code::Usage)
            .context("completion generates a shell script; omit --json and --jsonl")),
        Command::Bridge => {
            if let Err(e) = bridge::run(cli.no_boot) {
                eprintln!("{e:#}");
                return ExitCode::from(Code::classify(&e) as u8);
            }
            return ExitCode::SUCCESS;
        }
        _ => ctrlc::set_handler(|| CANCEL.store(true, Ordering::Release))
            .map_err(anyhow::Error::from)
            .and_then(|_| commands::run(cmd, &out)),
    };
    let mut report = result.unwrap_or_else(|e| Report::from_error(&e));
    if cancelled() {
        report = Report::failed(report.data, Code::Interrupted, "interrupted");
    }
    ExitCode::from(out.finish(report))
}
