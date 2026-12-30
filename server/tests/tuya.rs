mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};

use common::{FakeBulb, KEY, connect, eventually};
use rustuya_core::{CommandType, frame};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use torolights_common::{Attributes, Color, LightState, Link, Mode, Power};
use torolights_server::driver::{DriverError, LightDriver};
use torolights_server::import::merge;
use torolights_server::secrets::Secrets;
use torolights_server::tuya::{TuyaLight, connect_lights};

const OTHER_KEY: &str = "fedcba9876543210";

async fn ready(light: &TuyaLight, power: Power) {
    eventually("the light reports its state", || {
        light.state() == (Some(power), Link::Online)
    })
    .await;
}

async fn dead_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}

#[tokio::test]
async fn on_and_off_succeed_once_the_bulb_reports_them() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;

    for power in [Power::On, Power::Off] {
        light.set_power(power).await.unwrap();
        assert_eq!(fake.bulb.on.load(SeqCst), power == Power::On);
        assert_eq!(light.state(), (Some(power), Link::Online));
    }
    assert_eq!(fake.bulb.connections.load(SeqCst), 1);
}

#[tokio::test]
async fn a_change_made_elsewhere_is_picked_up() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    fake.bulb.switch(true);
    ready(&light, Power::On).await;
}

#[tokio::test]
async fn silent_bulb_is_not_confirmed_within_a_second() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    fake.bulb.silent.store(true, SeqCst);

    let start = Instant::now();
    assert_eq!(
        light.set_power(Power::On).await,
        Err(DriverError::NotConfirmed)
    );
    assert!(
        start.elapsed() < Duration::from_millis(1300),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(light.state().0, Some(Power::Off));
}

#[tokio::test]
async fn the_cached_state_never_confirms_a_command() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    fake.bulb.silent.store(true, SeqCst);
    assert_eq!(
        light.set_power(Power::Off).await,
        Err(DriverError::NotConfirmed)
    );
}

#[tokio::test]
async fn a_cached_equal_state_is_still_sent_and_confirmed_by_the_bulb() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    // Changed behind our back, without a push reaching us.
    fake.bulb.on.store(true, SeqCst);
    light.set_power(Power::Off).await.unwrap();
    assert!(!fake.bulb.on.load(SeqCst));
    // And when nothing changes the bulb pushes nothing, yet this is confirmed.
    light.set_power(Power::Off).await.unwrap();
    assert_eq!(fake.bulb.received(), [false, false]);
}

#[tokio::test]
async fn a_bulb_reporting_the_opposite_state_is_not_confirmed() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    fake.bulb.stubborn.store(true, SeqCst);
    assert_eq!(
        light.set_power(Power::On).await,
        Err(DriverError::NotConfirmed)
    );
}

#[tokio::test]
async fn dead_port_is_offline_quickly() {
    let light = connect(dead_port().await, KEY, "3.3");
    let start = Instant::now();
    assert_eq!(light.set_power(Power::On).await, Err(DriverError::Offline));
    assert!(start.elapsed() < Duration::from_millis(300));
    assert_eq!(light.state(), (None, Link::Offline));
}

#[tokio::test]
async fn a_command_that_failed_offline_is_not_executed_after_reconnecting() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    let (bulb, addr) = fake.stop().await;
    eventually("the link is seen down", || light.state().1 == Link::Offline).await;
    assert_eq!(light.set_power(Power::On).await, Err(DriverError::Offline));

    let fake = FakeBulb::serve(bulb, addr, KEY).await;
    ready(&light, Power::Off).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake.bulb.received(), [] as [bool; 0]);
    // The recovered link works.
    light.set_power(Power::On).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_racing_a_dropped_link_are_not_executed_after_reconnecting() {
    let fake = FakeBulb::start(KEY).await;
    let light = Arc::new(fake.light());
    ready(&light, Power::Off).await;

    let sender = tokio::spawn({
        let light = light.clone();
        async move {
            // Until the drop has certainly been noticed.
            while light.set_power(Power::On).await != Err(DriverError::Offline) {}
        }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    let (bulb, addr) = fake.stop().await;
    sender.await.unwrap();

    bulb.switch(false);
    let fake = FakeBulb::serve(bulb, addr, KEY).await;
    ready(&light, Power::Off).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let commands = fake.bulb.commands.lock().unwrap();
    assert!(!commands.is_empty(), "the race was exercised");
    assert!(commands.iter().all(|c| c.0 == 1), "{commands:?}");
}

#[tokio::test]
async fn wrong_key_is_an_auth_failure_and_not_offline() {
    let fake = FakeBulb::start(OTHER_KEY).await;
    let light = fake.light();
    eventually("the rejection is seen", || {
        light.state().1 == Link::AuthFailed
    })
    .await;
    assert_eq!(
        light.set_power(Power::On).await,
        Err(DriverError::AuthFailed)
    );

    fake.stop().await;
    eventually("an unplugged bulb is offline again", || {
        light.state().1 == Link::Offline
    })
    .await;
}

#[tokio::test]
async fn v34_rejected_handshake_is_an_auth_failure() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0; 512]).await;
            let reply = frame::pack_55aa(
                1,
                CommandType::SessKeyNegResp as u32,
                &[0; 68],
                frame::Integrity::Hmac(OTHER_KEY.as_bytes()),
            );
            let _ = socket.write_all(&reply).await;
            let _ = socket.read(&mut [0; 512]).await;
        }
    });
    let light = connect(port, KEY, "3.4");
    eventually("the rejection is seen", || {
        light.state().1 == Link::AuthFailed
    })
    .await;
    assert_eq!(
        light.set_power(Power::On).await,
        Err(DriverError::AuthFailed)
    );
}

