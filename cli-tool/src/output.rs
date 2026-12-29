// SPDX-License-Identifier: GPL-2.0-only
//! Output is formatted here, never parsed back from another program's display text.
use crate::cli::Cli;
use serde_json::{Value, json};
use std::io::{self, Write};
use ws73e_core::{error::Code, link::unhex};

pub struct Report {
    pub data: Value,
    pub error: Option<(Code, Value)>,
}
impl Report {
    pub fn ok(data: Value) -> Self {
        Self { data, error: None }
    }
    pub fn failed(data: Value, code: Code, message: impl Into<String>) -> Self {
        Self {
            data,
            error: Some((code, json!({"code":code.name(),"message":message.into()}))),
        }
    }
    pub fn from_error(err: &anyhow::Error) -> Self {
        Self::failed(Value::Null, Code::classify(err), format!("{err:#}"))
    }
}
pub fn text(v: &Value) -> String {
    match v {
        Value::String(s) => {
            let mut plain = String::new();
            for ch in s.chars() {
                if ch.is_control() {
                    plain.extend(ch.escape_default())
                } else {
                    plain.push(ch)
                }
            }
            plain
        }
        Value::Null => "-".into(),
        _ => v.to_string(),
    }
}
fn device_line(d: &Value) -> String {
    format!(
        "#{}  {:<10}  USB {:<12}  REV_{}  {}",
        d["index"],
        text(&d["stage"]),
        text(&d["port"]),
        text(&d["revision"]),
        text(&d["selector"])
    )
}
fn peer_line(p: &Value) -> String {
    format!(
        "{:>4} dBm  {}  {}  {}",
        p["rssi"],
        text(&p["selector"]),
        text(&p["name"]),
        if p["debugger"] == true {
            "[Debugger]"
        } else {
            ""
        }
    )
}
fn human(cmd: &str, v: &Value, w: &mut dyn Write) -> io::Result<()> {
    match cmd {
        "list" | "doctor" => {
            if let Some(ds) = v["devices"].as_array() {
                writeln!(w, "WS73E count: {}", ds.len())?;
                for d in ds {
                    writeln!(w, "{}", device_line(d))?;
                }
            }
            if let Some(checks) = v["checks"].as_array() {
                for c in checks {
                    writeln!(
                        w,
                        "[{}] {}  {}",
                        text(&c["status"]),
                        text(&c["name"]),
                        text(&c["message"])
                    )?;
                }
            }
        }
        "info" => {
            if let Some(o) = v.as_object() {
                for (k, v) in o {
                    writeln!(w, "{k:<18}  {}", text(v))?;
                }
            }
        }
        "version" => writeln!(w, "ws73e {}", text(&v["version"]))?,
        "probe" | "boot" | "reset" => {
            if let Some(rows) = v["results"].as_array() {
                for row in rows {
                    writeln!(
                        w,
                        "#{}  {}  {}",
                        row["index"],
                        text(&row["selector"]),
                        text(&row["status"])
                    )?;
                    if let Some(checks) = row["protocols"].as_array() {
                        for result in checks {
                            writeln!(
                                w,
                                "  {} {} {}",
                                text(&result["protocol"]).to_uppercase(),
                                if result["ok"] == true { "OK" } else { "FAIL" },
                                text(
                                    result
                                        .get("address")
                                        .or_else(|| result.get("action"))
                                        .unwrap_or(&result["error"]["message"])
                                )
                            )?;
                        }
                    }
                    if let Some(e) = row["error"].get("message") {
                        writeln!(w, "  {}", text(e))?;
                    }
                }
            }
        }
        "pair" => {
            if let Some(results) = v["results"].as_array() {
                for test in results {
                    writeln!(
                        w,
                        "{}  {}  {} dBm  {} bytes",
                        text(&test["protocol"]).to_uppercase(),
                        if test["ok"] == true { "PASS" } else { "FAIL" },
                        test["rssi_dbm"],
                        test["verified_bytes"]
                    )?;
                }
            }
        }
        "scan" => {
            if let Some(peers) = v["peers"].as_array() {
                for p in peers {
                    writeln!(w, "{}", peer_line(p))?;
                }
                writeln!(w, "{} peer(s)", peers.len())?;
            }
        }
        "stress" | "coex" => {
            writeln!(
                w,
                "{} {}  主设备 #{} → 从设备 #{}  {} 优先",
                cmd.to_uppercase(),
                if v["ok"] == true { "PASS" } else { "FAIL" },
                v["central"],
                v["peripheral"],
                text(&v["first"]).to_uppercase()
            )?;
            if cmd == "coex" {
                writeln!(
                    w,
                    "双链路交替验证 {} 轮。关闭第二条链路后，第一条继续通信。",
                    v["rounds"]
                )?;
            }
            if let Some(rows) = v["flows"].as_array() {
                writeln!(
                    w,
                    "{:<10} {:>9} {:>9} {:>6} {:>6} {:>5} {:>5} {:>8} {:>9} {:>7}",
                    "stream",
                    "sent",
                    "unique",
                    "lost",
                    "dup",
                    "bad",
                    "late",
                    "gap/ms",
                    "kbit/s",
                    "pending"
                )?;
                for r in rows {
                    writeln!(
                        w,
                        "{:<10} {:>9} {:>9} {:>6} {:>6} {:>5} {:>5} {:>8} {:>9.3} {:>7}",
                        text(&r["name"]),
                        text(&r["sent"]),
                        text(&r["unique"]),
                        text(&r["lost"]),
                        text(&r["duplicate"]),
                        text(&r["bad"]),
                        text(&r["reordered"]),
                        text(&r["max_gap_ms"]),
                        r["kbit_s"].as_f64().unwrap_or_default(),
                        text(&r["acl"]["pending"])
                    )?;
                }
            }
        }
        "link" | "chat" | "listen" | "watch" => {}
        _ => writeln!(w, "{v}")?,
    }
    Ok(())
}

