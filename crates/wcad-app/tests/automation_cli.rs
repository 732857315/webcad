#![cfg(not(target_arch = "wasm32"))]
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

fn output_path() -> std::path::PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "webcad-cli-test-{}-{}.wcad",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}

fn run(args: &[&str], requests: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_webcad-cli"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(requests.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn jsonl_persists_demo_and_reopens_it() {
    let path = output_path();
    let out = run(
        &["--demo", "--output", path.to_str().unwrap()],
        "{\"action\":\"snapshot\"}\n",
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let response: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(response["ok"], true);
    assert_eq!(response["result"]["revision"], 1);
    let loaded = wcad_doc::file::load(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        loaded.electronics,
        wcad_doc::electronics::Electronics::demo()
    );
    let out = run(
        &["--input", path.to_str().unwrap()],
        "{\"action\":\"snapshot\"}\n",
    );
    assert!(out.status.success());
    let response: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(response["result"]["document_generation"], 1);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn failed_request_never_writes_output_or_overwrites_an_existing_file() {
    let path = output_path();
    let out = run(
        &["--output", path.to_str().unwrap()],
        "{\"action\":\"bogus\"}\n",
    );
    assert!(!out.status.success());
    assert!(!path.exists());
    let response: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(response["ok"], false);
    std::fs::write(&path, b"human work").unwrap();
    let out = run(
        &["--output", path.to_str().unwrap()],
        "{\"action\":\"snapshot\"}\n",
    );
    assert!(!out.status.success());
    assert_eq!(std::fs::read(&path).unwrap(), b"human work");
    std::fs::remove_file(path).unwrap();
}
