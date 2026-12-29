// SPDX-License-Identifier: GPL-2.0-only
//! Line-delimited JSON adapter for WS73E Debugger. stdout is protocol only.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{self, BufRead, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::Duration,
};
use ws73e_core::{
    device, devices,
    error::Code,
    link::{Link, addr_text},
    platform, session,
};

fn emit(event: Value) {
    // An exited GUI closes stdin too, so don't panic and skip radio cleanup.
    let _ = writeln!(io::stdout().lock(), "{event}");
}

fn failure(cmd: &str, error: &anyhow::Error) {
    let code = Code::classify(error);
    emit(
        json!({"kind":"error","cmd":cmd,"message":format!("{error:#}"),"code":code.name(),"exit_code":code as u8}),
    );
}

fn capabilities() -> Value {
    json!({
        "kind":"hello","transport":platform::TRANSPORT,"version":env!("CARGO_PKG_VERSION"),"schema_version":1,
        "capabilities":["list","probe","scan","connect","test","coex","listen","remote","send","read","subscribe","close"],
    })
}

#[derive(Default)]
struct Inventory {
    previous: Value,
    attempted: HashSet<String>,
    loaded: HashSet<String>,
}
impl Inventory {
    fn refresh(&mut self, auto: bool, force: bool) -> Result<()> {
        let mut list = devices()?;
        self.attempted
            .retain(|key| list.iter().any(|d| d.path() == *key && d.is_rom()));
        self.loaded
            .retain(|key| list.iter().any(|d| d.path() == *key && !d.is_rom()));
        let mut changed = false;
        if auto && platform::BRIDGE_LOADER {
            for d in &list {
                if d.can_auto_boot() && (self.attempted.insert(d.path()) || force) {
                    changed = true;
                    emit(json!({"kind":"loading","port":d.port()}));
                    match d.open_with(false, Duration::from_secs(15)) {
                        Ok(_) => {
                            self.loaded.insert(d.path());
                        }
                        Err(e) => failure("boot", &e.context(format!("{} 固件加载失败", d.port()))),
                    }
                }
            }
        }
        if changed {
            list = devices()?;
        }
        let mut rows = device::inventory(&list);
        for (row, d) in rows.iter_mut().zip(&list) {
            // Retain the older GUI wire names and non-null string fields.
            row["port"] = json!(d.port());
            row["serial"] = json!(d.serial());
            let fw = if self.loaded.contains(&d.path()) && !d.is_rom() {
                platform::embedded_sha256().unwrap_or("")
            } else {
                ""
            };
            row["firmware"] = json!(fw);
        }
        let event = json!({"kind":"devices","devices":rows});
        if force || self.previous != event {
            emit(event.clone());
            self.previous = event;
        }
        Ok(())
    }
}

// A close cancels only requests queued before it. The receiver must not
// accidentally clear a second cancellation or replay stale input on a new link.
#[derive(Default)]
struct Signals {
    closed_through: AtomicU64,
    eof: AtomicBool,
    interrupted: AtomicBool,
}
impl Signals {
    fn cancelled(&self, id: u64) -> bool {
        self.interrupted.load(Ordering::Acquire)
            || self.eof.load(Ordering::Acquire)
            || self.closed_through.load(Ordering::Acquire) >= id
    }
}
type Queue = Receiver<(u64, Value)>;
fn input() -> (Queue, Arc<Signals>) {
    let (tx, input) = mpsc::sync_channel(32);
    let signals = Arc::new(Signals::default());
    let flag = signals.clone();
    thread::spawn(move || {
        for (n, line) in io::stdin().lock().lines().map_while(Result::ok).enumerate() {
            let id = n as u64 + 1;
            let v = serde_json::from_str::<Value>(&line).unwrap_or(Value::Null);
            if v["cmd"] == "quit" {
                break;
            }
            if v["cmd"] == "close" {
                flag.closed_through.store(id, Ordering::Release);
            }
            if tx.send((id, v)).is_err() {
                return;
            }
        }
        flag.eof.store(true, Ordering::Release);
    });
    (input, signals)
}

