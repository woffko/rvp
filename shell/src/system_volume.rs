//! The system's master volume (goal L): PotPlayer's "System Master volume
//! control" method and its System Volume menu change the default output
//! device's volume, through Windows' Core Audio (one FFI block, AGENTS.md).
//! The wave volume is mpv's `ao-volume` (`rvp_app::audio::commands`).
//! On Linux the default output's volume goes through PulseAudio's `pactl`,
//! which PipeWire answers too (`rvp_platform::pulse`).

use std::sync::atomic::{AtomicU64, Ordering};

use rvp_app::audio::commands::{SystemVolume, SystemVolumeDone};

/// The changes asked for until now.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// Changes or reads the default output device's volume.
///
/// # Errors
/// Fails when the system has no device or refuses the change.
fn change(change: SystemVolume) -> Result<SystemVolumeDone, String> {
    #[cfg(windows)]
    {
        windows_change(change).map_err(|error| format!("Master volume: {error}"))
    }
    #[cfg(target_os = "linux")]
    {
        rvp_platform::pulse::change_master(change).map_err(|error| {
            if error.starts_with("Master volume") {
                error
            } else {
                format!("Master volume: {error}")
            }
        })
    }
}

/// Carries the changes out on a thread of its own, so the window's thread
/// never waits for the sound system (Linux: a `pactl` call can take up to
/// 2 s, a hung server 4 s a step; the Linux audit's M3. Windows: while its
/// devices come and go). Changes asked while one runs wait together: steps
/// add up, two mutes cancel, only the last of several places counts, and the
/// OSD shows the last change's text. The volume found is told only while no
/// newer change was asked for: the slider is at that one's place already.
pub(crate) fn change_later(
    thread: cxx_qt::CxxQtThread<crate::player_qobject::qobject::Player>,
    change: SystemVolume,
) {
    use std::sync::{Condvar, Mutex, OnceLock};
    struct Queue {
        changes: Mutex<Vec<SystemVolume>>,
        wake: Condvar,
    }
    static QUEUE: OnceLock<Queue> = OnceLock::new();
    let mut started = false;
    let queue = QUEUE.get_or_init(|| {
        started = true;
        Queue {
            changes: Mutex::new(Vec::new()),
            wake: Condvar::new(),
        }
    });
    if started {
        let spawned = std::thread::Builder::new()
            .name("rvp-volume".to_owned())
            .spawn(move || {
                let queue = QUEUE.get().expect("the queue");
                loop {
                    let (changes, number) = {
                        let mut waiting = queue
                            .changes
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        while waiting.is_empty() {
                            waiting = queue
                                .wake
                                .wait(waiting)
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                        }
                        (std::mem::take(&mut *waiting), ASKED.load(Ordering::Acquire))
                    };
                    let mut done = SystemVolumeDone::default();
                    for change in changes {
                        let quiet = change == SystemVolume::MasterRead;
                        match self::change(change) {
                            Ok(now) => {
                                done.text = now.text.or(done.text);
                                done.level = now.level.or(done.level);
                            }
                            Err(error) if !quiet => done.text = Some(error),
                            Err(_) => {}
                        }
                    }
                    if done != SystemVolumeDone::default() {
                        // Fails only once the window is gone.
                        let _ = thread.queue(move |player| {
                            if ASKED.load(Ordering::Acquire) != number {
                                done.level = None;
                            }
                            player.system_volume_done(&done);
                        });
                    }
                }
            });
        if let Err(error) = spawned {
            rvp_app::log::report(
                rvp_app::log::Level::Warning,
                &format!("volume thread: {error}"),
            );
            return;
        }
    }
    let mut waiting = queue
        .changes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if change != SystemVolume::MasterRead {
        ASKED.fetch_add(1, Ordering::AcqRel);
    }
    merge(&mut waiting, change);
    queue.wake.notify_one();
}

