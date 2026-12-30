use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use torolights_common::{Attributes, LightState, Link, Power};
use torolights_server::api::{LightEntry, router, router_saving};
use torolights_server::driver::{DriverError, LightDriver, SetStateFuture};
use torolights_server::secrets::{LightSecret, Secret, Secrets, Store};
use torolights_server::simulated;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

struct Failing(DriverError);

impl LightDriver for Failing {
    fn state(&self) -> (Option<Power>, Link) {
        (None, Link::Offline)
    }
    fn attributes(&self) -> Attributes {
        Attributes::default()
    }
    fn set_state(&self, _: LightState) -> SetStateFuture<'_> {
        Box::pin(async { Err(self.0) })
    }
}

fn app() -> Router {
    router(Secret::new(TOKEN), simulated::lights())
}

fn request(method: &str, uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_owned()))
        .unwrap()
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    assert!(
        !response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&body).unwrap_or_else(|_| panic!("not JSON: {body:?}")),
    )
}

fn assert_error((status, body): (StatusCode, Value), expected: u16, code: &str) {
    assert_eq!(
        (status.as_u16(), &body["code"]),
        (expected, &json!(code)),
        "{body}"
    );
    assert!(body["message"].is_string());
    assert_eq!(body.as_object().unwrap().len(), 2);
}

fn simulated_view(id: &str, name: &str, power: &str) -> Value {
    json!({"id": id, "name": name, "power": power, "link": "online", "brightness": 100,
           "temperature": 50, "color": {"hue": 0, "saturation": 100}, "mode": "white"})
}

#[tokio::test]
async fn health_needs_no_token() {
    let request = Request::get("/api/health").body(Body::empty()).unwrap();
    let (status, body) = send(&app(), request).await;
    assert_eq!(status, 200);
    assert_eq!(body, json!({"name": "torolights", "version": "0.1.0"}));
}

#[tokio::test]
async fn everything_else_needs_the_exact_token() {
    let wrong = format!("Bearer {}", TOKEN.replace('0', "1"));
    let prefix = format!("Bearer {}", &TOKEN[..31]);
    let bad = [
        None,
        Some(TOKEN),
        Some("Bearer "),
        Some(&wrong),
        Some(&prefix),
    ];
    for auth in bad {
        for (method, uri) in [
            ("GET", "/api/lights"),
            ("PUT", "/api/lights/escritorio/power"),
            ("DELETE", "/api/lights"),
            ("GET", "/nope"),
        ] {
            let mut request = Request::builder().method(method).uri(uri);
            if let Some(auth) = auth {
                request = request.header(header::AUTHORIZATION, auth);
            }
            let request = request.body(Body::empty()).unwrap();
            assert_error(send(&app(), request).await, 401, "unauthorized");
        }
    }
}

