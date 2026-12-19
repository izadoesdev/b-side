use crate::{
    Player, library,
    spotify::{self, Playback},
};
use gpui::Context;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use smol::channel::{Receiver, Sender};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

mod view;
pub use view::Lyrics;

use http::{HeaderMap, Method, header::ACCEPT};
use librespot_core::{Session, SpotifyId, error::ErrorKind};
use prost::Message;

// Spotify color-lyrics v3. Only full lyrics are rendered, never preview lines.
#[derive(Message)]
struct Response {
    #[prost(message, optional, tag = "1")]
    lyrics: Option<Sheet>,
}
#[derive(Message, Clone, Serialize, Deserialize, PartialEq)]
struct Sheet {
    #[prost(uint32, tag = "1")]
    sync: u32,
    #[prost(message, repeated, tag = "2")]
    lines: Vec<Line>,
    #[prost(message, optional, tag = "4")]
    provider: Option<Provider>,
    #[prost(uint32, tag = "7")]
    cap: u32,
}
#[derive(Message, Clone, Serialize, Deserialize, PartialEq)]
struct Provider {
    #[prost(string, tag = "3")]
    name: String,
}
#[derive(Message, Clone, Serialize, Deserialize, PartialEq)]
struct Line {
    #[prost(uint32, tag = "1")]
    start: u32,
    #[prost(uint32, tag = "2")]
    end: u32,
    #[prost(string, tag = "3")]
    text: String,
    #[prost(message, repeated, tag = "4")]
    spans: Vec<Span>,
}
#[derive(Message, Clone, Serialize, Deserialize, PartialEq)]
struct Span {
    #[prost(uint32, tag = "1")]
    start: u32,
    #[prost(uint32, tag = "2")]
    end: u32,
    #[prost(uint32, tag = "3")]
    chars: u32,
}

async fn spotify_sheet(session: &Session, id: SpotifyId) -> Result<Sheet, ErrorKind> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, "application/protobuf".parse().unwrap());
    let route = format!(
        "/color-lyrics/v3/track/{}?clientLanguage=en&vocalRemoval=false&preview=false",
        id.to_base62()
    );
    let bytes = session
        .spclient()
        .request(&Method::GET, &route, Some(headers), None)
        .await
        .map_err(|err| err.kind)?;
    if bytes.len() > 256 * 1024 {
        return Err(ErrorKind::DataLoss);
    }
    let sheet = Response::decode(bytes)
        .map_err(|_| ErrorKind::DataLoss)?
        .lyrics
        .ok_or(ErrorKind::NotFound)?;
    if sheet.cap == 3 {
        return Err(ErrorKind::ResourceExhausted);
    }
    if sheet.lines.is_empty() {
        return Err(ErrorKind::NotFound);
    }
    Ok(sheet)
}

#[derive(Deserialize)]
struct Record {
    duration: f64,
    instrumental: bool,
    lyricsfile: String,
}

#[derive(Deserialize)]
struct LyricsFile {
    lines: Vec<FileLine>,
}
#[derive(Deserialize)]
struct FileLine {
    #[serde(default)]
    text: String,
    start_ms: Option<u32>,
    end_ms: Option<u32>,
    #[serde(default)]
    words: Vec<Word>,
}
#[derive(Deserialize)]
struct Word {
    text: String,
    start_ms: u32,
    end_ms: Option<u32>,
}

impl Sheet {
    fn from_record(record: Record, duration: u32) -> Option<Self> {
        if (record.duration * 1000. - duration as f64).abs() > 2200. {
            return None;
        }
        let mut sheet = Self {
            provider: Some(Provider {
                name: "LRCLIB".into(),
            }),
            ..Default::default()
        };
        if record.instrumental {
            return Some(sheet);
        }
        let file: LyricsFile = serde_saphyr::from_str(&record.lyricsfile).ok()?;
        let timed = file
            .lines
            .iter()
            .any(|line| line.start_ms.is_some() || !line.words.is_empty());
        for mut line in file.lines {
            let start = line
                .start_ms
                .or_else(|| line.words.first().map(|w| w.start_ms));
            if timed && start.is_none() {
                continue;
            }
            let mut spans = Vec::with_capacity(line.words.len());
            if !line.words.is_empty() {
                line.text.clear();
                for w in line.words {
                    line.text.push_str(&w.text);
                    spans.push(Span {
                        start: w.start_ms,
                        end: w.end_ms.unwrap_or(0),
                        chars: w.text.chars().count() as u32,
                    });
                }
            }
            if line.text.trim().is_empty() {
                continue;
            }
            sheet.lines.push(Line {
                start: start.unwrap_or(0),
                end: line.end_ms.unwrap_or(0),
                text: line.text,
                spans,
            });
        }
        if sheet.lines.is_empty() {
            return None;
        }
        sheet.sync = timed as u32;
        Some(sheet)
    }

