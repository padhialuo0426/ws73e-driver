// SPDX-License-Identifier: GPL-2.0-only
//! Raw GATT and SSAP access for explicitly selected third-party peers.
//! Do not put Debugger framing on a third-party characteristic.
use super::{Session, check_cancel};
use crate::{
    error::Code,
    link::{Link, hex, unhex},
    radio::word,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Debug)]
struct Characteristic {
    declaration: u16,
    value: u16,
    properties: u8,
    uuid: String,
}

fn declarations(pdu: &[u8], mut start: u16) -> Result<Vec<Characteristic>> {
    ensure!(
        pdu.len() >= 9 && pdu[0] == 9 && matches!(pdu[1], 7 | 21),
        "invalid characteristic response"
    );
    let width = usize::from(pdu[1]);
    ensure!(
        (pdu.len() - 2).is_multiple_of(width),
        "truncated characteristic list"
    );
    let mut items = Vec::new();
    for item in pdu[2..].chunks_exact(width) {
        let declaration = word(item, 0);
        let value = word(item, 3);
        ensure!(
            declaration >= start && value > declaration,
            "invalid characteristic handles"
        );
        let mut uuid = item[5..].to_vec();
        uuid.reverse();
        items.push(Characteristic {
            declaration,
            value,
            properties: item[2],
            uuid: hex(&uuid),
        });
        start = value.saturating_add(1);
    }
    Ok(items)
}

#[derive(Debug, PartialEq)]
enum Descriptor {
    Cccd(u16),
    Continue(u16),
    End,
}

// Never assume value+1 is a CCCD, and never write past a service boundary.
fn descriptor_page(pdu: &[u8], start: u16, end: u16) -> Result<Descriptor> {
    ensure!(pdu.len() >= 6 && pdu[0] == 5, "invalid descriptor response");
    let width = match pdu[1] {
        1 => 4,
        2 => 18,
        _ => bail!("unknown descriptor UUID format"),
    };
    ensure!(
        (pdu.len() - 2).is_multiple_of(width),
        "truncated descriptor list"
    );
    let mut next = start;
    for item in pdu[2..].chunks_exact(width) {
        let handle = word(item, 0);
        ensure!(
            (next..=end).contains(&handle),
            "descriptor handle out of range"
        );
        if width == 4 {
            match word(item, 2) {
                0x2902 => return Ok(Descriptor::Cccd(handle)),
                0x2800..=0x2803 => return Ok(Descriptor::End),
                _ => {}
            }
        }
        if handle == end {
            return Ok(Descriptor::End);
        }
        next = handle + 1;
    }
    Ok(Descriptor::Continue(next))
}

fn pdu(op: u8, h: u16, tail: &[u8]) -> Vec<u8> {
    let mut data = vec![op];
    data.extend(h.to_le_bytes());
    data.extend(tail);
    data
}

fn notification(sle: bool, bytes: &[u8]) -> Result<Option<(u16, &[u8], bool)>> {
    match (sle, bytes.first()) {
        (false, Some(0x1b | 0x1d)) => {
            ensure!(bytes.len() >= 3, "truncated BLE notification");
            Ok(Some((word(bytes, 1), &bytes[3..], bytes[0] == 0x1d)))
        }
        (true, Some(15)) => {
            ensure!(
                bytes.len() >= 6 && word(bytes, 4) as usize == bytes.len() - 6,
                "invalid SSAP notification"
            );
            Ok(Some((word(bytes, 2), &bytes[6..], false)))
        }
        _ => Ok(None),
    }
}

struct Access<'a, 'b> {
    io: &'a mut Session<'b>,
    link: Link,
    handle: u16,
    timeout: Duration,
    attributes: Vec<Characteristic>,
}

