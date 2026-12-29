// SPDX-License-Identifier: GPL-2.0-only
use crate::error::Code;
use crate::radio::{BLE, Radio, SLE, word};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

// WS73E Debugger v0.1.1 service UUID, in the same over-the-air byte order as Peer.cs.
pub const SERVICE: [u8; 16] = [
    0x55, 0xc9, 0x49, 0x87, 0x38, 0xf4, 0x63, 0x4c, 0x9a, 0x92, 0xc9, 0xde, 0xbb, 0x90, 0x73, 0x01,
];
pub type Address = [u8; 6];
pub fn addr_text(addr: &Address) -> String {
    addr.iter()
        .rev()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}
pub fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02X}")).collect()
}
pub fn unhex(s: &str) -> Result<Vec<u8>> {
    ensure!(
        s.is_ascii() && !s.is_empty() && s.len().is_multiple_of(2) && s.len() <= 131070,
        "invalid hex length"
    );
    (0..s.len())
        .step_by(2)
        .map(|i| Ok(u8::from_str_radix(&s[i..i + 2], 16)?))
        .collect()
}
pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes)?;
    Ok(bytes)
}

#[derive(Debug, Clone)]
pub struct Peer {
    pub addr: Address,
    pub kind: u8,
    pub rssi: i8,
    pub name: String,
    pub debugger: bool,
    pub data: Vec<u8>,
}
impl Peer {
    pub fn json(&self) -> Value {
        json!({"kind":"found","address":addr_text(&self.addr),"addressType":self.kind,"rssi":self.rssi,"name":self.name,"debugger":self.debugger,"hex":hex(&self.data)})
    }
    fn parse(addr: &[u8], kind: u8, rssi: u8, ad: &[u8]) -> Option<Self> {
        let mut p = Self {
            addr: addr.try_into().ok()?,
            kind,
            rssi: rssi as i8,
            name: String::new(),
            debugger: false,
            data: ad.to_vec(),
        };
        let mut rest = ad;
        while let Some((&len, tail)) = rest.split_first() {
            if len == 0 || len as usize > tail.len() {
                break;
            }
            let (field, next) = tail.split_at(len as usize);
            match field[0] {
                8 | 9 => {
                    p.name = String::from_utf8_lossy(&field[1..])
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect()
                }
                7 if field[1..] == SERVICE => p.debugger = true,
                _ => {}
            }
            rest = next;
        }
        Some(p)
    }
}
fn reports(sle: bool, b: &[u8], mut emit: impl FnMut(Peer)) {
    if sle {
        if b.len() < 28
            || b[0] != 0xa2
            || word(b, 1) != 0x180b
            || word(b, 3) as usize != b.len() - 5
        {
            return;
        }
        let d = &b[5..];
        if let Some(data) = d.get(23..23 + d[22] as usize)
            && let Some(p) = Peer::parse(&d[2..8], d[1], d[21], data)
        {
            emit(p);
        }
    } else {
        if b.len() < 5 || b[0] != 4 || b[1] != 0x3e || b[3] != 2 || b[2] as usize != b.len() - 3 {
            return;
        }
        let mut d = &b[5..];
        for _ in 0..b[4] {
            if d.len() < 10 {
                return;
            }
            let end = 9 + usize::from(d[8]);
            if d.len() <= end {
                return;
            }
            if let Some(p) = Peer::parse(&d[2..8], d[1], d[end], &d[9..end]) {
                emit(p);
            }
            d = &d[end + 1..];
        }
    }
}

