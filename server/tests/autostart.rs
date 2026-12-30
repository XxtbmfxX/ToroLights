//! The log written by the server that autostart launches. Autostart itself is not run here: it
//! would change the registry of the machine running the tests.

use std::process::{Command, Stdio};
use std::time::Duration;

use torolights_server::secrets::Store;

fn server(dir: &std::path::Path, listen: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_torolights-server"));
    command
        .args([
            "run",
            "--simulate",
            "--log-file",
            "--listen",
            listen,
            "--data-dir",
        ])
        .arg(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[test]
fn the_log_file_starts_empty_and_holds_no_token() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    std::fs::write(&log, "previous run\n").unwrap();
    let mut child = server(dir.path(), "127.0.0.1:0").spawn().unwrap();
    let read = || std::fs::read_to_string(&log).unwrap_or_default();
    for _ in 0..500 {
        if read().contains("listening on") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let text = read();
    assert!(text.contains("listening on http://127.0.0.1:"), "{text}");
    assert!(!text.contains("previous run"), "{text}");
    let token = Store::new(dir.path()).token(false).unwrap();
    assert!(!text.contains(token.expose()));
}

#[test]
fn a_failed_start_is_added_to_the_log_without_erasing_it() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    std::fs::write(&log, "running instance\n").unwrap();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = taken.local_addr().unwrap().to_string();
    assert!(!server(dir.path(), &address).status().unwrap().success());
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.starts_with("running instance\n"), "{text}");
    assert!(text.contains("error: cannot listen on"), "{text}");
}
