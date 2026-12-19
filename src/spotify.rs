use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use smol::channel::{Receiver, Sender};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokio_tungstenite::{connect_async, tungstenite::Message};

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("Home directory"))
}

fn data_name() -> &'static str {
    static NAME: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let root = home().join("Library/Application Support");
        if root.join("Needle/session/credentials.json").is_file() && !root.join("B-Side").exists() {
            "Needle"
        } else {
            "B-Side"
        }
    })
}

pub fn directory() -> PathBuf {
    home().join("Library/Application Support").join(data_name())
}

pub fn cache_dir() -> PathBuf {
    home().join("Library/Caches").join(data_name())
}

pub enum Audio {
    Started(Child),
    Attached(u32),
}

fn receiver() -> PathBuf {
    let brew = PathBuf::from("/opt/homebrew/bin/soloist");
    if brew.is_file() {
        brew
    } else {
        directory().join("soloist")
    }
}

// An app update or a crash can leave the local receiver playing.
fn receiver_parent(pid: u32) -> Option<u32> {
    let process = Command::new("/bin/ps")
        .args(["-ww", "-p", &pid.to_string(), "-o", "ppid=,comm="])
        .output()
        .ok()?;
    let output = std::str::from_utf8(&process.stdout).ok()?.trim();
    let (parent, path) = output.split_once(' ')?;
    let running = std::path::Path::new(path.trim());
    if running == directory().join("soloist")
        || running.canonicalize().ok()? == receiver().canonicalize().ok()?
    {
        parent.parse().ok()
    } else {
        None
    }
}

