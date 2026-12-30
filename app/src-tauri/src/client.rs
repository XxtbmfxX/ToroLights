use std::{io, net::SocketAddr, sync::Arc, time::Duration};

use reqwest::{
    Client, RequestBuilder, Response, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::Policy,
};
use serde::de::DeserializeOwned;
use torolights_common::{
    ApiError, Light, LightState, Power, SaveScene, Scene, SetName, SetPower, Timer, TimerSpec,
    music::{SyncFrame, SyncSession},
};

use crate::{
    connection::{Connection, is_local},
    error::AppError,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
// Longer than the server's own confirmation deadline, so its explanation arrives first.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(4);

/// Resolves names only to private addresses: the token travels unencrypted, so a public host
/// must never receive it. Checked on every connection because DNS answers can change.
struct LocalOnly;

impl Resolve for LocalOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            Ok(Box::new(only_local(found)?.into_iter()) as Addrs)
        })
    }
}

fn only_local(found: impl Iterator<Item = SocketAddr>) -> io::Result<Vec<SocketAddr>> {
    let local: Vec<_> = found.filter(|address| is_local(address.ip())).collect();
    if local.is_empty() {
        return Err(io::Error::other("the name is not in a private network"));
    }
    Ok(local)
}

pub fn build() -> reqwest::Result<Client> {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
        // Neither a redirect nor a system proxy may receive the token.
        .redirect(Policy::none())
        .no_proxy()
        .dns_resolver(Arc::new(LocalOnly))
        .build()
}

pub async fn list_lights(client: &Client, to: &Connection) -> Result<Vec<Light>, AppError> {
    send(client.get(url(to, &["api", "lights"])?), to).await
}

pub async fn set_power(
    client: &Client,
    to: &Connection,
    id: &str,
    power: Power,
) -> Result<Light, AppError> {
    let url = url(to, &["api", "lights", id, "power"])?;
    send(client.put(url).json(&SetPower { power }), to).await
}

pub async fn rename_light(
    client: &Client,
    to: &Connection,
    id: &str,
    name: &str,
) -> Result<Light, AppError> {
    let url = url(to, &["api", "lights", id, "name"])?;
    let body = SetName { name: name.into() };
    send(client.put(url).json(&body), to).await
}

pub async fn set_state(
    client: &Client,
    to: &Connection,
    id: &str,
    change: LightState,
) -> Result<Light, AppError> {
    let url = url(to, &["api", "lights", id, "state"])?;
    send(client.put(url).json(&change), to).await
}

pub async fn list_scenes(client: &Client, to: &Connection) -> Result<Vec<Scene>, AppError> {
    send(client.get(url(to, &["api", "scenes"])?), to).await
}

pub async fn save_scene(client: &Client, to: &Connection, light: &str) -> Result<Scene, AppError> {
    let url = url(to, &["api", "scenes", "custom"])?;
    let body = SaveScene {
        light: light.into(),
    };
    send(client.put(url).json(&body), to).await
}

pub async fn list_timers(client: &Client, to: &Connection) -> Result<Vec<Timer>, AppError> {
    send(client.get(url(to, &["api", "timers"])?), to).await
}

pub async fn create_timer(
    client: &Client,
    to: &Connection,
    spec: &TimerSpec,
) -> Result<Timer, AppError> {
    send(client.post(url(to, &["api", "timers"])?).json(spec), to).await
}

pub async fn update_timer(
    client: &Client,
    to: &Connection,
    id: u64,
    spec: &TimerSpec,
) -> Result<Timer, AppError> {
    let url = url(to, &["api", "timers", &id.to_string()])?;
    send(client.put(url).json(spec), to).await
}

pub async fn delete_timer(
    client: &Client,
    to: &Connection,
    id: u64,
) -> Result<Vec<Timer>, AppError> {
    let url = url(to, &["api", "timers", &id.to_string()])?;
    send(client.delete(url), to).await
}

pub async fn start_sync(client: &Client, to: &Connection) -> Result<SyncSession, AppError> {
    send(client.post(url(to, &["api", "sync"])?), to).await
}

/// A frame that takes longer than this is worthless.
const FRAME_TIMEOUT: Duration = Duration::from_secs(1);

pub async fn send_frame(
    client: &Client,
    to: &Connection,
    session: u64,
    frame: SyncFrame,
) -> Result<(), AppError> {
    let url = url(to, &["api", "sync", &session.to_string()])?;
    let request = client.put(url).timeout(FRAME_TIMEOUT).json(&frame);
    accepted(request, to).await.map(drop)
}

