use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::json;
use torolights_server::import::{Outcome, merge};
use torolights_server::secrets::{DEFAULT_POWER_DP, Secret, Secrets, Store, default_data_dir};

const KEY: &str = "k3y'\"\\<16bytes>!";
const NEW_KEY: &str = "another-16-bytes";
const TUYA_ID: &str = "bf0123456789abcdefghij";

fn devices() -> String {
    json!([
        {"name": "Lámpara Ñandú", "id": TUYA_ID, "key": KEY, "mac": "", "ip": "192.0.2.7", "version": "3.3"},
        {"name": "lampara nandu", "id": "id-2", "key": KEY, "ip": "", "version": ""},
        {"name": "電球", "id": "id-3", "key": KEY, "version": 3.4},
        {"name": "Short key", "id": "id-4", "key": "short"},
        {"name": "No key", "id": "id-5"},
        {"name": "No id", "key": KEY},
    ])
    .to_string()
}

fn imported() -> Secrets {
    let mut secrets = Secrets::default();
    merge(&mut secrets, &devices()).unwrap();
    secrets
}

fn cli(dir: &std::path::Path, args: &[&str]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_torolights-server"))
        .args(args)
        .arg("--data-dir")
        .arg(dir)
        .output()
        .unwrap();
    (
        output.status.success(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

#[test]
fn import_creates_unique_public_ids_and_skips_unusable_entries() {
    let mut secrets = Secrets::default();
    let outcomes = merge(&mut secrets, &devices()).unwrap();
    let skipped: Vec<_> = outcomes
        .iter()
        .filter_map(|o| match o {
            Outcome::Skipped { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(skipped, ["Short key", "No key", "No id"]);

    let ids: Vec<_> = secrets.lights.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids, ["lampara-nandu", "lampara-nandu-2", "light"]);
    let first = &secrets.lights[0];
    assert_eq!(first.name, "Lámpara Ñandú");
    assert_eq!(first.key.expose(), KEY);
    assert_eq!(first.ip, Some("192.0.2.7".parse().unwrap()));
    assert_eq!(first.version.as_deref(), Some("3.3"));
    assert_eq!(first.power_dp, DEFAULT_POWER_DP);
    assert_eq!(
        (&secrets.lights[1].ip, &secrets.lights[1].version),
        (&None, &None)
    );
    assert_eq!(secrets.lights[2].version.as_deref(), Some("3.4"));
}

#[test]
fn reimport_updates_known_lights_and_keeps_the_rest() {
    let mut secrets = imported();
    secrets.token = Some(Secret::new("t"));
    secrets.lights[0].power_dp = 1;
    // Set from the app.
    secrets.lights[0].name = "Sofá".into();
    let again = json!([
        {"name": "Renamed", "id": TUYA_ID, "key": NEW_KEY, "ip": "192.0.2.8", "version": "3.4"},
        {"name": "Second", "id": "id-2", "key": ""},
    ]);
    let outcomes = merge(&mut secrets, &again.to_string()).unwrap();

    assert_eq!(secrets.lights.len(), 3);
    let light = &secrets.lights[0];
    assert_eq!(
        (light.id.as_str(), light.name.as_str()),
        ("lampara-nandu", "Sofá")
    );
    assert_eq!(light.key.expose(), NEW_KEY);
    assert_eq!(light.ip, Some("192.0.2.8".parse().unwrap()));
    assert_eq!(light.version.as_deref(), Some("3.4"));
    assert_eq!(light.power_dp, 1);
    // Unusable in the new file: the working key survives.
    assert_eq!(secrets.lights[1].key.expose(), KEY);
    assert!(outcomes.contains(&Outcome::Updated {
        name: "Sofá".into(),
        id: "lampara-nandu".into()
    }));
    assert!(outcomes.contains(&Outcome::Kept {
        name: "電球".into(),
        id: "light".into()
    }));
    assert!(secrets.token.is_some());

    // An entry without an address does not erase the known one.
    let no_ip = json!([{"name": "Renamed", "id": TUYA_ID, "key": NEW_KEY, "ip": ""}]);
    merge(&mut secrets, &no_ip.to_string()).unwrap();
    assert!(secrets.lights[0].ip.is_some() && secrets.lights[0].version.is_some());
}

#[test]
fn debug_output_and_errors_never_contain_secrets() {
    let mut secrets = imported();
    secrets.token = Some(Secret::new(NEW_KEY));
    let debug = format!("{secrets:?}");
    for secret in [KEY, NEW_KEY, TUYA_ID] {
        assert!(!debug.contains(secret), "{debug}");
    }

    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let token = format!("token = \"{NEW_KEY}{NEW_KEY}\"\n");
    let light = |key: &str, dp: &str| {
        format!(
            "{token}[[lights]]\nid=\"a\"\nname=\"A\"\ntuya_id=\"{TUYA_ID}\"\nkey={key}\npower_dp={dp}\n"
        )
    };
    for broken in [
        light("another-16-bytes", "20"),        // unquoted
        light("1234567890123456", "20"),        // wrong type, echoed by the parser
        light("\"1234567890123456", "20"),      // unterminated
        light("\"1234567890123456789\"", "20"), // wrong length
        light("\"1234567890123456\"", "\"1234567890123456\""),
        "token = \"1234567890123456\"\n".to_string(), // too short to be ours
    ] {
        save_raw(&store, &broken);
        let error = store.load().unwrap_err();
        for secret in [NEW_KEY, TUYA_ID, "1234567890123456"] {
            assert!(!error.contains(secret), "{error}");
        }
    }
    let error = merge(&mut secrets, &format!("[{{\"key\": \"{KEY}\" oops")).unwrap_err();
    assert!(!error.contains(KEY));
    assert!(merge(&mut secrets, "{}").is_err());
}

fn save_raw(store: &Store, text: &str) {
    store.save(&Secrets::default()).unwrap(); // right permissions
    fs::write(store.path(), text).unwrap();
}

#[test]
fn saved_secrets_round_trip_and_leave_no_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("nested/data"));
    assert_eq!(store.load().unwrap(), Secrets::default());
    let secrets = imported();
    store.save(&Secrets::default()).unwrap();
    // A leftover from an interrupted save must not block the next one.
    fs::write(dir.path().join("nested/data/secrets.toml.tmp"), "junk").unwrap();
    store.save(&secrets).unwrap();
    assert_eq!(store.load().unwrap(), secrets);
    let mut files: Vec<_> = fs::read_dir(dir.path().join("nested/data"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    files.sort();
    assert_eq!(files, ["secrets.lock", "secrets.toml"]);
}

#[test]
fn repeated_public_ids_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut secrets = imported();
    secrets.lights[1].id = secrets.lights[0].id.clone();
    store.save(&secrets).unwrap();
    assert!(store.load().is_err());
}

#[test]
fn token_command_is_stable_until_rotated() {
    let dir = tempfile::tempdir().unwrap();
    let (ok, first, _) = cli(dir.path(), &["token"]);
    assert!(ok);
    assert_eq!(first.trim().len(), 64, "256 bits in hexadecimal");
    assert!(first.trim().bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(cli(dir.path(), &["token"]).1, first);
    let rotated = cli(dir.path(), &["token", "--rotate"]).1;
    assert_ne!(rotated, first);
    assert_eq!(cli(dir.path(), &["token"]).1, rotated);
}

#[test]
fn import_command_prints_names_and_slugs_only() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("devices.json");
    fs::write(&file, format!("\u{feff}{}", devices())).unwrap();
    let data = dir.path().join("data");
    let (ok, stdout, stderr) = cli(&data, &["import-devices", file.to_str().unwrap()]);
    assert!(ok, "{stderr}");
    for expected in ["Lámpara Ñandú", "lampara-nandu", "Short key", "Delete"] {
        assert!(stdout.contains(expected), "{stdout}");
    }
    for secret in [KEY, TUYA_ID, "id-2", "192.0.2.7"] {
        assert!(
            !stdout.contains(secret) && !stderr.contains(secret),
            "{stdout}{stderr}"
        );
    }
    assert!(file.exists());
    assert_eq!(Store::new(data).load().unwrap().lights.len(), 3);
}

#[test]
fn default_data_dir_follows_the_platform() {
    let dir = |vars: &'static [(&str, &str)]| {
        default_data_dir(|name| {
            vars.iter()
                .find(|v| v.0 == name)
                .map(|v| OsString::from(v.1))
        })
    };
    if cfg!(windows) {
        let expected = PathBuf::from("base").join("ToroLights");
        assert_eq!(dir(&[("LOCALAPPDATA", "base")]), Ok(expected));
    } else {
        const ALL: &[(&str, &str)] = &[
            ("STATE_DIRECTORY", "/state"),
            ("XDG_DATA_HOME", "/xdg"),
            ("HOME", "/home"),
        ];
        assert_eq!(dir(ALL), Ok("/state".into()));
        assert_eq!(
            dir(&[("XDG_DATA_HOME", "/xdg"), ("HOME", "/h")]),
            Ok("/xdg/torolights".into())
        );
        assert_eq!(
            dir(&[("HOME", "/h")]),
            Ok("/h/.local/share/torolights".into())
        );
    }
    assert!(dir(&[]).is_err());
}

#[cfg(unix)]
#[test]
fn unix_permissions_are_private_and_enforced() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("data"));
    store.save(&imported()).unwrap();
    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(store.path()), 0o600);
    assert_eq!(mode(dir.path().join("data")), 0o700);

    for readable in [0o640, 0o604] {
        fs::set_permissions(store.path(), fs::Permissions::from_mode(readable)).unwrap();
        assert!(store.load().unwrap_err().contains("chmod 600"));
    }
}

