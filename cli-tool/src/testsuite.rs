// SPDX-License-Identifier: GPL-2.0-only
//! Two real radios, each with simultaneous independent SLE and BLE links.
use crate::{
    error::Code,
    link::{Link, random},
    radio::Radio,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

pub struct StressOptions {
    pub ble_first: bool,
    pub timeout: Duration,
    pub duration: Duration,
    pub interval: Duration,
    pub window: usize,
}

/// Exercise the ATT / SSAP request and response PDUs used by the original
/// Windows pair test, including actual attribute discovery and read/write.
pub fn attributes(
    client: &mut Link,
    central_handle: u16,
    server: &mut Link,
    peripheral_handle: u16,
) -> Result<()> {
    let sle = client.sle;
    let mut command = |to_server: bool, pdu: &[u8]| -> Result<()> {
        let (tx, txh, rx, rxh) = if to_server {
            (
                &mut *client,
                central_handle,
                &mut *server,
                peripheral_handle,
            )
        } else {
            (
                &mut *server,
                peripheral_handle,
                &mut *client,
                central_handle,
            )
        };
        tx.write_pdu(txh, pdu)?;
        let (handle, actual) = rx
            .recv_pdu(Instant::now() + Duration::from_secs(5))?
            .context(Code::Timeout)?;
        if handle != rxh || actual != pdu {
            return Err(anyhow::anyhow!(Code::Validation).context("attribute PDU mismatch"));
        }
        Ok(())
    };
    if sle {
        command(true, &[2, 3, 64, 0, 1, 0])?;
        command(false, &[3, 3, 64, 0, 1, 0])?;
        command(true, &[&[13, 3, 2, 0, 0][..], &random::<16>()?].concat())?;
        command(false, &[14, 3])?;
        command(true, &[8, 3, 2, 0, 0])?;
        command(false, &[&[9, 3][..], &random::<16>()?].concat())?;
    } else {
        command(true, &[0x10, 1, 0, 255, 255, 0, 0x28])?;
        command(
            false,
            &[&[0x11, 20, 1, 0, 3, 0][..], &random::<16>()?].concat(),
        )?;
        command(true, &[8, 1, 0, 3, 0, 3, 0x28])?;
        command(
            false,
            &[&[9, 21, 2, 0, 10, 3, 0][..], &random::<16>()?].concat(),
        )?;
        command(true, &[&[0x12, 3, 0][..], &random::<18>()?].concat())?;
        command(false, &[0x13])?;
        command(true, &[0x0a, 3, 0])?;
        command(false, &[&[0x0b][..], &random::<18>()?].concat())?;
    }
    Ok(())
}

struct Pair {
    central: Link,
    peripheral: Link,
    ch: u16,
    ph: u16,
}
fn check_cancel(cancel: &dyn Fn() -> bool) -> Result<()> {
    if cancel() {
        return Err(Code::Interrupted.into());
    }
    Ok(())
}

impl Pair {
    fn establish(
        mut central: Link,
        mut peripheral: Link,
        timeout: Duration,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Self> {
        check_cancel(cancel)?;
        ensure!(
            central.addr != peripheral.addr,
            "duplicate controller address"
        );
        peripheral.advertise()?;
        let kind = u8::from(!central.sle);
        let (ch, ph) =
            crate::session::connect_links(&mut central, &mut peripheral, kind, timeout, cancel)?;
        Ok(Self {
            central,
            peripheral,
            ch,
            ph,
        })
    }
    fn exchange(&mut self, cancel: &dyn Fn() -> bool) -> Result<()> {
        check_cancel(cancel)?;
        attributes(&mut self.central, self.ch, &mut self.peripheral, self.ph)
    }
    fn close(mut self) -> Result<()> {
        let a = self.central.shutdown();
        let b = self.peripheral.shutdown();
        a.and(b)
    }
}

fn dual(
    a: Radio,
    b: Radio,
    ble_first: bool,
    timeout: Duration,
    cancel: &dyn Fn() -> bool,
) -> Result<(Pair, Pair)> {
    check_cancel(cancel)?;
    let mut first = Pair::establish(
        Link::new(a, !ble_first)?,
        Link::new(b, !ble_first)?,
        timeout,
        cancel,
    )
    .context("first link")?;
    first
        .exchange(cancel)
        .context("first link before coexistence")?;
    let second = Pair::establish(
        first.central.sibling()?,
        first.peripheral.sibling()?,
        timeout,
        cancel,
    )
    .context("second link")?;
    Ok((first, second))
}

/// Keep the first link active while the second starts, transfers, and stops.
pub fn coex(
    a: Radio,
    b: Radio,
    ble_first: bool,
    timeout: Duration,
    cancel: &dyn Fn() -> bool,
) -> Result<Value> {
    let (mut first, mut second) = dual(a, b, ble_first, timeout, cancel)?;
    for round in 1..=3 {
        second
            .exchange(cancel)
            .with_context(|| format!("second link, coexistence round {round}"))?;
        first
            .exchange(cancel)
            .with_context(|| format!("first link, coexistence round {round}"))?;
    }
    second.close()?;
    first
        .exchange(cancel)
        .context("first link after coexistence")?;
    first.close()?;
    Ok(
        json!({"ok":true,"first":if ble_first{"ble"}else{"sle"},"rounds":3,"before":true,"during":true,"after":true}),
    )
}

const VALUE_SIZE: usize = 16;
const DRAIN: Duration = Duration::from_secs(3);
const STALL: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Stream {
    name: &'static str,
    marker: [u8; 12],
    window: usize,
    sent: u32,
    unique: u32,
    highest: u32,
    missing: HashSet<u32>,
    duplicate: u64,
    bad: u64,
    reordered: u64,
    max_gap: Duration,
    last_receive: Duration,
    last_send: Duration,
}

impl Stream {
    fn new(name: &'static str, limit: usize, source: &Link) -> Result<Self> {
        let mut owner = source.io.borrow_mut();
        let c = owner.credits(source.sle)?;
        c.clear_stats()?;
        Ok(Self {
            name,
            marker: random()?,
            window: limit.min(c.capacity),
            ..Self::default()
        })
    }
    fn payload(&self, seq: u32) -> [u8; VALUE_SIZE] {
        let mut b = [0; VALUE_SIZE];
        b[..4].copy_from_slice(&seq.to_le_bytes());
        b[4..].copy_from_slice(&self.marker);
        b
    }
    fn fill(
        &mut self,
        source: &mut Link,
        handle: u16,
        client: bool,
        start: Instant,
        duration: Duration,
    ) -> Result<()> {
        while start.elapsed() < duration {
            // Do not block here, the other protocol and the receiver must progress.
            if source.io.borrow_mut().credits(source.sle)?.pending >= self.window {
                if start.elapsed().saturating_sub(self.last_send) > STALL {
                    return Err(anyhow::anyhow!(Code::Timeout)
                        .context(format!("{} stalled waiting for credits", self.name)));
                }
                break;
            }
            let n = self.sent.checked_add(1).context("sequence overflow")?;
            source.write(handle, client, &self.payload(n))?;
            self.sent = n;
            self.last_send = start.elapsed();
        }
        Ok(())
    }
    fn receive(&mut self, sle: bool, from_client: bool, pdu: &[u8], now: Duration) {
        let Some(bytes) = pdu.last_chunk::<VALUE_SIZE>() else {
            self.bad += 1;
            return;
        };
        let n = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        if n == 0
            || n > self.sent
            || pdu != crate::link::envelope(sle, from_client, &self.payload(n))
        {
            self.bad += 1;
            return;
        }
        if n <= self.highest {
            if !self.missing.remove(&n) {
                self.duplicate += 1;
                return;
            }
            self.reordered += 1;
        } else {
            self.missing.extend(self.highest + 1..n);
            self.highest = n;
        }
        self.max_gap = self.max_gap.max(now.saturating_sub(self.last_receive));
        self.last_receive = now;
        self.unique += 1;
    }
    fn report(&self, link: &Link, elapsed: Duration, final_report: bool) -> Result<Value> {
        let lost = self.sent - self.unique;
        let mut radio = link.io.borrow_mut();
        let acl = radio.credits(link.sle)?;
        // Samples include messages that are still in flight. Loss and pass/fail
        // are definitive only after the drain interval.
        let ok = final_report.then(|| {
            self.unique > 0 && lost == 0 && self.bad == 0 && self.duplicate == 0 && acl.clean()
        });
        Ok(json!({
            "name":self.name,"ok":ok,"sent":self.sent,"unique":self.unique,"lost":final_report.then_some(lost),"unconfirmed":lost,
            "bad":self.bad,"duplicate":self.duplicate,"reordered":self.reordered,
            "max_gap_ms":self.max_gap.as_millis(),"window":self.window,
            "loss_pct":final_report.then(||100.0*f64::from(lost)/f64::from(self.sent.max(1))),
            "kbit_s":f64::from(self.unique)*8.0*VALUE_SIZE as f64/(elapsed.as_secs_f64()*1000.).max(1.),
            "acl":acl.report()
        }))
    }
}

struct Measurement<'a> {
    sle: &'a mut Pair,
    ble: &'a mut Pair,
    flows: [Stream; 4],
    options: StressOptions,
    start: Instant,
}

fn stats(link: &Link) -> Option<Value> {
    link.io
        .borrow()
        .usb_stats()
        .map(|(reads, invalid, peak)| json!({"reads":reads,"invalid":invalid,"peak_pending":peak}))
}

impl Measurement<'_> {
    fn report(&self, stage: &str, interrupted: bool, elapsed: Duration) -> Result<Value> {
        let tx = [
            &self.sle.central,
            &self.sle.peripheral,
            &self.ble.central,
            &self.ble.peripheral,
        ];
        let flows = self
            .flows
            .iter()
            .zip(tx)
            .map(|(f, l)| f.report(l, elapsed, stage == "final"))
            .collect::<Result<Vec<_>>>()?;
        let usb =
            json!({"central":stats(&self.sle.central),"peripheral":stats(&self.sle.peripheral)});
        let ok = !interrupted
            && flows.iter().all(|f| f["ok"] == true)
            && ["central", "peripheral"]
                .iter()
                .all(|side| usb[*side].is_null() || usb[*side]["invalid"] == 0);
        Ok(
            json!({"stage":stage,"ok":(stage=="final").then_some(ok),"interrupted":interrupted,
            "first":if self.options.ble_first{"ble"}else{"sle"},
            "duration_ms":self.options.duration.as_millis(),"elapsed_ms":elapsed.as_millis(),
            "window":self.options.window,"value_size":VALUE_SIZE,"flows":flows,"usb":usb}),
        )
    }

    fn pump(&mut self, central: bool) -> Result<()> {
        let owner = if central {
            &self.sle.central
        } else {
            &self.sle.peripheral
        };
        // Both channels come from a single device. A short bounded wait prevents
        // an idle endpoint delaying the other device or starving its credits.
        let event = owner
            .io
            .borrow_mut()
            .next_packet(Duration::from_millis(1))?;
        let Some((ch, frame)) = event else {
            return Ok(());
        };
        let sle = ch == crate::radio::SLE;
        if !sle && ch != crate::radio::BLE {
            return Ok(());
        }
        let pair = if sle { &self.sle } else { &self.ble };
        let incoming = (if sle { 0 } else { 2 }) + usize::from(central);
        let stream = &mut self.flows[incoming];
        match crate::link::acl_data(sle, &frame)? {
            Some((h, pdu)) if h == if central { pair.ch } else { pair.ph } => {
                stream.receive(sle, !central, pdu, self.start.elapsed());
            }
            Some(_) => stream.bad += 1,
            None => {}
        }
        Ok(())
    }
    fn fill(&mut self) -> Result<()> {
        for (i, pair) in [&mut self.sle, &mut self.ble].into_iter().enumerate() {
            self.flows[2 * i].fill(
                &mut pair.central,
                pair.ch,
                true,
                self.start,
                self.options.duration,
            )?;
            self.flows[2 * i + 1].fill(
                &mut pair.peripheral,
                pair.ph,
                false,
                self.start,
                self.options.duration,
            )?;
        }
        Ok(())
    }
    fn run(&mut self, cancel: &dyn Fn() -> bool, emit: &mut dyn FnMut(Value)) -> Result<Value> {
        let mut next = self.options.interval;
        let (elapsed, interrupted) = loop {
            let now = self.start.elapsed();
            if cancel() {
                break (now, true);
            }
            if now >= self.options.duration {
                break (self.options.duration, false);
            }
            if now >= next {
                emit(self.report("sample", false, now)?);
                next = now + self.options.interval;
            }
            self.fill()?;
            self.pump(true)?;
            self.pump(false)?;
        };
        let drain = Instant::now();
        while drain.elapsed() < DRAIN {
            self.pump(true)?;
            self.pump(false)?;
        }
        self.report("final", interrupted || cancel(), elapsed)
    }
}

