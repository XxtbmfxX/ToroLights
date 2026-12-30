use std::fs::{File, OpenOptions};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use tokio::net::TcpListener;
use torolights_common::DEFAULT_PORT;
use torolights_server::import::{self, Outcome};
use torolights_server::secrets::{Store, default_data_dir};
use torolights_server::{api, autostart, logging, pair, simulated, timers, tuya};
use tracing::{info, warn};

/// Controls Tuya bulbs over the local network.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Where `secrets.toml` lives [default: a per-user directory]
    #[arg(long, global = true, value_name = "DIR")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start the HTTP server
    Run {
        /// Offer two in-memory bulbs instead of the real ones
        #[arg(long)]
        simulate: bool,
        /// Address and port to listen on
        #[arg(long, value_name = "ADDR", default_value_t = SocketAddr::from((Ipv4Addr::LOCALHOST, DEFAULT_PORT)))]
        listen: SocketAddr,
        /// Write the log to `server.log` in the data directory, emptied on each start
        #[arg(long)]
        log_file: bool,
    },
    /// Start the server with Windows, without a window, open to the local network
    Autostart {
        #[command(subcommand)]
        action: Autostart,
    },
    /// Import the bulbs from the `devices.json` written by TinyTuya's wizard
    ImportDevices { file: PathBuf },
    /// Show a QR code that the phone app scans to connect
    Pair {
        /// Address of this computer in your network [default: detected]
        #[arg(long, value_name = "IP")]
        host: Option<IpAddr>,
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
    },
    /// Print the token to type in the app, creating it on first use
    Token {
        /// Replace the token; every app must be given the new one
        #[arg(long)]
        rotate: bool,
    },
}

#[derive(Subcommand)]
enum Autostart {
    /// Run the server at every logon of this user
    Enable,
    /// Stop running it at logon
    Disable,
    /// Say whether it runs at logon
    Status,
}

#[tokio::main]
async fn main() -> ExitCode {
    match execute(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn execute(cli: Cli) -> Result<(), String> {
    let chosen_dir = cli.data_dir.clone();
    let dir = match cli.data_dir {
        Some(dir) => dir,
        None => default_data_dir(|name| std::env::var_os(name))?,
    };
    let store = Store::new(&dir);
    match cli.command {
        Command::Run {
            simulate,
            listen,
            log_file,
        } => {
            let log = log_file.then(|| dir.join("server.log"));
            let result = run(store, simulate, listen, log.as_deref()).await;
            // Started with Windows there is no console to read the error in.
            if let (Err(error), Some(log)) = (&result, &log) {
                append_error(log, error);
            }
            result
        }
        Command::Autostart { action } => set_autostart(action, chosen_dir.as_deref()),
        Command::Pair { host, port } => show_pairing(&store, host, port),
        Command::ImportDevices { file } => import_devices(&store, &file),
        Command::Token { rotate } => {
            println!("{}", store.token(rotate)?.expose());
            if rotate {
                eprintln!("Restart the server for the new token to take effect.");
            }
            Ok(())
        }
    }
}

async fn run(
    store: Store,
    simulate: bool,
    listen: SocketAddr,
    log: Option<&Path>,
) -> Result<(), String> {
    let listener = TcpListener::bind(listen)
        .await
        .map_err(|e| format!("cannot listen on {listen}: {e}"))?;
    let token = store.token(false)?;
    // Only now, holding the port, is it safe to empty the log: no other server is writing it.
    match log {
        Some(path) => logging::init(std::sync::Mutex::new(empty_log(path)?)),
        None => logging::init(std::io::stderr),
    }
    let lights = if simulate {
        simulated::lights()
    } else {
        tuya::connect_all(&store.load()?.lights)
    };
    if lights.is_empty() {
        warn!("no lights configured; run `torolights-server import-devices <devices.json>`");
    }
    if !listen.ip().is_loopback() {
        warn!("open to the network over unencrypted HTTP; never publish this port on the router");
    }
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    info!(
        simulate,
        lights = lights.len(),
        "listening on http://{address}"
    );
    info!("run `torolights-server token` to see the token the app needs");
    let store = (!simulate).then_some(store);
    let (app, scheduler) = api::app(token, lights, store, timers::system_clock());
    tokio::spawn(scheduler.run());
    axum::serve(listener, app).await.map_err(|e| e.to_string())
}

fn empty_log(path: &Path) -> Result<File, String> {
    let open = || {
        File::create(path)?;
        // Appending, so that a second start reporting its failure here is not overwritten.
        OpenOptions::new().append(true).open(path)
    };
    open().map_err(|e: std::io::Error| format!("cannot write {}: {e}", path.display()))
}

/// Best effort: the error also goes to stderr.
fn append_error(log: &Path, error: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log) {
        let _ = writeln!(file, "error: {error}");
    }
}

fn set_autostart(action: Autostart, data_dir: Option<&Path>) -> Result<(), String> {
    match action {
        Autostart::Enable => {
            let command = autostart::enable(data_dir)?;
            println!("The server will start with Windows:\n{command}");
            println!("It starts at your next logon. Do not move or delete the program.");
            println!("If Windows asks about the firewall, allow private networks only.");
        }
        Autostart::Disable => {
            autostart::disable()?;
            println!("The server will not start with Windows. A running server is not stopped.");
        }
        Autostart::Status => {
            let state = if autostart::is_enabled()? {
                "enabled"
            } else {
                "disabled"
            };
            println!("autostart: {state}");
        }
    }
    Ok(())
}

fn show_pairing(store: &Store, host: Option<IpAddr>, port: u16) -> Result<(), String> {
    let ip = match host {
        Some(ip) => ip,
        None => pair::lan_ip()?,
    };
    pair::check_host(ip)?;
    let address = SocketAddr::new(ip, port);
    println!("{}", pair::code(address, &store.token(false)?)?);
    println!("In the phone app, tap \"Escanear código QR\". Server: http://{address}");
    println!("Anyone who photographs this code can control the lights. Close it when done.");
    if !pair::answers(address) {
        eprintln!(
            "warning: nothing answers at {address}. Start the server with `run --listen 0.0.0.0:{port}`."
        );
    }
    Ok(())
}

fn import_devices(store: &Store, file: &PathBuf) -> Result<(), String> {
    let json = std::fs::read_to_string(file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let outcomes = store.update(|secrets| import::merge(secrets, &json))?;

    for outcome in outcomes {
        match outcome {
            Outcome::Added { name, id } => println!("added    {name} ({id})"),
            Outcome::Updated { name, id } => println!("updated  {name} ({id})"),
            Outcome::Kept { name, id } => println!("kept     {name} ({id}): not in this file"),
            Outcome::Skipped { name, reason } => println!("skipped  {name}: {reason}"),
        }
    }
    println!("\nSaved to {}", store.path().display());
    println!(
        "Delete {} and any other file TinyTuya left there: they still contain the keys.",
        file.display()
    );
    println!("Restart the server to use the changes.");
    Ok(())
}
