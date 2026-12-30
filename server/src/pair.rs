//! The QR code that gives the phone the address and the token.

use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

use qrcode::QrCode;
use qrcode::render::unicode::Dense1x2;
use torolights_common::{Pairing, is_local};

use crate::secrets::Secret;

/// The address of this computer in the local network. Connecting a UDP socket sends nothing;
/// it only asks the system which interface it would use.
pub fn lan_ip() -> Result<IpAddr, String> {
    let ask = || {
        let socket = UdpSocket::bind("0.0.0.0:0")?;
        socket.connect("192.0.2.1:9")?;
        socket.local_addr()
    };
    let found: std::io::Result<SocketAddr> = ask();
    found
        .map(|address| address.ip())
        .map_err(|e| format!("cannot find the local address ({e}); use --host"))
}

pub fn check_host(ip: IpAddr) -> Result<(), String> {
    if !is_local(ip) || ip.is_loopback() {
        return Err(format!(
            "{ip} is not an address of a private network; use --host"
        ));
    }
    Ok(())
}

pub fn answers(address: SocketAddr) -> bool {
    TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok()
}

/// Black on white whatever the terminal theme is, so that cameras can read it.
pub fn code(address: SocketAddr, token: &Secret) -> Result<String, String> {
    let pairing = Pairing {
        torolights: Pairing::VERSION,
        address: format!("http://{address}"),
        token: token.expose().to_owned(),
    };
    let json = serde_json::to_string(&pairing).map_err(|e| e.to_string())?;
    let code = QrCode::new(json).map_err(|e| e.to_string())?;
    let drawn = code.render::<Dense1x2>().build();
    Ok(drawn
        .lines()
        .map(|line| format!("\x1b[30;107m{line}\x1b[0m\n"))
        .collect())
}
