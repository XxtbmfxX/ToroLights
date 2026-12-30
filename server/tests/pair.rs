use std::process::{Command, Output};

use torolights_server::secrets::Store;

fn pair(dir: &std::path::Path, host: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_torolights-server"))
        .args(["pair", "--host", host, "--data-dir"])
        .arg(dir)
        .output()
        .unwrap()
}

#[test]
fn pair_shows_a_code_and_never_the_token_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let output = pair(dir.path(), "192.168.1.10");
    let token = Store::new(dir.path()).token(false).unwrap();
    let all = [output.stdout, output.stderr].concat();
    let all = String::from_utf8(all).unwrap();
    assert!(output.status.success(), "{all}");
    assert!(all.contains('█') && all.contains("http://192.168.1.10:7420"));
    assert!(!all.contains(token.expose()));
}

#[test]
fn pair_refuses_a_public_address() {
    let dir = tempfile::tempdir().unwrap();
    let output = pair(dir.path(), "8.8.8.8");
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stdout).contains('█'));
}
