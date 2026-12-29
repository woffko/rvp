//! The system's sound through PulseAudio's tools (`pactl`, `parec` from
//! pulseaudio-utils), which PipeWire's pulse server answers too: the
//! default output's master volume and mute (goal L's System Master volume
//! control), and the stream RVP itself plays, for recording it (goal L's
//! Audio Recording). The tools run with the C locale, so their output is
//! the same everywhere, and each call has a time limit.

use std::io::Read as _;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use rvp_app::audio::commands::{SystemVolume, SystemVolumeDone};

/// How long one `pactl` call may take.
const TIMEOUT: Duration = Duration::from_secs(2);
/// The recording's format, which `parec` converts RVP's stream to.
pub const RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;

/// Changes or reads the default output's volume.
///
/// # Errors
/// Fails without `pactl` or a sound server, or when the server refuses.
pub fn change_master(change: SystemVolume) -> Result<SystemVolumeDone, String> {
    match change {
        SystemVolume::MasterStep(_) | SystemVolume::MasterSet(_) => {
            let level = match change {
                SystemVolume::MasterStep(delta) => {
                    let current =
                        volume_percent(&pactl(&["get-sink-volume", "@DEFAULT_SINK@"])?)
                            .ok_or_else(|| "Master volume: pactl gave no volume".to_owned())?;
                    current + delta
                }
                SystemVolume::MasterSet(fraction) => fraction * 100.0,
                SystemVolume::MasterMute | SystemVolume::MasterRead => {
                    unreachable!("handled below")
                }
            }
            .clamp(0.0, 100.0)
            .round();
            pactl(&["set-sink-volume", "@DEFAULT_SINK@", &format!("{level:.0}%")])?;
            Ok(SystemVolumeDone {
                text: Some(format!("Master volume: {level:.0} %")),
                level: Some(level / 100.0),
            })
        }
        SystemVolume::MasterRead => Ok(SystemVolumeDone {
            text: None,
            level: volume_percent(&pactl(&["get-sink-volume", "@DEFAULT_SINK@"])?)
                .map(|percent| percent / 100.0),
        }),
        SystemVolume::MasterMute => {
            let muted = pactl(&["get-sink-mute", "@DEFAULT_SINK@"])?.contains("yes");
            pactl(&[
                "set-sink-mute",
                "@DEFAULT_SINK@",
                if muted { "0" } else { "1" },
            ])?;
            Ok(SystemVolumeDone {
                text: Some(format!(
                    "Master volume: {}",
                    if muted { "on" } else { "mute" }
                )),
                level: None,
            })
        }
    }
}

/// RVP's main core's playback stream (sink input) in process `pid`: the
/// one named [`MAIN_STREAM`] (`audio-client-name`), else its first. The
/// second audio device's stream has a name of its own: by order alone the
/// recording moved to it once mpv opened the main one again (the Linux
/// audit's M15).
///
/// # Errors
/// Fails without `pactl` or a sound server.
pub fn stream_of(pid: u32) -> Result<Option<u32>, String> {
    Ok(stream_in(
        &pactl(&["list", "sink-inputs"])?,
        pid,
        MAIN_STREAM,
    ))
}

/// The main core's `audio-client-name`, which the sound server shows as
/// the stream's program (it was mpv's own "mpv").
pub const MAIN_STREAM: &str = "RVP";
/// The second audio device's core's.
pub const SECOND_STREAM: &str = "RVP (second device)";

/// Starts `parec` on the stream `index`: its standard output is the
/// stream's sound as 32-bit float stereo at [`RATE`].
///
/// # Errors
/// Fails when `parec` cannot start.
pub fn record_stream(index: u32) -> Result<Child, String> {
    Command::new("parec")
        .args([
            &format!("--monitor-stream={index}"),
            "--format=float32le",
            &format!("--rate={RATE}"),
            &format!("--channels={CHANNELS}"),
            "--latency-msec=50",
        ])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Audio recording: parec (pulseaudio-utils): {error}"))
}