pub struct Output<'a> {
    pub cli: &'a Cli,
    pub command: &'a str,
}
impl Output<'_> {
    pub fn hint(&self, s: impl std::fmt::Display) {
        if !self.cli.quiet {
            eprintln!("{s}");
        }
    }
    pub fn event(&self, kind: &str, data: Value) {
        if !self.cli.json && self.write_event(kind, data).is_err() {
            // A closed pipeline must not leave a radio session running.
            crate::CANCEL.store(true, std::sync::atomic::Ordering::Release);
        }
    }
    fn write_event(&self, kind: &str, data: Value) -> io::Result<()> {
        let mut w = io::stdout().lock();
        if self.cli.jsonl {
            writeln!(
                w,
                "{}",
                json!({"schema_version":1,"command":self.command,"event":kind,"data":data})
            )?;
        } else {
            match kind {
                "received" | "delivered" => {
                    let payload = unhex(data["hex"].as_str().unwrap_or("")).unwrap_or_default();
                    let body = match std::str::from_utf8(&payload) {
                        Ok(s) if !s.contains('\0') => text(&Value::String(s.to_owned())),
                        _ => format!("HEX {}", text(&data["hex"])),
                    };
                    writeln!(
                        w,
                        "{} {}  {body}",
                        if kind == "received" { "RX" } else { "TX ✓" },
                        text(&data["target"])
                    )?;
                }
                "listening" => {
                    writeln!(w, "{}  {}", text(&data["name"]), text(&data["address"]))?;
                }
                "added" | "removed" | "changed" => {
                    writeln!(w, "{kind:>7}  {}", device_line(&data))?;
                }
                "sample" => {
                    if let Some(rows) = data["flows"].as_array() {
                        let rates = rows
                            .iter()
                            .map(|f| {
                                format!(
                                    "{} {:.2}",
                                    text(&f["name"]),
                                    f["kbit_s"].as_f64().unwrap_or_default()
                                )
                            })
                            .collect::<Vec<_>>();
                        self.hint(format_args!(
                            "[{} ms] {}  kbit/s",
                            data["elapsed_ms"],
                            rates.join("  ")
                        ));
                    }
                }
                "connected" => self.hint("已连接，输入消息后按回车发送。"),
                "joined" => self.hint(format_args!(
                    "已连接 {} (handle {})",
                    text(&data["path"]),
                    data["handle"]
                )),
                "fanout" => self.hint(format_args!(
                    "已确认 {}/{}",
                    data["count"]
                        .as_u64()
                        .unwrap_or_default()
                        .saturating_sub(data["failed"].as_u64().unwrap_or_default()),
                    data["count"]
                )),
                "found" => {} // the plain scan summary is already de-duplicated
                _ => self.hint(format_args!("{kind}: {data}")),
            }
        }
        w.flush()
    }
    pub fn finish(&self, report: Report) -> u8 {
        let status = report.error.as_ref().map_or(0, |(code, _)| *code as u8);
        let mut w = io::stdout().lock();
        let result = if self.cli.json || self.cli.jsonl {
            let mut obj = json!({"schema_version":1,"command":self.command,"ok":status==0,"data":report.data,"error":report.error.map(|(_,v)|v)});
            if self.cli.jsonl {
                obj["event"] = json!("summary");
            }
            writeln!(w, "{obj}")
        } else {
            if let Some((code, err)) = &report.error {
                eprintln!(
                    "{}: {}",
                    code.name(),
                    err["message"].as_str().unwrap_or_default()
                );
            }
            if report.data.is_null() {
                Ok(())
            } else {
                human(self.command, &report.data, &mut w)
            }
        };
        if result.and_then(|_| w.flush()).is_err() {
            return 1;
        }
        status
    }
}