#[tokio::test]
async fn lists_and_switches_simulated_lights() {
    let app = app();
    let desk = |power| simulated_view("escritorio", "Escritorio", power);
    let velador = simulated_view("velador", "Velador", "off");

    let (status, body) = send(&app, request("GET", "/api/lights", "")).await;
    assert_eq!(
        (status.as_u16(), body),
        (200, json!([desk("off"), velador]))
    );

    let put = request("PUT", "/api/lights/escritorio/power", r#"{"power":"on"}"#);
    let (status, body) = send(&app, put).await;
    assert_eq!((status.as_u16(), body), (200, desk("on")));

    let (_, body) = send(&app, request("GET", "/api/lights", "")).await;
    assert_eq!(body, json!([desk("on"), velador]));
}

#[tokio::test]
async fn invalid_requests_use_the_error_shape() {
    let app = app();
    let power = "/api/lights/escritorio/power";
    for body in ["", "{", "[]", r#"{"power":"toggle"}"#, r#"{"power":null}"#] {
        assert_error(
            send(&app, request("PUT", power, body)).await,
            400,
            "bad_request",
        );
    }
    let mut untyped = request("PUT", power, r#"{"power":"on"}"#);
    untyped.headers_mut().remove(header::CONTENT_TYPE);
    assert_error(send(&app, untyped).await, 400, "bad_request");

    let unknown = request("PUT", "/api/lights/nope/power", r#"{"power":"on"}"#);
    assert_error(send(&app, unknown).await, 404, "light_not_found");
    let bad_id = request("PUT", "/api/lights/%ff/power", r#"{"power":"on"}"#);
    assert_error(send(&app, bad_id).await, 400, "bad_request");
    assert_error(
        send(&app, request("GET", "/nope", "")).await,
        404,
        "bad_request",
    );
    assert_error(
        send(&app, request("POST", power, "")).await,
        405,
        "bad_request",
    );
    assert_error(
        send(&app, request("POST", "/api/health", "")).await,
        405,
        "bad_request",
    );
}

#[tokio::test]
async fn driver_errors_map_to_the_contract() {
    for (error, status, code) in [
        (DriverError::Offline, 503, "light_offline"),
        (DriverError::AuthFailed, 502, "light_auth_failed"),
        (DriverError::NotConfirmed, 504, "not_confirmed"),
    ] {
        let light = LightEntry {
            id: "desk".into(),
            name: "Desk".into(),
            driver: Box::new(Failing(error)),
        };
        let app = router(Secret::new(TOKEN), vec![light]);
        let put = request("PUT", "/api/lights/desk/power", r#"{"power":"on"}"#);
        assert_error(send(&app, put).await, status, code);
        let (_, body) = send(&app, request("GET", "/api/lights", "")).await;
        assert_eq!(body[0]["power"], Value::Null);
    }
}

mod common;

#[tokio::test]
async fn responses_never_reveal_the_tuya_id_address_or_key() {
    let fake = common::FakeBulb::start(common::KEY).await;
    let entry = LightEntry {
        id: "desk".into(),
        name: "Desk".into(),
        driver: Box::new(fake.light()),
    };
    let app = router(Secret::new(TOKEN), vec![entry]);
    let put = || request("PUT", "/api/lights/desk/power", r#"{"power":"on"}"#);

    let mut bodies = vec![send(&app, put()).await.1]; // still connecting
    for _ in 0..100 {
        let (_, body) = send(&app, request("GET", "/api/lights", "")).await;
        let online = body[0]["link"] == "online";
        bodies.push(body);
        if online {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let (status, body) = send(&app, put()).await;
    assert_eq!(status, 200, "{body}");
    bodies.push(body);
    fake.stop().await;
    bodies.push(send(&app, put()).await.1);

    for body in bodies {
        let text = body.to_string();
        for secret in [common::TUYA_ID, common::KEY, "127.0.0.1", TOKEN] {
            assert!(!text.contains(secret), "{text}");
        }
    }
}

#[tokio::test]
async fn renames_a_light_keeping_its_id() {
    let app = app();
    let name = "/api/lights/escritorio/name";
    let (status, body) = send(&app, request("PUT", name, r#"{"name":"  Sofá "}"#)).await;
    let renamed = simulated_view("escritorio", "Sofá", "off");
    assert_eq!((status.as_u16(), &body), (200, &renamed));
    let (_, body) = send(&app, request("GET", "/api/lights", "")).await;
    assert_eq!(body[0], renamed);

    for bad in [r#"{"name":"  "}"#, r#"{"name":"a\nb"}"#] {
        assert_error(
            send(&app, request("PUT", name, bad)).await,
            400,
            "invalid_name",
        );
    }
    for bad in ["", "{}", r#"{"name":1}"#] {
        assert_error(
            send(&app, request("PUT", name, bad)).await,
            400,
            "bad_request",
        );
    }
    let unknown = request("PUT", "/api/lights/nope/name", r#"{"name":"x"}"#);
    assert_error(send(&app, unknown).await, 404, "light_not_found");
    let mut anonymous = request("PUT", name, r#"{"name":"x"}"#);
    anonymous.headers_mut().remove(header::AUTHORIZATION);
    assert_error(send(&app, anonymous).await, 401, "unauthorized");
    let (_, body) = send(&app, request("GET", "/api/lights", "")).await;
    assert_eq!(body[0], renamed);
}

#[tokio::test]
async fn a_name_is_saved_in_the_secrets_file_and_kept_only_if_saved() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let saved = LightSecret {
        id: "escritorio".into(),
        name: "Escritorio".into(),
        tuya_id: Secret::new("tuya"),
        key: Secret::new("0123456789abcdef"),
        ip: None,
        version: None,
        power_dp: 20,
    };
    let secrets = Secrets {
        token: None,
        lights: vec![saved.clone()],
    };
    store.save(&secrets).unwrap();
    let token = store.token(false).unwrap();
    let app = router_saving(Secret::new(TOKEN), simulated::lights(), store);

    let put = request("PUT", "/api/lights/escritorio/name", r#"{"name":"Sofá"}"#);
    assert_eq!(send(&app, put).await.0, 200);
    let after = Store::new(dir.path()).load().unwrap();
    assert_eq!(
        after.lights,
        [LightSecret {
            name: "Sofá".into(),
            ..saved
        }]
    );
    assert_eq!(after.token, Some(token));

    // "velador" is not in the file, so it cannot be saved.
    let put = request("PUT", "/api/lights/velador/name", r#"{"name":"Cama"}"#);
    assert_error(send(&app, put).await, 500, "internal");
    let (_, body) = send(&app, request("GET", "/api/lights", "")).await;
    assert_eq!(body[1]["name"], "Velador");
}

#[tokio::test]
async fn changes_part_of_the_state_of_a_light() {
    let app = app();
    let state = "/api/lights/escritorio/state";
    let body = r#"{"color":{"hue":200,"saturation":40},"brightness":30}"#;
    let (status, light) = send(&app, request("PUT", state, body)).await;
    let mut expected = simulated_view("escritorio", "Escritorio", "off");
    expected["brightness"] = json!(30);
    expected["color"] = json!({"hue": 200, "saturation": 40});
    expected["mode"] = json!("color");
    assert_eq!((status.as_u16(), &light), (200, &expected));
    let (_, lights) = send(&app, request("GET", "/api/lights", "")).await;
    assert_eq!(lights[0], expected);

    for bad in [
        "",
        "{}",
        r#"{"brightness":0}"#,
        r#"{"brightness":1000}"#,
        r#"{"dps":{"22":1}}"#,
        r#"{"temperature":1,"color":{"hue":1,"saturation":1}}"#,
    ] {
        assert_error(
            send(&app, request("PUT", state, bad)).await,
            400,
            "bad_request",
        );
    }
    let unknown = request("PUT", "/api/lights/nope/state", r#"{"power":"on"}"#);
    assert_error(send(&app, unknown).await, 404, "light_not_found");
    let mut anonymous = request("PUT", state, r#"{"power":"on"}"#);
    anonymous.headers_mut().remove(header::AUTHORIZATION);
    assert_error(send(&app, anonymous).await, 401, "unauthorized");
}

#[tokio::test]
async fn an_unsupported_change_has_its_own_code() {
    let light = LightEntry {
        id: "desk".into(),
        name: "Desk".into(),
        driver: Box::new(Failing(DriverError::Unsupported)),
    };
    let app = router(Secret::new(TOKEN), vec![light]);
    let put = request("PUT", "/api/lights/desk/state", r#"{"brightness":5}"#);
    assert_error(send(&app, put).await, 400, "unsupported");
}

async fn scene_names(app: &Router) -> Vec<String> {
    let (status, body) = send(app, request("GET", "/api/scenes", "")).await;
    assert_eq!(status, 200);
    let scenes = body.as_array().unwrap().iter();
    scenes.map(|s| s["name"].as_str().unwrap().into()).collect()
}

#[tokio::test]
async fn offers_three_scenes_and_one_saved_from_a_light() {
    let dir = tempfile::tempdir().unwrap();
    let router = || {
        let store = Store::new(dir.path());
        router_saving(Secret::new(TOKEN), simulated::lights(), store)
    };
    let app = router();
    assert_eq!(scene_names(&app).await, ["Lectura", "Cine", "Dormir"]);

    let put = request(
        "PUT",
        "/api/lights/velador/state",
        r#"{"power":"on","brightness":40,"temperature":10}"#,
    );
    assert_eq!(send(&app, put).await.0, 200);
    let save = request("PUT", "/api/scenes/custom", r#"{"light":"velador"}"#);
    let (status, scene) = send(&app, save).await;
    let expected = json!({"id": "custom", "name": "Mi escena",
        "state": {"power": "on", "brightness": 40, "temperature": 10, "mode": "white"}});
    assert_eq!((status.as_u16(), &scene), (200, &expected));

    // Kept across restarts, without touching the secrets.
    let (_, body) = send(&router(), request("GET", "/api/scenes", "")).await;
    assert_eq!(body[3], expected);
    assert!(!dir.path().join("secrets.toml").exists());

    let unknown = request("PUT", "/api/scenes/custom", r#"{"light":"nope"}"#);
    assert_error(send(&app, unknown).await, 404, "light_not_found");
    let mut anonymous = request("GET", "/api/scenes", "");
    anonymous.headers_mut().remove(header::AUTHORIZATION);
    assert_error(send(&app, anonymous).await, 401, "unauthorized");
}
