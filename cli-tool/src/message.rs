// SPDX-License-Identifier: GPL-2.0-only
//! Debugger 0.1.1 wire protocol. The two directions have independent state.
//! A data frame is id, total and offset followed by 1..=8 bytes. An ACK has
//! only the header and its offset is the next expected byte.
use crate::{
    error::Code,
    link::{Link, random},
    radio::word,
};
use anyhow::{Context, Result, bail, ensure};
use std::time::{Duration, Instant};

fn header(id: [u8; 4], size: usize, offset: usize) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend((size as u16).to_le_bytes());
    bytes.extend((offset as u16).to_le_bytes());
    bytes
}

pub struct Sender {
    id: [u8; 4],
    data: Vec<u8>,
    offset: usize,
}
impl Sender {
    pub fn new(data: Vec<u8>) -> Result<Self> {
        ensure!((1..=65535).contains(&data.len()), "expected 1..65535 bytes");
        Ok(Self {
            id: random()?,
            data,
            offset: 0,
        })
    }
    pub fn fragment(&self) -> Vec<u8> {
        let mut b = header(self.id, self.data.len(), self.offset);
        b.extend(&self.data[self.offset..self.end()]);
        b
    }
    fn end(&self) -> usize {
        (self.offset + 8).min(self.data.len())
    }
    pub fn ack(&mut self, bytes: &[u8]) -> Result<bool> {
        ensure!(
            self.offset < self.data.len() && bytes == header(self.id, self.data.len(), self.end()),
            "invalid or stale ACK"
        );
        self.offset = self.end();
        Ok(self.offset == self.data.len())
    }
}

#[derive(Default)]
pub struct Receiver {
    message: Option<([u8; 4], usize, Vec<u8>)>,
}
impl Receiver {
    pub fn push(&mut self, frame: &[u8]) -> Result<(Vec<u8>, Option<Vec<u8>>)> {
        ensure!((9..=16).contains(&frame.len()), "invalid fragment length");
        let id = frame[..4].try_into()?;
        let total = word(frame, 4) as usize;
        let offset = word(frame, 6) as usize;
        ensure!(
            offset + frame.len() - 8 <= total,
            "fragment beyond message end"
        );
        if self.message.is_none() && offset == 0 {
            self.message = Some((id, total, Vec::with_capacity(total)));
        }
        let Some((token, len, data)) = self.message.as_mut() else {
            bail!("missing first fragment")
        };
        ensure!(
            id == *token && total == *len && data.len() == offset,
            "out of order fragment"
        );
        data.extend(&frame[8..]);
        let response = header(id, total, data.len());
        let value = if data.len() == total {
            self.message.take().map(|(_, _, bytes)| bytes)
        } else {
            None
        };
        Ok((response, value))
    }
}

/// Local controllers still use actual radio data and ACKs in both directions.
pub fn transfer(
    from: (&mut Link, u16),
    to: (&mut Link, u16),
    client: bool,
    data: &[u8],
    cancel: impl Fn() -> bool,
) -> Result<()> {
    let mut sender = Sender::new(data.to_vec())?;
    let mut receiver = Receiver::default();
    loop {
        ensure!(!cancel(), Code::Interrupted);
        let bytes = sender.fragment();
        from.0.write(from.1, client, &bytes)?;
        let actual = to.0.expect_with_cancel(to.1, !client, &cancel)?;
        ensure!(
            bytes == actual,
            anyhow::anyhow!(Code::Validation).context("radio fragment mismatch")
        );
        let (ack, msg) = receiver.push(&actual).context(Code::Validation)?;
        to.0.write(to.1, !client, &ack)?;
        if sender
            .ack(&from.0.expect_with_cancel(from.1, client, &cancel)?)
            .context(Code::Validation)?
        {
            ensure!(
                msg.as_deref() == Some(data),
                anyhow::anyhow!(Code::Validation).context("reassembly failed")
            );
            return Ok(());
        }
    }
}

