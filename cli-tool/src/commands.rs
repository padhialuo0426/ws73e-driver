// SPDX-License-Identifier: GPL-2.0-only
use crate::{
    cancelled,
    cli::{Batch, Command, Protocol, Roles},
    output::{Output, Report},
    terminal,
};
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, thread, time::Duration};
use ws73e_core::{
    Device, device, devices,
    error::Code,
    link::{Link, addr_text},
    session, testsuite,
};

pub fn resolve_one(ds: &[Device], s: Option<&str>) -> Result<usize> {
    if let Some(key) = s {
        return device::select(ds, key);
    }
    match ds.len() {
        0 => Err(anyhow!(Code::NotFound).context("未检测到 WS73E，请运行 ws73e doctor")),
        1 => Ok(0),
        _ => Err(anyhow!(Code::Usage).context("多台设备在线，请指定设备或使用支持的 --all 选项")),
    }
}

fn select_roles(ds: &[Device], r: &Roles, out: &Output) -> Result<(usize, usize)> {
    let (a, b) = if let (Some(a), Some(b)) = (&r.central, &r.peripheral) {
        (device::select(ds, a)?, device::select(ds, b)?)
    } else {
        let pair = match r.devices.as_slice() {
            [a, b] => (device::select(ds, a)?, device::select(ds, b)?),
            [] if ds.len() == 2 => (0, 1),
            [] if ds.len() < 2 => return Err(anyhow!(Code::NotFound).context("需要两台 WS73E")),
            _ => return Err(anyhow!(Code::Usage).context("请明确指定主设备和从设备")),
        };
        out.hint(format_args!(
            "主设备 #{} → 从设备 #{}。旧 Windows C# 版顺序相反。",
            pair.0, pair.1
        ));
        pair
    };
    ensure!(
        a != b,
        anyhow!(Code::Usage).context("主设备和从设备不能相同")
    );
    Ok((a, b))
}

fn participants(ds: &[Device], batch: &Batch) -> Result<Vec<usize>> {
    if batch.all {
        ensure!(
            !ds.is_empty(),
            anyhow!(Code::NotFound).context("未检测到 WS73E")
        );
        Ok((0..ds.len()).collect())
    } else {
        Ok(vec![resolve_one(ds, batch.device.as_deref())?])
    }
}

fn batch_run(ds: &[Device], cmd: &Command, selection: &Batch, out: &Output) -> Result<Report> {
    let ids = participants(ds, selection)?;
    let rows = device::inventory(ds);
    let mut results = Vec::new();
    let mut failures = Vec::new();
    let timeout = out.cli.limit();
    for i in ids {
        if cancelled() {
            break;
        }
        let d = &ds[i];
        let mut row = json!({"index":i,"selector":rows[i]["selector"],"status":"ok","ok":true});
        let result = (|| -> Result<()> {
            match cmd {
                Command::Boot(_) => {
                    d.boot_with(timeout)?;
                    row["status"] = if d.is_rom() {
                        json!("ready")
                    } else {
                        json!("unchanged")
                    };
                }
                Command::Reset { firmware: true, .. } => {
                    d.reset_firmware(timeout)?;
                    row["status"] = json!("firmware_reset");
                }
                Command::Probe { protocol, .. } | Command::Reset { protocol, .. } => {
                    let mut radio = d.open_with(out.cli.no_boot, timeout)?;
                    let mut checks = vec![];
                    let mut error = None;
                    for proto in Protocol::requested(*protocol) {
                        if cancelled() {
                            break;
                        }
                        let check = if matches!(cmd, Command::Probe { .. }) {
                            radio
                                .probe(proto.sle())
                                .map(|addr| json!({"address":addr_text(&addr)}))
                        } else {
                            radio.reset(proto.sle()).map(|_| json!({"action":"reset"}))
                        };
                        let mut item = match check {
                            Ok(data) => data,
                            Err(e) => {
                                let detail = json!({"code":Code::classify(&e).name(),"message":format!("{e:#}")});
                                error.get_or_insert(e);
                                json!({"error":detail})
                            }
                        };
                        item["ok"] = json!(item.get("error").is_none());
                        item["protocol"] = json!(proto.label());
                        checks.push(item);
                    }
                    row["protocols"] = json!(checks);
                    if let Some(e) = error {
                        return Err(e);
                    }
                }
                _ => unreachable!(),
            }
            Ok(())
        })();
        if let Err(e) = result {
            let code = Code::classify(&e);
            let detail = json!({"code":code.name(),"message":format!("{e:#}"),"index":i,"selector":rows[i]["selector"]});
            row["status"] = json!("failed");
            row["ok"] = json!(false);
            row["error"] = detail.clone();
            failures.push((code, detail));
        }
        if out.cli.jsonl {
            out.event("device", row.clone());
        }
        results.push(row);
    }
    let error = if failures.is_empty() {
        None
    } else if failures.len() != results.len() {
        Some((
            Code::Partial,
            json!({"code":Code::Partial.name(),"message":format!("{} of {} devices failed",failures.len(),results.len())}),
        ))
    } else {
        failures.into_iter().next()
    };
    Ok(Report {
        data: json!({"results":results}),
        error,
    })
}

