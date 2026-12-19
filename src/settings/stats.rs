use super::*;
use chrono::{Datelike, Local};
use spotify::Playback;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Default, Serialize, Deserialize)]
struct Entry {
    title: String,
    artist: String,
    ms: u64,
}

type Days = BTreeMap<i32, HashMap<String, Entry>>;

fn path() -> std::path::PathBuf {
    spotify::directory().join("listening.json")
}
fn today() -> i32 {
    Local::now().num_days_from_ce()
}

#[derive(Default)]
pub(crate) struct Stats {
    spotify: [Vec<(String, String)>; 2],
    fetched: Option<(Instant, u64)>,
    loading: bool,
    message: Option<&'static str>,
    export: Option<Summary>,
    importing: bool,
    import_error: bool,
    days: Days,
    loaded: bool,
    failed: bool,
    dirty: bool,
    last: Option<Instant>,
    remaining: u32,
    write: Option<Task<()>>,
    write_failed: Arc<AtomicBool>,
    by_artist: HashMap<String, u64>,
    month: bool,
    confirm: bool,
    summary: Summary,
}

#[derive(Default)]
struct Summary {
    daily: Vec<u64>,
    total: u64,
    tracks: Vec<(String, u64)>,
    artists: Vec<(String, u64)>,
}

impl Stats {
    fn read() -> std::io::Result<Days> {
        match std::fs::read(path()) {
            Ok(data) => Ok(serde_json::from_slice(&data)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Days::new()),
            Err(e) => Err(e),
        }
    }

    // Measure active time, never the difference between two playhead positions.
    fn sample(&mut self, p: &Playback, now: Instant, day: i32) {
        let Some(last) = self.last.replace(now) else {
            return;
        };
        if !self.loaded || !p.playing || !p.uri.starts_with("spotify:track:") {
            return;
        }
        let elapsed = now.saturating_duration_since(last).as_millis();
        if elapsed == 0 || elapsed > 15_000 {
            return;
        }
        let ms = self.remaining.min(elapsed as u32);
        if ms == 0 {
            return;
        }
        self.remaining -= ms;
        let row = self
            .days
            .entry(day)
            .or_default()
            .entry(p.uri.clone())
            .or_insert_with(|| Entry {
                title: p.title.clone(),
                artist: p.artist.clone(),
                ms: 0,
            });
        row.ms += u64::from(ms);
        *self.by_artist.entry(row.artist.clone()).or_default() += u64::from(ms);
        self.dirty = true;
    }

    fn prune(&mut self, day: i32) {
        let old = self.days.len();
        self.days.retain(|&d, _| d > day - 30);
        self.dirty |= old != self.days.len();
        if old != self.days.len() || self.by_artist.is_empty() {
            self.by_artist.clear();
            for entry in self.days.values().flat_map(|d| d.values()) {
                *self.by_artist.entry(entry.artist.clone()).or_default() += entry.ms;
            }
        }
    }
    pub(crate) fn artist_time(&self, name: &str) -> Option<String> {
        self.by_artist.get(name).map(|ms| duration(*ms))
    }

    fn flush(&mut self, cx: &Context<Player>) {
        if !(self.dirty || self.write_failed.load(Ordering::Relaxed)) || !self.loaded {
            return;
        }
        let days = self.days.clone();
        let failed = self.write_failed.clone();
        let previous = self.write.take();
        self.write = Some(cx.background_executor().spawn(async move {
            if let Some(write) = previous {
                write.await;
            }
            failed.store(
                library::save_json(&path(), &days).is_err(),
                Ordering::Relaxed,
            );
        }));
        self.dirty = false;
    }

    fn summarize(&mut self, day: i32) {
        let n = if self.month { 30 } else { 7 };
        let mut tracks = HashMap::new();
        let mut artists = HashMap::new();
        let mut result = Summary::default();
        for d in day - n + 1..=day {
            let mut ms = 0;
            if let Some(entries) = self.days.get(&d) {
                for (id, item) in entries {
                    ms += item.ms;
                    tracks.entry(id).or_insert((item, 0)).1 += item.ms;
                    if !item.artist.is_empty() {
                        *artists.entry(item.artist.clone()).or_insert(0) += item.ms;
                    }
                }
            }
            result.total += ms;
            result.daily.push(ms);
        }
        result.tracks = tracks
            .into_values()
            .map(|(t, ms)| (format!("{} · {}", t.title, t.artist), ms))
            .collect();
        result.artists = artists.into_iter().collect();
        result.sort();
        self.summary = result;
    }
}

