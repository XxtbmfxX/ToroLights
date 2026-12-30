//! Minimal v3.3 Tuya bulb on loopback.
//!
//! Like real firmware it acknowledges a command with an empty frame and pushes its state only
//! when that state changed.

// Each test binary uses its own part of this module.
#![allow(dead_code)]

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustuya_core::crypto::TuyaCipher;
use rustuya_core::message::decode_message;
use rustuya_core::payload::encode_payload;
use rustuya_core::{CommandType, Version, frame};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use torolights_server::secrets::{LightSecret, Secret};
use torolights_server::tuya::TuyaLight;

pub const KEY: &str = "0123456789abcdef";
pub const TUYA_ID: &str = "bf0123456789abcdefghij";

#[derive(Default)]
pub struct Bulb {
    pub on: AtomicBool,
    /// Receives commands but never answers.
    pub silent: AtomicBool,
    /// Answers, but does not obey.
    pub stubborn: AtomicBool,
    /// Rejects `DpQuery` with "data unvalid", as "device22" firmware does.
    pub device22: AtomicBool,
    /// Sends one unreadable frame, once, after its next reply.
    pub garble: AtomicBool,
    pub delay_ms: AtomicU64,
    pub connections: AtomicUsize,
    /// Every power command received, with the connection that carried it.
    pub commands: Mutex<Vec<(usize, bool)>>,
    /// Data points besides power (DP 20), as a colour bulb has them.
    pub extra: Mutex<Map<String, Value>>,
    /// The data points of every command received.
    pub writes: Mutex<Vec<Value>>,
    push: Notify,
}

impl Bulb {
    pub fn received(&self) -> Vec<bool> {
        self.commands.lock().unwrap().iter().map(|c| c.1).collect()
    }

    /// Changes state as another controller would, telling connected clients.
    pub fn switch(&self, on: bool) {
        self.on.store(on, SeqCst);
        self.push.notify_one();
    }

    /// A colour bulb: white at 50% brightness and middle temperature, red stored.
    pub fn colour_bulb(&self) {
        let dps = json!({"21": "white", "22": 500, "23": 500, "24": "000003e801f4"});
        *self.extra.lock().unwrap() = dps.as_object().unwrap().clone();
    }

    pub fn dp(&self, dp: &str) -> Value {
        self.extra
            .lock()
            .unwrap()
            .get(dp)
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn dps(&self) -> Map<String, Value> {
        let mut dps = self.extra.lock().unwrap().clone();
        dps.insert("20".into(), self.on.load(SeqCst).into());
        dps
    }

    fn state(&self) -> Value {
        json!({"dps": self.dps()})
    }
}

pub struct FakeBulb {
    pub bulb: Arc<Bulb>,
    pub addr: SocketAddr,
    server: JoinHandle<()>,
}

impl FakeBulb {
    pub async fn start(key: &'static str) -> Self {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        Self::serve(Arc::default(), addr, key).await
    }

    pub async fn serve(bulb: Arc<Bulb>, addr: SocketAddr, key: &'static str) -> Self {
        let listener = TcpListener::bind(addr).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let shared = bulb.clone();
        // Connections are awaited inside this task, so aborting it cuts them too.
        let server = tokio::spawn(async move {
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                shared.connections.fetch_add(1, SeqCst);
                let _ = session(&shared, socket, key.as_bytes()).await;
            }
        });
        Self { bulb, addr, server }
    }

    /// Cuts the power: the listener and the open connection disappear.
    pub async fn stop(self) -> (Arc<Bulb>, SocketAddr) {
        self.server.abort();
        let _ = self.server.await;
        (self.bulb, self.addr)
    }

    pub fn light(&self) -> TuyaLight {
        connect(self.addr.port(), KEY, "3.3")
    }
}

pub fn connect(port: u16, key: &str, version: &str) -> TuyaLight {
    let light = LightSecret {
        id: "desk".into(),
        name: "Desk".into(),
        tuya_id: Secret::new(TUYA_ID),
        key: Secret::new(key),
        ip: Some(Ipv4Addr::LOCALHOST.into()),
        version: Some(version.into()),
        power_dp: 20,
    };
    TuyaLight::connect(&light, port, None).unwrap()
}