    fn prepare(&mut self, duration: u32) {
        self.lines.retain(|line| !line.text.trim().is_empty());
        if self.sync == 0 {
            return;
        }
        self.lines.sort_by_key(|line| line.start);
        let mut next = duration;
        for line in self.lines.iter_mut().rev() {
            if line.end <= line.start {
                line.end = next;
            }
            next = line.start;
            if !line.spans.is_empty() {
                // Rich sync indexes characters. GPUI needs byte offsets, also for non-Latin text.
                let mut indices = line.text.char_indices();
                let mut valid = true;
                let mut prev = line.start;
                for span in &mut line.spans {
                    if span.start < prev || span.start >= line.end || span.chars == 0 {
                        valid = false;
                        break;
                    }
                    prev = span.start;
                    let Some((i, ch)) = indices.nth(span.chars as usize - 1) else {
                        valid = false;
                        break;
                    };
                    span.chars = (i + ch.len_utf8()) as u32;
                }
                if !valid || indices.next().is_some() {
                    line.spans.clear();
                    continue;
                }
                let mut end = line.end;
                for span in line.spans.iter_mut().rev() {
                    if span.end <= span.start {
                        span.end = end;
                    }
                    end = span.start;
                }
            }
        }
        self.sync = 1 + self.lines.iter().any(|line| !line.spans.is_empty()) as u32;
    }

    fn active(&self, ms: u32) -> Option<usize> {
        if self.sync == 0 {
            return None;
        }
        self.lines
            .partition_point(|line| line.start <= ms)
            .checked_sub(1)
    }
}

struct Track {
    id: SpotifyId,
    title: String,
    artist: String,
    album: String,
    duration: u32,
}

impl Track {
    fn id(p: &Playback) -> Option<SpotifyId> {
        let raw = p.uri.strip_prefix("spotify:track:")?;
        if raw.len() != 22 || p.title.is_empty() || p.duration == 0 {
            return None;
        }
        SpotifyId::from_base62(raw).ok()
    }

    fn from_player(p: &Playback, id: SpotifyId) -> Self {
        Self {
            id,
            title: p.title.clone(),
            artist: p.artist.clone(),
            album: p.album_name.clone(),
            duration: p.duration,
        }
    }

    fn path(&self, dir: &Path) -> PathBuf {
        dir.join(format!("{}.json", self.id.to_base16()))
    }

    async fn lookup(&self) -> Result<Sheet, ErrorKind> {
        static CLIENT: OnceLock<Client> = OnceLock::new();
        static RETRY_AT: AtomicU64 = AtomicU64::new(0);
        let now = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        };
        if now() < RETRY_AT.load(Ordering::Relaxed) {
            return Err(ErrorKind::ResourceExhausted);
        }
        let client = CLIENT.get_or_init(|| {
            Client::builder()
                .user_agent(concat!("B-Side/", env!("CARGO_PKG_VERSION")))
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(5))
                .build()
                .expect("Lyrics client")
        });
        let artist = self
            .artist
            .split_once(", ")
            .map_or(self.artist.as_str(), |a| a.0);
        let secs = (self.duration.saturating_add(500) / 1000).to_string();
        let mut response = client
            .get("https://lrclib.net/api/get")
            .query(&[
                ("artist_name", artist),
                ("track_name", &self.title),
                ("album_name", &self.album),
                ("duration", &secs),
            ])
            .send()
            .await
            .map_err(|_| ErrorKind::Unavailable)?;
        match response.status().as_u16() {
            200 => {}
            404 => return Err(ErrorKind::NotFound),
            429 | 503 => {
                let wait = response
                    .headers()
                    .get("retry-after")
                    .and_then(|h| h.to_str().ok()?.parse::<u64>().ok())
                    .unwrap_or(60);
                RETRY_AT.fetch_max(now().saturating_add(wait), Ordering::Relaxed);
                return Err(ErrorKind::ResourceExhausted);
            }
            _ => return Err(ErrorKind::Unavailable),
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| ErrorKind::Unavailable)? {
            if bytes.len() + chunk.len() > 512 * 1024 {
                return Err(ErrorKind::DataLoss);
            }
            bytes.extend_from_slice(&chunk)
        }
        let record: Record = serde_json::from_slice(&bytes).map_err(|_| ErrorKind::DataLoss)?;
        Sheet::from_record(record, self.duration).ok_or(ErrorKind::NotFound)
    }

    async fn fetch(&self, demand: Option<Receiver<()>>) -> Result<Sheet, ErrorKind> {
        let first = self.lookup().await;
        if first
            .as_ref()
            .is_ok_and(|s| s.sync != 0 || s.lines.is_empty())
        {
            return first;
        }
        // Only a visible song needs a separate Spotify session for fallback lyrics.
        if let Some(demand) = demand {
            demand.recv().await.map_err(|_| ErrorKind::Cancelled)?;
        }
        let response = tokio::time::timeout(Duration::from_secs(5), async {
            let Ok(session) = library::connect(&spotify::directory()).await else {
                return Err(ErrorKind::NotFound);
            };
            let result = spotify_sheet(&session, self.id).await;
            session.shutdown();
            result
        })
        .await
        .unwrap_or(Err(ErrorKind::DeadlineExceeded));
        match response {
            Ok(s) => Ok(s),
            Err(_) if first.is_ok() => first,
            Err(ErrorKind::NotFound) => first,
            Err(err) => Err(err),
        }
    }
}