pub async fn stop_sync(client: &Client, to: &Connection, session: u64) -> Result<(), AppError> {
    let url = url(to, &["api", "sync", &session.to_string()])?;
    accepted(client.delete(url), to).await.map(drop)
}

fn url(to: &Connection, path: &[&str]) -> Result<Url, AppError> {
    let invalid = || AppError::new("invalid_address", "not a valid address");
    let mut url = Url::parse(&to.address).map_err(|_| invalid())?;
    url.path_segments_mut()
        .map_err(|()| invalid())?
        .clear()
        .extend(path);
    Ok(url)
}

async fn send<T: DeserializeOwned>(
    request: RequestBuilder,
    to: &Connection,
) -> Result<T, AppError> {
    Ok(accepted(request, to).await?.json().await?)
}

/// The response, if the server accepted the request.
async fn accepted(request: RequestBuilder, to: &Connection) -> Result<Response, AppError> {
    let response = request.bearer_auth(&to.token).send().await?;
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status();
    match response.json::<ApiError>().await {
        Ok(error) => Err(error.into()),
        Err(_) => Err(AppError::new(
            "internal",
            &format!("unexpected response: {status}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    /// Answers one request with `response` and returns what it received.
    async fn serve(response: &'static str) -> (Connection, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let seen = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut seen = Vec::new();
            let mut chunk = [0; 1024];
            loop {
                let n = stream.read(&mut chunk).await.unwrap();
                seen.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&seen);
                let done = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                    head.starts_with("GET") || head.starts_with("DELETE") || body.ends_with('}')
                });
                if n == 0 || done {
                    break;
                }
            }
            stream.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8(seen).unwrap()
        });
        (Connection::new(&address, "s3cret").unwrap(), seen)
    }

    #[tokio::test]
    async fn sends_an_absolute_state_with_the_token() {
        let (to, seen) = serve(
            "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-type: application/json\r\n\r\n\
             {\"id\":\"a/b\",\"name\":\"x\",\"power\":\"off\",\"link\":\"online\"}",
        )
        .await;
        let light = set_power(&build().unwrap(), &to, "a/b", Power::Off)
            .await
            .unwrap();
        assert_eq!(light.power, Some(Power::Off));
        let seen = seen.await.unwrap();
        assert!(
            seen.starts_with("PUT /api/lights/a%2Fb/power HTTP/1.1"),
            "{seen}"
        );
        assert!(seen.contains("authorization: Bearer s3cret"), "{seen}");
        assert!(seen.ends_with(r#"{"power":"off"}"#), "{seen}");
    }

    #[tokio::test]
    async fn sends_the_new_name() {
        let (to, seen) = serve(
            "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n\
             {\"id\":\"desk\",\"name\":\"x\",\"power\":null,\"link\":\"offline\"}",
        )
        .await;
        rename_light(&build().unwrap(), &to, "desk", "x")
            .await
            .unwrap();
        let seen = seen.await.unwrap();
        assert!(
            seen.starts_with("PUT /api/lights/desk/name HTTP/1.1"),
            "{seen}"
        );
        assert!(seen.ends_with(r#"{"name":"x"}"#), "{seen}");
    }

    #[tokio::test]
    async fn sends_a_partial_state() {
        let (to, seen) = serve(
            "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n\
             {\"id\":\"desk\",\"name\":\"x\",\"power\":\"on\",\"link\":\"online\",\"brightness\":30}",
        )
        .await;
        let change = LightState {
            brightness: Some(30),
            ..LightState::default()
        };
        let light = set_state(&build().unwrap(), &to, "desk", change)
            .await
            .unwrap();
        assert_eq!(light.attributes.brightness, Some(30));
        let seen = seen.await.unwrap();
        assert!(
            seen.starts_with("PUT /api/lights/desk/state HTTP/1.1"),
            "{seen}"
        );
        assert!(seen.ends_with(r#"{"brightness":30}"#), "{seen}");
    }

    #[tokio::test]
    async fn lists_and_saves_scenes() {
        let (to, seen) = serve("HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n[]").await;
        assert_eq!(list_scenes(&build().unwrap(), &to).await, Ok(vec![]));
        assert!(seen.await.unwrap().starts_with("GET /api/scenes HTTP/1.1"));

        let (to, seen) = serve(
            "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n\
             {\"id\":\"custom\",\"name\":\"Mi escena\",\"state\":{}}",
        )
        .await;
        save_scene(&build().unwrap(), &to, "desk").await.unwrap();
        let seen = seen.await.unwrap();
        assert!(
            seen.starts_with("PUT /api/scenes/custom HTTP/1.1"),
            "{seen}"
        );
        assert!(seen.ends_with(r#"{"light":"desk"}"#), "{seen}");
    }

    #[tokio::test]
    async fn manages_timers() {
        let spec: TimerSpec =
            serde_json::from_str(r#"{"kind":"off","time":"23:00","days":["mon"]}"#).unwrap();
        let timer = "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n\
                     {\"id\":3,\"spec\":{\"kind\":\"off\",\"time\":\"23:00\"},\"next\":null,\"running\":false}";

        let (to, seen) = serve(timer).await;
        create_timer(&build().unwrap(), &to, &spec).await.unwrap();
        let seen = seen.await.unwrap();
        assert!(seen.starts_with("POST /api/timers HTTP/1.1"), "{seen}");
        assert!(
            seen.ends_with(r#""days":["mon"],"enabled":true}"#),
            "{seen}"
        );

        let (to, seen) = serve(timer).await;
        update_timer(&build().unwrap(), &to, 3, &spec)
            .await
            .unwrap();
        assert!(
            seen.await
                .unwrap()
                .starts_with("PUT /api/timers/3 HTTP/1.1")
        );

        let (to, seen) = serve("HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n[]").await;
        assert_eq!(list_timers(&build().unwrap(), &to).await, Ok(vec![]));
        assert!(seen.await.unwrap().starts_with("GET /api/timers HTTP/1.1"));

        let (to, seen) = serve("HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n[]").await;
        assert_eq!(delete_timer(&build().unwrap(), &to, 3).await, Ok(vec![]));
        assert!(
            seen.await
                .unwrap()
                .starts_with("DELETE /api/timers/3 HTTP/1.1")
        );
    }

    #[tokio::test]
    async fn keeps_the_error_code_of_the_server() {
        let (to, _) = serve(
            "HTTP/1.1 503 X\r\nconnection: close\r\n\r\n{\"code\":\"light_offline\",\"message\":\"m\"}",
        )
        .await;
        let error = list_lights(&build().unwrap(), &to).await.unwrap_err();
        assert_eq!(error, AppError::new("light_offline", "m"));
    }

    #[tokio::test]
    async fn does_not_follow_redirects() {
        let (elsewhere, seen) = serve("HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n[]").await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let to = Connection::new(&listener.local_addr().unwrap().to_string(), "s3cret").unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 2048]).await;
            let reply = format!(
                "HTTP/1.1 302 Found\r\nlocation: {}/api/lights\r\nconnection: close\r\n\r\n",
                elsewhere.address
            );
            stream.write_all(reply.as_bytes()).await.unwrap();
        });
        let error = list_lights(&build().unwrap(), &to).await.unwrap_err();
        assert_eq!(error.code, "internal");
        assert!(!seen.is_finished());
    }

    #[tokio::test]
    async fn reports_an_unreachable_server_without_its_address() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        drop(listener);
        let to = Connection::new(&address, "s3cret").unwrap();
        let error = list_lights(&build().unwrap(), &to).await.unwrap_err();
        assert_eq!(error.code, "server_unreachable");
        assert!(!error.message.contains(&address), "{}", error.message);
    }

    #[test]
    fn public_addresses_behind_a_name_are_dropped() {
        let address = |ip: &str| SocketAddr::new(ip.parse().unwrap(), 0);
        let public = ["93.184.216.34", "2606:4700::1111", "::ffff:8.8.8.8"].map(address);
        assert!(only_local(public.into_iter()).is_err());
        let private = address("192.168.1.10");
        let mixed = public.into_iter().chain([private]);
        assert_eq!(only_local(mixed).unwrap(), [private]);
    }

    #[tokio::test]
    async fn local_names_still_work() {
        let (to, _) = serve("HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n[]").await;
        let port = Url::parse(&to.address).unwrap().port().unwrap();
        let to = Connection::new(&format!("localhost:{port}"), "s3cret").unwrap();
        assert_eq!(list_lights(&build().unwrap(), &to).await, Ok(vec![]));
    }
}