/// Adds `change` to the changes waiting: a step after a step adds up, a
/// place takes that of the step or place before it, a mute after a mute takes both back, and what waits tells the volume
/// without a reading of its own.
fn merge(waiting: &mut Vec<SystemVolume>, change: SystemVolume) {
    match (waiting.last_mut(), change) {
        (Some(SystemVolume::MasterStep(sum)), SystemVolume::MasterStep(delta)) => *sum += delta,
        (
            Some(last @ (SystemVolume::MasterStep(_) | SystemVolume::MasterSet(_))),
            SystemVolume::MasterSet(_),
        ) => *last = change,
        (Some(SystemVolume::MasterMute), SystemVolume::MasterMute) => {
            waiting.pop();
        }
        (Some(_), SystemVolume::MasterRead) => {}
        _ => waiting.push(change),
    }
}

#[cfg(windows)]
fn windows_change(change: SystemVolume) -> windows::core::Result<SystemVolumeDone> {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::System::Com::{CoCreateInstance, CoUninitialize};

    // SAFETY: FFI point. This runs on the volume's own thread, which joins
    // COM for each change and leaves it below; the enumerator, the device and its volume are
    // reference-counted COM objects released when they drop, before COM is
    // left; the event context GUID may be null; no pointer outlives a call.
    #[allow(unsafe_code)]
    unsafe {
        let joined = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            match change {
                SystemVolume::MasterStep(delta) | SystemVolume::MasterSet(delta) => {
                    let current = volume.GetMasterVolumeLevelScalar()?;
                    // Volume steps are a few percent.
                    #[allow(clippy::cast_possible_truncation)]
                    let level = match change {
                        SystemVolume::MasterStep(_) => current + (delta / 100.0) as f32,
                        _ => delta as f32,
                    }
                    .clamp(0.0, 1.0);
                    volume.SetMasterVolumeLevelScalar(level, std::ptr::null())?;
                    Ok(SystemVolumeDone {
                        text: Some(format!("Master volume: {:.0} %", level * 100.0)),
                        level: Some(f64::from(level)),
                    })
                }
                SystemVolume::MasterRead => Ok(SystemVolumeDone {
                    text: None,
                    level: Some(f64::from(volume.GetMasterVolumeLevelScalar()?)),
                }),
                SystemVolume::MasterMute => {
                    let mute = !volume.GetMute()?.as_bool();
                    volume.SetMute(mute, std::ptr::null())?;
                    Ok(SystemVolumeDone {
                        text: Some(format!(
                            "Master volume: {}",
                            if mute { "mute" } else { "on" }
                        )),
                        level: None,
                    })
                }
            }
        })();
        if joined {
            CoUninitialize();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_changes_add_up() {
        let mut waiting = Vec::new();
        merge(&mut waiting, SystemVolume::MasterStep(2.0));
        merge(&mut waiting, SystemVolume::MasterStep(3.0));
        assert_eq!(waiting, [SystemVolume::MasterStep(5.0)]);
        // Two mutes take each other back.
        merge(&mut waiting, SystemVolume::MasterMute);
        merge(&mut waiting, SystemVolume::MasterMute);
        assert_eq!(waiting, [SystemVolume::MasterStep(5.0)]);
        // A place stands for what was asked before it.
        merge(&mut waiting, SystemVolume::MasterRead);
        merge(&mut waiting, SystemVolume::MasterSet(0.4));
        merge(&mut waiting, SystemVolume::MasterSet(0.5));
        merge(&mut waiting, SystemVolume::MasterStep(-1.0));
        assert_eq!(
            waiting,
            [SystemVolume::MasterSet(0.5), SystemVolume::MasterStep(-1.0)]
        );
        merge(&mut waiting, SystemVolume::MasterMute);
        merge(&mut waiting, SystemVolume::MasterSet(0.6));
        assert_eq!(
            waiting[2..],
            [SystemVolume::MasterMute, SystemVolume::MasterSet(0.6)]
        );
    }
}