type ResultSheet = Result<Arc<Sheet>, ErrorKind>;
type Update = (tokio::task::Id, ResultSheet);
struct Slot {
    uri: String,
    result: Option<ResultSheet>,
    demand: Sender<()>,
    job: tokio::task::JoinHandle<()>,
}
impl Drop for Slot {
    fn drop(&mut self) {
        self.job.abort()
    }
}

const FRESH: Duration = Duration::from_secs(7 * 24 * 60 * 60);

fn read_cache(file: &Path) -> Option<(Sheet, bool)> {
    let meta = std::fs::metadata(file).ok()?;
    if meta.len() > 1024 * 1024 {
        return None;
    }
    let sheet: Sheet = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    if sheet.cap == 3 || sheet.sync > 2 || (sheet.sync != 0 && sheet.lines.is_empty()) {
        return None;
    }
    let fresh = meta.modified().ok()?.elapsed().is_ok_and(|age| age < FRESH);
    Some((sheet, fresh))
}

impl Slot {
    fn start(
        p: &Playback,
        id: SpotifyId,
        updates: Sender<Update>,
        runtime: &tokio::runtime::Runtime,
        rank: usize,
    ) -> Self {
        let track = Track::from_player(p, id);
        let (demand, requested) = smol::channel::bounded(1);
        let job = runtime.spawn(async move {
            let job_id = tokio::task::id();
            let dir = spotify::cache_dir().join("Lyrics");
            let file = track.path(&dir);
            let path = file.clone();
            let cached = tokio::task::spawn_blocking(move || read_cache(&path))
                .await
                .ok()
                .flatten();
            let stale = cached.is_some();
            if let Some((mut sheet, fresh)) = cached {
                sheet.prepare(track.duration);
                let _ = updates.send((job_id, Ok(Arc::new(sheet)))).await;
                if fresh {
                    return;
                }
            }
            // Debounce skips and stagger the queue. Opening a song bypasses the queue delay.
            tokio::time::sleep(Duration::from_millis(100)).await;
            let visible = tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(750 * rank as u64)) => false,
                result = requested.recv() => result.is_ok(),
            };
            match track.fetch((!visible).then_some(requested)).await {
                Ok(mut sheet) => {
                    let raw = sheet.clone();
                    tokio::task::spawn_blocking(move || {
                        if std::fs::create_dir_all(dir).is_ok() {
                            let _ = library::save_json(&file, &raw);
                        }
                    });
                    sheet.prepare(track.duration);
                    let _ = updates.send((job_id, Ok(Arc::new(sheet)))).await;
                }
                Err(err) if !stale => {
                    let _ = updates.send((job_id, Err(err))).await;
                }
                _ => {}
            }
        });
        Self {
            uri: p.uri.clone(),
            result: None,
            demand,
            job,
        }
    }
}

