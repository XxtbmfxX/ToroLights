mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::{FakeBulb, KEY, TUYA_ID, eventually};
use torolights_common::{Link, Power};
use torolights_server::driver::LightDriver;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Alone in its binary because the subscriber is global.
#[tokio::test]
async fn logs_carry_no_key_tuya_id_or_address() {
    let capture = Capture::default();
    let writer = capture.clone();
    torolights_server::logging::init(move || writer.clone());

    let fake = FakeBulb::start("fedcba9876543210").await;
    let light = fake.light();
    eventually("the key is rejected", || {
        light.state().1 == Link::AuthFailed
    })
    .await;
    let _ = light.set_power(Power::On).await;
    fake.stop().await;
    eventually("the link is seen down", || light.state().1 == Link::Offline).await;

    let output = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(
        output.contains("desk"),
        "our own records are present: {output}"
    );
    for secret in [KEY, TUYA_ID, "127.0.0.1"] {
        assert!(!output.contains(secret), "{output}");
    }
}
