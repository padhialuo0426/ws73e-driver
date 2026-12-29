// SPDX-License-Identifier: GPL-2.0-only
//! Per-controller ACL capacity. Only local completion events release credits.
use crate::{
    error::Code,
    radio::{BLE, SLE, word},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Debug)]
pub(crate) struct Credits {
    pub capacity: usize,
    pub max_payload: usize,
    pub pending: usize,
    by_handle: HashMap<u16, usize>,
    submitted: u64,
    completed: u64,
    peak: usize,
    overflow: u64,
    unexpected: u64,
}

impl Credits {
    pub fn new(reply: &[u8]) -> Result<Self> {
        ensure!(
            reply.len() >= 3 && reply[2] != 0 && word(reply, 0) != 0,
            "invalid controller buffer size"
        );
        Ok(Self {
            capacity: reply[2] as usize,
            max_payload: word(reply, 0) as usize,
            pending: 0,
            by_handle: HashMap::new(),
            submitted: 0,
            completed: 0,
            peak: 0,
            overflow: 0,
            unexpected: 0,
        })
    }
    pub fn submitted(&mut self, handle: u16) {
        *self.by_handle.entry(handle).or_default() += 1;
        self.submitted += 1;
        self.pending += 1;
        self.peak = self.peak.max(self.pending);
    }
    fn complete(&mut self, handle: u16, count: usize) {
        let used = self.by_handle.remove(&handle).unwrap_or_default();
        let released = used.min(count);
        if used > released {
            self.by_handle.insert(handle, used - released);
        }
        self.completed += released as u64;
        self.pending -= released;
        self.unexpected += (count - released) as u64;
    }
    /// Called exactly once, when dequeuing the transport, before Radio::wait
    /// dispatches either protocol. Never return credit for the other protocol.
    pub fn event(&mut self, ch: u8, p: &[u8]) -> Result<bool> {
        match (ch, p) {
            (SLE, [0xa2, 9, 0, ..]) => {
                ensure!(p.len() == 8 && word(p, 3) == 3, "invalid DLI completion");
                self.complete(word(p, 5), p[7] as usize);
            }
            (BLE, [4, 0x13, ..]) => {
                ensure!(
                    p.len() >= 4
                        && p.len() == 4 + 4 * usize::from(p[3])
                        && usize::from(p[2]) + 3 == p.len(),
                    "invalid HCI completion"
                );
                for row in p[4..].as_chunks::<4>().0 {
                    self.complete(word(row, 0), word(row, 2) as usize);
                }
            }
            (SLE, [0xa2, 0x0b, 0, ..]) | (BLE, [4, 0x1a, ..]) => self.overflow += 1,
            _ => return Ok(false),
        }
        Ok(true)
    }
    pub fn clean(&self) -> bool {
        self.submitted == self.completed
            && self.pending == 0
            && self.overflow == 0
            && self.unexpected == 0
    }
    pub fn clear_stats(&mut self) -> Result<()> {
        if !self.clean() {
            return Err(anyhow::anyhow!(Code::Validation)
                .context("outstanding ACL credits before measurement"));
        }
        self.peak = 0;
        self.submitted = 0;
        self.completed = 0;
        Ok(())
    }
    pub fn report(&self) -> Value {
        json!({"capacity":self.capacity,"max_payload":self.max_payload,"submitted":self.submitted,"completed":self.completed,
            "pending":self.pending,"peak":self.peak,"overflow":self.overflow,"unexpected":self.unexpected})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credits_do_not_leak_between_handles() {
        let mut c = Credits::new(&[32, 0, 3]).unwrap();
        c.submitted(1);
        c.submitted(2);
        c.submitted(2);
        assert!(!c.event(BLE, &[0xa2, 9, 0, 3, 0, 2, 0, 1]).unwrap());
        assert!(
            c.event(BLE, &[4, 0x13, 9, 2, 1, 0, 1, 0, 2, 0, 1, 0])
                .unwrap()
        );
        assert_eq!(c.pending, 1);
        c.event(BLE, &[4, 0x13, 5, 1, 1, 0, 9, 0]).unwrap();
        assert_eq!(c.pending, 1);
        assert_eq!(c.unexpected, 9);
        c.event(BLE, &[4, 0x13, 5, 1, 2, 0, 1, 0]).unwrap();
        assert_eq!(c.pending, 0);
        assert!(!c.clean());
    }
    #[test]
    fn malformed_event_does_not_release_credit() {
        assert!(Credits::new(&[0, 0, 1]).is_err());
        let mut c = Credits::new(&[27, 0, 1]).unwrap();
        c.submitted(7);
        assert!(c.event(SLE, &[0xa2, 9, 0, 2, 0, 7, 0, 1]).is_err());
        assert_eq!(c.pending, 1);
        c.event(SLE, &[0xa2, 9, 0, 3, 0, 7, 0, 1]).unwrap();
        assert!(c.clean());
        c.clear_stats().unwrap();
        c.event(SLE, &[0xa2, 0xb, 0, 0, 0]).unwrap();
        assert!(!c.clean());
    }
}