fn encode(key: &[u8], cmd: CommandType, payload: &[u8]) -> Vec<u8> {
    let mut body = vec![0; 4]; // return code
    if !payload.is_empty() {
        let cipher = TuyaCipher::new(key).unwrap();
        body.extend(encode_payload(Version::V3_3, cmd as u32, payload, &cipher).unwrap());
    }
    frame::pack_55aa(1, cmd as u32, &body, frame::Integrity::Crc32)
}

async fn session(bulb: &Bulb, mut socket: TcpStream, key: &[u8]) -> std::io::Result<()> {
    let connection = bulb.connections.load(SeqCst);
    let mut buffer = Vec::new();
    loop {
        while let Ok(Some(header)) = frame::peek_header(&buffer) {
            if buffer.len() < header.frame_len {
                break;
            }
            let bytes: Vec<u8> = buffer.drain(..header.frame_len).collect();
            for reply in handle(bulb, &bytes, key, connection).await {
                socket.write_all(&reply).await?;
            }
        }
        if bulb.garble.swap(false, SeqCst) {
            let noise = encode(key, CommandType::Status, b"parse data error");
            socket.write_all(&noise).await?;
        }
        tokio::select! {
            read = socket.read_buf(&mut buffer) => if read? == 0 { return Ok(()) },
            () = bulb.push.notified() => {
                let push = encode(key, CommandType::Status, bulb.state().to_string().as_bytes());
                socket.write_all(&push).await?;
            }
        }
    }
}

async fn handle(bulb: &Bulb, bytes: &[u8], key: &[u8], connection: usize) -> Vec<Vec<u8>> {
    let Ok(message) = decode_message(Version::V3_3, bytes, key, false) else {
        return vec![];
    };
    let request = serde_json::from_slice::<Value>(&message.payload).ok();
    let cmd = CommandType::from_code(message.cmd).unwrap();
    let wanted = request
        .as_ref()
        .and_then(|r| r["dps"]["20"].as_bool())
        .filter(|_| cmd == CommandType::Control);
    if let Some(on) = wanted {
        bulb.commands.lock().unwrap().push((connection, on));
    }
    let written = request
        .as_ref()
        .and_then(|r| r["dps"].as_object().cloned())
        .filter(|_| cmd == CommandType::Control);
    if let Some(written) = &written {
        bulb.writes.lock().unwrap().push(written.clone().into());
    }
    if bulb.silent.load(SeqCst) {
        return vec![];
    }
    if request.is_none() {
        return vec![encode(key, cmd, b"parse data error")];
    }
    tokio::time::sleep(Duration::from_millis(bulb.delay_ms.load(SeqCst))).await;

    let state = |cmd| encode(key, cmd, bulb.state().to_string().as_bytes());
    match (cmd, written) {
        (CommandType::Control, Some(written)) => {
            let mut replies = vec![encode(key, cmd, b"")];
            if !bulb.stubborn.load(SeqCst) {
                let before = bulb.dps();
                for (dp, value) in &written {
                    match (dp.as_str(), value.as_bool()) {
                        ("20", Some(on)) => bulb.on.store(on, SeqCst),
                        _ => {
                            bulb.extra.lock().unwrap().insert(dp.clone(), value.clone());
                        }
                    }
                }
                // Only what changed is pushed.
                let changed: Map<_, _> = bulb
                    .dps()
                    .into_iter()
                    .filter(|(dp, value)| before.get(dp) != Some(value))
                    .collect();
                if !changed.is_empty() {
                    let push = json!({"dps": changed}).to_string();
                    replies.push(encode(key, CommandType::Status, push.as_bytes()));
                }
            }
            replies
        }
        (CommandType::DpQuery, _) if bulb.device22.load(SeqCst) => {
            vec![encode(key, cmd, b"json obj data unvalid")]
        }
        (CommandType::DpQuery | CommandType::ControlNew, _) => vec![state(cmd)],
        _ => vec![encode(key, cmd, b"")],
    }
}

/// Polls until `condition` holds; the bound only turns a hang into a failure.
pub async fn eventually(what: &str, condition: impl Fn() -> bool) {
    for _ in 0..500 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting until {what}");
}