#[tokio::test]
async fn v34_unanswered_handshake_is_an_auth_failure() {
    // Accepted by the backlog, never answered.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let light = connect(listener.local_addr().unwrap().port(), KEY, "3.4");
    eventually("the handshake is given up", || {
        light.state().1 == Link::AuthFailed
    })
    .await;
}

#[tokio::test]
async fn device22_firmware_is_not_mistaken_for_a_wrong_key() {
    let fake = FakeBulb::start(KEY).await;
    fake.bulb.device22.store(true, SeqCst);
    let light = fake.light();
    ready(&light, Power::Off).await;
    light.set_power(Power::Off).await.unwrap();
}

#[tokio::test]
async fn opposite_commands_are_serialised_and_the_last_wins() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    fake.bulb.delay_ms.store(100, SeqCst);

    let (first, second, third) = tokio::join!(
        light.set_power(Power::On),
        light.set_power(Power::Off),
        light.set_power(Power::On),
    );
    assert_eq!((first, second, third), (Ok(()), Ok(()), Ok(())));
    assert_eq!(fake.bulb.received(), [true, false, true]);
    assert_eq!(light.state().0, Some(Power::On));
}

#[tokio::test]
async fn the_last_command_wins_even_if_the_first_is_never_confirmed() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    fake.bulb.silent.store(true, SeqCst);

    let start = Instant::now();
    let _ = tokio::join!(light.set_power(Power::On), light.set_power(Power::Off));
    assert!(start.elapsed() < Duration::from_millis(1300));
    eventually("both arrive in order", || {
        fake.bulb.received() == [true, false]
    })
    .await;
}

#[tokio::test]
async fn a_slow_bulb_does_not_delay_another() {
    let (slow, fast) = (FakeBulb::start(KEY).await, FakeBulb::start(KEY).await);
    let (slow_light, fast_light) = (slow.light(), fast.light());
    ready(&slow_light, Power::Off).await;
    ready(&fast_light, Power::Off).await;
    slow.bulb.silent.store(true, SeqCst);

    let (slow_result, fast_time) = tokio::join!(slow_light.set_power(Power::On), async {
        let start = Instant::now();
        fast_light.set_power(Power::On).await.unwrap();
        start.elapsed()
    });
    assert_eq!(slow_result, Err(DriverError::NotConfirmed));
    assert!(fast_time < Duration::from_millis(500), "{fast_time:?}");
}

#[tokio::test]
async fn an_abandoned_command_leaves_the_light_usable() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    fake.bulb.silent.store(true, SeqCst);
    let abandoned = light.set_power(Power::On);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), abandoned)
            .await
            .is_err()
    );

    fake.bulb.silent.store(false, SeqCst);
    light.set_power(Power::Off).await.unwrap();
    assert_eq!(light.state(), (Some(Power::Off), Link::Online));
}

#[tokio::test]
async fn one_unreadable_reply_does_not_lock_the_light() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    fake.bulb.garble.store(true, SeqCst);
    fake.bulb.switch(true);
    eventually("the unreadable reply is seen", || {
        light.state().1 == Link::AuthFailed
    })
    .await;
    eventually("the light recovers by itself", || {
        light.state() == (Some(Power::On), Link::Online)
    })
    .await;
}

#[tokio::test]
async fn one_unusable_light_does_not_stop_the_rest() {
    let mut secrets = Secrets::default();
    let json = r#"[{"name":"A","id":"a1","key":"0123456789abcdef","ip":"127.0.0.1","version":"3.3"},
                   {"name":"B","id":"b1","key":"0123456789abcdef","ip":"127.0.0.1","version":"3.3"}]"#;
    merge(&mut secrets, json).unwrap();
    secrets.lights[0].version = Some("9.9".into());
    let ids: Vec<_> = connect_lights(&secrets.lights, None)
        .into_iter()
        .map(|l| l.id)
        .collect();
    assert_eq!(ids, ["b"]);
}

const RED_HALF: Color = Color {
    hue: 0,
    saturation: 100,
};

async fn colour_light() -> (FakeBulb, TuyaLight) {
    let fake = FakeBulb::start(KEY).await;
    fake.bulb.colour_bulb();
    let light = fake.light();
    eventually("the light reports its data points", || {
        light.attributes().color.is_some()
    })
    .await;
    (fake, light)
}