#[test]
fn concurrent_commands_lose_neither_lights_nor_token() {
    for _ in 0..8 {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("devices.json");
        fs::write(&file, devices()).unwrap();
        let run = |args: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_torolights-server"))
                .arg("--data-dir")
                .arg(dir.path())
                .args(args)
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        };
        let import = run(&["import-devices", file.to_str().unwrap()]);
        let tokens = [run(&["token"]), run(&["token"]), run(&["token"])];
        assert!(import.wait_with_output().unwrap().status.success());
        let saved = |store: &Store| store.load().unwrap();
        let printed = tokens.map(|t| {
            let output = t.wait_with_output().unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        });
        let secrets = saved(&Store::new(dir.path()));
        assert_eq!(secrets.lights.len(), imported().lights.len());
        for token in printed {
            assert_eq!(Some(Secret::new(token)), secrets.token);
        }
    }
}

#[test]
fn import_skips_unsupported_protocol_versions() {
    let json = json!([{"name": "Future", "id": TUYA_ID, "key": NEW_KEY, "version": "9.9"}]);
    let mut secrets = Secrets::default();
    let outcomes = merge(&mut secrets, &json.to_string()).unwrap();
    assert!(matches!(&outcomes[..], [Outcome::Skipped { name, .. }] if name == "Future"));
    assert!(secrets.lights.is_empty());
}
