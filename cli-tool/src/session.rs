// SPDX-License-Identifier: GPL-2.0-only
//! Shared sessions for interactive CLI commands and the GUI JSON bridge.
//! Device paths are pinned by the caller. They are never reinterpreted as indices.
use crate::{
    Device, Radio, devices,
    error::Code,
    link::{Address, Link, SERVICE, addr_text, hex, random, unhex},
    message::{self, Chat, Event},
    testsuite,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

mod attributes;

fn check_cancel(cancel: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancel(), Code::Interrupted);
    Ok(())
}

// Mark only timeouts during setup. Transport acquisition, handshake and
// application data are never replayed.
#[derive(Debug)]
struct DialTimeout;
impl std::fmt::Display for DialTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("wireless connection timed out")
    }
}
fn dial_error(e: anyhow::Error) -> anyhow::Error {
    if Code::classify(&e) == Code::Timeout {
        e.context(DialTimeout)
    } else {
        e
    }
}

pub(crate) fn connect_links(
    central: &mut Link,
    peripheral: &mut Link,
    kind: u8,
    timeout: Duration,
    cancel: &dyn Fn() -> bool,
) -> Result<(u16, u16)> {
    check_cancel(cancel)?;
    central.connect(peripheral.addr, kind)?;
    let deadline = Instant::now() + timeout;
    let (ch, ca) = central
        .connected(false, timeout, cancel)
        .map_err(dial_error)?;
    let (ph, pa) = peripheral
        .connected(
            true,
            deadline.saturating_duration_since(Instant::now()),
            cancel,
        )
        .map_err(dial_error)?;
    ensure!(
        ca == peripheral.addr && pa == central.addr,
        anyhow::Error::new(Code::Validation).context("unexpected peer address")
    );
    Ok((ch, ph))
}

/// Validate discovery, attribute access, and both directions at fragmentation boundaries.
pub fn pair(
    a: Radio,
    b: Radio,
    sle: bool,
    timeout: Duration,
    cancel: &dyn Fn() -> bool,
) -> Result<Value> {
    check_cancel(cancel)?;
    let mut central = Link::new(a, sle)?;
    let mut peripheral = Link::new(b, sle)?;
    ensure!(
        central.addr != peripheral.addr,
        anyhow::Error::new(Code::Validation).context("duplicate controller address")
    );
    let name = peripheral.advertise()?;
    let mut found = None;
    central.scan(
        Duration::from_secs(2),
        |p| {
            if p.addr == peripheral.addr && p.name == name && p.debugger {
                found = Some(p);
            }
        },
        cancel,
    )?;
    check_cancel(cancel)?;
    let peer = found
        .context(Code::Timeout)
        .context("expected local advertisement not found")?;
    let (ch, ph) = connect_links(&mut central, &mut peripheral, peer.kind, timeout, cancel)?;
    check_cancel(cancel)?;
    testsuite::attributes(&mut central, ch, &mut peripheral, ph)?;
    let sizes = [1, 9, 63, 256];
    for n in sizes {
        let outbound = random::<256>()?;
        let reply = random::<256>()?;
        message::transfer(
            (&mut central, ch),
            (&mut peripheral, ph),
            true,
            &outbound[..n],
            cancel,
        )?;
        message::transfer(
            (&mut peripheral, ph),
            (&mut central, ch),
            false,
            &reply[..n],
            cancel,
        )?;
    }
    check_cancel(cancel)?;
    let first = central.shutdown();
    let second = peripheral.shutdown();
    first.and(second)?;
    Ok(json!({
        "ok":true,"protocol":if sle{"sle"}else{"ble"},"name":name,"rssi_dbm":peer.rssi,
        "central_handle":ch,"peripheral_handle":ph,"attributes_verified":true,
        "sizes":sizes,"messages":sizes.len()*2,"verified_bytes":sizes.iter().sum::<usize>()*2
    }))
}

