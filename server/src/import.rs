//! Reads the `devices.json` written by TinyTuya's wizard.

use std::net::IpAddr;

use rustuya::tokio::Version;
use serde_json::Value;

use crate::secrets::{DEFAULT_POWER_DP, LightSecret, Secret, Secrets, is_valid_key};

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Added {
        name: String,
        id: String,
    },
    Updated {
        name: String,
        id: String,
    },
    /// Already configured but absent from the file; left as it was.
    Kept {
        name: String,
        id: String,
    },
    Skipped {
        name: String,
        reason: &'static str,
    },
}

pub fn merge(secrets: &mut Secrets, devices_json: &str) -> Result<Vec<Outcome>, String> {
    // The parser's own message can quote the file, so only the position is reported.
    let devices: Vec<Value> = serde_json::from_str(devices_json.trim_start_matches('\u{feff}'))
        .map_err(|e| {
            let (line, column) = (e.line(), e.column());
            format!("the file is not a JSON list of devices (line {line}, column {column})")
        })?;

    let mut seen = Vec::new();
    let mut outcomes = Vec::new();
    for (index, device) in devices.iter().enumerate() {
        let text = |field: &str| device[field].as_str().filter(|value| !value.is_empty());
        let name = text("name").map_or_else(|| format!("entry {}", index + 1), String::from);
        let Some(tuya_id) = text("id") else {
            let reason = "it has no device id";
            outcomes.push(Outcome::Skipped { name, reason });
            continue;
        };
        seen.push(tuya_id);
        let Some(key) = text("key").filter(|key| is_valid_key(key)) else {
            let reason = "it has no 16-byte local key";
            outcomes.push(Outcome::Skipped { name, reason });
            continue;
        };
        let key = Secret::new(key);
        let ip: Option<IpAddr> = text("ip").and_then(|ip| ip.parse().ok());
        // The wizard writes a string, but other TinyTuya files carry a number.
        let version = match &device["version"] {
            Value::Number(number) => Some(number.to_string()),
            _ => text("version").map(String::from),
        };
        if version
            .as_deref()
            .is_some_and(|v| Version::parse(v).is_none())
        {
            let reason = "its protocol version is not supported";
            outcomes.push(Outcome::Skipped { name, reason });
            continue;
        }

        let known = |light: &&mut LightSecret| light.tuya_id.expose() == tuya_id;
        if let Some(light) = secrets.lights.iter_mut().find(known) {
            // The name stays: it may have been chosen in the app.
            light.key = key;
            light.ip = ip.or(light.ip);
            light.version = version.or(light.version.take());
            let (name, id) = (light.name.clone(), light.id.clone());
            outcomes.push(Outcome::Updated { name, id });
        } else {
            let id = unique_slug(&name, &secrets.lights);
            secrets.lights.push(LightSecret {
                id: id.clone(),
                name: name.clone(),
                tuya_id: Secret::new(tuya_id),
                key,
                ip,
                version,
                power_dp: DEFAULT_POWER_DP,
            });
            outcomes.push(Outcome::Added { name, id });
        }
    }

    for light in &secrets.lights {
        if !seen.contains(&light.tuya_id.expose()) {
            let (name, id) = (light.name.clone(), light.id.clone());
            outcomes.push(Outcome::Kept { name, id });
        }
    }
    Ok(outcomes)
}

fn unique_slug(name: &str, lights: &[LightSecret]) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        let c = match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            'ñ' => 'n',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = match slug.trim_end_matches('-') {
        "" => "light",
        slug => slug,
    };
    let free = |id: &String| lights.iter().all(|light| light.id != *id);
    std::iter::once(slug.to_owned())
        .chain((2..).map(|n| format!("{slug}-{n}")))
        .find(free)
        .expect("the candidates are endless")
}
