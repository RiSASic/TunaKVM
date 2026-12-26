//! A small, allowlisted JSONL trace that also works when the UI owns stdout.
use serde_json::{json, Map, Value};
use std::{io::Write, time::SystemTime};
use tracing::field::{Field, Visit};
use tracing_appender::{
    non_blocking::{NonBlocking, WorkerGuard},
    rolling::{RollingFileAppender, Rotation},
};
use tracing_subscriber::Layer;

pub struct Diagnostics(NonBlocking);

pub fn open(worker: bool) -> anyhow::Result<(Diagnostics, WorkerGuard)> {
    let dir = if worker {
        std::path::PathBuf::from(
            std::env::var_os("ProgramData")
                .ok_or_else(|| anyhow::anyhow!("ProgramData unavailable"))?,
        )
        .join("TunaKVM/logs")
        .join(tunakvm_platform::windows::ipc::current_sid()?)
    } else {
        std::path::PathBuf::from(
            std::env::var_os("LOCALAPPDATA")
                .ok_or_else(|| anyhow::anyhow!("missing local application directory"))?,
        )
        .join("TunaKVM/Diagnostics")
    };
    std::fs::create_dir_all(&dir)?;
    let log = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("health")
        .filename_suffix("jsonl")
        .max_log_files(5)
        .build(dir)?;
    let (writer, guard) = tracing_appender::non_blocking(log);
    Ok((Diagnostics(writer), guard))
}
#[derive(Default)]
struct Fields(Map<String, Value>);
impl Visit for Fields {
    fn record_str(&mut self, f: &Field, v: &str) {
        if matches!(f.name(), "event" | "reason")
            && v.len() <= 96
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" _-".contains(&b))
        {
            self.0.insert(f.name().into(), v.into());
        }
    }
    fn record_u64(&mut self, f: &Field, v: u64) {
        self.0.insert(f.name().into(), v.into());
    }
    fn record_i64(&mut self, f: &Field, v: i64) {
        self.0.insert(f.name().into(), v.into());
    }
    fn record_bool(&mut self, f: &Field, v: bool) {
        self.0.insert(f.name().into(), v.into());
    }
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}
impl<S: tracing::Subscriber> Layer<S> for Diagnostics {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().fields().field("event").is_none() {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let Some(name) = fields.0.get("event").and_then(Value::as_str) else {
            return;
        };
        if ![
            "audio_",
            "input_",
            "native_input_",
            "injected_",
            "inject_",
            "focus_",
            "debug_watchdog",
            "clipboard_",
            "slow_hook",
            "hook_",
            "watchdog_",
            "topology_",
            "daemon_ready",
            "daemon_exit",
            "connected",
            "disconnected",
            "session_preempted",
        ]
        .iter()
        .any(|p| name.starts_with(p))
        {
            return;
        }
        fields.0.insert(
            "ms".into(),
            json!(SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()),
        );
        fields.0.insert("pid".into(), std::process::id().into());
        fields
            .0
            .insert("level".into(), event.metadata().level().as_str().into());
        if let Ok(mut bytes) = serde_json::to_vec(&fields.0) {
            bytes.push(b'\n');
            let _ = self.0.clone().write_all(&bytes);
        }
    }
}