impl Summary {
    fn sort(&mut self) {
        for rows in [&mut self.artists, &mut self.tracks] {
            rows.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        }
    }

    fn from_spotify(files: impl Iterator<Item = std::io::Result<Vec<u8>>>) -> Option<Self> {
        #[derive(Deserialize)]
        struct Play {
            #[serde(alias = "trackName")]
            master_metadata_track_name: Option<String>,
            #[serde(alias = "artistName")]
            master_metadata_album_artist_name: Option<String>,
            #[serde(alias = "msPlayed")]
            ms_played: u32,
        }
        let mut songs = HashMap::new();
        let mut artists = HashMap::new();
        let mut total = 0;
        for file in files {
            let plays: Vec<Play> = serde_json::from_slice(&file.ok()?).ok()?;
            for play in plays {
                let (Some(title), Some(artist)) = (
                    play.master_metadata_track_name,
                    play.master_metadata_album_artist_name,
                ) else {
                    continue;
                };
                let ms = u64::from(play.ms_played);
                if ms == 0 {
                    continue;
                }
                total += ms;
                *songs.entry(format!("{title} · {artist}")).or_default() += ms;
                *artists.entry(artist).or_default() += ms;
            }
        }
        if total == 0 {
            return None;
        }
        let mut result = Self {
            total,
            artists: artists.into_iter().collect(),
            tracks: songs.into_iter().collect(),
            ..Default::default()
        };
        result.sort();
        result.artists.truncate(5);
        result.tracks.truncate(5);
        Some(result)
    }
}

fn duration(ms: u64) -> String {
    let minutes = ms / 60000;
    if minutes >= 60 {
        format!("{}h {}m", minutes / 60, minutes % 60)
    } else if minutes > 0 {
        format!("{minutes}m")
    } else if ms > 0 && ms < 1000 {
        "<1s".into()
    } else {
        format!("{}s", ms / 1000)
    }
}