impl Access<'_, '_> {
    fn poll(&mut self, deadline: Instant) -> Result<Option<Vec<u8>>> {
        check_cancel(self.io.cancel)?;
        let Some((handle, packet)) = self.link.recv_pdu(deadline)? else {
            return Ok(None);
        };
        ensure!(handle == self.handle, Code::Validation);
        if let Some((attribute, data, confirm)) =
            notification(self.link.sle, &packet).context(Code::Validation)?
        {
            if confirm {
                self.link.write_pdu(self.handle, &[0x1e])?;
            }
            (self.io.emit)(json!({"kind":"received","handle":attribute,"hex":hex(data)}));
            return Ok(None);
        }
        Ok(Some(packet))
    }
    fn reply(&mut self, request: &[u8], response: u8) -> Result<Option<Vec<u8>>> {
        check_cancel(self.io.cancel)?;
        self.link.write_pdu(self.handle, request)?;
        let deadline = Instant::now() + self.timeout;
        while Instant::now() < deadline {
            let Some(bytes) =
                self.poll(deadline.min(Instant::now() + Duration::from_millis(100)))?
            else {
                continue;
            };
            if bytes.first() == Some(&response) {
                if self.link.sle {
                    ensure!(bytes.get(1) == Some(&3), Code::Validation);
                }
                return Ok(Some(bytes));
            }
            if !self.link.sle && bytes.first() == Some(&1) {
                ensure!(bytes.len() == 5 && bytes[1] == request[0], Code::Validation);
                // Attribute Not Found terminates discovery normally.
                if bytes[4] == 0x0a {
                    return Ok(None);
                }
                bail!(anyhow::anyhow!(Code::Unsupported).context(format!(
                    "ATT error 0x{:02X} at handle {}",
                    bytes[4],
                    word(&bytes, 2)
                )));
            }
        }
        // A delayed response carries no transaction ID. End this link on timeout
        // so a later operation cannot consume that packet as its own confirmation.
        Err(anyhow::anyhow!(Code::Timeout).context("attribute response timeout"))
    }
    fn discover(&mut self) -> Result<()> {
        let mut start = 1;
        loop {
            let Some(bytes) = self.reply(&pdu(8, start, &[255, 255, 3, 40]), 9)? else {
                break;
            };
            let page = declarations(&bytes, start).context(Code::Validation)?;
            let last = page.last().context(Code::Validation)?.value;
            for ch in page {
                (self.io.emit)(
                    json!({"kind":"attribute","handle":ch.value,"properties":ch.properties,"uuid":ch.uuid}),
                );
                self.attributes.push(ch);
            }
            let Some(next) = last.checked_add(1) else {
                break;
            };
            start = next;
        }
        Ok(())
    }
    fn cccd(&mut self, value: u16) -> Result<u16> {
        let mut start = value.checked_add(1).context(Code::Unsupported)?;
        let end = self
            .attributes
            .iter()
            .find(|c| c.declaration > value)
            .map_or(u16::MAX, |c| c.declaration - 1);
        while start <= end {
            let Some(reply) = self.reply(&pdu(4, start, &end.to_le_bytes()), 5)? else {
                break;
            };
            match descriptor_page(&reply, start, end).context(Code::Validation)? {
                Descriptor::Cccd(h) => return Ok(h),
                Descriptor::Continue(next) => start = next,
                Descriptor::End => break,
            }
        }
        Err(anyhow::anyhow!(Code::Unsupported)
            .context("CCCD not found for selected characteristic"))
    }
    fn exchange(&mut self, v: &Value) -> Result<()> {
        let h = v["handle"]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|h| *h != 0)
            .context(Code::Usage)
            .context("请选择有效的属性句柄")?;
        let sle = self.link.sle;
        let props = if sle {
            0
        } else {
            self.attributes
                .iter()
                .find(|c| c.value == h)
                .context(Code::Usage)
                .context("unknown characteristic")?
                .properties
        };
        match v["cmd"].as_str() {
            Some("read") => {
                ensure!(sle || props & 2 != 0, Code::Unsupported);
                let reply = if sle {
                    self.reply(&[8, 3, h as u8, (h >> 8) as u8, 0], 9)?
                } else {
                    self.reply(&pdu(10, h, &[]), 11)?
                };
                let bytes = reply
                    .context(Code::Unsupported)
                    .context("attribute not found")?;
                (self.io.emit)(
                    json!({"kind":"received","handle":h,"hex":hex(&bytes[if sle{2}else{1}..])}),
                );
            }
            Some("subscribe") => {
                let indicate = v["reverse"] == true;
                ensure!(
                    !sle && props & if indicate { 32 } else { 16 } != 0,
                    Code::Unsupported
                );
                let cccd = self.cccd(h)?;
                self.reply(&pdu(0x12, cccd, &[if indicate { 2 } else { 1 }, 0]), 0x13)?
                    .context(Code::Unsupported)
                    .context("subscription rejected")?;
                (self.io.emit)(json!({"kind":"subscribed","handle":h}));
            }
            Some("send") => {
                let bytes = unhex(v["hex"].as_str().context(Code::Usage)?).context(Code::Usage)?;
                ensure!(
                    bytes.len() <= if sle { 16 } else { 20 },
                    anyhow::anyhow!(Code::Usage).context("原始写入超过单包长度")
                );
                let unconfirmed = !sle && v["reverse"] == true;
                if sle {
                    let mut data = vec![13, 3, h as u8, (h >> 8) as u8, 0];
                    data.extend(&bytes);
                    self.reply(&data, 14)?.context(Code::Unsupported)?;
                } else if unconfirmed {
                    ensure!(props & 4 != 0, Code::Unsupported);
                    self.link.write_pdu(self.handle, &pdu(0x52, h, &bytes))?;
                } else {
                    ensure!(props & 8 != 0, Code::Unsupported);
                    self.reply(&pdu(0x12, h, &bytes), 0x13)?
                        .context(Code::Unsupported)?;
                }
                (self.io.emit)(
                    json!({"kind":"written","handle":h,"seq":v["seq"],"hex":hex(&bytes),"unconfirmed":unconfirmed}),
                );
            }
            _ => bail!(Code::Usage),
        }
        Ok(())
    }
}