#[derive(Deserialize)]
struct Request {
    local: String,
    #[serde(default)]
    sle: bool,
    #[serde(default)]
    no_boot: bool,
    timeout: Option<u64>,
    #[serde(flatten)]
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
enum Operation {
    Connect {
        peers: Vec<String>,
    },
    Test {
        peers: Vec<String>,
    },
    Coex {
        peers: Vec<String>,
    },
    Listen,
    Remote {
        address: String,
        #[serde(rename = "addressType")]
        address_type: u8,
        debugger: bool,
    },
}

fn parse_address(text: &str, kind: u8) -> Result<Address> {
    let mut bytes = unhex(&text.replace(':', "")).context(Code::Usage)?;
    ensure!(
        kind <= 1 && bytes.len() == 6,
        anyhow::Error::new(Code::Usage)
            .context("expected a 6-byte address and address type 0 or 1")
    );
    bytes.reverse();
    Ok(bytes.try_into().unwrap())
}

impl Request {
    fn timeout(&self) -> Duration {
        let default = if matches!(self.operation, Operation::Listen) {
            120
        } else {
            10
        };
        Duration::from_secs(self.timeout.unwrap_or(default))
    }
    fn paths(&self) -> Result<Vec<&str>> {
        let mut paths = vec![self.local.as_str()];
        match &self.operation {
            Operation::Connect { peers }
            | Operation::Test { peers }
            | Operation::Coex { peers } => {
                let max = if matches!(self.operation, Operation::Connect { .. }) {
                    20
                } else {
                    1
                };
                ensure!(
                    (1..=max).contains(&peers.len()),
                    "expected 1 to {max} peripheral devices"
                );
                paths.extend(peers.iter().map(String::as_str));
            }
            Operation::Remote {
                address,
                address_type,
                ..
            } => {
                parse_address(address, *address_type)?;
            }
            Operation::Listen => {}
        }
        ensure!(
            paths.iter().all(|p| !p.is_empty())
                && paths.iter().collect::<HashSet<_>>().len() == paths.len(),
            "expected distinct nonempty device paths"
        );
        ensure!(
            (1..=86400).contains(&self.timeout().as_secs()),
            "timeout must be 1 to 86400 seconds"
        );
        Ok(paths)
    }
    fn open(&self, device: &Device) -> Result<Radio> {
        device.open_with(self.no_boot, self.timeout())
    }
}

#[derive(Deserialize)]
struct Send {
    #[serde(default)]
    seq: Value,
    hex: String,
    #[serde(default)]
    reverse: bool,
    #[serde(default)]
    broadcast: bool,
    target: Option<String>,
}
impl Send {
    fn targets(&self, peers: &[&str]) -> Result<std::ops::Range<usize>> {
        if self.broadcast {
            ensure!(
                !self.reverse && peers.len() > 1 && self.target.is_none(),
                "only the central can send to all peripherals"
            );
            Ok(0..peers.len())
        } else {
            let i = match self.target.as_deref() {
                None => 0,
                Some(path) => peers
                    .iter()
                    .position(|p| *p == path)
                    .context("target is not a member")?,
            };
            ensure!(i < peers.len(), "no target");
            Ok(i..i + 1)
        }
    }
}

struct Member {
    link: Link,
    central: u16,
    peripheral: u16,
}

fn is_close(v: Option<&Value>) -> bool {
    matches!(v.and_then(|r| r["cmd"].as_str()), Some("close" | "quit"))
}

struct Session<'a> {
    next: &'a mut dyn FnMut(Duration) -> Option<Value>,
    cancel: &'a dyn Fn() -> bool,
    emit: &'a mut dyn FnMut(Value),
}
impl Session<'_> {
    fn input(&mut self, timeout: Duration) -> Result<Option<Value>> {
        check_cancel(self.cancel)?;
        let v = (self.next)(timeout);
        check_cancel(self.cancel)?;
        Ok(v)
    }
    fn retry_dial<T>(
        &mut self,
        allowed: bool,
        mut open: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let first = open(self);
        if allowed && first.as_ref().is_err_and(|e| e.is::<DialTimeout>()) {
            check_cancel(self.cancel)?;
            (self.emit)(json!({"kind":"retry","message":"首次无线建链超时，正在重试…"}));
            return open(self);
        }
        first
    }
    fn establish(
        &mut self,
        request: &Request,
        ds: &[&Device],
        paths: &[&str],
    ) -> Result<(Link, Vec<Member>)> {
        let mut primary = Link::new(request.open(ds[0])?, request.sle)?;
        let mut links: Vec<Member> = Vec::new();
        for (d, path) in ds[1..].iter().zip(paths) {
            check_cancel(self.cancel)?;
            let mut link = Link::new(request.open(d)?, request.sle)?;
            ensure!(
                link.addr != primary.addr && !links.iter().any(|l| l.link.addr == link.addr),
                anyhow::Error::new(Code::Validation).context("duplicate device address")
            );
            link.advertise()?;
            let (ch, ph) = connect_links(
                &mut primary,
                &mut link,
                u8::from(!request.sle),
                request.timeout(),
                self.cancel,
            )?;
            ensure!(
                !links.iter().any(|l| l.central == ch),
                anyhow::Error::new(Code::Validation).context("duplicate connection handle")
            );
            (self.emit)(json!({"kind":"joined","path":path,"handle":ch}));
            links.push(Member {
                link,
                central: ch,
                peripheral: ph,
            });
        }
        Ok((primary, links))
    }
    fn local(&mut self, request: &Request, ds: &[&Device], paths: &[&str]) -> Result<()> {
        let (mut primary, mut links) =
            self.retry_dial(request.sle, |this| this.establish(request, ds, paths))?;
        // Check each link after all peers have joined. No user payload is used.
        for m in &mut links {
            message::transfer(
                (&mut primary, m.central),
                (&mut m.link, m.peripheral),
                true,
                &SERVICE,
                self.cancel,
            )?;
            message::transfer(
                (&mut m.link, m.peripheral),
                (&mut primary, m.central),
                false,
                &SERVICE,
                self.cancel,
            )?;
        }
        (self.emit)(json!({"kind":"connected","sle":primary.sle}));
        loop {
            if let Some(v) = self.input(Duration::from_millis(25))? {
                match v["cmd"].as_str() {
                    Some("close" | "quit") => return Ok(()),
                    Some("send") => self.dispatch(
                        &mut primary,
                        &mut links,
                        paths,
                        serde_json::from_value(v).context(Code::Usage)?,
                    )?,
                    _ => bail!(anyhow::Error::new(Code::Usage).context("expected send or close")),
                }
            }
            primary.recv(Instant::now() + Duration::from_millis(2), true)?;
            for member in &mut links {
                member
                    .link
                    .recv(Instant::now() + Duration::from_millis(2), false)?;
            }
        }
    }
    fn dispatch(
        &mut self,
        primary: &mut Link,
        links: &mut [Member],
        paths: &[&str],
        msg: Send,
    ) -> Result<()> {
        let bytes = unhex(&msg.hex).context(Code::Usage)?;
        let targets = msg.targets(paths).context(Code::Usage)?;
        let count = targets.len();
        let mut failed = 0;
        let mut first_error = None;
        for i in targets {
            check_cancel(self.cancel)?;
            let m = &mut links[i];
            let start = Instant::now();
            let a = (&mut *primary, m.central);
            let b = (&mut m.link, m.peripheral);
            let (src, dst) = if msg.reverse { (b, a) } else { (a, b) };
            match message::transfer(src, dst, !msg.reverse, &bytes, self.cancel) {
                Ok(()) => (self.emit)(json!({
                    "kind":"delivered","target":paths[i],"seq":msg.seq,"hex":msg.hex,
                    "reverse":msg.reverse,"ms":start.elapsed().as_millis()
                })),
                Err(e) => {
                    check_cancel(self.cancel)?;
                    failed += 1;
                    (self.emit)(json!({"kind":"target_error","path":paths[i],"seq":msg.seq,
                        "message":format!("{e:#}"),"code":Code::classify(&e).name()}));
                    first_error.get_or_insert(e);
                }
            }
        }
        (self.emit)(json!({"kind":"fanout","count":count,"failed":failed,"seq":msg.seq}));
        if let Some(err) = first_error {
            if failed < count {
                return Err(err.context(Code::Partial));
            }
            return Err(err.context("消息未确认，已停止会话"));
        }
        Ok(())
    }
    fn remote(&mut self, r: &Request, d: &Device) -> Result<()> {
        let mut staged = None;
        let client = matches!(r.operation, Operation::Remote { .. });
        let (link, handle, peer) = if let Operation::Remote {
            address,
            address_type,
            debugger,
        } = &r.operation
        {
            let addr = parse_address(address, *address_type)?;
            let (link, result) = self.retry_dial(*debugger, |this| {
                check_cancel(this.cancel)?;
                let mut link = Link::new(r.open(d)?, r.sle)?;
                link.connect(addr, *address_type)?;
                let result = link
                    .connected(false, r.timeout(), this.cancel)
                    .map_err(dial_error)?;
                Ok((link, result))
            })?;
            ensure!(
                result.1 == addr,
                anyhow::Error::new(Code::Validation).context("对端地址不匹配")
            );
            if !debugger {
                return attributes::run(self, link, result.0, r.timeout());
            }
            (link, result.0, result.1)
        } else {
            let mut link = Link::new(r.open(d)?, r.sle)?;
            let name = link.advertise()?;
            (self.emit)(
                json!({"kind":"listening","sle":r.sle,"name":name,"address":addr_text(&link.addr)}),
            );
            // Honor /quit or EOF even before a connection arrives. If stdin
            // already supplied data, keep the first command until handshake.
            let result = link.connected(true, r.timeout(), || {
                if staged.is_none() {
                    staged = (self.next)(Duration::ZERO);
                }
                (self.cancel)() || is_close(staged.as_ref())
            });
            if is_close(staged.as_ref()) {
                return Ok(());
            }
            let (h, p) = result?;
            (link, h, p)
        };
        check_cancel(self.cancel)?;
        let mut chat = Chat::with_cancel(link, handle, client, self.cancel)?;
        (self.emit)(
            json!({"kind":"connected","sle":r.sle,"debugger":true,"remote":addr_text(&peer)}),
        );
        let mut sending = None;
        loop {
            check_cancel(self.cancel)?;
            // Leave later input (including piped EOF) queued until the ACK. Incoming
            // radio messages still flow while our own message is in flight.
            if sending.is_none()
                && let Some(v) = match staged.take() {
                    Some(v) => Some(v),
                    None => self.input(Duration::from_millis(2))?,
                }
            {
                match v["cmd"].as_str() {
                    Some("close" | "quit") => return Ok(()),
                    Some("send") => {
                        let msg: Send = serde_json::from_value(v).context(Code::Usage)?;
                        ensure!(
                            !msg.broadcast,
                            anyhow::Error::new(Code::Usage).context("chat is point-to-point")
                        );
                        chat.send(unhex(&msg.hex).context(Code::Usage)?)?;
                        sending = Some((msg, Instant::now()));
                    }
                    _ => bail!(anyhow::Error::new(Code::Usage).context("expected send or close")),
                }
            }
            match chat.poll()? {
                Some(Event::Delivered) => {
                    let (msg, start) = sending.take().context(Code::Validation)?;
                    (self.emit)(
                        json!({"kind":"delivered","seq":msg.seq,"hex":msg.hex,"ms":start.elapsed().as_millis()}),
                    );
                }
                Some(Event::Received(bytes)) => {
                    (self.emit)(json!({"kind":"received","hex":hex(&bytes)}))
                }
                None => {}
            }
        }
    }
}

