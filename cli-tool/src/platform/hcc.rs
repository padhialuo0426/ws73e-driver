// SPDX-License-Identifier: GPL-2.0-only
use super::{Transport, usb::Usb};
use crate::{
    error::Code,
    radio::{BLE, SLE, word},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const PLATFORM: u8 = 9;
const BSLE: u8 = 10;
const RESPONSE: Duration = Duration::from_millis(2500);

const HEADER: usize = 92;
const SLOTS: usize = 24;

pub(super) struct Hcc {
    dev: Usb,
    sequence: u32,
    queue: Option<u8>,
    pending: VecDeque<(u8, Vec<u8>)>,
    reads: u64,
    invalid: u64,
    peak: usize,
}

fn dword(data: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap())
}

fn decode(mut data: &[u8]) -> Result<Vec<(u8, Vec<u8>)>> {
    ensure!(
        data.len() >= HEADER && dword(data, 0) == 2 && dword(data, 4) as usize == data.len(),
        "bad HCC length: {}",
        data.len()
    );
    let (header, slots) = data.split_at(HEADER);
    data = slots;
    let mut frames = Vec::new();
    for i in 0..SLOTS {
        let size = word(header, 12 + i * 2) as usize;
        if size == 0 {
            break;
        }
        ensure!(
            (4..=data.len()).contains(&size),
            "bad HCC slot {i} size {size}"
        );
        let (slot, rest) = data.split_at(size);
        data = rest;
        let n = word(slot, 2) as usize;
        ensure!(n <= size - 4, "bad HCC payload size {n} in slot {i}");
        if matches!(slot[1], BLE | SLE | BSLE) {
            frames.push((slot[1], slot[4..4 + n].to_vec()));
        }
    }
    Ok(frames)
}

fn encode(seq: u32, channel: u8, kind: u8, data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() <= 4096, "payload too large");
    let size = 64 + (data.len() + 4).next_multiple_of(8).max(64);
    let mut frame = vec![0; size];
    frame[4..8].copy_from_slice(&(size as u32).to_le_bytes());
    frame[8..12].copy_from_slice(&seq.to_le_bytes());
    frame[64] = kind;
    frame[65] = channel;
    let len = data.len() + if matches!(channel, BLE | SLE) { 0 } else { 4 };
    frame[66..68].copy_from_slice(&(len as u16).to_le_bytes());
    frame[68..68 + data.len()].copy_from_slice(data);
    Ok(frame)
}