fn change(value: serde_json::Value) -> LightState {
    serde_json::from_value(value).unwrap()
}

#[tokio::test]
async fn capabilities_come_from_the_reported_data_points() {
    let (_fake, light) = colour_light().await;
    assert_eq!(
        light.attributes(),
        Attributes {
            brightness: Some(50),
            temperature: Some(50),
            color: Some(RED_HALF),
            mode: Some(Mode::White),
        }
    );
}

#[tokio::test]
async fn unexpected_values_are_tolerated() {
    let fake = FakeBulb::start(KEY).await;
    *fake.bulb.extra.lock().unwrap() =
        json!({"21": "scene", "22": "high", "23": 9999, "24": "nonsense"})
            .as_object()
            .unwrap()
            .clone();
    let light = fake.light();
    ready(&light, Power::Off).await;
    let only_temperature = Attributes {
        temperature: Some(100),
        ..Attributes::default()
    };
    assert_eq!(light.attributes(), only_temperature);
}

#[tokio::test]
async fn a_bulb_without_those_data_points_refuses_them() {
    let fake = FakeBulb::start(KEY).await;
    let light = fake.light();
    ready(&light, Power::Off).await;
    assert_eq!(light.attributes(), Attributes::default());
    for bad in [
        json!({"brightness": 10, "power": "on"}),
        json!({"temperature": 10}),
        json!({"color": {"hue": 1, "saturation": 1}}),
    ] {
        assert_eq!(
            light.set_state(change(bad)).await,
            Err(DriverError::Unsupported)
        );
    }
    assert!(fake.bulb.writes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn white_and_colour_changes_are_written_and_confirmed() {
    let (fake, light) = colour_light().await;

    light
        .set_state(change(
            json!({"brightness": 80, "temperature": 20, "power": "on"}),
        ))
        .await
        .unwrap();
    assert_eq!(
        fake.bulb.writes.lock().unwrap().last().unwrap(),
        &json!({"20": true, "21": "white", "22": 800, "23": 200})
    );

    // Switching to colour keeps the brightness in use.
    light
        .set_state(change(json!({"color": {"hue": 240, "saturation": 50}})))
        .await
        .unwrap();
    assert_eq!(fake.bulb.dp("21"), "colour");
    assert_eq!(fake.bulb.dp("24"), "00f001f40320");

    // In colour mode brightness is the colour's value.
    light
        .set_state(change(json!({"brightness": 1})))
        .await
        .unwrap();
    assert_eq!(fake.bulb.dp("24"), "00f001f4000a");
    assert_eq!(fake.bulb.dp("22"), 800);
    assert_eq!(light.attributes().brightness, Some(1));
    assert_eq!(light.attributes().mode, Some(Mode::Color));

    light
        .set_state(change(json!({"mode": "white"})))
        .await
        .unwrap();
    assert_eq!(fake.bulb.dp("21"), "white");
    assert_eq!(light.attributes().brightness, Some(80));
}

#[tokio::test]
async fn an_unchanged_value_is_confirmed_by_asking() {
    let (_fake, light) = colour_light().await;
    light
        .set_state(change(json!({"brightness": 50})))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_change_the_bulb_ignores_is_not_confirmed() {
    let (fake, light) = colour_light().await;
    fake.bulb.stubborn.store(true, SeqCst);
    assert_eq!(
        light.set_state(change(json!({"brightness": 90}))).await,
        Err(DriverError::NotConfirmed)
    );
    assert_eq!(light.attributes().brightness, Some(50));
}

#[tokio::test]
async fn device22_firmware_is_asked_for_the_colour_data_points_too() {
    let fake = FakeBulb::start(KEY).await;
    fake.bulb.colour_bulb();
    fake.bulb.device22.store(true, SeqCst);
    let light = fake.light();
    eventually("the light reports its data points", || {
        light.attributes().temperature == Some(50)
    })
    .await;
    light
        .set_state(change(json!({"temperature": 50})))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_sync_frame_is_written_without_waiting_for_confirmation() {
    let fake = FakeBulb::start(KEY).await;
    fake.bulb.colour_bulb();
    let light = fake.light();
    ready(&light, Power::Off).await;
    eventually("the colour is known", || light.attributes().color.is_some()).await;
    fake.bulb.silent.store(true, SeqCst);

    let started = Instant::now();
    light
        .send_frame(LightState {
            power: Some(Power::On),
            brightness: Some(30),
            color: Some(Color {
                hue: 120,
                saturation: 90,
            }),
            mode: Some(Mode::Color),
            temperature: None,
        })
        .await;
    assert!(started.elapsed() < Duration::from_millis(500));
    eventually("the bulb receives the frame", || {
        fake.bulb
            .writes
            .lock()
            .unwrap()
            .iter()
            .any(|w| w["24"] == json!("00780384012c") && w["21"] == json!("colour"))
    })
    .await;
}