pub fn scan(
    device: &Device,
    protocol: Protocol,
    seconds: u64,
    out: &Output,
    stream: bool,
) -> Result<Vec<Value>> {
    let mut found = BTreeMap::<(String, u8), Value>::new();
    let mut radio = Link::new(
        device.open_with(out.cli.no_boot, out.cli.limit())?,
        protocol.sle(),
    )?;
    radio.scan(
        Duration::from_secs(seconds),
        |peer| {
            let mut row = peer.json();
            row["address_type"] = json!(peer.kind);
            row.as_object_mut().unwrap().remove("addressType");
            let addr = addr_text(&peer.addr);
            row["selector"] = json!(format!("{}:{}:{addr}", protocol.label(), peer.kind));
            row["protocol"] = json!(protocol.label());
            let key = (addr, peer.kind);
            if let Some(prev) = found.get_mut(&key) {
                if peer.name.is_empty() {
                    row["name"] = prev["name"].clone();
                }
                if prev["debugger"] == true {
                    row["debugger"] = json!(true);
                }
                if row["name"] == prev["name"] && row["debugger"] == prev["debugger"] {
                    prev["rssi"] = row["rssi"].take();
                    return;
                }
            } else if found.len() >= 4096 {
                return;
            }
            if stream {
                out.event("found", row.clone());
            }
            found.insert(key, row);
        },
        cancelled,
    )?;
    Ok(found.into_values().collect())
}

fn watch(out: &Output) -> Result<Report> {
    let mut last = BTreeMap::<String, Value>::new();
    while !cancelled() {
        let now: BTreeMap<_, _> = device::inventory(&devices()?)
            .into_iter()
            .map(|d| (d["path"].as_str().unwrap().to_owned(), d))
            .collect();
        for (key, old) in &last {
            if !now.contains_key(key) {
                out.event("removed", old.clone());
            }
        }
        for (key, row) in &now {
            match last.get(key) {
                None => out.event("added", row.clone()),
                Some(old) if old["stage"] != row["stage"] || old["revision"] != row["revision"] => {
                    out.event("changed", row.clone())
                }
                _ => {}
            }
        }
        last = now;
        thread::sleep(Duration::from_millis(250));
    }
    Ok(Report::ok(json!({"count":last.len()})))
}