impl Player {
    pub(crate) fn start_stats(cx: &mut Context<Self>) {
        cx.on_app_quit(|p, cx| {
            p.sample_stats(None);
            p.stats.flush(cx);
            let pending = p.stats.write.take();
            async move {
                if let Some(write) = pending {
                    write.await;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let loaded = smol::unblock(Stats::read).await;
            if this
                .update(cx, |p, cx| {
                    match loaded {
                        Ok(days) => {
                            p.stats.days = days;
                            p.stats.loaded = true;
                            p.stats.prune(today());
                        }
                        Err(_) => p.stats.failed = true,
                    }
                    p.stats.last = Some(Instant::now());
                    if p.settings.page == Page::Stats {
                        p.stats.summarize(today());
                        cx.notify();
                    }
                })
                .is_err()
            {
                return;
            }
            let mut last_save = Instant::now();
            loop {
                smol::Timer::after(Duration::from_secs(5)).await;
                if this
                    .update(cx, |p, cx| {
                        let open = p.settings.page == Page::Stats;
                        if p.playback.playing {
                            p.sample_stats(None);
                        }
                        if last_save.elapsed() >= Duration::from_secs(30) {
                            p.stats.prune(today());
                            p.stats.flush(cx);
                            last_save = Instant::now();
                        }
                        if open {
                            p.stats.summarize(today());
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn sample_stats(&mut self, next: Option<&Playback>) {
        if self.prefs.listening && self.playback.playing {
            self.stats.sample(&self.playback, Instant::now(), today());
        } else {
            self.stats.last = Some(Instant::now());
        }
        if let Some(next) = next {
            self.stats.remaining = next.duration.saturating_sub(next.position);
        }
    }

    pub(crate) fn open_stats(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Page::Stats, w, cx);
    }

    pub(super) fn refresh_stats(&mut self) {
        self.sample_stats(None);
        self.stats.confirm = false;
        self.stats.summarize(today());
    }

    pub(crate) fn reset_rankings(&mut self) {
        self.stats.spotify = Default::default();
        self.stats.message = None;
        self.stats.fetched = None;
        self.stats.export = None;
    }
    pub(super) fn load_rankings(&mut self, cx: &mut Context<Self>) {
        if self.stats.loading
            || self
                .stats
                .fetched
                .is_some_and(|(at, delay)| at.elapsed().as_secs() < delay)
        {
            return;
        }
        self.stats.loading = true;
        let catalog = self.search.catalog.clone();
        let catalog_ref = catalog.clone();
        let task = self.runtime.spawn(async move {
            tokio::time::timeout(Duration::from_secs(12), catalog.rankings()).await
        });
        cx.spawn(async move |this, cx| {
            let result = task
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(Err(("Spotify took too long to respond.", 60)));
            let _ = this.update(cx, |p, cx| {
                p.stats.loading = false;
                if !Arc::ptr_eq(&catalog_ref, &p.search.catalog) {
                    return;
                }
                let delay = match result {
                    Ok(rows) => {
                        p.stats.message = rows
                            .iter()
                            .all(Vec::is_empty)
                            .then_some("Spotify hasn’t ranked any music yet.");
                        p.stats.spotify = rows;
                        3600
                    }
                    Err((message, delay)) => {
                        p.stats.message = Some(message);
                        delay
                    }
                };
                p.stats.fetched = Some((Instant::now(), delay));
                if p.settings.page == Page::Stats {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn ranked_rows(mut body: Div, summary: &Summary, source: &'static str) -> Div {
        for (group, (heading, rows)) in [
            ("Top artists", &summary.artists),
            ("Top songs", &summary.tracks),
        ]
        .into_iter()
        .enumerate()
        {
            if rows.is_empty() {
                continue;
            }
            body = body
                .child(line())
                .child(div().font_weight(FontWeight::BOLD).child(heading))
                .children(rows.iter().take(5).enumerate().map(|(i, (name, ms))| {
                    row()
                        .gap(px(10.))
                        .child(div().text_color(rgb(SECONDARY)).child((i + 1).to_string()))
                        .child(
                            crate::single_line()
                                .id((source, group * 5 + i))
                                .flex_1()
                                .tooltip(hint(name.clone()))
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(SECONDARY))
                                .child(duration(*ms)),
                        )
                }));
        }

        body
    }

    fn read_export(&mut self, cx: &mut Context<Self>) {
        if self.stats.importing {
            return;
        }
        self.stats.importing = true;
        self.stats.import_error = false;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open Spotify history JSON".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = match paths.await {
                Ok(Ok(Some(files))) => Some(
                    smol::unblock(move || {
                        Summary::from_spotify(files.into_iter().map(std::fs::read))
                    })
                    .await,
                ),
                Ok(Ok(None)) => None,
                _ => Some(None),
            };
            let _ = this.update(cx, |p, cx| {
                p.stats.importing = false;
                if let Some(data) = result {
                    p.stats.import_error = data.is_none();
                    p.stats.export = data;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn spotify_panel(&self, cx: &Context<Self>) -> Div {
        let stats = &self.stats;
        let mut body = div().flex().flex_col().gap(px(10.)).child(
            row()
                .justify_between()
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(16.))
                        .child("Spotify"),
                )
                .child(note("Last 4 weeks")),
        );
        if stats.loading {
            body = body.child(note("Getting your top artists and songs…"));
        } else if let Some(message) = stats.message {
            body = body.child(note(message));
        }
        for (label, rows) in ["Top artists", "Top songs"].into_iter().zip(&stats.spotify) {
            if rows.is_empty() {
                continue;
            }
            body = body.child(div().font_weight(FontWeight::BOLD).child(label));
            for (i, (uri, title)) in rows.iter().enumerate() {
                let id = uri.clone();
                let artist = id.starts_with("spotify:artist:");
                body = body.child(
                    focus_target(cx, (if artist { "rank-artist" } else { "rank-song" }, i))
                        .gap(px(10.))
                        .h(px(28.))
                        .rounded(px(5.))
                        .hover(|d| d.bg(rgba(0xffffff10)))
                        .tooltip(hint(format!(
                            "{} {title}",
                            if artist { "Open" } else { "Play" }
                        )))
                        .child(div().text_color(rgb(SECONDARY)).child((i + 1).to_string()))
                        .child(crate::single_line().flex_1().child(title.clone()))
                        .child(icon(
                            if artist {
                                "M9 6L15 12L9 18"
                            } else {
                                crate::PLAY
                            },
                            14.,
                            SECONDARY,
                            !artist,
                        ))
                        .on_click(cx.listener(move |p, _, _, cx| {
                            p.close_settings(cx);
                            if artist {
                                p.open_artist(id.clone(), cx)
                            } else {
                                p.play(id.clone(), cx)
                            }
                        })),
                );
            }
        }
        if let Some(export) = &stats.export {
            body = body.child(line()).child(
                row()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("History · {}", duration(export.total))),
                    )
                    .child(action(cx, "forget-export", "Remove").on_click(cx.listener(
                        |p, _, _, cx| {
                            p.stats.export = None;
                            cx.notify()
                        },
                    ))),
            );
            body = Self::ranked_rows(body, export, "export");
        } else {
            body=body.child(row().gap(px(8.)).child(action(cx,"import",if stats.importing{"Reading…"}else{"Open history…"}).on_click(cx.listener(|p,_,_,cx|p.read_export(cx))))
            .child(action(cx,"get-history","Get my data").on_click(|_,_,cx|cx.open_url("https://www.spotify.com/account/privacy/"))))
            .child(note(if stats.import_error{"No songs found. Select Spotify’s unzipped streaming history JSON files."}else{"Open Spotify history JSON for minutes across devices. Kept only until you quit."}));
        }
        body
    }

    pub(super) fn stats_page(&self, cx: &Context<Self>) -> Div {
        let stats = &self.stats;
        let summary = &stats.summary;
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.spotify_panel(cx))
            .child(line())
            .child(
                row()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("On this Mac"),
                    )
                    .child(segments(
                        "period",
                        &[(false, "7 days"), (true, "30 days")],
                        stats.month,
                        |p, month, cx| {
                            p.stats.month = month;
                            p.refresh_stats();
                            cx.notify()
                        },
                        cx,
                    )),
            );
        if stats.write_failed.load(Ordering::Relaxed) {
            body = body.child(note("Couldn’t save history. Retrying automatically."));
        }
        if stats.failed {
            body = body.child(note(
                "Couldn’t read listening history. Your file was left untouched.",
            ));
        } else if !stats.loaded {
            body = body.child(note("Loading listening history…"));
        } else if summary.total == 0 {
            body = body.child(note(if self.prefs.listening {
                "Play a song here to start your listening history."
            } else {
                "Listening history is paused."
            }));
        } else {
            let peak = *summary.daily.iter().max().unwrap();
            let now = Local::now().date_naive();
            body = body
                .child(
                    row()
                        .gap(px(10.))
                        .items_end()
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(28.))
                                .child(duration(summary.total)),
                        )
                        .child(
                            div()
                                .pb(px(4.))
                                .text_color(rgb(SECONDARY))
                                .child(crate::track_count(summary.tracks.len())),
                        ),
                )
                .child(row().gap(px(if stats.month { 3. } else { 9. })).children(
                    summary.daily.iter().enumerate().map(|(i, &ms)| {
                        let date = now - chrono::Days::new((summary.daily.len() - 1 - i) as u64);
                        div()
                            .id(("day", i))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .text_center()
                            .text_size(px(11.))
                            .text_color(rgb(SECONDARY))
                            .tooltip(hint(format!("{} · {}", date.format("%b %d"), duration(ms))))
                            .child(
                                div().flex().flex_col().justify_end().h(px(68.)).child(
                                    div()
                                        .rounded(px(3.))
                                        .bg(rgb(if ms == 0 { BORDER } else { ACCENT }))
                                        .h(px((68. * ms as f32 / peak as f32).max(2.))),
                                ),
                            )
                            .when(!stats.month, |d| d.child(date.format("%a").to_string()))
                    }),
                ));
            body = Self::ranked_rows(body, summary, "local");
        }
        if let Some(lib) = &self.library {
            body = body
                .child(line())
                .child(div().font_weight(FontWeight::BOLD).child("Your library"))
                .children(
                    [
                        ("Albums in library", lib.albums.len()),
                        ("Saved albums", lib.saved),
                        ("Liked songs", lib.likes.len()),
                        ("Playlists", lib.playlists.len()),
                        ("Unique tracks", lib.song_search.len()),
                    ]
                    .into_iter()
                    .map(|(label, n)| row().justify_between().child(label).child(crate::count(n))),
                );
        }
        let history = toggle(cx, "listening", self.prefs.listening, None).on_click(cx.listener(
            |p, _, _, cx| {
                p.refresh_stats();
                p.prefs.listening = !p.prefs.listening;
                p.save_preferences(cx);
            },
        ));
        body = body
            .child(line())
            .child(
                row()
                    .justify_between()
                    .child("Listening history")
                    .child(history),
            )
            .child(note(
                "Only playback here counts. Daily song totals stay on this Mac for 30 days.",
            ));
        if !stats.days.is_empty() {
            body = body.child(
                row()
                    .gap(px(8.))
                    .child(
                        action(
                            cx,
                            "reset-stats",
                            if stats.confirm {
                                "Delete history"
                            } else {
                                "Clear history"
                            },
                        )
                        .on_click(cx.listener(|p, _, _, cx| {
                            if p.stats.confirm {
                                p.stats.days.clear();
                                p.stats.by_artist.clear();
                                p.stats.dirty = true;
                                p.stats.flush(cx);
                                p.stats.last = Some(Instant::now());
                                p.stats.summarize(today());
                            }
                            p.stats.confirm = !p.stats.confirm;
                            cx.notify();
                        })),
                    )
                    .when(stats.confirm, |d| {
                        d.child(action(cx, "cancel-reset", "Cancel").on_click(cx.listener(
                            |p, _, _, cx| {
                                p.stats.confirm = false;
                                cx.notify()
                            },
                        )))
                    }),
            );
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Instant, Playback, Stats};
    #[test]
    fn active_time_ignores_seeks_pauses_and_sleep_and_stops_at_track_end() {
        let start = Instant::now();
        let mut s = Stats {
            loaded: true,
            last: Some(start),
            remaining: 9000,
            ..Default::default()
        };
        let mut p = Playback {
            playing: true,
            uri: "spotify:track:one".into(),
            artist: "Band".into(),
            ..Default::default()
        };
        let at = |n| start + Duration::from_secs(n);
        s.sample(&p, at(3), 70);
        p.position = 120000;
        s.sample(&p, at(4), 70);
        p.playing = false;
        s.sample(&p, at(9), 70);
        p.playing = true;
        s.sample(&p, at(30), 70);
        s.sample(&p, at(40), 94);
        s.summarize(100);
        assert_eq!(s.summary.total, 5000);
        assert_eq!(s.artist_time("Band").as_deref(), Some("9s"));
        s.month = true;
        s.summarize(99);
        assert_eq!(s.summary.total, 9000);
        assert_eq!(s.summary.tracks.len(), 1);
        s.prune(100);
        assert_eq!(s.artist_time("Band").as_deref(), Some("5s"));
        s.prune(124);
        assert!(s.days.is_empty() && s.by_artist.is_empty());
    }
}

#[cfg(test)]
mod export_tests {
    use super::Summary;
    #[test]
    fn spotify_history_totals() {
        let a=br#"[{"trackName":"A","artistName":"X","msPlayed":1000},{"trackName":"B","artistName":"Y","msPlayed":2000}]"#;
        let b=br#"[{"master_metadata_track_name":"A","master_metadata_album_artist_name":"X","ms_played":4000},{"ms_played":400}]"#;
        let summary = Summary::from_spotify([Ok(a.to_vec()), Ok(b.to_vec())].into_iter()).unwrap();
        assert_eq!(summary.total, 7000);
        assert_eq!(summary.artists[0], ("X".into(), 5000));
        assert!(Summary::from_spotify([Ok(a.to_vec()), Ok(vec![])].into_iter()).is_none());
    }
}
