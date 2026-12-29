// SPDX-License-Identifier: GPL-2.0-only
//! Safe with zero or many devices. The malformed cases must not start a session.
use serde_json::Value;
use std::process::{Command, Output, Stdio};
fn tool() -> Command {
    Command::new(
        std::env::var_os("WS73E_TEST_EXE").unwrap_or_else(|| env!("CARGO_BIN_EXE_ws73e").into()),
    )
}
fn invoke(args: &[&str]) -> Output {
    tool().args(args).stdin(Stdio::null()).output().unwrap()
}
fn parsed(o: &Output, code: i32) -> Value {
    assert_eq!(
        o.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let v: Value = serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|_| panic!("{:?}", String::from_utf8_lossy(&o.stdout)));
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["ok"], code == 0);
    assert!(v["error"].is_null() == (code == 0));
    v
}
#[test]
fn formats_and_empty_inventory() {
    for args in [
        vec!["--json"],
        vec!["list", "--json"],
        vec!["--json", "list"],
    ] {
        let v = parsed(&invoke(&args), 0);
        assert_eq!(v["command"], "list");
        for (i, d) in v["data"]["devices"].as_array().unwrap().iter().enumerate() {
            assert_eq!(d["index"], i);
            assert!(d["selector"].is_string());
        }
    }
    let v = parsed(&invoke(&["--jsonl", "list"]), 0);
    assert_eq!(v["event"], "summary");
}
#[test]
fn no_hardware_needed() {
    for arg in ["--version", "-V", "version"] {
        let o = invoke(&[arg, "--json"]);
        let v = parsed(&o, 0);
        assert_eq!(v["data"]["version"], env!("CARGO_PKG_VERSION"));
        let kernel = cfg!(all(target_os = "linux", feature = "linux-kernel"));
        assert_eq!(
            v["data"]["transport"],
            if kernel { "ws73e.ko" } else { "nusb" }
        );
    }
    for arg in ["--help", "-h", "help"] {
        let o = invoke(&[arg]);
        assert!(o.status.success());
        assert!(String::from_utf8_lossy(&o.stdout).contains("stress"));
    }
    for cmd in [
        "list", "doctor", "boot", "probe", "info", "pair", "coex", "stress", "scan", "link",
        "chat", "listen", "reset", "watch",
    ] {
        let o = invoke(&[cmd, "--help"]);
        assert!(o.status.success(), "{cmd}");
        assert!(String::from_utf8_lossy(&o.stdout).contains("Usage:"));
    }
    for shell in ["zsh", "powershell", "fish", "bash"] {
        let o = invoke(&["completion", shell]);
        assert!(o.status.success());
        assert!(String::from_utf8_lossy(&o.stdout).contains("ws73e"));
    }
}
#[test]
fn rejects_conflicting_and_legacy_arguments() {
    for bad in [
        "list --jsonl",
        "--jsonl list",
        "--quiet list -v",
        "list --quiet -v",
        "probe 0 --all",
        "scan zigbee 0",
        "scan sle --duration 0",
        "pair 0",
        "pair --central 0",
        "pair 0 1 --peripheral 1 --central 0",
        "pair --protocol wifi",
        "stress 60 0 1",
        "stress 0 1",
        "stress 0 1 --duration 0",
        "stress --window 7 --duration 5",
        "reset",
        "reset 0 --firmware --protocol ble",
        "watch",
        "chat ble --peer bad",
        "boot 0 --no-boot",
        "probe --timeout 0",
        "link 0",
    ] {
        let args: Vec<_> = std::iter::once("--json")
            .chain(bad.split_ascii_whitespace())
            .collect();
        let o = invoke(&args);
        assert_eq!(parsed(&o, 2)["error"]["code"], "INVALID_ARGUMENT", "{bad}");
    }
}
#[test]
fn invalid_selectors_and_legacy_aliases() {
    for (alias, cmd) in [
        ("ble", "pair"),
        ("sle", "pair"),
        ("scan-ble", "scan"),
        ("scan-sle", "scan"),
    ] {
        let mut args = vec![alias, "serial:__ws73e_unassigned_test__"];
        if cmd == "pair" {
            args.push("0");
        }
        args.push("--json");
        let o = invoke(&args);
        let v = parsed(&o, 3);
        assert_eq!(v["command"], cmd);
        assert_eq!(v["error"]["code"], "DEVICE_NOT_FOUND");
        assert!(String::from_utf8_lossy(&o.stderr).contains("Deprecated"));
    }
    assert_eq!(
        parsed(&invoke(&["info", "serial:", "--json"]), 2)["error"]["code"],
        "INVALID_ARGUMENT"
    );
}

#[test]
fn bridge_negotiates_capabilities_without_opening_a_device() {
    use std::io::Write;
    let mut proc = tool()
        .args(["bridge", "--no-boot"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = proc.stdin.take().unwrap();
    writeln!(input, "{}", serde_json::json!({"cmd":"hello"})).unwrap();
    writeln!(input, "{}", serde_json::json!({"cmd":"quit"})).unwrap();
    drop(input);
    let output = proc.wait_with_output().unwrap();
    assert!(output.status.success());
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["kind"], "hello");
    assert_eq!(
        v["transport"],
        parsed(&invoke(&["version", "--json"]), 0)["data"]["transport"]
    );
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    for cap in [
        "list",
        "probe",
        "coex",
        "connect",
        "send",
        "read",
        "subscribe",
    ] {
        assert!(
            v["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s == cap)
        );
    }
}
