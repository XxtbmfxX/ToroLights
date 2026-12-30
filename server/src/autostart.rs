//! Starting with Windows, for the current user: an entry in the registry `Run` key, written
//! with `reg.exe` so that no administrator rights are needed.

use std::path::Path;
use std::process::{Command, Output};

use torolights_common::DEFAULT_PORT;

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const ENTRY: &str = "ToroLights";
/// Windows ignores a longer `Run` value.
const MAX_COMMAND_CHARS: usize = 260;

/// What Windows runs at logon. `conhost --headless` gives the server a console with no window.
pub fn command_line(exe: &Path, data_dir: Option<&Path>) -> Result<String, String> {
    let data_dir = data_dir
        .map(|dir| format!(" --data-dir {}", quoted(dir)))
        .unwrap_or_default();
    let command = format!(
        "conhost.exe --headless {}{data_dir} run --listen 0.0.0.0:{DEFAULT_PORT} --log-file",
        quoted(exe)
    );
    if command.encode_utf16().count() > MAX_COMMAND_CHARS {
        return Err(format!(
            "the startup command is longer than {MAX_COMMAND_CHARS} characters; \
             move the program or the data directory to a shorter path"
        ));
    }
    Ok(command)
}

/// Windows paths cannot hold quotes, but a final backslash would escape the closing one.
fn quoted(path: &Path) -> String {
    let path = path.display().to_string();
    let trailing = path.len() - path.trim_end_matches('\\').len();
    format!("\"{path}{}\"", "\\".repeat(trailing))
}

fn add_args(command: &str) -> [&str; 9] {
    [
        "add", RUN_KEY, "/v", ENTRY, "/t", "REG_SZ", "/d", command, "/f",
    ]
}

fn query_args() -> [&'static str; 4] {
    ["query", RUN_KEY, "/v", ENTRY]
}

fn delete_args() -> [&'static str; 5] {
    ["delete", RUN_KEY, "/v", ENTRY, "/f"]
}

fn reg(args: &[&str]) -> Result<Output, String> {
    if !cfg!(windows) {
        return Err("autostart is only available on Windows".into());
    }
    Command::new("reg")
        .args(args)
        .output()
        .map_err(|e| format!("cannot run reg.exe: {e}"))
}

fn succeeded(output: Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    let reason = String::from_utf8_lossy(&output.stderr);
    Err(format!("reg.exe failed: {}", reason.trim()))
}

pub fn enable(data_dir: Option<&Path>) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find this program: {e}"))?;
    let data_dir = data_dir
        .map(std::path::absolute)
        .transpose()
        .map_err(|e| format!("invalid data directory: {e}"))?;
    let command = command_line(&exe, data_dir.as_deref())?;
    succeeded(reg(&add_args(&command))?)?;
    Ok(command)
}

pub fn is_enabled() -> Result<bool, String> {
    Ok(reg(&query_args())?.status.success())
}

pub fn disable() -> Result<(), String> {
    if !is_enabled()? {
        return Ok(());
    }
    succeeded(reg(&delete_args())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_logon_command_hides_the_console_and_survives_spaces() {
        let exe = Path::new(r"C:\Program Files\Toro\torolights-server.exe");
        assert_eq!(
            command_line(exe, None).unwrap(),
            r#"conhost.exe --headless "C:\Program Files\Toro\torolights-server.exe" run --listen 0.0.0.0:7420 --log-file"#
        );
        assert_eq!(
            command_line(exe, Some(Path::new(r"D:\my data\"))).unwrap(),
            r#"conhost.exe --headless "C:\Program Files\Toro\torolights-server.exe" --data-dir "D:\my data\\" run --listen 0.0.0.0:7420 --log-file"#
        );
    }

    #[test]
    fn a_command_windows_would_not_run_is_refused() {
        let long = format!(r"C:\{}\torolights-server.exe", "a".repeat(200));
        assert!(command_line(Path::new(&long), None).is_err());
    }

    #[test]
    fn only_the_current_user_entry_is_touched() {
        const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        assert_eq!(
            add_args("cmd"),
            [
                "add",
                KEY,
                "/v",
                "ToroLights",
                "/t",
                "REG_SZ",
                "/d",
                "cmd",
                "/f"
            ]
        );
        assert_eq!(query_args(), ["query", KEY, "/v", "ToroLights"]);
        assert_eq!(delete_args(), ["delete", KEY, "/v", "ToroLights", "/f"]);
    }
}