pub(super) fn run(
    session: &mut Session<'_>,
    link: Link,
    handle: u16,
    timeout: Duration,
) -> Result<()> {
    let mut peer = Access {
        io: session,
        link,
        handle,
        timeout,
        attributes: Vec::new(),
    };
    if !peer.link.sle {
        peer.discover()?;
    }
    (peer.io.emit)(json!({"kind":"connected","sle":peer.link.sle,"debugger":false}));
    loop {
        if let Some(v) = peer.io.input(Duration::from_millis(5))? {
            if matches!(v["cmd"].as_str(), Some("close" | "quit")) {
                return peer.link.shutdown();
            }
            if let Err(e) = peer.exchange(&v) {
                let code = Code::classify(&e);
                if !matches!(code, Code::Usage | Code::Unsupported) {
                    return Err(e);
                }
                (peer.io.emit)(
                    json!({"kind":"operation_error","message":format!("{e:#}"),"code":code.name(),"seq":v["seq"]}),
                );
            }
        }
        peer.poll(Instant::now() + Duration::from_millis(20))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_attributes_and_reject_backwards_handles() {
        let pdu = [9, 7, 2, 0, 18, 3, 0, 0x19, 0x2a, 5, 0, 2, 6, 0, 0x29, 0x2a];
        let attrs = declarations(&pdu, 1).unwrap();
        assert_eq!(attrs.len(), 2);
        assert_eq!(attrs[0].uuid, "2A19");
        assert_eq!(attrs[1].value, 6);
        assert!(declarations(&pdu, 3).is_err());
        assert!(declarations(&pdu[..15], 1).is_err());
    }
    #[test]
    fn cccd_search_never_crosses_service_or_characteristic() {
        let page = [5, 1, 4, 0, 1, 0x29, 5, 0, 2, 0x29];
        assert_eq!(descriptor_page(&page, 4, 6).unwrap(), Descriptor::Cccd(5));
        assert_eq!(descriptor_page(&page, 4, 4).unwrap(), Descriptor::End);
        assert_eq!(
            descriptor_page(&page[..6], 4, 9).unwrap(),
            Descriptor::Continue(5)
        );
        for kind in [0, 1, 2, 3] {
            let mut guard = page;
            guard[4] = kind;
            guard[5] = 0x28;
            assert_eq!(descriptor_page(&guard, 4, 6).unwrap(), Descriptor::End);
        }
    }
    #[test]
    fn raw_notifications_and_indications_are_distinct() {
        assert_eq!(
            notification(false, &[29, 3, 0, 7]).unwrap(),
            Some((3, &[7][..], true))
        );
        assert_eq!(
            notification(true, &[15, 3, 2, 0, 1, 0, 42]).unwrap(),
            Some((2, &[42][..], false))
        );
        assert!(notification(true, &[15, 3, 2, 0, 2, 0, 42]).is_err());
    }

    /// A minimal in-memory HCI transport exercises the actual ATT data path,
    /// including interleaved notifications and a non-adjacent descriptor.
    #[derive(Default)]
    struct MockGatt(std::collections::VecDeque<Vec<u8>>);
    impl MockGatt {
        fn queue(&mut self, pdu: &[u8]) {
            let mut pkt = vec![2, 7, 0, (pdu.len() + 4) as u8, 0, 4, 0, pdu.len() as u8, 0];
            pkt.extend(pdu);
            self.0.push_back(pkt);
        }
    }
    impl crate::platform::Transport for MockGatt {
        fn switch(&mut self, _: u32) -> Result<()> {
            Ok(())
        }
        fn send(&mut self, ch: u8, _: u8, bytes: &[u8]) -> Result<()> {
            assert_eq!(ch, crate::radio::BLE);
            if bytes[0] == 1 {
                let mut event = vec![4, 14, 4, 1, bytes[1], bytes[2], 0];
                if word(bytes, 1) == 0x2002 {
                    event[2] = 7;
                    event.extend([64, 0, 8]);
                }
                self.0.push_back(event);
            } else {
                assert_eq!(word(bytes, 1), 7);
                self.0.push_back(vec![4, 19, 5, 1, 7, 0, 1, 0]);
                match &bytes[9..] {
                    [8, 1, 0, 255, 255, 3, 40] => self.queue(&[9, 7, 2, 0, 30, 3, 0, 0x19, 0x2a]),
                    [8, 4, 0, 255, 255, 3, 40] => self.queue(&[1, 8, 4, 0, 10]),
                    [10, 3, 0] => {
                        self.queue(&[27, 3, 0, 7]);
                        self.queue(&[11, 99]);
                    }
                    [4, 4, 0, 255, 255] => self.queue(&[5, 1, 4, 0, 1, 0x29, 5, 0, 2, 0x29]),
                    [18, 5, 0, 1, 0] | [18, 3, 0, 0xfe] => self.queue(&[19]),
                    [82, 3, 0, 0xff] => {}
                    other => panic!("unexpected raw request {other:?}"),
                }
            }
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<(u8, Vec<u8>)>> {
            Ok(self.0.pop_front().map(|p| (crate::radio::BLE, p)))
        }
    }
    #[test]
    fn gatt_discovery_read_subscribe_and_two_write_modes() {
        let link = Link::new(crate::Radio::new(MockGatt::default()), false).unwrap();
        let mut requests = vec![
            json!({"cmd":"read","handle":3}),
            json!({"cmd":"subscribe","handle":3}),
            json!({"cmd":"send","handle":3,"hex":"fe","seq":11}),
            json!({"cmd":"send","handle":3,"hex":"ff","seq":12,"reverse":true}),
            json!({"cmd":"close"}),
        ]
        .into_iter();
        let mut events = vec![];
        let mut io = Session {
            next: &mut |_| requests.next(),
            cancel: &|| false,
            emit: &mut |e| events.push(e),
        };
        run(&mut io, link, 7, Duration::from_secs(2)).unwrap();
        assert_eq!(
            events
                .iter()
                .map(|v| v["kind"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "attribute",
                "connected",
                "received",
                "received",
                "subscribed",
                "written",
                "written"
            ]
        );
        assert_eq!(events[2]["hex"], "07");
        assert_eq!(events[3]["hex"], "63");
        assert_eq!(events[5]["unconfirmed"], false);
        assert_eq!(events[6]["unconfirmed"], true);
    }
}