/// Runs `pactl` with `args` and returns its output.
fn pactl(args: &[&str]) -> Result<String, String> {
    let mut child = Command::new("pactl")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("pactl (pulseaudio-utils): {error}"))?;
    let mut stdout = child.stdout.take().ok_or("pactl: no output")?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let read = stdout.read_to_string(&mut text);
        drop(sender.send(read.map(|_| text)));
    });
    let text = match receiver.recv_timeout(TIMEOUT) {
        Ok(Ok(text)) => text,
        Ok(Err(error)) => return Err(format!("pactl: {error}")),
        Err(_) => {
            drop(child.kill());
            drop(child.wait());
            return Err("pactl: the sound server did not answer".to_owned());
        }
    };
    let status = child.wait().map_err(|error| format!("pactl: {error}"))?;
    if status.success() {
        Ok(text)
    } else {
        let mut error = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            drop(stderr.read_to_string(&mut error));
        }
        Err(format!("pactl {}: {}", args.join(" "), error.trim()))
    }
}

/// The first channel's percent in `pactl get-sink-volume`'s answer
/// (`Volume: front-left: 32768 /  50% / -18.06 dB, ...`).
fn volume_percent(text: &str) -> Option<f64> {
    let line = text
        .lines()
        .find(|line| line.trim_start().starts_with("Volume:"))?;
    let percent = line.split('/').nth(1)?.trim().strip_suffix('%')?;
    percent.trim().parse().ok()
}

/// The sink input in `pactl list sink-inputs`'s answer of process `pid`
/// whose `application.name` is `name`, else the process's first.
fn stream_in(text: &str, pid: u32, name: &str) -> Option<u32> {
    let wanted = format!("application.process.id = \"{pid}\"");
    let named = format!("application.name = \"{name}\"");
    // Each stream: its index, whether it is the process's, its name's.
    let mut streams: Vec<(u32, bool, bool)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(index) = line.strip_prefix("Sink Input #") {
            if let Ok(index) = index.trim().parse::<u32>() {
                streams.push((index, false, false));
            }
        } else if let Some(stream) = streams.last_mut() {
            stream.1 |= line == wanted;
            stream.2 |= line == named;
        }
    }
    let own = streams.iter().filter(|stream| stream.1);
    own.clone()
        .filter(|stream| stream.2)
        .map(|stream| stream.0)
        .min()
        .or_else(|| own.map(|stream| stream.0).min())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume_is_read_from_the_first_channel() {
        let text = "Volume: front-left: 26214 /  40% / -23.88 dB,   front-right: 26214 /  40% / -23.88 dB\n        balance 0.00\n";
        assert_eq!(volume_percent(text), Some(40.0));
        assert_eq!(volume_percent("Mute: no\n"), None);
    }

    #[test]
    fn rvps_first_stream_is_found_by_its_process() {
        let text = "Sink Input #71\n\tDriver: protocol-native.c\n\tProperties:\n\t\tapplication.name = \"Firefox\"\n\t\tapplication.process.id = \"999\"\n\nSink Input #84\n\tProperties:\n\t\tmedia.name = \"film.mkv\"\n\t\tapplication.process.id = \"4242\"\nSink Input #80\n\tProperties:\n\t\tapplication.process.id = \"4242\"\n";
        assert_eq!(stream_in(text, 4242, MAIN_STREAM), Some(80));
        assert_eq!(stream_in(text, 999, MAIN_STREAM), Some(71));
        assert_eq!(stream_in(text, 1, MAIN_STREAM), None);
    }

    #[test]
    fn the_main_stream_is_found_by_its_name() {
        // The second device's stream came first (mpv reopened the main one).
        let text = "Sink Input #90\n\tProperties:\n\t\tapplication.name = \"RVP (second device)\"\n\t\tapplication.process.id = \"4242\"\nSink Input #95\n\tProperties:\n\t\tapplication.name = \"RVP\"\n\t\tapplication.process.id = \"4242\"\n";
        assert_eq!(stream_in(text, 4242, MAIN_STREAM), Some(95));
        assert_eq!(stream_in(text, 4242, SECOND_STREAM), Some(90));
    }
}
