// SPDX-License-Identifier: GPL-2.0-only
use crate::{error::Code, flow::Credits, platform::Transport};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub const BLE: u8 = 7;
pub const SLE: u8 = 8;
const RESPONSE: Duration = Duration::from_millis(2500);
const CONTROL: u8 = 0xa0;
pub struct Radio {
    transport: Box<dyn Transport>,
    credits: [Option<Credits>; 2],
    pending: VecDeque<(u8, Vec<u8>)>,
}
pub fn word(data: &[u8], pos: usize) -> u16 {
    u16::from_le_bytes([data[pos], data[pos + 1]])
}
impl Radio {
    pub fn new(transport: impl Transport + 'static) -> Self {
        Self {
            transport: Box::new(transport),
            credits: [None, None],
            pending: VecDeque::new(),
        }
    }
    pub(crate) fn send(&mut self, ch: u8, kind: u8, data: &[u8]) -> Result<()> {
        self.transport.send(ch, kind, data)
    }
    pub(crate) fn switch(&mut self, action: u32) -> Result<()> {
        let result = self.transport.switch(action);
        if action == 1 || action == 3 {
            let ch = if action == 1 { BLE } else { SLE };
            self.pending.retain(|(q, _)| *q != ch);
            self.credits[usize::from(action == 3)] = None;
        }
        result
    }
    /// Enable the selected controller just long enough to send its reset command.
    pub fn reset(&mut self, sle: bool) -> Result<()> {
        self.session(if sle { 2 } else { 0 }, |r| {
            if sle {
                r.dli(0x0408, &[])?;
            } else {
                r.hci(0x0c03, &[])?;
            }
            Ok(())
        })
    }
    pub(crate) fn credits(&mut self, sle: bool) -> Result<&mut Credits> {
        let i = usize::from(sle);
        if self.credits[i].is_none() {
            let reply = if sle {
                self.dli(0x0402, &[])?
            } else {
                self.hci(0x2002, &[])?
            };
            self.credits[i] = Some(Credits::new(&reply)?);
        }
        Ok(self.credits[i].as_mut().expect("initialized above"))
    }
    pub(crate) fn usb_stats(&self) -> Option<(u64, u64, usize)> {
        self.transport.usb_stats()
    }
    /// Account completions at the transport boundary exactly once. Events already
    /// in pending have already passed this step, even when another radio waited.
    fn receive(&mut self, timeout: Duration) -> Result<Option<(u8, Vec<u8>)>> {
        let packet = self.transport.read(timeout)?;
        if let Some((ch, data)) = &packet
            && matches!(*ch, BLE | SLE)
            && let Some(c) = &mut self.credits[usize::from(*ch == SLE)]
            && c.event(*ch, data)?
        {
            return Ok(None);
        }
        Ok(packet)
    }
    pub(crate) fn next_packet(&mut self, timeout: Duration) -> Result<Option<(u8, Vec<u8>)>> {
        if let Some(p) = self.pending.pop_front() {
            return Ok(Some(p));
        }
        self.receive(timeout)
    }
    fn queue(&mut self, ch: u8, data: Vec<u8>) -> Result<()> {
        if matches!(ch, BLE | SLE) {
            ensure!(self.pending.len() < 512, "controller queue full");
            self.pending.push_back((ch, data));
        }
        Ok(())
    }
    pub(crate) fn send_acl(&mut self, sle: bool, handle: u16, frame: &[u8]) -> Result<()> {
        ensure!(
            frame.len() >= 5 && frame.len() - 5 <= self.credits(sle)?.max_payload,
            "controller ACL payload exceeds capacity"
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let c = self.credits(sle)?;
            if c.pending < c.capacity {
                break;
            }
            let left = deadline
                .checked_duration_since(Instant::now())
                .context(Code::Timeout)
                .context("ACL credit timeout")?;
            if let Some((ch, data)) = self.receive(left)? {
                self.queue(ch, data)?;
            }
        }
        self.send(
            if sle { SLE } else { BLE },
            if sle { CONTROL } else { 0 },
            frame,
        )?;
        self.credits(sle)?.submitted(handle);
        Ok(())
    }
    pub(crate) fn wait(
        &mut self,
        ch: u8,
        until: Instant,
        accept: impl Fn(&[u8]) -> bool,
    ) -> Result<Option<Vec<u8>>> {
        if let Some(pos) = self.pending.iter().position(|(q, b)| *q == ch && accept(b)) {
            return Ok(self.pending.remove(pos).map(|(_, b)| b));
        }
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            let Some((q, frame)) = self.receive(left)? else {
                if Instant::now() < until {
                    continue;
                }
                break;
            };
            if q == ch && accept(&frame) {
                return Ok(Some(frame));
            }
            self.queue(q, frame)?;
        }
        Ok(None)
    }
    fn session<T>(&mut self, open: u32, run: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.switch(open)?;
        let result = run(self);
        let closed = self.switch(open + 1);
        let output = result?;
        closed.context("radio shutdown")?;
        Ok(output)
    }
    pub fn dli(&mut self, opcode: u16, args: &[u8]) -> Result<Vec<u8>> {
        self.dli_request(opcode, args, false)
    }
    pub fn dli_request(&mut self, opcode: u16, args: &[u8], asynchronous: bool) -> Result<Vec<u8>> {
        let mut data = vec![0xa1];
        data.extend(opcode.to_le_bytes());
        data.extend(u16::try_from(args.len())?.to_le_bytes());
        data.extend(args);
        self.send(SLE, CONTROL, &data)?;
        let deadline = Instant::now() + RESPONSE;
        for _ in 0..2 {
            let b = self
                .wait(SLE, deadline, |b| {
                    b.len() >= 9
                        && b[0] == 0xa2
                        && word(b, 3) as usize == b.len() - 5
                        && matches!(word(b, 1), 1 | 2)
                        && word(b, 5) == opcode
                })?
                .context(Code::Timeout)
                .with_context(|| format!("SLE DLI {opcode:#06x} timeout"))?;
            ensure!(b[8] == 0, "SLE DLI {opcode:#06x} status {}", b[8]);
            if asynchronous || word(&b, 1) == 2 {
                return Ok(b[9..].to_vec());
            }
        }
        bail!("missing SLE command completion")
    }
    pub fn hci(&mut self, opcode: u16, args: &[u8]) -> Result<Vec<u8>> {
        let mut data = vec![1];
        data.extend(opcode.to_le_bytes());
        data.push(u8::try_from(args.len())?);
        data.extend(args);
        self.send(BLE, 0, &data)?;
        let b = self
            .wait(BLE, Instant::now() + RESPONSE, |b| {
                b.len() >= 7
                    && b[0] == 4
                    && b[2] as usize == b.len() - 3
                    && ((b[1] == 0x0e && word(b, 4) == opcode)
                        || (b[1] == 0x0f && word(b, 5) == opcode))
            })?
            .context(Code::Timeout)
            .with_context(|| format!("BLE HCI {opcode:#06x} timeout"))?;
        let status = if b[1] == 0x0e { b[6] } else { b[3] };
        ensure!(status == 0, "BLE HCI {opcode:#06x} status {status}");
        Ok(b[7..].to_vec())
    }
    pub fn probe(&mut self, sle: bool) -> Result<[u8; 6]> {
        self.session(if sle { 2 } else { 0 }, |r| {
            let addr = if sle {
                let address = r.dli(0x0406, &[])?;
                r.dli(0x0408, &[])?;
                address
            } else {
                r.hci(0x0c03, &[])?;
                let version = r.hci(0x1001, &[])?;
                let address = r.hci(0x1009, &[])?;
                let features = r.hci(0x1003, &[])?;
                ensure!(
                    version.len() == 8 && features.len() == 8 && features[4] & 0x40 != 0,
                    "invalid HCI identity or LE unsupported"
                );
                address
            };
            addr.try_into()
                .map_err(|_| anyhow::anyhow!("invalid address length"))
        })
    }
}
