//! Where the server is and how we prove who we are. The token stays on the Rust side.

use std::{fmt, fs, io, net::IpAddr, path::Path};

use reqwest::Url;
use serde::{Deserialize, Serialize};
pub use torolights_common::is_local;
use torolights_common::{DEFAULT_PORT, Pairing};

use crate::error::AppError;

const FILE: &str = "connection.json";

#[derive(Clone, Serialize, Deserialize)]
pub struct Connection {
    pub address: String,
    pub token: String,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("address", &self.address)
            .field("token", &"[redacted]")
            .finish()
    }
}

impl Connection {
    pub fn new(address: &str, token: &str) -> Result<Self, AppError> {
        let token = token.trim();
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(AppError::new(
                "unauthorized",
                "the token is empty or malformed",
            ));
        }
        Ok(Self {
            address: normalize(address)?,
            token: token.to_owned(),
        })
    }

    /// Reads what `torolights-server pair` puts in its QR code.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn from_pairing(code: &str) -> Result<Self, AppError> {
        let invalid = || AppError::new("invalid_qr", "not a ToroLights pairing code");
        // The parse error would quote the text, which may hold a token.
        let pairing: Pairing = serde_json::from_str(code).map_err(|_| invalid())?;
        if pairing.torolights != Pairing::VERSION {
            return Err(invalid());
        }
        Self::new(&pairing.address, &pairing.token)
    }

    pub fn load(dir: &Path) -> io::Result<Option<Self>> {
        match fs::read(dir.join(FILE)) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        // Rename so that a crash cannot leave half a file behind.
        let temporary = dir.join("connection.json.tmp");
        fs::write(&temporary, serde_json::to_vec(self)?)?;
        fs::rename(temporary, dir.join(FILE))
    }

    pub fn delete(dir: &Path) -> io::Result<()> {
        match fs::remove_file(dir.join(FILE)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

fn normalize(input: &str) -> Result<String, AppError> {
    let invalid = |why| AppError::new("invalid_address", why);
    let input = input.trim();
    let with_scheme = if input.contains("://") {
        input.to_owned()
    } else {
        format!("http://{input}")
    };
    let mut url = Url::parse(&with_scheme).map_err(|_| invalid("not a valid address"))?;
    if url.scheme() != "http" {
        return Err(invalid("only http is supported"));
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid("expected only a host and an optional port"));
    }
    let host = url.host_str().ok_or_else(|| invalid("missing host"))?;
    // Plain HTTP would expose the token on the internet, so public addresses are refused.
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>()
        && !is_local(ip)
    {
        return Err(invalid("not a private network address"));
    }
    // `Url` hides an explicit :80, so look at the text to tell it from "no port".
    let explicit_80 = with_scheme.trim_end_matches('/').ends_with(":80");
    if url.port().is_none() && !explicit_80 {
        url.set_port(Some(DEFAULT_PORT))
            .map_err(|()| invalid("invalid port"))?;
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_only_its_own_pairing_codes() {
        let code = r#"{"torolights":1,"address":"http://192.168.1.10:7420","token":"abc"}"#;
        let connection = super::Connection::from_pairing(code).unwrap();
        assert_eq!(connection.address, "http://192.168.1.10:7420");
        assert_eq!(connection.token, "abc");
        let newer = code.replace(":1,", ":2,");
        let public = code.replace("192.168.1.10", "8.8.8.8");
        for bad in ["https://example.com", "{}", &newer, &public] {
            assert!(super::Connection::from_pairing(bad).is_err(), "{bad}");
        }
    }

    use super::*;

    fn address(input: &str) -> Result<String, String> {
        Connection::new(input, "token")
            .map(|c| c.address)
            .map_err(|e| e.code)
    }

    #[test]
    fn completes_short_addresses() {
        for (input, expected) in [
            ("192.168.1.10", "http://192.168.1.10:7420"),
            (" http://192.168.1.10:9000/ ", "http://192.168.1.10:9000"),
            ("192.168.1.10:80", "http://192.168.1.10"),
            ("laptop.local", "http://laptop.local:7420"),
            ("100.101.2.3", "http://100.101.2.3:7420"),
            ("[::1]", "http://[::1]:7420"),
        ] {
            assert_eq!(address(input).as_deref(), Ok(expected), "{input}");
        }
    }

    #[test]
    fn refuses_addresses_that_would_leak_or_misroute_the_token() {
        for input in [
            "",
            "https://192.168.1.10",
            "8.8.8.8",
            "100.128.0.1",
            "user:pass@192.168.1.10",
            "192.168.1.10/other",
            "192.168.1.10?x=1",
            "file:///etc/passwd",
            "[2606:4700::1111]",
        ] {
            assert_eq!(address(input), Err("invalid_address".into()), "{input}");
        }
    }

    #[test]
    fn refuses_unusable_tokens() {
        for token in ["", "  ", "a b", "a\nb"] {
            assert_eq!(
                Connection::new("10.0.0.2", token).unwrap_err().code,
                "unauthorized"
            );
        }
    }

    #[test]
    fn debug_hides_the_token() {
        let text = format!("{:?}", Connection::new("10.0.0.2", "s3cret").unwrap());
        assert!(!text.contains("s3cret"));
    }

    #[test]
    fn survives_a_save_and_a_delete() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("nested");
        assert!(Connection::load(&dir).unwrap().is_none());
        Connection::new("10.0.0.2", "one")
            .unwrap()
            .save(&dir)
            .unwrap();
        Connection::new("10.0.0.3", "two")
            .unwrap()
            .save(&dir)
            .unwrap();
        let loaded = Connection::load(&dir).unwrap().unwrap();
        assert_eq!(
            (loaded.address.as_str(), loaded.token.as_str()),
            ("http://10.0.0.3:7420", "two")
        );
        Connection::delete(&dir).unwrap();
        Connection::delete(&dir).unwrap();
        assert!(Connection::load(&dir).unwrap().is_none());
    }
}