impl Hcc {
    pub fn start(dev: Usb) -> Result<Self> {
        ensure!(dev.runtime(), "runtime required");
        let mut r = Self {
            dev,
            sequence: 0,
            queue: None,
            pending: VecDeque::new(),
            reads: 0,
            invalid: 0,
            peak: 0,
        };
        r.dev.wait_ready()?;
        let mut platform = [0; 28];
        platform[..6].copy_from_slice(&[0, 0, 4, 0, 0x15, 0xa2]);
        r.send(PLATFORM, 0x19, &platform).context("platform init")?;
        let cfg = config();
        r.send(BSLE, 0x50, &cfg).context("BSLE configuration")?;
        if let Err(e) = r.ack(2, 2) {
            if Code::classify(&e) != Code::Timeout {
                return Err(e);
            }
            // Only replay the idempotent configuration after a missing ACK.
            r.queue = None;
            r.send(BSLE, 0x50, &cfg)?;
            r.ack(2, 2).context("no BSLE acknowledgement on retry")?;
        }

        Ok(r)
    }
    fn next_seq(&mut self) -> u32 {
        let n = self.sequence;
        self.sequence = n.wrapping_add(1);
        n
    }
    fn descriptor(&mut self, kind: u8, channel: u8) -> Result<()> {
        let mut msg = [0; 36];
        msg[0] = 3;
        msg[8..12].copy_from_slice(&self.next_seq().to_le_bytes());
        msg[12] = kind;
        msg[16] = channel;
        self.dev.write(&msg)
    }
    fn transmit(&mut self, ch: u8, kind: u8, data: &[u8]) -> Result<()> {
        if self.queue != Some(ch) {
            self.queue = None;
            if let Err(e) = self.descriptor(1, ch) {
                if ch != PLATFORM || Code::classify(&e) != Code::Timeout {
                    return Err(e.context(format!("select HCC queue {ch}")));
                }
                // A single wake-up, only for the initial selector after warm reset.
                self.dev.control(14)?;
                std::thread::sleep(Duration::from_millis(50));
                self.descriptor(1, ch)?;
            }
            self.descriptor(0, 0).context("reset aggregation")?;
            self.queue = Some(ch);
        }
        let frame = encode(self.next_seq(), ch, kind, data)?;
        if let Err(e) = self.dev.write(&frame) {
            self.queue = None;
            return Err(e);
        }
        Ok(())
    }
    fn receive(&mut self, timeout: Duration) -> Result<bool> {
        let Some(frame) = self.dev.read(timeout)? else {
            return Ok(false);
        };
        self.reads += 1;
        let frames = decode(&frame).inspect_err(|_| self.invalid += 1)?;
        self.pending.extend(frames);
        self.peak = self.peak.max(self.pending.len());
        ensure!(self.pending.len() <= 512, "HCC receive queue overflow");
        Ok(true)
    }
    fn wait(
        &mut self,
        ch: u8,
        until: Instant,
        accept: impl Fn(&[u8]) -> bool,
    ) -> Result<Option<Vec<u8>>> {
        loop {
            if let Some(pos) = self.pending.iter().position(|(q, b)| *q == ch && accept(b)) {
                return Ok(self.pending.remove(pos).map(|(_, b)| b));
            }
            let Some(time) = until.checked_duration_since(Instant::now()) else {
                return Ok(None);
            };
            if !self.receive(time)? {
                return Ok(None);
            }
        }
    }
    fn ack(&mut self, tag: u16, action: u32) -> Result<()> {
        self.wait(BSLE, Instant::now() + RESPONSE, |b| {
            b.len() >= 8 && word(b, 0) == tag && dword(b, 4) == action
        })?
        .context(Code::Timeout)
        .with_context(|| format!("timeout waiting for BSLE ACK {tag}/{action}"))?;
        Ok(())
    }
}
impl Transport for Hcc {
    fn usb_stats(&self) -> Option<(u64, u64, usize)> {
        Some((self.reads, self.invalid, self.peak))
    }
    fn send(&mut self, channel: u8, kind: u8, data: &[u8]) -> Result<()> {
        self.transmit(channel, kind, data)
    }
    fn read(&mut self, timeout: Duration) -> Result<Option<(u8, Vec<u8>)>> {
        if self.pending.is_empty() {
            self.receive(timeout)?;
        }
        Ok(self.pending.pop_front())
    }
    fn switch(&mut self, action: u32) -> Result<()> {
        self.queue = None;
        self.dev.control(
            *[25, 26, 29, 30]
                .get(action as usize)
                .context("invalid radio action")?,
        )?;
        self.ack(4, action)?;
        if action == 1 || action == 3 {
            self.pending
                .retain(|(ch, _)| *ch != if action == 1 { BLE } else { SLE });
        }
        Ok(())
    }
}
// WS73E USB E configuration shared with ws73e_usb_e_config in the Linux driver.
fn config() -> [u8; 796] {
    let mut b = [0; 796];
    b[2] = 0x98;
    b[4] = 1;
    b[16..18].copy_from_slice(&300u16.to_le_bytes());
    b[20] = 30;
    b[28] = 7;
    b[32] = 8;
    for i in (36..=68).step_by(4) {
        b[i] = 20;
    }
    b[70] = 10;
    for (i, v) in [50, 32, 70, 64, 74, 0, 1, 0, 10, 0, 6, 75, 6, 76, 14, 77]
        .iter()
        .enumerate()
    {
        b[72 + i * 2] = *v;
    }
    for i in (104..120).step_by(2) {
        b[i] = 0xff;
    }
    b[128] = 0x1f;
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hcc_length_fields_and_alignment() {
        for size in [0, 60, 61, 64, 445, 796, 4096] {
            for channel in [SLE, BLE, PLATFORM, BSLE] {
                let data = vec![0x3a; size];
                let frame = encode(23, channel, 0, &data).unwrap();
                assert_eq!(dword(&frame, 8), 23);
                assert_eq!(dword(&frame, 4) as usize, frame.len());
                assert_eq!(frame.len() % 8, 0);
                assert_eq!(&frame[68..68 + size], &data);
                assert_eq!(
                    word(&frame, 66) as usize,
                    if channel >= 9 { size + 4 } else { size }
                );
            }
        }
        assert!(encode(0, BLE, 0, &[0; 4097]).is_err());
    }
    #[test]
    fn aggregates_and_invalid_slots() {
        let mut b = vec![0; 108];
        b[0] = 2;
        b[4] = 108;
        b[12] = 8;
        b[14] = 8;
        b[93] = SLE;
        b[94] = 2;
        b[96] = 1;
        b[97] = 2;
        b[101] = BLE;
        b[102] = 1;
        b[104] = 3;
        assert_eq!(decode(&b).unwrap(), vec![(SLE, vec![1, 2]), (BLE, vec![3])]);
        for i in 0..108 {
            assert!(decode(&b[..i]).is_err())
        }
        b[14] = 10;
        assert!(decode(&b).is_err());
        b[14] = 8;
        b[102] = 5;
        assert!(decode(&b).is_err());
    }
}
