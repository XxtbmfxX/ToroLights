//! `secrets.toml`: the API token and the bulbs' local keys.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use torolights_common::LightState;
use tracing::warn;

/// Newer bulbs switch on DP 20; older ones use DP 1.
pub const DEFAULT_POWER_DP: u8 = 20;
const TOKEN_BYTES: usize = 32;
/// Rejects an empty or trivially guessable hand-written token.
const MIN_TOKEN_LENGTH: usize = 32;

/// Text that must not reach logs, errors or API responses.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightSecret {
    /// Public slug used by the API.
    pub id: String,
    pub name: String,
    pub tuya_id: Secret,
    pub key: Secret,
    /// Found by discovery when absent.
    pub ip: Option<IpAddr>,
    /// Protocol version; found by discovery when absent.
    pub version: Option<String>,
    #[serde(default = "default_power_dp")]
    pub power_dp: u8,
}

fn default_power_dp() -> u8 {
    DEFAULT_POWER_DP
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Secrets {
    pub token: Option<Secret>,
    #[serde(default)]
    pub lights: Vec<LightSecret>,
}

pub fn is_valid_key(key: &str) -> bool {
    key.len() == 16
}

impl Secrets {
    fn validate(&self) -> Result<(), String> {
        if let Some(token) = &self.token
            && token.expose().len() < MIN_TOKEN_LENGTH
        {
            return Err("the token is too short; run `torolights-server token --rotate`".into());
        }
        let mut ids = HashSet::new();
        for light in &self.lights {
            if !is_valid_key(light.key.expose()) {
                return Err(format!("the key of {:?} is not 16 bytes long", light.name));
            }
            if !ids.insert(&light.id) {
                return Err(format!("the id {:?} is repeated", light.id));
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join("secrets.toml")
    }

    /// Empty when the file does not exist yet.
    pub fn load(&self) -> Result<Secrets, String> {
        let _lock = self.lock()?;
        self.read_valid()
    }

    /// Reads, changes and saves as one step, whatever other processes do meanwhile.
    pub fn update<T>(
        &self,
        change: impl FnOnce(&mut Secrets) -> Result<T, String>,
    ) -> Result<T, String> {
        let _lock = self.lock()?;
        let mut secrets = self.read_valid()?;
        let result = change(&mut secrets)?;
        self.write(&secrets)?;
        Ok(result)
    }

    pub fn rename_light(&self, id: &str, name: &str) -> Result<(), String> {
        self.update(|secrets| {
            let light = secrets.lights.iter_mut().find(|light| light.id == id);
            let light = light.ok_or_else(|| format!("no light {id:?} in the file"))?;
            light.name = name.into();
            Ok(())
        })
    }

    /// The user's scene, in its own file because it holds no secrets.
    pub fn load_scene(&self) -> Result<Option<LightState>, String> {
        let _lock = self.lock()?;
        let path = self.dir.join("scene.json");
        let failed = |e: &dyn fmt::Display| format!("cannot read {}: {e}", path.display());
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(failed(&e)),
        };
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| failed(&e))
    }

    pub fn save_scene(&self, scene: &LightState) -> Result<(), String> {
        let _lock = self.lock()?;
        let text = serde_json::to_string(scene).map_err(|_| "cannot encode the scene")?;
        self.replace("scene.json", &text)
    }

    /// The timers, which hold no secrets. A file that `parse` rejects is moved aside, so that
    /// the next save cannot destroy it.
    pub fn load_timers<T>(
        &self,
        parse: impl FnOnce(&str) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        let _lock = self.lock()?;
        let path = self.dir.join("timers.json");
        let failed = |e: &dyn fmt::Display| format!("cannot read {}: {e}", path.display());
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(failed(&e)),
        };
        let parsed = String::from_utf8(bytes)
            .map_err(|e| e.to_string())
            .and_then(|text| parse(&text));
        match parsed {
            Ok(value) => Ok(Some(value)),
            Err(problem) => {
                let kept = (1..)
                    .map(|n| self.dir.join(format!("timers.json.corrupt-{n}")))
                    .find(|path| !path.exists())
                    .ok_or_else(|| failed(&problem))?;
                fs::rename(&path, &kept).map_err(|e| failed(&e))?;
                warn!(
                    "{} is damaged ({problem}); it is kept as {} and the timers start empty",
                    path.display(),
                    kept.display()
                );
                Ok(None)
            }
        }
    }

    pub fn save_timers(&self, text: &str) -> Result<(), String> {
        let _lock = self.lock()?;
        self.replace("timers.json", text)
    }

    /// Held until the returned file is dropped. A separate file, because saving replaces
    /// `secrets.toml` itself.
    fn lock(&self) -> Result<File, String> {
        let path = self.dir.join("secrets.lock");
        let open = || {
            create_private_dir(&self.dir)?;
            let file = private_file().create(true).open(&path)?;
            file.lock()?;
            Ok(file)
        };
        open().map_err(|e: std::io::Error| format!("cannot lock {}: {e}", path.display()))
    }

    fn read_valid(&self) -> Result<Secrets, String> {
        let secrets = self.read()?;
        let invalid = |e| format!("{}: {e}", self.path().display());
        secrets.validate().map_err(invalid)?;
        Ok(secrets)
    }

    fn read(&self) -> Result<Secrets, String> {
        let path = self.path();
        let failed = |e: std::io::Error| format!("cannot read {}: {e}", path.display());
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Secrets::default()),
            Err(e) => return Err(failed(e)),
        };
        ensure_private(&file, &path)?;
        let mut text = String::new();
        file.read_to_string(&mut text).map_err(failed)?;
        // The parser's own message quotes the offending line, which may hold a key.
        toml::from_str(&text).map_err(|e| {
            let start = e.span().map_or(0, |span| span.start);
            let line = text.bytes().take(start).filter(|b| *b == b'\n').count() + 1;
            format!("{}: invalid content near line {line}", path.display())
        })
    }

    pub fn save(&self, secrets: &Secrets) -> Result<(), String> {
        let _lock = self.lock()?;
        self.write(secrets)
    }

    fn write(&self, secrets: &Secrets) -> Result<(), String> {
        let text = toml::to_string(secrets).map_err(|_| "cannot encode the secrets")?;
        self.replace("secrets.toml", &text)
    }

    /// Atomic: a crash leaves either the old file or the new one.
    fn replace(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.dir.join(name);
        let temporary = self.dir.join(format!("{name}.tmp"));
        let write = || {
            // `create_new` below must create the file itself for its mode to apply.
            match fs::remove_file(&temporary) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            let mut file = private_file().create_new(true).open(&temporary)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &path)
        };
        write().map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    /// The API token, created on first use or when `rotate` is set.
    pub fn token(&self, rotate: bool) -> Result<Secret, String> {
        let _lock = self.lock()?;
        // Rotation is the way out of a rejected token, so it must not validate the old one.
        let mut secrets = if rotate {
            self.read()?
        } else {
            self.read_valid()?
        };
        if let Some(token) = secrets.token.take().filter(|_| !rotate) {
            return Ok(token);
        }
        let mut bytes = [0; TOKEN_BYTES];
        getrandom::fill(&mut bytes).map_err(|e| format!("no secure randomness: {e}"))?;
        let token = Secret(bytes.iter().map(|byte| format!("{byte:02x}")).collect());
        secrets.token = Some(token.clone());
        self.write(&secrets)?;
        Ok(token)
    }
}

fn private_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

#[cfg(unix)]
fn ensure_private(file: &File, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let path = path.display();
    let metadata = file
        .metadata()
        .map_err(|e| format!("cannot read {path}: {e}"))?;
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err(format!("other users can access {path}; run `chmod 600`"));
    }
    Ok(())
}

/// Windows relies on the ACL inherited from the user profile; see `docs/servidor.md`.
#[cfg(not(unix))]
fn ensure_private(_: &File, _: &Path) -> Result<(), String> {
    Ok(())
}

pub fn default_data_dir(env: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf, String> {
    let var = |name| env(name).filter(|value| !value.is_empty());
    let dir = if cfg!(windows) {
        var("LOCALAPPDATA").map(|base| Path::new(&base).join("ToroLights"))
    } else {
        var("STATE_DIRECTORY")
            .map(PathBuf::from)
            .or_else(|| Some(Path::new(&var("XDG_DATA_HOME")?).join("torolights")))
            .or_else(|| Some(Path::new(&var("HOME")?).join(".local/share/torolights")))
    };
    dir.ok_or_else(|| "no default data directory; pass --data-dir".into())
}