fn handle(
    r: Value,
    input: &Queue,
    inventory: &mut Inventory,
    cancel: &dyn Fn() -> bool,
    close_consumed: &mut bool,
) -> Result<()> {
    let cmd = r["cmd"]
        .as_str()
        .context(Code::Usage)
        .context("missing cmd or invalid JSON")?;
    match cmd {
        "hello" | "capabilities" | "version" => emit(capabilities()),
        "list" => return inventory.refresh(r["no_boot"] != true, true),
        "close" => {}
        "test" | "connect" | "remote" | "listen" | "coex" => {
            let mut next = |timeout| match input.recv_timeout(timeout) {
                Ok((_, msg)) => match msg["cmd"].as_str() {
                    Some("list") => {
                        if let Err(e) = inventory.refresh(false, true) {
                            failure("list", &e);
                        }
                        None
                    }
                    Some("close") => {
                        *close_consumed = true;
                        Some(msg)
                    }
                    Some("send" | "read" | "subscribe") => Some(msg),
                    _ => {
                        emit(json!({"kind":"operation_error","message":"请先断开当前连接"}));
                        None
                    }
                },
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(json!({"cmd":"close"})),
            };
            session::run(r, &mut next, cancel, &mut emit)?;
        }
        "probe" | "scan" => {
            ensure!(!cancel(), Code::Interrupted);
            let path = r["local"].as_str().context(Code::Usage)?;
            let device = devices()?
                .into_iter()
                .find(|d| d.path() == path)
                .context(Code::NotFound)
                .context("设备已离线，请刷新")?;
            let mut radio = device.open_with(r["no_boot"] == true, Duration::from_secs(15))?;
            if cmd == "probe" {
                let mut failure = None;
                for sle in [true, false] {
                    ensure!(!cancel(), Code::Interrupted);
                    let result = radio.probe(sle);
                    let address = result.as_ref().map(addr_text).unwrap_or_default();
                    let message = result
                        .as_ref()
                        .err()
                        .map(|e| format!("{e:#}"))
                        .unwrap_or_default();
                    emit(
                        json!({"kind":"probe","path":path,"sle":sle,"ok":result.is_ok(),"address":address,"message":message}),
                    );
                    if let Err(e) = result {
                        failure.get_or_insert(e);
                    }
                }
                if let Some(e) = failure {
                    return Err(e);
                }
            } else {
                let duration = r["duration"].as_u64().unwrap_or(6);
                ensure!((1..=86400).contains(&duration), Code::Usage);
                Link::new(radio, r["sle"] == true)?.scan(
                    Duration::from_secs(duration),
                    |p| emit(p.json()),
                    cancel,
                )?;
            }
        }
        _ => {
            return Err(
                anyhow::Error::new(Code::Usage).context(format!("unsupported command: {cmd}"))
            );
        }
    }
    Ok(())
}

// The process option is a ceiling on every request, even when a caller
// explicitly supplies no_boot=false. Leave malformed input to handle().
fn apply_boot_policy(request: &mut Value, no_boot: bool) {
    if no_boot && request.is_object() {
        request["no_boot"] = Value::Bool(true);
    }
}

pub fn run(no_boot: bool) -> Result<()> {
    let (input, signals) = input();
    let stop = signals.clone();
    ctrlc::set_handler(move || stop.interrupted.store(true, Ordering::Release))?;
    let mut inventory = Inventory::default();
    loop {
        ensure!(
            !signals.interrupted.load(Ordering::Acquire),
            Code::Interrupted
        );
        let (id, mut r) = match input.recv_timeout(Duration::from_millis(850)) {
            Ok(item) => item,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {
                ensure!(
                    !signals.interrupted.load(Ordering::Acquire),
                    Code::Interrupted
                );
                if let Err(e) = inventory.refresh(!no_boot, false) {
                    failure("list", &e);
                }
                continue;
            }
        };
        apply_boot_policy(&mut r, no_boot);
        let cmd = r["cmd"].as_str().unwrap_or_default().to_owned();
        let sle = r["sle"] == true;
        let mut close_consumed = false;
        let result = handle(
            r,
            &input,
            &mut inventory,
            &|| signals.cancelled(id),
            &mut close_consumed,
        );
        let cancelled = signals.cancelled(id) && cmd != "close";
        if !cancelled && let Err(e) = &result {
            failure(&cmd, e);
        }
        if !matches!(cmd.as_str(), "list" | "hello" | "capabilities" | "version") {
            emit(
                json!({"kind":"done","cmd":cmd,"ok":result.is_ok() && !cancelled,"sle":sle,"cancelled":cancelled}),
            );
        }
        if close_consumed {
            emit(json!({"kind":"done","cmd":"close","ok":true}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Signals, apply_boot_policy, capabilities};
    use serde_json::json;
    use std::sync::atomic::Ordering;
    #[test]
    fn no_boot_cannot_be_overridden_by_requests() {
        for mut request in [
            json!({"cmd":"list"}),
            json!({"cmd":"probe","no_boot":false}),
            json!({"cmd":"connect","no_boot":true}),
            json!(null),
            json!([]),
        ] {
            let initial = request.clone();
            apply_boot_policy(&mut request, false);
            assert_eq!(request, initial);
            apply_boot_policy(&mut request, true);
            if request.is_object() {
                assert_eq!(request["no_boot"], true);
            } else {
                assert_eq!(request, initial);
            }
        }
    }
    #[test]
    fn close_does_not_cancel_a_later_session() {
        let signals = Signals::default();
        signals.closed_through.store(2, Ordering::Release);
        assert!(signals.cancelled(1));
        assert!(!signals.cancelled(3));
        signals.eof.store(true, Ordering::Release);
        assert!(signals.cancelled(3));
    }
    #[test]
    fn bridge_version_matches_binary() {
        let v = capabilities();
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(v["schema_version"], 1);
        assert_eq!(v["transport"], ws73e_core::platform::TRANSPORT);
    }
}