/// Share the exact same session implementation between GUI and CLI.
/// `next` returns None on timeout and {"cmd":"close"} on EOF. All device
/// arguments are full paths selected from the same inventory snapshot.
pub fn run(
    request: Value,
    next: &mut dyn FnMut(Duration) -> Option<Value>,
    cancel: &dyn Fn() -> bool,
    emit: &mut dyn FnMut(Value),
) -> Result<()> {
    check_cancel(cancel)?;
    let request: Request = serde_json::from_value(request).context(Code::Usage)?;
    let paths = request.paths().context(Code::Usage)?;
    let devices = devices()?;
    let ds: Vec<_> = paths
        .iter()
        .map(|path| {
            devices
                .iter()
                .find(|d| d.path() == *path)
                .context(Code::NotFound)
                .context("设备已离线，请刷新")
        })
        .collect::<Result<_>>()?;
    check_cancel(cancel)?;
    let mut session = Session { next, cancel, emit };
    let result = match &request.operation {
        Operation::Connect { .. } => session.local(&request, &ds, &paths[1..]),
        Operation::Listen | Operation::Remote { .. } => session.remote(&request, ds[0]),
        Operation::Test { .. } | Operation::Coex { .. } => {
            let a = request.open(ds[0])?;
            check_cancel(cancel)?;
            let b = request.open(ds[1])?;
            let report = if matches!(request.operation, Operation::Test { .. }) {
                pair(a, b, request.sle, request.timeout(), cancel)?
            } else {
                // The GUI specifies the protocol to establish first.
                testsuite::coex(a, b, !request.sle, request.timeout(), cancel)?
            };
            ensure!(report["ok"] != false, Code::Validation);
            Ok(())
        }
    };
    check_cancel(cancel)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_members_before_open() {
        for peers in [
            json!([]),
            json!(["A"]),
            json!(["B", "B"]),
            json!(["B", ""]),
            json!(vec!["C"; 21]),
        ] {
            let r: Request =
                serde_json::from_value(json!({"cmd":"connect","local":"A","peers":peers})).unwrap();
            assert!(r.paths().is_err());
        }
        let r: Request =
            serde_json::from_value(json!({"cmd":"connect","local":"A","peers":["C","B"]})).unwrap();
        assert_eq!(r.paths().unwrap(), ["A", "C", "B"]);
    }
    #[test]
    fn default_unicast_and_explicit_broadcast() {
        let peers = ["p1", "p2"];
        let parse = |v| serde_json::from_value::<Send>(v).unwrap().targets(&peers);
        assert_eq!(parse(json!({"hex":"AB"})).unwrap(), 0..1);
        assert_eq!(
            parse(json!({"hex":"AB","target":"p2","reverse":true})).unwrap(),
            1..2
        );
        assert_eq!(parse(json!({"hex":"AB","broadcast":true})).unwrap(), 0..2);
        assert!(parse(json!({"hex":"AB","target":"unknown"})).is_err());
        assert!(parse(json!({"hex":"AB","target":"p1","broadcast":true})).is_err());
        assert!(parse(json!({"hex":"AB","reverse":true,"broadcast":true})).is_err());
    }
    #[test]
    fn retry_is_bounded_and_excludes_data_timeouts() {
        let mut events = vec![];
        let mut next = |_| None;
        let mut out = |e| events.push(e);
        let mut session = Session {
            next: &mut next,
            cancel: &|| false,
            emit: &mut out,
        };
        let mut calls = 0;
        let result: Result<()> = session.retry_dial(true, |_| {
            calls += 1;
            Err(dial_error(Code::Timeout.into()))
        });
        assert_eq!(Code::classify(&result.unwrap_err()), Code::Timeout);
        assert_eq!(calls, 2);
        let result: Result<()> = session.retry_dial(true, |_| {
            calls += 1;
            Err(Code::Timeout.into())
        });
        assert!(result.is_err());
        assert_eq!(calls, 3);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["kind"], "retry");
    }
    #[test]
    fn cancellation_precedes_access() {
        let err = run(
            json!({"cmd":"listen","local":"no-device"}),
            &mut |_| None,
            &|| true,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(Code::classify(&err), Code::Interrupted);
    }
}
