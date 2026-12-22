//! PipeWire's graph, polled with `pw-dump`: a running audio capture stream names who records the
//! microphone, and a running video capture stream is a screen share or a camera.

use crate::platform::{MicUser, Signals};
use serde_json::Value;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(3);
/// A `pw-dump` that hangs leaves the last answer this old, which then no longer counts.
const STALE: Duration = Duration::from_secs(15);

static LATEST: Mutex<Option<(Instant, Result<Signals, String>)>> = Mutex::new(None);

/// The latest poll. A `pw-dump` that runs for each break tick would spawn a process every second.
pub fn signals() -> Result<Signals, String> {
    static POLL: Once = Once::new();
    POLL.call_once(|| {
        std::thread::spawn(|| {
            loop {
                let signals = dump();
                *LATEST.lock().unwrap() = Some((Instant::now(), signals));
                std::thread::sleep(EVERY);
            }
        });
    });
    match &*LATEST.lock().unwrap() {
        Some((at, signals)) if at.elapsed() < STALE => signals.clone(),
        Some(_) => Err("pw-dump stopped answering".into()),
        None => Err("pw-dump has not answered yet".into()),
    }
}

fn dump() -> Result<Signals, String> {
    let output = Command::new("pw-dump")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("can't run pw-dump: {e}"))?;
    if !output.status.success() {
        return Err(format!("pw-dump failed: {}", output.status));
    }
    parse(&output.stdout)
}

fn parse(json: &[u8]) -> Result<Signals, String> {
    let objects: Vec<Value> =
        serde_json::from_slice(json).map_err(|e| format!("can't read pw-dump: {e}"))?;
    let props = |object: &Value| {
        object
            .pointer("/info/props")
            .cloned()
            .unwrap_or(Value::Null)
    };
    let text = |props: &Value, key: &str| props.get(key).and_then(Value::as_str).map(str::to_owned);
    // PipeWire writes ids and pids as numbers or strings.
    let int = |props: &Value, key: &str| {
        props
            .get(key)
            .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
    };
    let clients: HashMap<i64, Value> = objects
        .iter()
        .filter(|o| o["type"] == "PipeWire:Interface:Client")
        .filter_map(|o| Some((o["id"].as_i64()?, props(o))))
        .collect();
    let mut signals = Signals::default();
    for node in objects
        .iter()
        .filter(|o| o["type"] == "PipeWire:Interface:Node")
        .filter(|o| o.pointer("/info/state").and_then(Value::as_str) == Some("running"))
    {
        let node_props = props(node);
        let class = text(&node_props, "media.class").unwrap_or_default();
        let name = text(&node_props, "node.name").unwrap_or_default();
        // xdg-desktop-portal-hyprland's screen cast source.
        if class == "Stream/Input/Video" || name.starts_with("xdph-streaming-") {
            signals.sharing = true;
        }
        // A stream recording an output's monitor, such as a meeting recorder's, is no microphone.
        let monitor = node_props
            .get("stream.capture.sink")
            .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
        if class != "Stream/Input/Audio" || monitor {
            continue;
        }
        let client = int(&node_props, "client.id")
            .and_then(|id| clients.get(&id))
            .unwrap_or(&Value::Null);
        let either = |key: &str| text(&node_props, key).or_else(|| text(client, key));
        let app = either("application.name");
        let id = either("application.process.binary")
            .or_else(|| app.clone())
            .unwrap_or(name);
        signals.mic.push(MicUser {
            name: app.unwrap_or_else(|| id.clone()),
            id,
            pid: int(&node_props, "application.process.id")
                .or_else(|| int(client, "application.process.id"))
                .unwrap_or(0) as i32,
        });
    }
    Ok(signals)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Signals {
        let path = format!(
            "{}/src/platform/linux/fixtures/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        parse(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn idle_graph_is_free() {
        assert_eq!(fixture("pw-dump-idle"), Signals::default());
    }

    #[test]
    fn a_call_records_the_microphone_and_a_monitor_capture_does_not() {
        assert_eq!(
            fixture("pw-dump-call"),
            Signals {
                mic: vec![
                    MicUser {
                        id: "zoom".into(),
                        name: "ZOOM VoiceEngine".into(),
                        pid: 4120,
                    },
                    MicUser {
                        id: "chromium".into(),
                        name: "Chromium".into(),
                        pid: 3377,
                    },
                ],
                camera: false,
                sharing: false,
            }
        );
    }

    #[test]
    fn a_hyprland_screen_cast_is_sharing() {
        assert_eq!(
            fixture("pw-dump-share"),
            Signals {
                mic: Vec::new(),
                camera: false,
                sharing: true,
            }
        );
    }

    #[test]
    fn output_that_is_not_pw_dump_json_fails() {
        assert_eq!(
            parse(b"Error: failed to connect"),
            Err("can't read pw-dump: expected value at line 1 column 1".into())
        );
    }
}