pub struct Link {
    pub(crate) io: Rc<RefCell<Radio>>,
    open: bool,
    pub sle: bool,
    pub addr: Address,
}
impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}
impl Link {
    pub(crate) fn shutdown(&mut self) -> Result<()> {
        if !self.open {
            return Ok(());
        }
        self.open = false;
        let mut r = self.io.borrow_mut();
        let reset = if self.sle {
            r.dli(0x0408, &[])
        } else {
            r.hci(0x0c03, &[])
        };
        let close = r.switch(if self.sle { 3 } else { 1 });
        reset.context("radio reset on close")?;
        close.context("radio shutdown")
    }
    pub fn new(io: Radio, sle: bool) -> Result<Self> {
        Self::start(Rc::new(RefCell::new(io)), sle)
    }
    /// Both protocols share the same transport and receive queue.
    pub(crate) fn sibling(&self) -> Result<Self> {
        Self::start(Rc::clone(&self.io), !self.sle)
    }
    fn start(io: Rc<RefCell<Radio>>, sle: bool) -> Result<Self> {
        io.borrow_mut().switch(if sle { 2 } else { 0 })?;
        let mut link = Self {
            io,
            sle,
            addr: [0; 6],
            open: true,
        };
        let mut r = link.io.borrow_mut();
        if sle {
            r.dli(0x0408, &[])?;
            link.addr = r
                .dli(0x0406, &[])?
                .try_into()
                .map_err(|_| anyhow::anyhow!("invalid SLE address"))?;
        } else {
            r.hci(0x0c03, &[])?;
            link.addr = random()?;
            link.addr[5] |= 0xc0;
            r.hci(0x2005, &link.addr)?;
            r.hci(0x0c01, &[0x10, 0, 0, 0, 0, 0, 0, 0x20])?;
            r.hci(0x2001, &[3, 0, 0, 0, 0, 0, 0, 0])?;
        }
        drop(r);
        Ok(link)
    }
    fn channel(&self) -> u8 {
        if self.sle { SLE } else { BLE }
    }
    pub fn scan(
        &mut self,
        time: Duration,
        mut emit: impl FnMut(Peer),
        stop: impl Fn() -> bool,
    ) -> Result<()> {
        if self.sle {
            self.io
                .borrow_mut()
                .dli(0x1001, &[0, 0, 1, 1, 100, 0, 100, 0])?;
            self.io.borrow_mut().dli(0x1002, &[1, 0])?;
        } else {
            self.io.borrow_mut().hci(0x200b, &[1, 48, 0, 48, 0, 1, 0])?;
            self.io.borrow_mut().hci(0x200c, &[1, 1])?;
        }
        let deadline = Instant::now() + time;
        while Instant::now() < deadline && !stop() {
            if let Some(b) = self.io.borrow_mut().wait(
                self.channel(),
                deadline.min(Instant::now() + Duration::from_millis(100)),
                |_| true,
            )? {
                reports(self.sle, &b, &mut emit);
            }
        }
        if self.sle {
            self.io.borrow_mut().dli(0x1002, &[0, 0])?;
        } else {
            self.io.borrow_mut().hci(0x200c, &[0, 0])?;
        }
        Ok(())
    }
    pub fn advertise(&mut self) -> Result<String> {
        let name = format!("WS73E-{}", hex(&random::<2>()?));
        let mut ad = vec![name.len() as u8 + 1, 9];
        ad.extend(name.as_bytes());
        ad.extend([17, 7]);
        ad.extend(SERVICE);
        if self.sle {
            let mut settings = [0; 49];
            settings[..10].copy_from_slice(&[1, 3, 0, 211, 0, 0, 211, 0, 0, 7]);
            settings[12..18].copy_from_slice(&self.addr);
            settings[25] = 0x7f;
            settings[34] = 1;
            settings[37..45].copy_from_slice(&[100, 0, 100, 0, 0, 0, 244, 1]);
            self.io.borrow_mut().dli(0x0c02, &settings)?;
            let mut d = vec![1, 3, ad.len() as u8];
            d.extend(ad);
            self.io.borrow_mut().dli(0x0c03, &d)?;
            self.io.borrow_mut().dli(0x0c05, &[1, 1, 0, 0, 0])?;
        } else {
            self.io
                .borrow_mut()
                .hci(0x2006, &[48, 0, 64, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 7, 0])?;
            let mut d = [0; 32];
            d[0] = ad.len() as u8;
            d[1..1 + ad.len()].copy_from_slice(&ad);
            self.io.borrow_mut().hci(0x2008, &d)?;
            self.io.borrow_mut().hci(0x200a, &[1])?;
        }
        Ok(name)
    }
    pub fn connect(&mut self, peer: Address, kind: u8) -> Result<()> {
        ensure!(kind <= 1, "invalid address type");
        if self.sle {
            let mut p = [0; 27];
            p[2] = kind;
            p[3..9].copy_from_slice(&peer);
            p[9..23].copy_from_slice(&[1, 1, 32, 0, 32, 0, 100, 0, 100, 0, 0, 0, 252, 1]);
            self.io.borrow_mut().dli_request(0x1401, &p, true)?;
        } else {
            let mut p = [0; 25];
            p[..6].copy_from_slice(&[96, 0, 48, 0, 0, kind]);
            p[6..12].copy_from_slice(&peer);
            p[12..21].copy_from_slice(&[1, 24, 0, 40, 0, 0, 0, 200, 0]);
            self.io.borrow_mut().hci(0x200d, &p)?;
        }
        Ok(())
    }
    pub fn connected(
        &mut self,
        server: bool,
        timeout: Duration,
        mut stop: impl FnMut() -> bool,
    ) -> Result<(u16, Address)> {
        let deadline = Instant::now() + timeout;
        let sle = self.sle;
        while Instant::now() < deadline {
            if stop() {
                bail!(Code::Interrupted);
            }
            let b = self.io.borrow_mut().wait(
                self.channel(),
                deadline.min(Instant::now() + Duration::from_millis(150)),
                |b| {
                    if sle {
                        b.len() >= 6 && b[0] == 0xa2 && word(b, 1) == 0x1401
                    } else {
                        b.len() >= 5 && b[0] == 4 && b[1] == 0x3e && b[3] == 1
                    }
                },
            )?;
            if let Some(b) = b {
                let (status, h, a) = if sle { (b[5], 6, 10) } else { (b[4], 5, 9) };
                ensure!(
                    status == 0 && b.len() >= a + 6,
                    "connection failed, status {status}"
                );
                ensure!(sle || b[7] == u8::from(server), "unexpected BLE role");
                let handle = word(&b, h);
                ensure!(handle < 4096, "invalid handle");
                return Ok((handle, b[a..a + 6].try_into()?));
            }
        }
        Err(anyhow::anyhow!(Code::Timeout).context("connection timed out"))
    }
    pub fn write(&mut self, handle: u16, client: bool, data: &[u8]) -> Result<()> {
        ensure!(data.len() <= 16, "Debugger fragment too long");
        self.write_pdu(handle, &envelope(self.sle, client, data))
    }
    pub fn write_pdu(&mut self, handle: u16, pdu: &[u8]) -> Result<()> {
        ensure!(
            handle < 4096 && pdu.len() <= 4087,
            "invalid ACL handle or length"
        );
        let mut b = Vec::with_capacity(9 + pdu.len());
        b.push(if self.sle { 0xa3 } else { 2 });
        b.extend(handle.to_le_bytes());
        b.extend(((pdu.len() + 4) as u16).to_le_bytes());
        b.extend([if self.sle { 10 } else { 4 }, 0]);
        b.extend((pdu.len() as u16).to_le_bytes());
        b.extend(pdu);
        self.io.borrow_mut().send_acl(self.sle, handle, &b)
    }
    pub fn recv_pdu(&mut self, until: Instant) -> Result<Option<(u16, Vec<u8>)>> {
        while Instant::now() < until {
            let Some(frame) = self.io.borrow_mut().wait(self.channel(), until, |_| true)? else {
                return Ok(None);
            };
            if let Some((h, data)) = acl_data(self.sle, &frame)? {
                return Ok(Some((h, data.to_vec())));
            }
        }
        Ok(None)
    }
    pub fn recv(&mut self, until: Instant, client: bool) -> Result<Option<(u16, Vec<u8>)>> {
        let Some((h, pdu)) = self.recv_pdu(until)? else {
            return Ok(None);
        };
        let header = if self.sle {
            if client { 6 } else { 5 }
        } else {
            3
        };
        let data = pdu.get(header..).context("short radio message")?;
        ensure!(
            data.len() <= 16 && pdu == envelope(self.sle, !client, data),
            "unexpected peer frame"
        );
        Ok(Some((h, data.to_vec())))
    }
    pub fn expect(&mut self, handle: u16, client: bool) -> Result<Vec<u8>> {
        self.expect_with_cancel(handle, client, &|| false)
    }
    pub fn expect_with_cancel(
        &mut self,
        handle: u16,
        client: bool,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>> {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if cancel() {
                bail!(Code::Interrupted);
            }
            let poll = until.min(Instant::now() + Duration::from_millis(100));
            if let Some((h, data)) = self.recv(poll, client)? {
                ensure!(
                    handle == h,
                    anyhow::anyhow!(Code::Validation).context("wrong connection handle")
                );
                return Ok(data);
            }
        }
        Err(anyhow::anyhow!(Code::Timeout).context("wireless response timeout"))
    }
}

