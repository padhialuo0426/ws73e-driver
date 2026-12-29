// SPDX-License-Identifier: GPL-2.0-only
//! Line-based input for the same session used by the GUI.
use crate::{
    cancelled,
    cli::{Command, Protocol},
    commands::{resolve_one, scan},
    output::{Output, Report},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead},
    sync::mpsc,
    thread,
    time::Duration,
};
use ws73e_core::{
    Device, device,
    error::Code,
    link::{hex, unhex},
    session,
};

#[derive(Default)]
struct Route {
    target: Option<String>,
    reverse: bool,
    broadcast: bool,
    seq: u64,
}
impl Route {
    fn input(&mut self, line: &str, peers: &[(usize, String)]) -> Result<Option<Value>> {
        if line.is_empty() {
            return Ok(None);
        }
        let (verb, arg) = line.split_once(' ').unwrap_or((line, ""));
        let bytes = match verb {
            "/quit" => return Ok(Some(json!({"cmd":"close"}))),
            "/to" | "/from" => {
                let id = arg
                    .trim()
                    .parse::<usize>()
                    .context("expected the device index")?;
                self.target = Some(
                    peers
                        .iter()
                        .find(|(i, _)| *i == id)
                        .context("target is not a selected peripheral")?
                        .1
                        .clone(),
                );
                self.broadcast = false;
                self.reverse = verb == "/from";
                return Ok(None);
            }
            "/all" => {
                ensure!(
                    peers.len() > 1 && arg.is_empty(),
                    "/all requires several peripherals"
                );
                self.target = None;
                self.reverse = false;
                self.broadcast = true;
                return Ok(None);
            }
            "/hex" => unhex(&arg.split_whitespace().collect::<String>())?,
            _ if line.starts_with("//") => line.as_bytes()[1..].to_vec(),
            _ if line.starts_with('/') => {
                bail!("use /to N, /from N, /all, /hex HEX, /quit or // for a literal slash")
            }
            _ => line.as_bytes().to_vec(),
        };
        ensure!(
            (1..=65535).contains(&bytes.len()),
            "expected 1..65535 bytes"
        );
        self.seq += 1;
        Ok(Some(
            json!({"cmd":"send","hex":hex(&bytes),"target":self.target,"reverse":self.reverse,"broadcast":self.broadcast,"seq":self.seq}),
        ))
    }
}

fn peer_address(raw: &str, p: Protocol) -> Result<String> {
    let s = raw.to_ascii_uppercase();
    let addr = if s.len() == 17 {
        &s
    } else {
        let (proto, rest) = s
            .split_once(':')
            .context("expected protocol:type:address")?;
        ensure!(
            proto.eq_ignore_ascii_case(p.label()),
            "protocol does not match peer"
        );
        let (kind, addr) = rest.split_once(':').context("missing peer address")?;
        ensure!(matches!(kind, "0" | "1"), "bad address type");
        addr
    };
    ensure!(
        addr.len() == 17
            && addr.split(':').count() == 6
            && addr
                .split(':')
                .all(|v| v.len() == 2 && v.bytes().all(|c| c.is_ascii_hexdigit())),
        "expected a Bluetooth or SLE address"
    );
    Ok(s)
}