impl Audio {
    pub fn start(prefs: &mut crate::Preferences) -> std::io::Result<Self> {
        let dir = directory();
        if let Ok(pid) = std::fs::read_to_string(dir.join("soloist.pid"))
            && let Ok(pid) = pid.trim().parse::<u32>()
            && pid > 1
            && receiver_parent(pid).is_some()
        {
            return Ok(Self::Attached(pid));
        }
        if prefs.clear_audio && matches!(dir.join("soloist.pid").try_exists(), Ok(false)) {
            prefs.clear_audio = false;
            // Consume the request before removing files so a later launch cannot replay it.
            if prefs.save().is_err() || crate::storage::clear_audio(&cache_dir()).is_err() {
                prefs.clear_audio = true;
                let _ = prefs.save();
            }
        }
        Command::new(receiver())
            .args(["--device-name", "B-Side", "--data-dir"])
            .arg(&dir)
            .arg("--cache-dir")
            .arg(cache_dir())
            .arg("--cache-size")
            .arg(prefs.audio_mb().to_string())
            .args(["--ws", "127.0.0.1:0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(Self::Started)
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        let pid = match self {
            Self::Started(child) => match child.try_wait() {
                Ok(None) => child.id(),
                _ => return,
            },
            Self::Attached(pid) if receiver_parent(*pid) == Some(1) => *pid,
            Self::Attached(_) => return,
        };
        // Let Soloist save the pairing and remove its runtime files.
        let _ = Command::new("/bin/kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .status();
    }
}

#[derive(Default, PartialEq)]
pub struct Playback {
    pub uri: String,
    pub album_name: String,
    pub context: String,
    pub title: String,
    pub artist: String,
    pub cover: String,
    pub album: String,
    pub playing: bool,
    pub queued: bool,
    pub shuffle: bool,
    pub repeat: bool,
    pub repeat_track: bool,
    pub duration: u32,
    pub position: u32,
    pub volume: u8,
}

impl Playback {
    pub fn matches(&self, uri: &str) -> bool {
        !uri.is_empty() && (uri == self.uri || uri == self.context)
    }

    fn parse(state: &Value) -> Self {
        let info = &state["item"]["decorations"];
        let artists = info["creators"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["entity"]["decorations"]["identity"]["name"].as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let cover = info["visual_identity"]["cover"]
            .as_array()
            .into_iter()
            .flatten()
            .min_by_key(|c| match c["size"].as_str() {
                Some("default") => 0,
                Some("small") => 1,
                _ => 2,
            })
            .and_then(|c| c["url"].as_str())
            .unwrap_or_default();
        let position = &state["position"];
        let elapsed = if position["speed"].as_f64().unwrap_or(0.) > 0. {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            now.saturating_sub(position["timestamp_ms"].as_u64().unwrap_or(now))
        } else {
            0
        };
        let duration = info["playback"]["duration_ms"].as_u64().unwrap_or_default();
        Self {
            uri: state["item"]["uri"].as_str().unwrap_or_default().to_owned(),
            context: state["context"]["uri"].as_str().unwrap_or_default().into(),
            album_name: info["parent"]["entity"]["decorations"]["identity"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            title: info["identity"]["name"].as_str().unwrap_or_default().into(),
            artist: artists,
            cover: cover.into(),
            album: info["parent"]["entity"]["uri"]
                .as_str()
                .unwrap_or_default()
                .into(),
            queued: state["source"] == "queue",
            playing: state["status"] == "playing" && state["is_active"] == true,
            shuffle: state["options"]["shuffle"] == true,
            repeat: state["options"]["repeat"] == "context",
            repeat_track: state["options"]["repeat"] == "track",
            duration: duration as u32,
            position: (position["position_ms"].as_u64().unwrap_or_default() + elapsed).min(duration)
                as u32,
            volume: state["volume"].as_u64().unwrap_or(40).min(100) as u8,
        }
    }
}

pub enum Event {
    Now(Playback),
    Queue(Vec<Playback>),
    PlaybackError,
}
pub type Update = Result<Event, &'static str>;

pub async fn listen(
    commands: Receiver<Value>,
    updates: Sender<Update>,
) -> Result<(), &'static str> {
    let socket = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(port) = std::fs::read_to_string(directory().join("ws.port"))
                && let Ok(port) = port.trim().parse::<u16>()
                && let Ok((socket, _)) = connect_async(format!("ws://127.0.0.1:{port}")).await
            {
                return socket;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .map_err(|_| "Couldn’t start Spotify Soloist")?;
    let (mut sink, mut events) = socket.split();
    let disconnected = "The audio player disconnected";
    let mut logged_in = false;
    let mut pending = false;
    let login_deadline = tokio::time::sleep(Duration::from_secs(15));
    tokio::pin!(login_deadline);
    loop {
        let request = tokio::select! {
            _ = &mut login_deadline, if !logged_in => return Err("Reconnect this player in Spotify Connect"),
            command=commands.recv(), if logged_in => match command {
                Ok(command)=>command,
                Err(_)=>return Ok(()),
            },
            event = events.next() => {
                let incoming=event.ok_or(disconnected)?.map_err(|_| disconnected)?;
                if incoming.is_close() {return Err(disconnected)}
                let Message::Text(text) = incoming else {continue};
                let Ok(event) = serde_json::from_str::<Value>(&text) else { continue };
                match event["type"].as_str() {
                    Some("auth_state") => {
                        logged_in=event["logged_in"]==true;
                        continue;
                    }
                    Some("playback_state") => {
                        logged_in=true;
                        pending=false;
                        if updates.send(Ok(Event::Now(Playback::parse(&event)))).await.is_err(){return Ok(())}
                        continue;
                    }
                    Some("queue_changed") => {
                        let items = event["upcoming"].as_array().into_iter().flatten()
                            .map(Playback::parse).filter(|item| !item.uri.is_empty()).collect();
                        if updates.send(Ok(Event::Queue(items))).await.is_err() {return Ok(())}
                        continue;
                    }
                    Some("error") => {
                        pending=false;
                        let _=updates.send(Ok(Event::PlaybackError)).await;
                        continue;
                    }
                    Some("track_changed"|"playback_changed"|"volume_changed"|"device_changed"|"options_changed"|"position_sync"|"context_changed") if logged_in && !pending => {
                        pending=true;
                        json!({"command":"get_state"})
                    }
                    _=>continue,
                }
            }
        };
        let mut request = request;
        request["type"] = json!("command");
        sink.send(Message::Text(request.to_string().into()))
            .await
            .map_err(|_| disconnected)?;
    }
}

pub fn uri(input: &str) -> Option<String> {
    let input = input.trim();
    let (kind, id) = if let Some(uri) = input.strip_prefix("spotify:") {
        uri.split_once(':')?
    } else {
        let path = input
            .strip_prefix("https://open.spotify.com/")?
            .split(['?', '#'])
            .next()?;
        let path = if path.starts_with("intl-") {
            path.split_once('/')?.1
        } else {
            path
        };
        path.trim_end_matches('/').split_once('/')?
    };
    (matches!(kind, "track" | "album" | "playlist" | "episode")
        && id.len() == 22
        && id.bytes().all(|b| b.is_ascii_alphanumeric()))
    .then(|| format!("spotify:{kind}:{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_and_player_reuse_the_library_cover() {
        let item = json!({"item":{"decorations":{"visual_identity":{"cover":[
            {"size":"large","url":"full"},
            {"size":"default","url":"medium"},
            {"size":"small","url":"thumbnail"}
        ]}}}});
        assert_eq!(Playback::parse(&item).cover, "medium");
    }

    #[test]
    fn a_remote_device_cannot_advance_the_local_player() {
        let mut state = json!({
            "status":"playing", "is_active": false,
            "position":{"position_ms":23_000, "speed":0},
            "item":{"decorations":{
                "playback":{"duration_ms":120_000},
                "parent":{"entity":{"uri":"spotify:album:example"}},
                "creators":[
                    {"entity":{"decorations":{"identity":{"name":"First"}}}},
                    {"entity":{"decorations":{"identity":{"name":"Second"}}}}
                ]
            }}
        });
        assert!(!Playback::parse(&state).playing);
        state["is_active"] = json!(true);
        let player = Playback::parse(&state);
        assert!(player.playing);
        assert_eq!(player.album, "spotify:album:example");
        assert_eq!(player.artist, "First, Second");
        assert_eq!(player.position, 23_000);
    }

    #[test]
    fn playlist_song_does_not_turn_its_parent_album_into_a_pause_button() {
        let state = Playback {
            uri: "spotify:track:song".into(),
            album: "spotify:album:release".into(),
            context: "spotify:playlist:mix".into(),
            ..Default::default()
        };
        assert!(state.matches(&state.uri));
        assert!(state.matches(&state.context));
        assert!(!state.matches(&state.album));
        assert!(!Playback::default().matches(""));
    }

    #[tokio::test]
    #[ignore = "Requires B-Side playing a local album"]
    async fn local_album_progresses() {
        let (tx, commands) = smol::channel::unbounded();
        let (updates, rx) = smol::channel::unbounded();
        let task = tokio::spawn(listen(commands, updates));
        let next_state = async || loop {
            if let Event::Now(state) = rx.recv().await.unwrap().unwrap() {
                return state;
            }
        };
        let initial = tokio::time::timeout(Duration::from_secs(4), next_state())
            .await
            .unwrap();
        assert!(initial.playing && initial.album.starts_with("spotify:album:"));
        assert!(initial.duration > 0 && !initial.title.is_empty());
        tokio::time::sleep(Duration::from_millis(1200)).await;
        tx.send(json!({"command":"get_state"})).await.unwrap();
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                let state = next_state().await;
                if state.playing
                    && (state.position > initial.position || state.title != initial.title)
                {
                    break;
                }
            }
        })
        .await
        .unwrap();
        task.abort();
    }

    #[test]
    fn share_links_and_uris_accept_only_playable_spotify_items() {
        let url = "https://open.spotify.com/intl-fr/album/4aawyAB9vmqN3uQ7FjRGTy?si=example";
        let parsed = uri(url).unwrap();
        assert_eq!(
            uri(&parsed).as_deref(),
            Some("spotify:album:4aawyAB9vmqN3uQ7FjRGTy")
        );
        assert!(uri(&url.replace(".com/", ".com.example/")).is_none());
        assert!(uri("spotify:track:bad").is_none());
        assert!(uri(&url.replace("album", "artist")).is_none());
    }
}