pub fn run(cmd: &Command, out: &Output) -> Result<Report> {
    use Command::*;
    let options = out.cli;
    if matches!(cmd, Watch | Link { .. } | Listen { .. } | Chat { .. }) && options.json {
        return Err(anyhow!(Code::Usage).context("持续命令请使用 --jsonl"));
    }
    if options.no_boot && matches!(cmd, Boot(_) | Reset { firmware: true, .. }) {
        return Err(anyhow!(Code::Usage).context("--no-boot 与请求加载固件的操作冲突"));
    }
    if matches!(cmd, Watch) {
        return watch(out);
    }
    let ds = devices()?;
    if options.verbose {
        eprintln!(
            "{}: {} device(s), timeout={}s",
            out.command,
            ds.len(),
            options.limit().as_secs()
        );
    }
    let data = match cmd {
        List => json!({"devices":device::inventory(&ds)}),
        Info { device } => device::inventory(&ds)[resolve_one(&ds, device.as_deref())?].take(),
        Doctor => {
            let report = device::doctor(&ds)?;
            if report["ok"] == false {
                return Ok(Report::failed(
                    report,
                    Code::Init,
                    "发现驱动环境问题，请查看 checks",
                ));
            }
            report
        }
        Boot(sel) | Probe { selection: sel, .. } => return batch_run(&ds, cmd, sel, out),
        Reset { device, .. } => {
            return batch_run(
                &ds,
                cmd,
                &Batch {
                    device: Some(device.clone()),
                    all: false,
                },
                out,
            );
        }
        Scan {
            protocol,
            scan: params,
        } => {
            let i = resolve_one(&ds, params.device.as_deref())?;
            let peers = scan(&ds[i], *protocol, params.duration, out, true)?;
            json!({"index":i,"protocol":protocol.label(),"duration_s":params.duration,"peers":peers})
        }
        Pair { roles, .. } | Coex { roles, .. } | Stress { roles, .. } => {
            let (a, b) = select_roles(&ds, roles, out)?;
            let timeout = options.limit();
            let open = || -> Result<_> {
                ensure!(!cancelled(), Code::Interrupted);
                let left = ds[a]
                    .open_with(options.no_boot, timeout)
                    .with_context(|| format!("central #{a}"))?;
                let right = ds[b]
                    .open_with(options.no_boot, timeout)
                    .with_context(|| format!("peripheral #{b}"))?;
                Ok((left, right))
            };
            let mut result = match cmd {
                Pair { protocol, .. } => {
                    let mut tests = vec![];
                    for proto in Protocol::requested(*protocol) {
                        let (left, right) = open()?;
                        let res = session::pair(left, right, proto.sle(), timeout, &cancelled)
                            .with_context(|| format!("{} pair", proto.label()))?;
                        if options.jsonl {
                            out.event("test", res.clone());
                        }
                        tests.push(res);
                    }
                    json!({"results":tests})
                }
                Coex { ble_first, .. } => {
                    let (left, right) = open()?;
                    testsuite::coex(left, right, *ble_first, timeout, &cancelled)?
                }
                Stress {
                    ble_first,
                    duration,
                    window,
                    interval,
                    ..
                } => {
                    let (left, right) = open()?;
                    let opts = testsuite::StressOptions {
                        ble_first: *ble_first,
                        timeout,
                        duration: Duration::from_secs(*duration),
                        interval: Duration::from_secs(*interval),
                        window: *window as usize,
                    };
                    let mut partial = None;
                    match testsuite::stress(left, right, opts, &cancelled, &mut |sample| {
                        if sample["stage"] == "final" {
                            partial = Some(sample);
                        } else {
                            out.event("sample", sample);
                        }
                    }) {
                        Ok(stats) => stats,
                        Err(e) => {
                            let mut stats = partial.unwrap_or_else(|| json!({}));
                            stats["central"] = json!(a);
                            stats["peripheral"] = json!(b);
                            return Ok(Report::failed(stats, Code::classify(&e), format!("{e:#}")));
                        }
                    }
                }
                _ => unreachable!(),
            };
            result["central"] = json!(a);
            result["peripheral"] = json!(b);
            if result["interrupted"] == true {
                return Ok(Report::failed(result, Code::Interrupted, "interrupted"));
            }
            if result["ok"] == false {
                return Ok(Report::failed(
                    result,
                    Code::Validation,
                    "测试未通过，请查看各方向统计",
                ));
            }
            result
        }
        Link { .. } | Chat { .. } | Listen { .. } => return terminal::run(cmd, &ds, out),
        _ => unreachable!(),
    };
    Ok(Report::ok(data))
}