pub fn run(cmd: &Command, ds: &[Device], out: &Output) -> Result<Report> {
    let mut peers = Vec::new();
    let mut req = match cmd {
        Command::Link { devices, protocol } => {
            let mut indices = Vec::new();
            for key in devices {
                let id = device::select(ds, key)?;
                ensure!(
                    !indices.contains(&id),
                    anyhow!(Code::Usage).context("duplicate device")
                );
                indices.push(id);
            }
            let (&a, rest) = indices.split_first().context(Code::Usage)?;
            peers = rest.iter().map(|i| (*i, ds[*i].path())).collect();
            out.hint(format_args!(
                "主设备 #{a}，从设备 {rest:?}。/to N 指定接收端，/from N 回复，/all 群发。"
            ));
            json!({"cmd":"connect","local":ds[a].path(),"peers":peers.iter().map(|(_,s)|s).collect::<Vec<_>>(),"sle":protocol.sle()})
        }
        Command::Listen { device, protocol } => {
            json!({"cmd":"listen","local":ds[resolve_one(ds,device.as_deref())?].path(),"sle":protocol.sle()})
        }
        Command::Chat {
            device,
            protocol,
            peer,
        } => {
            let wanted = peer_address(peer, *protocol).context(Code::Usage)?;
            let d = &ds[resolve_one(ds, device.as_deref())?];
            let candidates: Vec<_> = scan(d, *protocol, 6, out, false)?
                .into_iter()
                .filter(|p| {
                    p["debugger"] == true
                        && (p["address"] == wanted
                            || p["selector"]
                                .as_str()
                                .is_some_and(|key| key.eq_ignore_ascii_case(&wanted)))
                })
                .collect();
            ensure!(
                !candidates.is_empty(),
                anyhow!(Code::NotFound).context("没有发现匹配的 Debugger 广播，请确认对端仍在广播")
            );
            ensure!(
                candidates.len() == 1,
                anyhow!(Code::Usage).context("ambiguous address; copy the complete scan selector")
            );
            let p = &candidates[0];
            json!({"cmd":"remote","local":d.path(),"sle":protocol.sle(),"address":p["address"],"addressType":p["address_type"],"debugger":true})
        }
        _ => unreachable!(),
    };
    req["timeout"] = json!(
        out.cli
            .timeout
            .unwrap_or(if matches!(cmd, Command::Listen { .. }) {
                120
            } else {
                15
            })
    );
    req["no_boot"] = json!(out.cli.no_boot);
    out.hint("调试通道未加密。每行一条消息，/hex 00ff 发送二进制，/quit 断开。");
    let (tx, rx) = mpsc::sync_channel(16);
    thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let last = line.as_deref().is_ok_and(|s| s == "/quit");
            if tx.send(line).is_err() || last {
                break;
            }
        }
    });
    let mut route = Route::default();
    let mut failed = None;
    let mut next = |timeout: Duration| match rx.recv_timeout(timeout) {
        Err(mpsc::RecvTimeoutError::Timeout) => None,
        Err(mpsc::RecvTimeoutError::Disconnected) => Some(json!({"cmd":"close"})),
        Ok(line) => match line
            .map_err(anyhow::Error::from)
            .and_then(|s| route.input(&s, &peers))
        {
            Ok(req) => req,
            Err(e) => {
                failed = Some(e.context(Code::Usage));
                Some(json!({"cmd":"close"}))
            }
        },
    };
    let mut sent = 0;
    let mut received = 0;
    session::run(req, &mut next, &cancelled, &mut |mut event| {
        let kind = event["kind"].as_str().unwrap_or("event").to_owned();
        match kind.as_str() {
            "delivered" => sent += 1,
            "received" => received += 1,
            _ => {}
        }
        if let Some((index, _)) = peers.iter().find(|(_, key)| event["target"] == *key) {
            event["target"] = json!(index);
        }
        out.event(&kind, event)
    })?;
    if let Some(err) = failed {
        return Err(err);
    }
    Ok(Report::ok(json!({"sent":sent,"received":received})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_broadcast_and_reply() {
        let peers = vec![(2, "two".into()), (5, "five".into())];
        let mut r = Route::default();
        assert_eq!(r.input("abc", &peers).unwrap().unwrap()["broadcast"], false);
        r.input("/all", &peers).unwrap();
        assert_eq!(r.input("abc", &peers).unwrap().unwrap()["broadcast"], true);
        r.input("/from 5", &peers).unwrap();
        let v = r.input("/hex 00 ff", &peers).unwrap().unwrap();
        assert_eq!(v["hex"], "00FF");
        assert_eq!(v["target"], "five");
        assert_eq!(v["reverse"], true);
        assert_eq!(v["broadcast"], false);
        assert!(r.input("/to 4", &peers).is_err());
        assert!(r.input("/all", &peers[..1]).is_err());
    }
}
