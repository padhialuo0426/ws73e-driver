// SPDX-License-Identifier: GPL-2.0-only
//! Read-only inventory and selector resolution on one frozen device snapshot.
use crate::{Device, error::Code, platform};
use anyhow::{Result, anyhow};
use serde_json::{Value, json};

fn resolve(keys: &[(String, String)], selector: &str) -> Result<usize> {
    let invalid =
        || anyhow!(Code::Usage).context("use an index, serial:<full serial>, or port:<port>");
    if !selector.is_empty() && selector.bytes().all(|b| b.is_ascii_digit()) {
        let index: usize = selector.parse().map_err(|_| invalid())?;
        if index < keys.len() {
            return Ok(index);
        }
    } else {
        let (kind, value) = selector.split_once(':').ok_or_else(invalid)?;
        if !matches!(kind, "serial" | "port") || value.trim().is_empty() {
            return Err(invalid());
        }
        let mut matches = keys.iter().enumerate().filter(|(_, (serial, port))| {
            if kind == "serial" {
                serial == value
            } else {
                port == value
            }
        });
        if let Some((index, _)) = matches.next() {
            if matches.next().is_some() {
                return Err(anyhow!(Code::Usage).context(format!(
                    "ambiguous selector {selector:?}; use a unique port"
                )));
            }
            return Ok(index);
        }
    }
    Err(anyhow!(Code::NotFound).context(format!("no device matching {selector:?}; run ws73e list")))
}

fn keys(ds: &[Device]) -> Vec<(String, String)> {
    ds.iter().map(|d| (d.serial(), d.port_id())).collect()
}

pub fn select(ds: &[Device], selector: &str) -> Result<usize> {
    resolve(&keys(ds), selector)
}

fn preferred(keys: &[(String, String)], index: usize) -> String {
    let (serial, port) = &keys[index];
    for (prefix, value) in [("serial", serial), ("port", port)] {
        let key = format!("{prefix}:{value}");
        if resolve(keys, &key).ok() == Some(index) {
            return key;
        }
    }
    index.to_string()
}

pub fn inventory(ds: &[Device]) -> Vec<Value> {
    let keys = keys(ds);
    ds.iter()
        .enumerate()
        .map(|(i, d)| {
            let (serial, port) = &keys[i];
            let revision = d.revision();
            let stage = match revision {
                0x0100 => "ROM",
                0x0318 => "runtime",
                _ => "unknown",
            };
            // REV_0318 is shared by multiple images. Never infer an uploaded
            // firmware digest from the revision or from the bundled file.
            json!({
                "index": i, "selector": preferred(&keys, i), "path": d.path(),
                "serial": (!serial.is_empty()).then_some(serial), "port": port,
                "stage": stage, "revision": format!("{revision:04x}"),
                "firmware_sha256": null, "driver": d.driver(),
                "firmware_source": if platform::KERNEL_DRIVER {"kernel"} else {"embedded"},
                "embedded_sha256": platform::embedded_sha256(),
                "capabilities": {"ble": stage!="unknown", "sle":stage!="unknown",
                    "firmware_reset":d.supports_reset(),
                    "firmware_reset_requires_hotplug":cfg!(windows)},
            })
        })
        .collect()
}

pub(crate) fn check(name: &str, status: &str, message: impl Into<String>) -> Value {
    json!({"name":name,"status":status,"message":message.into()})
}

pub fn doctor(ds: &[Device]) -> Result<Value> {
    let mut checks = Vec::new();
    if ds.is_empty() {
        checks.push(check(
            "enumeration",
            "warn",
            "No WS73E detected; check USB connection and VM ownership.",
        ));
    } else {
        checks.push(check(
            "enumeration",
            "pass",
            format!("{} WS73E device(s)", ds.len()),
        ));
    }
    platform::diagnose(ds, &mut checks);
    Ok(json!({
        "ok":!checks.iter().any(|v|v["status"]=="fail"),
        "platform":std::env::consts::OS,"transport":platform::TRANSPORT,
        "devices":inventory(ds),"checks":checks,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selector_is_exact_and_round_trips() {
        let keys = vec![
            (":0507<29:3".into(), "01120000".into()),
            ("duplicate".into(), "01130000".into()),
            ("duplicate".into(), "01140000".into()),
            (String::new(), "01150000".into()),
        ];
        for i in 0..keys.len() {
            assert_eq!(resolve(&keys, &preferred(&keys, i)).unwrap(), i);
        }
        assert_eq!(preferred(&keys, 0), "serial::0507<29:3");
        assert_eq!(preferred(&keys, 1), "port:01130000");
        assert_eq!(resolve(&keys, "0").unwrap(), 0);
        for s in ["", "-1", "serial:", "port: ", "id:3", "serial:duplicate"] {
            assert_eq!(Code::classify(&resolve(&keys, s).unwrap_err()), Code::Usage);
        }
        for s in ["serial:0507", "serial:Duplicate", "port:0112", "4"] {
            assert_eq!(
                Code::classify(&resolve(&keys, s).unwrap_err()),
                Code::NotFound
            );
        }
    }

    #[test]
    fn no_implicit_fallback_after_unplug() {
        let keys = vec![("new".into(), "2-1".into())];
        assert_eq!(
            Code::classify(&resolve(&keys, "serial:old").unwrap_err()),
            Code::NotFound
        );
        assert_eq!(
            Code::classify(&resolve(&[], "0").unwrap_err()),
            Code::NotFound
        );
    }
}
