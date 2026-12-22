//! PipeWire's graph, read with `pw-dump` whenever breaks need it: a running audio capture stream
//! names who records the microphone, and running video is a camera or a screen capture.
//!
//! X11 apps capture the screen without PipeWire (Zoom and Teams use XShm there), so on X11 only
//! the microphone and camera hold breaks.

use crate::platform::{MicUser, Signals};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// PipeWire answers in milliseconds; a `pw-dump` stuck on it counts as failed detection.
const TIMEOUT: Duration = Duration::from_secs(1);

pub fn signals() -> Result<Signals, String> {
    parse(&run(&mut Command::new("pw-dump"))?)
}

/// The command's output. One that fails or outlives `TIMEOUT` is an error, killed and reaped.
fn run(command: &mut Command) -> Result<Vec<u8>, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let late = || format!("{name} did not answer within {TIMEOUT:?}");
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("can't run {name}: {e}"))?;
    let deadline = Instant::now() + TIMEOUT;
    // A thread drains the output, which outgrows the pipe's buffer, while this one keeps time.
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = tx.send(stdout.read_to_end(&mut output).map(|_| output));
    });
    let output = rx.recv_timeout(TIMEOUT);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(late());
            }
        }
    };
    if !status.success() {
        return Err(format!("{name} failed: {status}"));
    }
    match output {
        Ok(output) => output.map_err(|e| format!("can't read {name}: {e}")),
        Err(_) => Err(late()),
    }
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
    let of_type = |kind: &'static str| objects.iter().filter(move |o| o["type"] == kind);
    let clients: HashMap<i64, Value> = of_type("PipeWire:Interface:Client")
        .filter_map(|o| Some((o["id"].as_i64()?, props(o))))
        .collect();
    let nodes: HashMap<i64, Value> = of_type("PipeWire:Interface:Node")
        .filter_map(|o| Some((o["id"].as_i64()?, props(o))))
        .collect();
    // Each link's (output node, input node).
    let links: Vec<(i64, i64)> = of_type("PipeWire:Interface:Link")
        .filter_map(|o| {
            Some((
                o.pointer("/info/output-node-id")?.as_i64()?,
                o.pointer("/info/input-node-id")?.as_i64()?,
            ))
        })
        .collect();
    // A V4L2 or libcamera device. Any other video source, such as a portal's screen cast, is a
    // capture.
    let camera = |props: &Value| {
        matches!(
            text(props, "device.api").as_deref(),
            Some("v4l2" | "libcamera")
        )
    };
    let mut signals = Signals::default();
    for node in of_type("PipeWire:Interface:Node")
        .filter(|o| o.pointer("/info/state").and_then(Value::as_str) == Some("running"))
    {
        let node_props = props(node);
        // Apps may qualify a stream's class, as in Stream/Input/Audio/Internal.
        let class = text(&node_props, "media.class").unwrap_or_default();
        let name = text(&node_props, "node.name").unwrap_or_default();
        if class.starts_with("Video/Source") || class.starts_with("Stream/Output/Video") {
            if camera(&node_props) {
                signals.camera = true;
            } else {
                signals.sharing = true;
            }
            continue;
        }
        if class.starts_with("Stream/Input/Video") {
            // An app reading video reads a camera only if every source it reads is one; a source
            // that can't be told apart counts as a screen capture.
            let mut sources = links
                .iter()
                .filter(|&&(_, input)| Some(input) == node["id"].as_i64())
                .map(|(output, _)| nodes.get(output).is_some_and(camera))
                .peekable();
            if sources.peek().is_some() && sources.all(|camera| camera) {
                signals.camera = true;
            } else {
                signals.sharing = true;
            }
            continue;
        }
        // A stream recording an output's monitor, such as a meeting recorder's, is no microphone.
        let monitor = node_props
            .get("stream.capture.sink")
            .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
        if !class.starts_with("Stream/Input/Audio") || monitor {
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
    fn a_camera_in_a_call_is_no_screen_share() {
        assert_eq!(
            fixture("pw-dump-camera"),
            Signals {
                mic: Vec::new(),
                camera: true,
                sharing: false,
            }
        );
    }

    #[test]
    fn video_from_an_unknown_source_counts_as_sharing() {
        let stream = br#"[{"id": 5, "type": "PipeWire:Interface:Node",
            "info": {"state": "running", "props": {"media.class": "Stream/Input/Video"}}}]"#;
        assert_eq!(
            parse(stream),
            Ok(Signals {
                mic: Vec::new(),
                camera: false,
                sharing: true,
            })
        );
    }

    #[test]
    fn a_command_that_hangs_is_killed_and_fails() {
        let start = Instant::now();
        assert_eq!(
            run(Command::new("sleep").arg("10")),
            Err("sleep did not answer within 1s".into())
        );
        assert!(start.elapsed() < Duration::from_secs(3));
        assert!(
            run(&mut Command::new("dwell-no-such-command"))
                .unwrap_err()
                .starts_with("can't run dwell-no-such-command: ")
        );
        assert_eq!(
            run(Command::new("sh").args(["-c", "exit 3"])),
            Err("sh failed: exit status: 3".into())
        );
        // More than a pipe's buffer holds.
        assert_eq!(
            run(Command::new("head").args(["-c", "300000", "/dev/zero"])).map(|out| out.len()),
            Ok(300_000)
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
