//! RVP's remote control page (M21) with a player that only pretends, for
//! looking at the page in a browser and for `tools/phone/page.mjs`:
//!
//! `cargo run -p rvp-app --example phone_page -- STATE_FOLDER [TEXTS.json] [allow] [https]`
//!
//! It listens on 127.0.0.1, with `https` over that, and prints the pairing
//! address; with `allow` it lets each phone in by itself. Each line on the
//! standard input is a command: `code` prints a new address, `quit` ends it.

use std::io::BufRead as _;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rvp_app::control::{Answer, Command, SeekTo, State, Track};
use rvp_app::phone::{Files, Place, Server};
use rvp_engine::TrackKind;
use serde_json::json;

struct Pretend {
    state: State,
    position: f64,
    at: Instant,
    /// The entries' numbers begin here: the user changed the playlist.
    first: usize,
}

impl Pretend {
    fn new() -> Self {
        let track = |id, title: &str, selected| Track {
            id,
            title: title.to_owned(),
            published: title.to_owned(),
            language: None,
            selected,
        };
        Self {
            state: State {
                state: "playing".to_owned(),
                title: "[2/40] A Film with a Rather Long Name, the Director's Cut (2024).mkv"
                    .to_owned(),
                album: Some(0),
                album_name: Some("Films".to_owned()),
                entry: Some(1),
                entries: Some(40),
                duration: Some(6120.0),
                volume: 62.0,
                volume_max: 100.0,
                speed: 1.0,
                audio_tracks: vec![
                    track(1, "Deutsch (AC-3, 5.1)", true),
                    track(2, "English (DTS-HD MA)", false),
                    track(3, "Commentary with a long title that goes on", false),
                ],
                subtitle_tracks: vec![track(1, "English", false), track(2, "Deutsch", true)],
                repeat: "off".to_owned(),
                subtitles_shown: true,
                ..State::default()
            },
            position: 1834.0,
            at: Instant::now(),
            first: 0,
        }
    }

    fn run_on(&mut self) {
        let now = Instant::now();
        if self.state.state == "playing" {
            self.position += now.duration_since(self.at).as_secs_f64() * self.state.speed;
        }
        self.at = now;
    }

    fn carry_out(&mut self, command: &Command) -> Answer {
        self.run_on();
        let state = &mut self.state;
        let name = |at: usize| format!("Film number {}.mkv", self.first + at);
        match *command {
            Command::Action(action) => match action.name() {
                "play-pause" => {
                    let paused = state.state != "playing";
                    if paused { "playing" } else { "paused" }.clone_into(&mut state.state);
                }
                "toggle-mute" => state.mute = !state.mute,
                "shuffle" => state.shuffle = !state.shuffle,
                "toggle-fullscreen" => state.fullscreen = !state.fullscreen,
                "toggle-subtitles" => state.subtitles_shown = !state.subtitles_shown,
                "repeat-off" => "off".clone_into(&mut state.repeat),
                "repeat-album" => "album".clone_into(&mut state.repeat),
                "repeat-item" => "item".clone_into(&mut state.repeat),
                "speed-up" => state.speed += 0.1,
                "speed-down" => state.speed -= 0.1,
                "speed-default" => state.speed = 1.0,
                "audio-delay-up" => state.audio_delay += 0.05,
                "audio-delay-down" => state.audio_delay -= 0.05,
                "audio-delay-reset" => state.audio_delay = 0.0,
                "close-media" => {
                    "stopped".clone_into(&mut state.state);
                    state.title.clear();
                    state.duration = None;
                    self.position = 0.0;
                }
                other => return Err((409, format!("pretends no {other}"))),
            },
            Command::Seek(SeekTo::To(to)) => self.position = to,
            Command::Seek(SeekTo::By(by)) => self.position += by,
            Command::Volume { percent, mute } => {
                state.volume = percent.unwrap_or(state.volume);
                state.mute = mute.unwrap_or(state.mute);
            }
            Command::Track(kind, id) => {
                let tracks = if kind == TrackKind::Audio {
                    &mut state.audio_tracks
                } else {
                    &mut state.subtitle_tracks
                };
                for track in tracks {
                    track.selected = Some(track.id) == id;
                }
            }
            Command::Albums { .. } => {
                return Ok(json!([
                    { "index": 0, "name": "Films", "entries": 40, "playing": true, "current": state.entry },
                    { "index": 1, "name": "Music", "entries": 0, "playing": false },
                ]));
            }
            Command::Album { album, .. } => {
                let entries: Vec<_> = (0..if album == 0 { 40 } else { 0 })
                    .map(|at| json!({ "index": at, "title": name(at), "tag": name(at), "duration": 5400 + at }))
                    .collect();
                return Ok(
                    json!({ "index": album, "name": "Films", "entries": entries, "current": state.entry }),
                );
            }
            Command::Play { entry, ref tag, .. } => {
                if tag.as_ref() != Some(&name(entry)) {
                    return Err((409, "another entry is there by now".to_owned()));
                }
                state.entry = Some(entry);
                state.title = format!("[{}/40] {}", entry + 1, name(entry));
                self.position = 0.0;
            }
            Command::Seek(SeekTo::Fraction(_)) | Command::Open(_) => {
                return Err((409, "pretends not to".to_owned()));
            }
        }
        Ok(json!({}))
    }
}

fn lock(player: &Mutex<Pretend>) -> MutexGuard<'_, Pretend> {
    player.lock().unwrap_or_else(PoisonError::into_inner)
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let dir = PathBuf::from(arguments.next().expect("the state folder"));
    let rest: Vec<String> = arguments.collect();
    let texts = rest
        .iter()
        .find(|argument| !["allow", "https"].contains(&argument.as_str()))
        .map_or_else(
            || "{}".to_owned(),
            |file| std::fs::read_to_string(file).expect("the texts"),
        );
    let player = Arc::new(Mutex::new(Pretend::new()));
    let server = Server::start(
        Place {
            address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            prefix: 8,
            wide: false,
            https: rest.iter().any(|argument| argument == "https"),
        },
        &dir,
        Files { texts, icon: b"" },
        {
            let player = Arc::clone(&player);
            Arc::new(move |command, reply| {
                eprintln!("{command:?}");
                let _ = reply.send(lock(&player).carry_out(&command));
            })
        },
    )
    .expect("a server");
    println!("{}", server.offer().expect("random bytes"));
    let (sender, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let _ = sender.send(line);
        }
    });
    let mut looks: Option<Instant> = None;
    loop {
        let (position, state) = {
            let mut player = lock(&player);
            player.run_on();
            (player.position, player.state.clone())
        };
        server.publish(position, state);
        if rest.iter().any(|argument| argument == "allow") {
            let view = server.pairing().view(Instant::now());
            // The user looks at the digits first.
            let asked = (view.step == "asked").then(Instant::now);
            looks = asked.map(|now| looks.unwrap_or(now));
            if looks.is_some_and(|since| since.elapsed() > Duration::from_millis(700)) {
                println!("asks: {} {}", view.name, view.code);
                server.pairing().answer(Instant::now(), &view.id, true);
            }
        }
        match lines.recv_timeout(Duration::from_millis(100)).as_deref() {
            Ok("code") => println!("{}", server.offer().expect("random bytes")),
            // The user changes the playlist: another first film, and a name
            // without a space to break it at.
            Ok("edit") => {
                let mut player = lock(&player);
                player.first += 1;
                player.state.album_name = Some("Films_".repeat(10));
            }
            Ok("quit") => return,
            _ => {}
        }
    }
}