pub struct Chat {
    link: Link,
    handle: u16,
    client: bool,
    tx: Option<(Sender, Instant)>,
    rx: Receiver,
    last_receive: Option<Instant>,
}
pub enum Event {
    Delivered,
    Received(Vec<u8>),
}
impl Chat {
    pub fn new(link: Link, handle: u16, client: bool) -> Result<Self> {
        Self::with_cancel(link, handle, client, &|| false)
    }
    pub fn with_cancel(
        mut link: Link,
        handle: u16,
        client: bool,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Self> {
        use crate::link::SERVICE;
        if client {
            link.write(handle, true, &SERVICE)?;
        }
        ensure!(
            link.expect_with_cancel(handle, client, cancel)? == SERVICE,
            anyhow::anyhow!(Code::Validation).context("Debugger handshake failed")
        );
        if !client {
            link.write(handle, false, &SERVICE)?;
        }
        Ok(Self {
            link,
            handle,
            client,
            tx: None,
            rx: Receiver::default(),
            last_receive: None,
        })
    }
    pub fn send(&mut self, data: Vec<u8>) -> Result<()> {
        ensure!(self.tx.is_none(), "message pending");
        let tx = Sender::new(data)?;
        self.link.write(self.handle, self.client, &tx.fragment())?;
        self.tx = Some((tx, Instant::now()));
        Ok(())
    }
    pub fn poll(&mut self) -> Result<Option<Event>> {
        let timeout = Duration::from_secs(5);
        ensure!(
            !self.last_receive.is_some_and(|t| t.elapsed() > timeout),
            anyhow::anyhow!(Code::Timeout).context("receive timeout")
        );
        ensure!(
            !self.tx.as_ref().is_some_and(|(_, t)| t.elapsed() > timeout),
            anyhow::anyhow!(Code::Timeout).context("ACK timeout")
        );
        if let Some((h, b)) = self
            .link
            .recv(Instant::now() + Duration::from_millis(15), self.client)?
        {
            ensure!(h == self.handle, "unexpected peer");
            if b.len() == 8 {
                let Some((tx, last)) = &mut self.tx else {
                    bail!("unexpected ACK")
                };
                if tx.ack(&b).context(Code::Validation)? {
                    self.tx = None;
                    return Ok(Some(Event::Delivered));
                }
                self.link.write(h, self.client, &tx.fragment())?;
                *last = Instant::now();
            } else {
                let (ack, data) = self.rx.push(&b).context(Code::Validation)?;
                self.link.write(h, self.client, &ack)?;
                self.last_receive = data.is_none().then(Instant::now);
                return Ok(data.map(Event::Received));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::{Receiver, Sender};
    #[test]
    fn round_trip() {
        for size in [1, 7, 8, 9, 255, 256, 65535] {
            let src = (0..size).map(|v| v as u8).collect::<Vec<_>>();
            let mut tx = Sender::new(src.clone()).unwrap();
            let mut rx = Receiver::default();
            loop {
                let (ack, value) = rx.push(&tx.fragment()).unwrap();
                if tx.ack(&ack).unwrap() {
                    assert_eq!(value.unwrap(), src);
                    break;
                }
                assert!(value.is_none());
            }
        }
        assert!(Sender::new(vec![]).is_err());
        assert!(Sender::new(vec![0; 65536]).is_err());
    }
    #[test]
    fn reject_reordered_and_stale_frames() {
        let mut tx = Sender::new(vec![0; 20]).unwrap();
        let mut rx = Receiver::default();
        let b = tx.fragment();
        let (ack, _) = rx.push(&b).unwrap();
        assert!(rx.push(&b).is_err());
        assert!(!tx.ack(&ack).unwrap());
        assert!(tx.ack(&ack).is_err());
        assert!(Receiver::default().push(&tx.fragment()).is_err());
    }
}