fn planned<'a>(current: &'a Playback, queue: &'a [Playback]) -> Vec<(&'a Playback, SpotifyId)> {
    let Some(id) = Track::id(current) else {
        return Vec::new();
    };
    let mut songs = Vec::with_capacity(crate::QUEUE_LOOKAHEAD + 1);
    songs.push((current, id));
    for song in queue {
        if songs.iter().any(|(p, _)| p.uri == song.uri) {
            continue;
        }
        if let Some(id) = Track::id(song) {
            songs.push((song, id));
            if songs.len() > crate::QUEUE_LOOKAHEAD {
                break;
            }
        }
    }
    songs
}

pub struct Cache {
    slots: Vec<Slot>,
    updates: Sender<Update>,
    played: bool,
}

impl Cache {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (updates, rx) = smol::channel::unbounded::<Update>();
        cx.spawn(async move |this, cx| {
            while let Ok((id, response)) = rx.recv().await {
                if this
                    .update(cx, |cache, cx| {
                        // A retry or rapid skip can supersede a job for the very same URI.
                        let Some((index, slot)) = cache
                            .slots
                            .iter_mut()
                            .enumerate()
                            .find(|(_, s)| s.job.id() == id)
                        else {
                            return;
                        };
                        if slot.result.as_ref() != Some(&response) {
                            slot.result = Some(response);
                            if index == 0 {
                                cx.notify();
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            slots: Vec::new(),
            updates,
            played: false,
        }
    }

    fn uri(&self) -> &str {
        self.slots.first().map_or("", |s| &s.uri)
    }

    pub fn cues(&self, uri: &str) -> impl Iterator<Item = u32> + '_ {
        self.slots
            .first()
            .filter(|slot| slot.uri == uri)
            .and_then(|slot| slot.result.as_ref()?.as_ref().ok())
            .filter(|sheet| sheet.sync > 0)
            .into_iter()
            .flat_map(|sheet| &sheet.lines)
            .flat_map(|line| {
                std::iter::once(line.start).chain(line.spans.iter().skip(1).map(|span| span.start))
            })
    }

    pub fn sync(&mut self, p: &Player, cx: &mut Context<Self>) {
        self.played |= p.playback.playing;
        let visible = p.lyrics.is_some() || p.floating_lyrics.is_some();
        if visible || (self.played && p.prefs.preload_lyrics) {
            self.refresh(p, visible, cx);
        } else {
            self.slots.clear();
        }
    }

    fn refresh(&mut self, p: &Player, visible: bool, cx: &mut Context<Self>) {
        let songs = planned(
            &p.playback,
            if self.played && p.prefs.preload_lyrics {
                &p.queue
            } else {
                &[]
            },
        );
        if !self
            .slots
            .iter()
            .map(|s| &s.uri)
            .eq(songs.iter().map(|(p, _)| &p.uri))
        {
            let changed = self.uri() != songs.first().map_or("", |(p, _)| p.uri.as_str());
            let mut old = std::mem::take(&mut self.slots);
            self.slots = songs
                .into_iter()
                .enumerate()
                .map(|(rank, (song, id))| {
                    if let Some(index) = old.iter().position(|s| s.uri == song.uri) {
                        return old.swap_remove(index);
                    }
                    Slot::start(song, id, self.updates.clone(), &p.runtime, rank)
                })
                .collect();
            if changed {
                cx.notify();
            }
        }
        if visible && let Some(current) = self.slots.first() {
            let _ = current.demand.try_send(());
        }
    }

    fn retry(&mut self, p: &Player, cx: &mut Context<Self>) {
        self.slots.retain(|s| s.uri != p.playback.uri);
        self.refresh(p, true, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record(yaml: &str) -> Record {
        Record {
            duration: 60.,
            instrumental: false,
            lyricsfile: yaml.into(),
        }
    }

    #[test]
    fn lyrics_follow_the_first_three_distinct_playable_songs_in_queue_order() {
        let song = |n: u32| Playback {
            uri: format!("spotify:track:{n:022}"),
            title: n.to_string(),
            duration: 60_000,
            ..Playback::default()
        };
        let current = song(4);
        let queue = [
            song(4),
            song(2),
            Playback::default(),
            song(2),
            song(1),
            song(3),
            song(5),
        ];
        let songs = planned(&current, &queue);
        assert_eq!(
            songs
                .iter()
                .map(|(p, _)| p.title.as_str())
                .collect::<Vec<_>>(),
            ["4", "2", "1", "3"]
        );
        assert!(planned(&Playback::default(), &queue).is_empty());
    }

    #[test]
    fn word_cues_survive_wrapping_unicode_and_rewinds() {
        let raw = record(
            r#"lines:
  - text: later
    start_ms: 4100
  - start_ms: 1200
    words:
      - {text: "é ", start_ms: 1200}
      - {text: "月", start_ms: 1600}
"#,
        );
        let mut sheet = Sheet::from_record(raw, 60_000).unwrap();
        sheet.prepare(60_000);
        let line = &sheet.lines[0];
        assert_eq!(sheet.sync, 2);
        assert_eq!(line.text, "é 月");
        assert_eq!(&line.text[..line.spans[0].chars as usize], "é ");
        assert_eq!(line.spans[0].end, 1600);
        assert_eq!(line.spans[1].end, 4100);
        assert_eq!(sheet.active(4100), Some(1));
        assert_eq!(sheet.active(4099), Some(0));
        assert_eq!(sheet.active(1100), None);
        assert_eq!(sheet.active(1200), Some(0));
    }

    #[test]
    fn rejects_wrong_versions_and_keeps_plain_text_untimed() {
        let plain = "lines: [{text: first}, {text: second}]";
        assert!(Sheet::from_record(record(plain), 68_000).is_none());
        let mut sheet = Sheet::from_record(record(plain), 60_000).unwrap();
        sheet.prepare(60_000);
        assert_eq!(sheet.active(10_000), None);
        assert_eq!(sheet.lines.len(), 2);
        assert!(Sheet::from_record(record("lines: []"), 60_000).is_none());
        let mut record = record("");
        record.instrumental = true;
        assert!(Sheet::from_record(record, 60_000).unwrap().lines.is_empty());
    }

    #[test]
    fn bad_word_data_falls_back_to_line_highlighting() {
        let mut sheet = Sheet::from_record(
            record(
                r#"lines:
  - start_ms: 1200
    words:
      - {text: "one ", start_ms: 1400}
      - {text: two, start_ms: 1300}"#,
            ),
            60_000,
        )
        .unwrap();
        sheet.prepare(60_000);
        assert_eq!(sheet.sync, 1);
        assert_eq!(sheet.lines[0].text, "one two");
        assert!(sheet.lines[0].spans.is_empty());
    }

    #[test]
    fn stale_lyrics_are_readable_and_corrupt_lyrics_are_a_miss() {
        let file = std::env::temp_dir().join(format!("needle-lyrics-{}.json", std::process::id()));
        let sheet =
            Sheet::from_record(record("lines: [{text: first, start_ms: 20}]"), 60_000).unwrap();
        library::save_json(&file, &sheet).unwrap();
        assert!(read_cache(&file).unwrap().1);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - FRESH - Duration::from_secs(1))
            .unwrap();
        assert_eq!(read_cache(&file), Some((sheet, false)));
        std::fs::write(&file, b"{").unwrap();
        assert!(read_cache(&file).is_none());
        std::fs::remove_file(file).unwrap();
    }

    #[tokio::test]
    #[ignore = "Needs Spotify and LRCLIB"]
    async fn timed_lyrics() {
        let track = Track {
            id: SpotifyId::from_base62("60a0Rd6pjrkxjPbaKzXjfq").unwrap(),
            title: "In the End".into(),
            artist: "Linkin Park".into(),
            album: "Hybrid Theory".into(),
            duration: 216880,
        };
        let start = std::time::Instant::now();
        let mut sheet = track.lookup().await.unwrap();
        let cold = start.elapsed();
        let cache =
            std::env::temp_dir().join(format!("needle-live-lyrics-{}.json", std::process::id()));
        library::save_json(&cache, &sheet).unwrap();
        let start = std::time::Instant::now();
        for _ in 0..100 {
            let (mut saved, fresh) = read_cache(&cache).unwrap();
            assert!(fresh);
            saved.prepare(track.duration);
            std::hint::black_box(saved);
        }
        let warm = start.elapsed() / 100;
        std::fs::remove_file(cache).unwrap();
        sheet.prepare(track.duration);
        eprintln!(
            "Lyrics lookup {cold:?}, mean local read and sync {warm:?} for {} lines, {} timed words",
            sheet.lines.len(),
            sheet.lines.iter().map(|l| l.spans.len()).sum::<usize>()
        );
        assert_eq!(sheet.sync, 2);
        let session = library::connect(&spotify::directory()).await.unwrap();
        let mut backup = spotify_sheet(&session, track.id).await.unwrap();
        session.shutdown();
        backup.prepare(track.duration);
        assert!(backup.lines.len() > 1 && backup.sync != 0);
    }
}
