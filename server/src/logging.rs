use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

/// Only our own records are enabled, on purpose ignoring `RUST_LOG`: `rustuya` logs Tuya ids
/// at `warn`, addresses at `debug` and decoded frames at `trace`.
pub fn init<W>(writer: W)
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new("off,torolights_server=info"))
        .with_ansi(false)
        .with_writer(writer)
        .init();
}