fn settle(pair: &Pair) -> Result<()> {
    for link in [&pair.central, &pair.peripheral] {
        let until = Instant::now() + DRAIN;
        let mut radio = link.io.borrow_mut();
        while radio.credits(link.sle)?.pending > 0 {
            let time = until
                .checked_duration_since(Instant::now())
                .context(Code::Timeout)
                .context("pre-test credit drain")?;
            if let Some((ch, b)) = radio.next_packet(time)? {
                ensure!(
                    crate::link::acl_data(ch == crate::radio::SLE, &b)?.is_none(),
                    "unexpected data before measurement"
                );
            }
        }
    }
    Ok(())
}

/// Four bidirectional streams, scheduled in a single bounded loop. Delivery is
/// counted at the receiving radio, separately from local ACL completions.
pub fn stress(
    a: Radio,
    b: Radio,
    opts: StressOptions,
    cancel: &dyn Fn() -> bool,
    emit: &mut dyn FnMut(Value),
) -> Result<Value> {
    ensure!(
        (1..=6).contains(&opts.window) && !opts.duration.is_zero() && !opts.interval.is_zero(),
        "invalid stress options"
    );
    let (mut first, mut second) = dual(a, b, opts.ble_first, opts.timeout, cancel)?;
    second.exchange(cancel)?;
    settle(&first)?;
    settle(&second)?;
    let (sle, ble) = if opts.ble_first {
        (&mut second, &mut first)
    } else {
        (&mut first, &mut second)
    };
    let flows = [
        Stream::new("SLE_C2S", opts.window, &sle.central)?,
        Stream::new("SLE_S2C", opts.window, &sle.peripheral)?,
        Stream::new("BLE_C2S", opts.window, &ble.central)?,
        Stream::new("BLE_S2C", opts.window, &ble.peripheral)?,
    ];
    let mut test = Measurement {
        sle,
        ble,
        flows,
        options: opts,
        start: Instant::now(),
    };
    let report = match test.run(cancel, emit) {
        Ok(report) => report,
        Err(e) => {
            if let Ok(mut result) = test.report(
                "final",
                cancel(),
                test.start.elapsed().min(test.options.duration),
            ) {
                result["ok"] = json!(false);
                result["error"] = json!(format!("{e:#}"));
                emit(result);
            }
            return Err(e);
        }
    };
    let clean_up = || -> Result<()> {
        second.close()?;
        if !cancel() {
            first.exchange(cancel).context("first link after stress")?;
        }
        first.close()
    };
    if let Err(e) = clean_up() {
        let mut partial = report;
        partial["ok"] = json!(false);
        partial["error"] = json!(format!("{e:#}"));
        emit(partial);
        return Err(e);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::envelope;
    use crate::platform::Transport;
    use crate::radio::{SLE, word};
    use std::{cell::RefCell, collections::VecDeque, rc::Rc};

    #[test]
    fn only_unique_valid_values_count_for_delivery() {
        let mut flow = Stream {
            sent: 4,
            ..Default::default()
        };
        for (index, seq) in [1, 3, 2, 3, 0, 5].into_iter().enumerate() {
            flow.receive(
                false,
                true,
                &envelope(false, true, &flow.payload(seq)),
                Duration::from_millis(index as u64 + 1),
            );
        }
        flow.receive(
            false,
            true,
            &envelope(false, false, &flow.payload(4)),
            Duration::ZERO,
        );
        assert_eq!(flow.unique, 3);
        assert_eq!(flow.duplicate, 1);
        assert_eq!(flow.bad, 3);
        assert_eq!(flow.reordered, 1);
        assert!(flow.missing.is_empty());
    }

    #[derive(Default)]
    struct Side {
        frames: VecDeque<(u8, Vec<u8>)>,
        ble_address: [u8; 6],
        open: [bool; 2],
        switches: Vec<u32>,
    }
    type Cable = Rc<RefCell<[Side; 2]>>;
    struct TestRadio(Cable, usize);
    fn pair() -> (Radio, Radio, Cable) {
        let cable = Cable::default();
        (
            Radio::new(TestRadio(cable.clone(), 0)),
            Radio::new(TestRadio(cable.clone(), 1)),
            cable,
        )
    }
    impl Transport for TestRadio {
        fn switch(&mut self, action: u32) -> Result<()> {
            let side = &mut self.0.borrow_mut()[self.1];
            let index = (action / 2) as usize;
            assert_eq!(side.open[index], action % 2 == 1);
            side.open[index] = action.is_multiple_of(2);
            side.switches.push(action);
            Ok(())
        }
        fn send(&mut self, channel: u8, _kind: u8, b: &[u8]) -> Result<()> {
            let mut c = self.0.borrow_mut();
            let local = self.1;
            let remote = 1 - local;
            let sle = channel == SLE;
            assert!(c[local].open[usize::from(sle)]);
            if b[0] == if sle { 0xa3 } else { 2 } {
                assert!(c[remote].open[usize::from(sle)]);
                let mut frame = b.to_vec();
                let handle = local as u8 + 1;
                assert_eq!(frame[1], handle);
                frame[1] = remote as u8 + 1;
                c[remote].frames.push_back((channel, frame));
                let completed = if sle {
                    vec![0xa2, 9, 0, 3, 0, handle, 0, 1]
                } else {
                    vec![4, 0x13, 5, 1, handle, 0, 1, 0]
                };
                c[local].frames.push_back((channel, completed));
                return Ok(());
            }
            let opcode = word(b, 1);
            let mut response = if sle {
                vec![0xa2, 2, 0, 4, 0, b[1], b[2], 1, 0]
            } else {
                vec![4, 14, 4, 1, b[1], b[2], 0]
            };
            match opcode {
                0x0402 | 0x2002 => response.extend([27, 0, 2]),
                0x0406 => response.extend([local as u8 + 1; 6]),
                0x2005 => c[local].ble_address.copy_from_slice(&b[4..10]),
                _ => {}
            }
            if sle {
                response[3] = (response.len() - 5) as u8;
            } else {
                response[2] = (response.len() - 3) as u8;
            }
            c[local].frames.push_back((channel, response));
            if matches!(opcode, 0x1401 | 0x200d) {
                for i in 0..=1 {
                    let mut event = if sle {
                        vec![0xa2, 1, 0x14, 11, 0, 0, i as u8 + 1, 0, 0, 0]
                    } else {
                        vec![4, 0x3e, 12, 1, 0, i as u8 + 1, 0, i as u8, 1]
                    };
                    event.extend(if sle {
                        [2 - i as u8; 6]
                    } else {
                        c[1 - i].ble_address
                    });
                    c[i].frames.push_back((channel, event));
                }
            }
            Ok(())
        }
        fn read(&mut self, timeout: Duration) -> Result<Option<(u8, Vec<u8>)>> {
            let pkt = self.0.borrow_mut()[self.1].frames.pop_front();
            if pkt.is_none() {
                std::thread::sleep(timeout.min(Duration::from_millis(1)));
            }
            Ok(pkt)
        }
    }
    #[test]
    fn two_overlapping_sessions_and_reverse_close() {
        for first in [true, false] {
            let (a, b, cable) = pair();
            let summary = coex(a, b, first, Duration::from_secs(1), &|| false).unwrap();
            assert_eq!(summary["rounds"], 3);
            for side in cable.borrow().iter() {
                assert_eq!(side.open, [false, false]);
                assert_eq!(
                    side.switches,
                    if first { [0, 2, 3, 1] } else { [2, 0, 1, 3] }
                );
            }
        }
    }

    #[test]
    fn four_flows_are_measured_separately() {
        let (a, b, cable) = pair();
        let options = StressOptions {
            ble_first: false,
            timeout: Duration::from_secs(1),
            duration: Duration::from_millis(55),
            interval: Duration::from_millis(10),
            window: 6,
        };
        let mut samples = vec![];
        let result = stress(a, b, options, &|| false, &mut |v| samples.push(v)).unwrap();
        assert!(samples.iter().all(|s| s["stage"] == "sample"));
        assert_eq!(result["ok"], true, "{result}");
        let flows = result["flows"].as_array().unwrap();
        assert_eq!(flows.len(), 4);
        for f in flows {
            assert_eq!(f["window"], 2);
            assert_eq!(f["sent"], f["unique"]);
            assert_eq!(f["sent"], f["acl"]["completed"]);
            assert_eq!(f["acl"]["pending"], 0);
            assert_eq!(f["lost"], 0);
        }
        assert!(cable.borrow().iter().all(|s| s.open == [false, false]));
    }
}