pub(crate) fn acl_data(sle: bool, b: &[u8]) -> Result<Option<(u16, &[u8])>> {
    let disc = if sle {
        b.starts_with(&[0xa2, 3, 0x14])
    } else {
        b.starts_with(&[4, 5])
    };
    if disc {
        return Err(anyhow::anyhow!(Code::Disconnected).context("无线连接已断开"));
    }
    if b.first() != Some(&if sle { 0xa3 } else { 2 }) {
        return Ok(None);
    }
    ensure!(
        b.len() >= 9 && word(b, 3) as usize == b.len() - 5 && word(b, 7) as usize == b.len() - 9,
        "invalid ACL length"
    );
    if word(b, 5) != if sle { 10 } else { 4 } {
        return Ok(None);
    }
    Ok(Some((word(b, 1) & 4095, &b[9..])))
}
pub(crate) fn envelope(sle: bool, client: bool, data: &[u8]) -> Vec<u8> {
    let mut p = match (sle, client) {
        (true, true) => vec![12, 3, 2, 0, 0],
        (true, false) => vec![15, 3, 2, 0, data.len() as u8, 0],
        (false, true) => vec![0x52, 3, 0],
        (false, false) => vec![0x1b, 3, 0],
    };
    p.extend(data);
    p
}

#[cfg(test)]
mod tests {
    use super::{Peer, SERVICE, hex, reports, unhex};
    #[test]
    fn rejects_truncated_advertising_and_requires_service_id() {
        let mut ad = vec![4, 9, b'M', b'a', b'c'];
        let addr = [1, 2, 3, 4, 5, 6];
        assert!(!Peer::parse(&addr, 0, 0, &ad).unwrap().debugger);
        ad.extend([17, 7]);
        ad.extend(SERVICE);
        let mut b = vec![4, 0x3e, (12 + ad.len()) as u8, 2, 1, 0, 1];
        b.extend(addr);
        b.push(ad.len() as u8);
        b.extend(&ad);
        b.push(210);
        let mut s = vec![0; 28];
        s[0] = 0xa2;
        s[1] = 11;
        s[2] = 24;
        s[3] = (23 + ad.len()) as u8;
        s[7..13].copy_from_slice(&addr);
        s[26] = 210;
        s[27] = ad.len() as u8;
        s.extend(&ad);
        for (sle, data) in [(false, b), (true, s)] {
            for i in 0..data.len() {
                reports(sle, &data[..i], |_| panic!("truncated report"));
            }
            let mut found = vec![];
            reports(sle, &data, |p| found.push(p));
            assert_eq!(found.len(), 1);
            assert!(found[0].debugger);
            assert_eq!(
                (found[0].addr, found[0].name.as_str(), found[0].rssi),
                (addr, "Mac", -46)
            );
        }
    }
    #[test]
    fn binary_and_utf8() {
        for value in ["测试📡\n".as_bytes(), &[0, 0xff, 128, 10]] {
            assert_eq!(unhex(&hex(value)).unwrap(), value);
        }
        for bad in ["", "F", "FFxx", "00中"] {
            assert!(unhex(bad).is_err());
        }
    }
}
