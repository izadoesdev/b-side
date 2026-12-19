mod artist;
mod artwork;
mod audio;
mod context_menu;
mod deck;
mod library;
mod lyrics;
mod saves;
mod settings;
mod slider;
mod spotify;
mod storage;

use context_menu::Target;
use gpui::{prelude::*, *};

const QUEUE_LOOKAHEAD: usize = 3;

actions!(
    b_side,
    [
        Quit,
        Settings,
        Statistics,
        RevealSetting,
        Hide,
        Paste,
        Browse,
        Refresh,
        Liked,
        Find,
        Queue,
        Playlists,
        Songs,
        Mini,
        Toggle,
        Next,
        Previous,
        Shuffle,
        RepeatMode,
        Mute,
        Louder,
        Quieter,
        Forward,
        Back,
        GoBack,
        CoverStyle,
        Layout,
        ToggleLyrics,
        FullscreenLyrics,
        LikeSong,
        AddToPlaylist
    ]
);

fn ui_font() -> Font {
    static UI: LazyLock<Font> = LazyLock::new(|| font("DM Sans"));
    UI.clone()
}

fn number_font() -> Font {
    static NUMBERS: LazyLock<Font> = LazyLock::new(|| {
        let mut font = font(".SystemUIFont");
        font.features = FontFeatures(Arc::new(vec![("tnum".into(), 1)]));
        font
    });
    NUMBERS.clone()
}

fn main() {
    Application::new().run(|cx| {
        // GPUI on macOS matches weights using individual CoreText faces.
        cx.text_system()
            .add_fonts(vec![
                std::borrow::Cow::Borrowed(include_bytes!("../fonts/DM-Sans-400.ttf")),
                std::borrow::Cow::Borrowed(include_bytes!("../fonts/DM-Sans-500.ttf")),
                std::borrow::Cow::Borrowed(include_bytes!("../fonts/DM-Sans-600.ttf")),
                std::borrow::Cow::Borrowed(include_bytes!("../fonts/DM-Sans-700.ttf")),
            ])
            .expect("Embedded DM Sans fonts");
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &Hide, cx| cx.hide());
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-,", Settings, None),
            KeyBinding::new("cmd-w", GoBack, Some("Modal")),
            KeyBinding::new("cmd-w", Quit, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("cmd-v", Paste, None),
            KeyBinding::new("cmd-l", Liked, None),
            KeyBinding::new("cmd-o", Browse, None),
            KeyBinding::new("cmd-[", GoBack, None),
            KeyBinding::new("cmd-s", LikeSong, None),
            KeyBinding::new("cmd-shift-p", AddToPlaylist, None),
            KeyBinding::new("cmd-y", ToggleLyrics, None),
            KeyBinding::new("cmd-shift-y", FullscreenLyrics, None),
            KeyBinding::new("cmd-d", CoverStyle, None),
            KeyBinding::new("cmd-shift-l", Layout, None),
            KeyBinding::new("cmd-r", Refresh, None),
            KeyBinding::new("cmd-f", Find, None),
            KeyBinding::new("cmd-i", Statistics, None),
            KeyBinding::new("cmd-k", Find, None),
            KeyBinding::new("cmd-2", Queue, None),
            KeyBinding::new("cmd-1", Browse, None),
            KeyBinding::new("cmd-3", Playlists, None),
            KeyBinding::new("cmd-4", Songs, None),
            KeyBinding::new("cmd-shift-m", Mini, None),
            KeyBinding::new("space", Toggle, None),
            KeyBinding::new("cmd-shift-s", Shuffle, None),
            KeyBinding::new("cmd-shift-r", RepeatMode, None),
            KeyBinding::new("cmd-shift-down", Mute, None),
            KeyBinding::new("cmd-right", Next, None),
            KeyBinding::new("cmd-left", Previous, None),
            KeyBinding::new("right", Forward, None),
            KeyBinding::new("left", Back, None),
            KeyBinding::new("up", Louder, None),
            KeyBinding::new("down", Quieter, None),
        ]);
        cx.set_menus(vec![
            Menu {
                name: "B-Side".into(),
                items: vec![
                    MenuItem::action("Settings…", Settings),
                    MenuItem::separator(),
                    MenuItem::action("Hide B-Side", Hide),
                    MenuItem::action("Quit B-Side", Quit),
                ],
            },
            Menu {
                name: "Library".into(),
                items: vec![
                    MenuItem::action("Albums", Browse),
                    MenuItem::action("Playlists", Playlists),
                    MenuItem::action("Songs", Songs),
                    MenuItem::action("Up Next", Queue),
                    MenuItem::separator(),
                    MenuItem::action("Back", GoBack),
                    MenuItem::action("Search", Find),
                    MenuItem::action("Listening Statistics", Statistics),
                    MenuItem::action("Refresh Library", Refresh),
                    MenuItem::separator(),
                    MenuItem::action("Like or Unlike Song", LikeSong),
                    MenuItem::action("Add to Playlist…", AddToPlaylist),
                ],
            },
            Menu {
                name: "Playback".into(),
                items: vec![
                    MenuItem::action("Play or Pause", Toggle),
                    MenuItem::action("Previous Track", Previous),
                    MenuItem::action("Next Track", Next),
                    MenuItem::action("Go Back 10 Seconds", Back),
                    MenuItem::action("Skip Ahead 10 Seconds", Forward),
                    MenuItem::separator(),
                    MenuItem::action("Shuffle", Shuffle),
                    MenuItem::action("Change Repeat Mode", RepeatMode),
                    MenuItem::action("Play Liked Songs", Liked),
                    MenuItem::action("Play from Clipboard", Paste),
                    MenuItem::separator(),
                    MenuItem::action("Volume Up", Louder),
                    MenuItem::action("Volume Down", Quieter),
                    MenuItem::action("Mute or Unmute", Mute),
                ],
            },
            Menu {
                name: "View".into(),
                items: vec![
                    MenuItem::action("Switch Grid and List", Layout),
                    MenuItem::action("Cycle Cover Style", CoverStyle),
                    MenuItem::separator(),
                    MenuItem::action("Mini Player", Mini),
                    MenuItem::action("Show or Hide Lyrics", ToggleLyrics),
                    MenuItem::action("Full Screen Lyrics", FullscreenLyrics),
                ],
            },
        ]);
        cx.on_window_closed(|cx| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(1080.), px(780.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(340.), px(208.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("B-Side".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(16.), px(19.))),
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Player::new(window, cx)),
        )
        .expect("Could not open B-Side");
        cx.activate(true);
    });
}

use library::{Album, Library, Song};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use spotify::{Audio, Playback};
use std::collections::HashMap;
use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use slider::Slider;
use std::{cell::RefCell, rc::Rc, time::Instant};
const BG: u32 = 0x060606;
const RAIL: u32 = 0x111111;
const SEAM: u32 = 0x202020;
const PANEL: u32 = 0x1f1f1f;
const BORDER: u32 = 0x303030;
const TEXT: u32 = 0xffffff;
const SECONDARY: u32 = 0xb7b7b7;
const MUTED: u32 = 0x999999;
const ACCENT: u32 = 0x1ed661;
const ACCENT_HOVER: u32 = 0x3be77b;
const ACCENT_PRESSED: u32 = 0x18b451;
const LYRIC_BG: u32 = 0x1b1d21;
const LEFT: &str = "M15 5L8 12L15 19";
const MUSIC: &str = "M9 17V5L20 3V15M9 17A3.5 3 0 1 1 2 17A3.5 3 0 1 1 9 17M20 15A3.5 3 0 1 1 13 15A3.5 3 0 1 1 20 15M9 9L20 7";
const PLAY: &str = "M6 3.5Q6 2.4 7.4 3.2L21 11Q22.5 12 21 13L7.4 20.8Q6 21.6 6 20.5Z";
const PAUSE: &str = "M5 4Q5 3 6 3H9Q10 3 10 4V20Q10 21 9 21H6Q5 21 5 20ZM14 4Q14 3 15 3H18Q19 3 19 4V20Q19 21 18 21H15Q14 21 14 20Z";
const REFRESH: &str = "M20 10A8 8 0 1 0 19 16M20 4V10H14";
const SEARCH: &str = "M16.5 10.5A6.5 6.5 0 1 1 3.5 10.5A6.5 6.5 0 1 1 16.5 10.5M15 15L21 21";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Albums,
    Playlists,
    Songs,
    Queue,
}
const TABS: [(Tab, &str); 4] = [
    (Tab::Albums, "Albums"),
    (Tab::Playlists, "Playlists"),
    (Tab::Songs, "Songs"),
    (Tab::Queue, "Up Next"),
];
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    All,
    Saved,
    Likes,
    Lists,
}
#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
enum Sort {
    #[default]
    Library,
    Title,
    Artist,
}

use settings::Preferences;

#[derive(Clone, Copy, Default, PartialEq)]
struct Rows {
    columns: usize,
    height: f32,
}

const TILE_CAPTION: f32 = 74.;

fn tile_gap(width: f32) -> f32 {
    if width < 700. { 13. } else { 17. }
}

impl Rows {
    fn grid(width: f32, height: f32) -> Option<Self> {
        if width < 520. {
            return None;
        }
        let gap = tile_gap(width);
        let available = width - 2. * gutter(width);
        let columns = ((available + gap) / (140. + gap)).floor().max(3.);
        let side = (available + gap) / columns - gap;
        let row = Self {
            columns: columns as usize,
            height: side + TILE_CAPTION,
        };
        (row.height <= height).then_some(row)
    }

    fn step(
        self,
        current: Option<usize>,
        len: usize,
        forward: bool,
        vertical: bool,
    ) -> Option<usize> {
        let last = len.checked_sub(1)?;
        let stride = if vertical { self.columns.max(1) } else { 1 };
        Some(match current {
            None => 0,
            Some(i) if forward => (i + stride).min(last),
            Some(i) => i.saturating_sub(stride),
        })
    }

    fn reflow(self, old: Self, offset: f32) -> f32 {
        if old.height <= 0. || self.columns == 0 {
            return 0.;
        }
        let position = offset / old.height;
        let row = position.floor() as usize * old.columns / self.columns;
        (row as f32 + position.fract()) * self.height
    }
}

struct Location {
    tab: Tab,
    source: Source,
    query: String,
    scroll: UniformListScrollHandle,
    rows: Rows,
}

fn tab_step(current: Option<usize>, count: usize, reverse: bool) -> usize {
    if reverse {
        (current.unwrap_or(0) + count - 1) % count
    } else {
        current.map_or(0, |i| (i + 1) % count)
    }
}

// Keep a single virtual list even when a record is expanded.
fn library_row(row: usize, expanded: Option<(usize, usize)>) -> (usize, bool) {
    let Some((at, count)) = expanded else {
        return (row, false);
    };
    if row <= at {
        (row, false)
    } else if row <= at + count {
        (row - at - 1, true)
    } else {
        (row - count, false)
    }
}

enum OpenedFrom {
    Page(Location),
    Row(usize),
}

struct Detail {
    record: Album,
    origin: OpenedFrom,
    extra: HashMap<String, Song>,
    duration: std::cell::OnceCell<Option<u64>>,
    loading: bool,
    error: Option<&'static str>,
}

#[derive(Default)]
struct Search {
    artists: artist::History,
    origin: Option<(UniformListScrollHandle, Rows)>,
    scoped: bool,
    catalog: Arc<library::Catalog>,
    task: Option<tokio::task::AbortHandle>,
    hits: Arc<library::Hits>,
    recent: indexmap::IndexMap<String, (Instant, Arc<library::Hits>)>,
    ids: Vec<String>,
    error: Option<&'static str>,
}

impl Search {
    const INSTANT: usize = 4;
    fn merge(&mut self, hits: Arc<library::Hits>) {
        // Pin the instant matches. Put Spotify above the rest of the library.
        let split = self.ids.len().min(Self::INSTANT);
        let mut rest = self.ids.split_off(split);
        rest.retain(|id| !hits.contains_key(id));
        for id in hits.keys() {
            if !self.ids[..split].contains(id) {
                self.ids.push(id.clone());
            }
        }
        self.ids.append(&mut rest);
        self.hits = hits;
    }
}

struct Player {
    stats: settings::stats::Stats,
    artist: Option<artist::ArtistPage>,
    search: Search,
    focus: FocusHandle,
    runtime: tokio::runtime::Runtime,
    audio: Option<Audio>,
    commands: smol::channel::Sender<Value>,
    playback: Playback,
    timeline: Entity<Slider>,
    level: Entity<Slider>,
    saved_volume: u8,
    queue: Vec<Playback>,
    shortcuts: Vec<usize>,
    sidebar_scroll: UniformListScrollHandle,
    tab: Tab,
    tab_origin: f32,
    source: Source,
    detail: Option<Detail>,
    tabs: [Option<Location>; 4],
    prefs: Preferences,
    settings: settings::SettingsState,
    album_load: Option<Task<()>>,
    last_refresh: Option<Instant>,
    sync_warning: Option<&'static str>,
    query: String,
    editing: bool,
    selected: bool,
    cursor: Option<usize>,
    hovered_tile: Option<usize>,
    clicked_record: Option<String>,
    menu: Option<context_menu::Menu>,
    visible: Vec<usize>,
    scroll: UniformListScrollHandle,
    rows: Rows,
    browser: AnyView,
    lyrics: Option<Entity<lyrics::Lyrics>>,
    floating_lyrics: Option<Entity<lyrics::Lyrics>>,
    lists_collapsed: bool,
    lyric_cache: Entity<lyrics::Cache>,
    saves: saves::Saves,
    restore: Size<Pixels>,
    switch_time: Instant,
    library: Option<Arc<Library>>,
    refreshing: bool,
    artwork: artwork::Artwork,
    note: Option<&'static str>,
}

impl Player {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        let parent = cx.entity();
        let browser = cx.new(|_| Browser(parent.downgrade()));
        let prefs = Preferences::load();
        let mut player = Self {
            focus,
            runtime: tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .worker_threads(1)
                .build()
                .expect("Background player"),
            commands: smol::channel::unbounded().0,
            audio: None,
            playback: Playback::default(),
            timeline: cx.new(|cx| Slider::timeline(parent.downgrade(), window, cx)),
            level: cx.new(|_| Slider::new(parent.downgrade(), false)),
            saved_volume: 40,
            queue: Vec::new(),
            shortcuts: Vec::new(),
            sidebar_scroll: UniformListScrollHandle::new(),
            tab: Tab::Albums,
            tab_origin: 0.,
            source: Source::All,
            detail: None,
            tabs: Default::default(),
            prefs,
            settings: Default::default(),
            album_load: None,
            last_refresh: None,
            sync_warning: None,
            query: String::new(),
            search: Search::default(),
            stats: Default::default(),
            artist: None,
            editing: false,
            cursor: None,
            hovered_tile: None,
            clicked_record: None,
            menu: None,
            selected: false,
            visible: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            rows: Rows::default(),
            lyrics: None,
            floating_lyrics: None,
            lists_collapsed: false,
            lyric_cache: cx.new(lyrics::Cache::new),
            saves: Default::default(),
            browser: AnyView::from(browser)
                .cached(StyleRefinement::default().flex_1().min_h_0().w_full()),
            restore: size(px(1080.), px(780.)),
            switch_time: Instant::now() - Duration::from_secs(1),
            note: None,
            library: None,
            refreshing: false,
            artwork: artwork::Artwork::new(),
        };
        cx.observe(&player.lyric_cache, |p, cache, cx| {
            let peaks = artwork::accents(p.playback.duration, cache.read(cx).cues(&p.playback.uri));
            p.timeline.update(cx, |s, cx| s.update_cues(peaks, cx));
        })
        .detach();
        cx.on_app_quit(|this, _| {
            this.audio.take();
            async {}
        })
        .detach();
        Self::start_stats(cx);
        player.start(cx);
        player.refreshing = true;
        let cached = player
            .runtime
            .spawn_blocking(|| Library::cached(&spotify::directory()));
        cx.spawn(async move |this, cx| {
            let library = cached.await.ok().flatten();
            let _ = this.update(cx, |p, cx| {
                p.refreshing = false;
                if let Some(lib) = library {
                    p.show(lib, cx);
                }
                p.auto_clean(cx);
                p.refresh(cx);
            });
            while this.upgrade().is_some() {
                smol::Timer::after(Duration::from_secs(300)).await;
                if this
                    .update(cx, |p, cx| {
                        p.refresh_if_stale(cx);
                        p.auto_clean(cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.observe_window_activation(window, |p, w, cx| {
            if w.is_window_active() {
                p.refresh_audio(cx);
                p.refresh_if_stale(cx);
            } else {
                p.clicked_record = None;
                if p.menu.take().is_some() {
                    p.notify_library(cx);
                }
            }
        })
        .detach();
        player
    }

    // The cached library also provides the sidebar and the scroll hit targets.
    fn notify_library(&self, cx: &mut Context<Self>) {
        App::notify(cx, self.browser.entity_id());
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        match Audio::start(&mut self.prefs) {
            Ok(audio) => self.audio = Some(audio),
            Err(_) => {
                self.note = Some("Spotify Soloist is unavailable");
                return;
            }
        }
        let (tx, rx) = smol::channel::unbounded();
        self.commands = tx;
        let (updates, events) = smol::channel::unbounded();
        self.runtime.spawn(async move {
            if let Err(message) = spotify::listen(rx, updates.clone()).await {
                let _ = updates.send(Err(message)).await;
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update(cx, |this, cx| match event {
                        Ok(spotify::Event::Now(playback)) => this.apply(playback, cx),
                        Ok(spotify::Event::Queue(queue)) => {
                            if queue != this.queue {
                                let count_changed = this.queue.len() != queue.len();
                                this.queue = queue;
                                this.prefetch_queue(cx);
                                this.sync_lyrics(cx);
                                if this.showing_queue() {
                                    this.filter();
                                }
                                if this.tab == Tab::Queue || this.is_songs() {
                                    this.notify_library(cx);
                                } else if count_changed {
                                    App::notify(cx, this.browser.entity_id());
                                }
                            }
                        }
                        Ok(spotify::Event::PlaybackError) => {
                            this.notice("Spotify couldn’t complete that action".into(), cx)
                        }
                        Err(note) => {
                            this.note = Some(note);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.audio.take();
                this.sample_stats(None);
                this.playback.playing = false;
                this.timeline.update(cx, |s, cx| {
                    s.sync(s.value(), this.playback.duration, false, cx)
                });
                this.notify_library(cx);
            });
        })
        .detach();
    }

    fn show(&mut self, library: Library, cx: &mut Context<Self>) {
        let library = Arc::new(library);
        if self.prefs.preload {
            self.prefetch_library(library.clone());
        }
        self.replace_library(library, cx);
    }

    fn replace_library(&mut self, library: Arc<Library>, cx: &mut Context<Self>) {
        if let Some(detail) = &mut self.detail {
            let records = if self.tab == Tab::Albums {
                &library.albums
            } else {
                &library.playlists
            };
            if let Some(record) = records.iter().find(|a| a.uri == detail.record.uri) {
                detail.record = record.clone();
                detail.duration.take();
            } else {
                self.leave_detail();
            }
        }
        self.shortcuts = library
            .playlists
            .iter()
            .enumerate()
            .filter_map(|(i, p)| (p.can_play() || !p.revision.is_empty()).then_some(i))
            .collect();
        self.library = Some(library);
        self.filter();
        self.notify_library(cx);
    }
    fn refresh_if_stale(&mut self, cx: &mut Context<Self>) {
        if self
            .last_refresh
            .is_some_and(|t| t.elapsed() >= Duration::from_secs(60))
        {
            self.refresh(cx);
        }
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_library(false, cx);
    }

    fn refresh_library(&mut self, sign_in: bool, cx: &mut Context<Self>) {
        if self.refreshing || self.saves.busy() {
            return;
        }
        let revision = self.saves.revision;
        self.sync_warning = None;
        self.artwork.retry();
        if self.audio.is_none() {
            self.start(cx);
        }
        self.refreshing = true;
        let old = self.library.clone();
        if sign_in {
            self.reset_rankings();
            self.reset_filter(cx);
            self.search = Search::default();
        }
        let catalog = self.search.catalog.clone();
        let task = self.runtime.spawn(async move {
            let dir = spotify::directory();
            if sign_in {
                tokio::time::timeout(Duration::from_secs(180), library::sign_in(&dir))
                    .await
                    .map_err(|_| library::SIGN_IN)??;
            }
            let library = tokio::time::timeout(
                Duration::from_secs(180),
                library::load(&catalog, &dir, old.as_deref()),
            )
            .await
            .map_err(|_| "Library request timed out")??;
            let warning = library.partial.then_some("Some items couldn’t refresh");
            if !library.replaces(old.as_deref()) {
                return Ok((None, warning));
            }
            Ok((Some(library), warning))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or(Err("Couldn’t refresh library"));
            let _ = this.update(cx, |p, cx| {
                p.last_refresh = Some(Instant::now());
                p.refreshing = false;
                if p.saves.revision != revision || p.saves.busy() {
                    p.notify_library(cx);
                    return;
                }
                match result {
                    Ok((new, warning)) => {
                        if let Some(library) = new {
                            p.show(library, cx);
                            p.save_library(cx);
                        }
                        p.sync_warning = warning;
                    }
                    Err(error) => {
                        p.sync_warning = Some(if p.library.is_some() {
                            "Using cached library"
                        } else {
                            error
                        })
                    }
                }
                p.notify_library(cx);
            });
        })
        .detach();
        self.notify_library(cx);
    }

    fn apply(&mut self, playback: Playback, cx: &mut Context<Self>) {
        self.sample_stats(Some(&playback));
        self.timeline.update(cx, |s, cx| {
            if self.playback.uri != playback.uri || self.playback.duration != playback.duration {
                s.reset_waveform(cx);
            }
            s.sync(playback.position, playback.duration, playback.playing, cx)
        });
        self.level
            .update(cx, |s, cx| s.sync(playback.volume.into(), 100, false, cx));
        if !playback.uri.is_empty() && playback.uri != self.playback.uri {
            self.request_queue();
        }
        self.playback.position = playback.position;
        if self.playback != playback || self.note.is_some() {
            self.note = None;
            let update_lyrics = playback.uri != self.playback.uri
                || playback.duration != self.playback.duration
                || playback.title != self.playback.title
                || playback.playing && !self.playback.playing;
            let active_changed = playback.uri != self.playback.uri
                || playback.context != self.playback.context
                || playback.playing != self.playback.playing;
            self.playback = playback;
            if update_lyrics {
                self.sync_lyrics(cx);
            }
            if active_changed {
                self.notify_library(cx);
            } else {
                cx.notify();
            }
        }
    }

    fn sync_lyrics(&self, cx: &mut Context<Self>) {
        self.lyric_cache
            .update(cx, |cache, cx| cache.sync(self, cx));
    }

    fn fullscreen_lyrics(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let entering = self.lyrics.is_none();
        if entering {
            self.open_lyrics_stage(w, cx);
        }
        if !entering || !w.is_fullscreen() {
            w.toggle_fullscreen();
        }
    }

    fn fullscreen_button(&self, full: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        button("full-lyrics")
            .size(px(28.))
            .tooltip(hint(if full {
                "Exit full screen   ⇧⌘Y"
            } else {
                "Full screen lyrics   ⇧⌘Y"
            }))
            .child(icon(
                if full {
                    "M4 9H9V4M20 9H15V4M4 15H9V20M20 15H15V20"
                } else {
                    "M9 4H4V9M15 4H20V9M4 15V20H9M15 20H20V15"
                },
                17.,
                SECONDARY,
                false,
            ))
            .on_click(cx.listener(|p, _, w, cx| p.fullscreen_lyrics(w, cx)))
    }

    fn toggle_lyrics(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.reveal_library(w);
        if self.lyrics.is_some() || self.floating_lyrics.is_some() {
            return self.go_back(cx);
        }
        let parent = cx.weak_entity();
        self.floating_lyrics = Some(cx.new(|cx| lyrics::Lyrics::floating(parent, self, w, cx)));
        self.request_queue();
        cx.notify();
    }

    fn open_lyrics_stage(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.reveal_library(w);
        self.editing = false;
        self.selected = false;
        self.lyrics = Some(if let Some(view) = self.floating_lyrics.take() {
            view.update(cx, |lyrics, cx| lyrics.expand(cx));
            view
        } else {
            self.request_queue();
            let parent = cx.weak_entity();
            cx.new(|cx| lyrics::Lyrics::new(parent, self, w, cx))
        });
        self.notify_library(cx);
    }

    fn request_queue(&self) {
        // Background reads should never wake the audio process.
        let _ = self
            .commands
            .try_send(json!({"command":"get_queue","limit":50}));
    }

    fn collection(&self) -> &[Album] {
        self.records_for(self.tab)
    }

    fn records_for(&self, tab: Tab) -> &[Album] {
        let Some(lib) = self.library.as_deref() else {
            return &[];
        };
        if tab == Tab::Playlists {
            &lib.playlists
        } else {
            &lib.albums
        }
    }
    fn song(&self, id: &str) -> Option<&Song> {
        self.library
            .as_ref()
            .and_then(|lib| lib.songs.get(id))
            .or_else(|| self.detail.as_ref()?.extra.get(id))
            .or_else(|| self.search.hits.get(id))
            .or_else(|| self.artist.as_ref()?.songs()?.get(id))
    }

    fn location(&mut self) -> Location {
        Location {
            tab: self.tab,
            source: self.source,
            query: std::mem::take(&mut self.query),
            scroll: std::mem::replace(&mut self.scroll, UniformListScrollHandle::new()),
            rows: self.rows,
        }
    }

    fn restore_location(&mut self, pos: Location) {
        self.tab = pos.tab;
        self.source = pos.source;
        self.query = pos.query;
        self.scroll = pos.scroll;
        self.rows = pos.rows;
        self.editing = false;
        self.selected = false;
    }

    fn leave_detail(&mut self) {
        let Some(detail) = self.detail.take() else {
            return;
        };
        self.album_load = None;
        match detail.origin {
            OpenedFrom::Page(origin) => self.restore_location(origin),
            OpenedFrom::Row(row) => {
                self.artwork.invalidate_viewport();
                let state = self.scroll.0.borrow();
                let y = -f32::from(state.base_handle.offset().y);
                let offset =
                    disclosure_offset(y, row, detail.record.items.len(), self.line_height(), None);
                state.base_handle.set_offset(point(px(0.), -px(offset)));
            }
        }
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            self.notify_library(cx);
            return;
        }
        if self.settings.open() {
            self.close_settings(cx);
            return;
        }
        if self.saves.picker.take().is_some() {
            self.notify_library(cx);
            return;
        }
        if self.floating_lyrics.take().is_some() {
            cx.notify();
            return;
        }
        if self.lyrics.take().is_some() {
            self.start_transition();
            self.notify_library(cx);
            return;
        }
        if self.artist.is_some() {
            return self.artist_back(cx);
        }
        if self.search.origin.is_some() {
            return self.reset_filter(cx);
        }
        if self.detail.is_none() {
            return;
        }
        self.start_transition();
        self.leave_detail();
        self.filter();
        self.notify_library(cx);
    }

    fn page_detail(&self) -> Option<&Detail> {
        self.detail
            .as_ref()
            .filter(|d| matches!(d.origin, OpenedFrom::Page(_)))
    }

    fn showing_record(&self, uri: &str) -> bool {
        self.page_detail().is_some_and(|d| d.record.uri == uri)
    }

    fn at_tab_root(&self, tab: Tab) -> bool {
        self.tab == tab && self.detail.is_none()
    }

    fn expanded(&self) -> Option<(usize, usize)> {
        if self.searching() {
            return None;
        }
        let d = self.detail.as_ref()?;
        match d.origin {
            OpenedFrom::Row(row) => Some((row, d.record.items.len())),
            OpenedFrom::Page(_) => None,
        }
    }

    fn inspect(&mut self, tab: Tab, index: usize, cx: &mut Context<Self>) {
        self.open_record(tab, index, None, cx)
    }

    fn click_record(&mut self, tab: Tab, index: usize, row: Option<usize>, cx: &mut Context<Self>) {
        self.clicked_record = self
            .records_for(tab)
            .get(index)
            .filter(|r| r.can_play())
            .map(|r| r.uri.clone());
        self.open_record(tab, index, row, cx);
    }

    fn open_record(&mut self, tab: Tab, index: usize, row: Option<usize>, cx: &mut Context<Self>) {
        self.close_artist();
        if row.is_none() && self.search.origin.is_some() {
            self.reset_filter(cx);
        }
        if let Some(row) = row
            && self.expanded().is_some_and(|(i, _)| i == row)
        {
            self.leave_detail();
            self.notify_library(cx);
            return;
        }
        let Some(record) = self.records_for(tab).get(index) else {
            return;
        };
        if self.showing_record(&record.uri) {
            if self.lyrics.is_some() {
                self.go_back(cx);
            }
            return;
        }
        let record = record.clone();
        // Capture the visible tab before leave_detail restores the Back destination.
        if self.tab != tab || self.page_detail().is_none() {
            self.start_transition();
        }
        self.leave_detail();
        self.lyrics = None;
        let row = row.filter(|_| !record.items.is_empty());
        let origin = if let Some(row) = row {
            self.artwork.invalidate_viewport();
            let scroll = self.scroll.0.borrow().base_handle.clone();
            let y = -f32::from(scroll.offset().y);
            let viewport = f32::from(scroll.bounds().size.height);
            let offset = disclosure_offset(
                y,
                row,
                record.items.len(),
                self.line_height(),
                Some(viewport),
            );
            scroll.set_offset(point(px(0.), -px(offset)));
            OpenedFrom::Row(row)
        } else {
            OpenedFrom::Page(self.location())
        };
        self.tab = tab;
        self.detail = Some(Detail {
            record,
            origin,
            extra: HashMap::new(),
            duration: Default::default(),
            loading: false,
            error: None,
        });
        if row.is_none() {
            self.reset_filter(cx);
        } else {
            self.editing = false;
            self.cursor = None;
            self.notify_library(cx);
        }
        self.load_tracks(cx);
    }

    fn load_tracks(&mut self, cx: &mut Context<Self>) {
        let (Some(detail), Some(lib)) = (&mut self.detail, self.library.clone()) else {
            return;
        };
        if self.tab != Tab::Albums
            || detail.loading
            || detail
                .record
                .items
                .iter()
                .all(|id| lib.songs.contains_key(id))
        {
            return;
        }
        detail.loading = true;
        detail.error = None;
        let record = detail.record.clone();
        let task = self.runtime.spawn(async move {
            tokio::time::timeout(
                Duration::from_secs(18),
                library::album_tracks(&spotify::directory(), &record, &lib),
            )
            .await
            .unwrap_or(Err("Track list timed out"))
        });
        // Dropping the UI subscription when leaving a record keeps late results
        // out of other albums while the worker can still finish writing its cache.
        self.album_load = Some(cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or(Err("Couldn’t load tracks"));
            let _ = this.update(cx, |p, cx| {
                if let Some(detail) = &mut p.detail {
                    detail.loading = false;
                    match result {
                        Ok(tracks) => {
                            detail.extra = tracks;
                            detail.duration.take();
                        }
                        Err(message) => detail.error = Some(message),
                    }
                    p.filter();
                    p.notify_library(cx);
                }
            });
        }));
        self.notify_library(cx);
    }

    fn is_songs(&self) -> bool {
        self.searching() || self.tab == Tab::Songs || self.page_detail().is_some()
    }
    fn searching(&self) -> bool {
        self.artist.is_some() || self.search.origin.is_some() && !self.search.scoped
    }

    fn showing_queue(&self) -> bool {
        self.tab == Tab::Queue && !self.searching()
    }

    fn lookup(&mut self, cx: &mut Context<Self>) {
        if let Some(task) = self.search.task.take() {
            task.abort();
        }
        self.search.error = None;
        self.search
            .recent
            .retain(|_, (at, _)| at.elapsed() < Duration::from_secs(300));
        self.search.hits = Arc::default();
        self.search.ids.clear();
        let text = self.query.trim();
        if text.is_empty() {
            return;
        }
        let query = library::Query::parse(text);
        if let Some(lib) = &self.library {
            self.search.ids.extend(query.local(lib).cloned());
            let key = library::search_key(text.to_owned());
            if let Some(i) = self
                .search
                .ids
                .iter()
                .position(|id| lib.song_search[id].starts_with(&key))
            {
                self.search.ids[..=i].rotate_right(1);
            }
        }
        let key = text.to_lowercase();
        if let Some((_, hits)) = self.search.recent.get(&key) {
            self.search.merge(hits.clone());
            return;
        }
        let catalog = self.search.catalog.clone();
        let job = self.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(95)).await;
            tokio::time::timeout(Duration::from_secs(12), catalog.search(&query))
                .await
                .unwrap_or(Err("Spotify search timed out"))
        });
        let handle = job.abort_handle();
        let id = handle.id();
        self.search.task = Some(handle);
        cx.spawn(async move |this, cx| {
            let result = job.await.unwrap_or(Err("Couldn’t search Spotify"));
            let _ = this.update(cx, |p, cx| {
                if p.search.task.as_ref().is_none_or(|h| h.id() != id) {
                    return;
                }
                p.search.task = None;
                let cursor = p.cursor;
                match result {
                    Ok(hits) => {
                        let hits = Arc::new(hits);
                        p.search.recent.insert(key, (Instant::now(), hits.clone()));
                        if p.search.recent.len() > 12 {
                            p.search.recent.shift_remove_index(0);
                        }
                        p.search.merge(hits);
                    }
                    Err(message) => p.search.error = Some(message),
                }
                if p.searching() && p.artist.is_none() {
                    p.filter();
                    p.cursor = cursor;
                    p.notify_library(cx);
                }
            });
        })
        .detach();
    }

    fn filter(&mut self) {
        self.hovered_tile = None;
        self.artwork.invalidate_viewport();
        self.cursor = None;
        let query = library::search_key(self.query.trim().to_owned());
        let matches = library::matcher(&query);
        let mut visible = std::mem::take(&mut self.visible);
        visible.clear();
        if let Some(page) = &self.artist {
            visible.extend(0..page.songs().map_or(0, library::Hits::len));
        } else if self.searching() {
            let count = self.search.ids.len();
            visible.extend(
                0..if self.search.task.is_some() {
                    count.min(Search::INSTANT)
                } else {
                    count
                },
            );
        } else if self.tab == Tab::Queue {
            visible.extend(
                self.queue
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| {
                        query.is_empty()
                            || matches(&library::search_key(format!(
                                "{} {} {}",
                                t.title, t.artist, t.album_name
                            )))
                    })
                    .map(|(i, _)| i),
            );
        } else if let Some(lib) = &self.library {
            if self.is_songs() {
                if query.is_empty() {
                    let len = if let Some(detail) = self.page_detail() {
                        detail.record.items.len()
                    } else if self.source == Source::Likes {
                        lib.likes.len()
                    } else {
                        lib.song_search.len()
                    };
                    visible.extend(0..len);
                } else if let Some(detail) = self.page_detail() {
                    visible.extend(detail.record.items.iter().enumerate().filter_map(
                        |(i, uri)| {
                            (lib.song_search.get(uri).is_some_and(|s| matches(s))
                                || detail
                                    .extra
                                    .get(uri)
                                    .is_some_and(|s| matches(&s.search_key())))
                            .then_some(i)
                        },
                    ));
                } else if self.source == Source::Likes {
                    visible.extend(
                        lib.liked_rows
                            .iter()
                            .enumerate()
                            .filter_map(|(i, &row)| matches(&lib.song_search[row]).then_some(i)),
                    );
                } else {
                    visible.extend(
                        lib.song_search
                            .values()
                            .enumerate()
                            .filter_map(|(i, fields)| matches(fields).then_some(i)),
                    );
                }
            } else {
                let rows = self.collection();
                let range = match self.source {
                    Source::Saved => 0..lib.saved,
                    Source::Likes => lib.saved..lib.from_likes,
                    Source::Lists => lib.from_likes..rows.len(),
                    Source::All => 0..rows.len(),
                };
                if self.tab == Tab::Albums {
                    let accepts = |&i: &usize| query.is_empty() || matches(&lib.album_search[i]);
                    let order = match self.prefs.sort {
                        Sort::Library => None,
                        Sort::Title => Some(&lib.by_title),
                        Sort::Artist => Some(&lib.by_artist),
                    };
                    if let Some(order) = order {
                        visible.extend(
                            order
                                .iter()
                                .copied()
                                .filter(|i| range.contains(i))
                                .filter(accepts),
                        );
                    } else if query.is_empty() {
                        visible.extend(range);
                    } else {
                        visible.extend(range.filter(accepts));
                    }
                } else {
                    visible.extend(
                        range.filter(|&i| query.is_empty() || matches(&lib.playlist_search[i])),
                    );
                    if self.prefs.playlist_sort == Sort::Title {
                        visible
                            .sort_by(|&a, &b| lib.playlist_search[a].cmp(&lib.playlist_search[b]));
                    }
                    visible.sort_by_key(|&i| !rows[i].can_play() && rows[i].revision.is_empty());
                }
            }
        }
        if !self.searching()
            && let Some(detail) = &mut self.detail
            && let OpenedFrom::Row(row) = &mut detail.origin
        {
            if let Some(index) = self.library.as_ref().and_then(|lib| {
                visible
                    .iter()
                    .position(|&i| lib.albums[i].uri == detail.record.uri)
            }) {
                *row = index;
            } else {
                self.leave_detail();
            }
        }
        self.visible = visible;
    }

    fn reset_filter(&mut self, cx: &mut Context<Self>) {
        self.query.clear();
        self.editing = false;
        self.query_changed(cx);
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        self.close_artist();
        if self.query.is_empty() {
            if let Some(task) = self.search.task.take() {
                task.abort();
            }
            self.search.scoped = false;
            if let Some((scroll, rows)) = self.search.origin.take() {
                self.scroll = scroll;
                self.rows = rows;
            }
        } else {
            let old = std::mem::replace(&mut self.scroll, UniformListScrollHandle::new());
            self.search.origin.get_or_insert((old, self.rows));
            if self.searching() {
                self.lookup(cx);
            }
        }
        self.selected = false;
        self.filter();
        self.notify_library(cx);
    }
    fn switch(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.close_artist();
        if self.search.origin.is_some() {
            self.reset_filter(cx);
        }
        if self.at_tab_root(tab) {
            if self.lyrics.is_some() || self.saves.picker.is_some() {
                self.go_back(cx);
            }
            return;
        }
        self.lyrics = None;
        self.saves.picker = None;
        self.start_transition();
        self.leave_detail();
        if self.tab != tab {
            let old = self.location();
            let ix = old.tab as usize;
            self.tabs[ix] = Some(old);
            if let Some(location) = self.tabs[tab as usize].take() {
                self.restore_location(location);
            } else {
                self.tab = tab;
                self.source = if tab == Tab::Songs {
                    Source::Likes
                } else {
                    Source::All
                };
            }
        }
        if tab == Tab::Queue {
            self.request_queue();
        }
        self.editing = false;
        self.selected = false;
        self.filter();
        self.notify_library(cx);
    }

    fn list_layout(&self) -> bool {
        self.prefs.list || self.expanded().is_some()
    }

    fn set_layout(&mut self, list: bool, cx: &mut Context<Self>) {
        if self.list_layout() == list {
            return;
        }
        if self.expanded().is_some() {
            self.leave_detail();
        }
        self.prefs.list = list;
        self.start_transition();
        self.save_preferences(cx);
    }

    fn cycle_finish(&mut self, cx: &mut Context<Self>) {
        self.set_finish(self.prefs.finish.next(), cx)
    }

    fn set_finish(&mut self, finish: artwork::Finish, cx: &mut Context<Self>) {
        if self.prefs.finish != finish {
            self.prefs.finish = finish;
            self.artwork.reset(cx);
            self.prefetch_queue(cx);
            self.save_preferences(cx);
        }
    }

    fn move_result(&mut self, forward: bool, vertical: bool, cx: &mut Context<Self>) {
        self.cursor = self
            .rows
            .step(self.cursor, self.visible.len(), forward, vertical);
        if let Some(i) = self.cursor {
            let offset = self
                .expanded()
                .filter(|(row, _)| i > *row)
                .map_or(0, |(_, n)| n);
            self.scroll.scroll_to_item(
                (i + offset) / self.rows.columns.max(1),
                if forward {
                    ScrollStrategy::Bottom
                } else {
                    ScrollStrategy::Top
                },
            );
            self.notify_library(cx);
        }
    }

    fn focused_result(&self, index: usize) -> bool {
        self.editing && self.cursor.and_then(|i| self.visible.get(i)) == Some(&index)
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.clicked_record = None;
        let k = &e.keystroke;
        if self.menu_key(k, w, cx) {
            cx.stop_propagation();
            return;
        }
        if self.settings.open() {
            match k.key.as_str() {
                "escape" => self.close_settings(cx),
                "tab" => {
                    if k.modifiers.shift {
                        w.focus_prev()
                    } else {
                        w.focus_next()
                    }
                    w.dispatch_action(Box::new(RevealSetting), cx);
                }
                _ => {}
            }
            return;
        }
        if self.saves.picker.is_some() {
            self.picker_key(k, cx);
            return;
        }
        if k.modifiers.platform {
            if self.editing {
                match k.key.as_str() {
                    "a" => {
                        self.selected = !self.query.is_empty();
                        cx.notify();
                    }
                    "backspace" => {
                        self.query.clear();
                        self.query_changed(cx);
                    }
                    _ => {}
                }
            }
            return;
        }
        if k.modifiers.control || is_mini(w) {
            return;
        }
        if self.lyrics.is_some() {
            if k.key == "escape" {
                if w.is_fullscreen() {
                    w.toggle_fullscreen();
                } else {
                    self.go_back(cx)
                }
            }
            return;
        }
        match k.key.as_str() {
            "tab" => {
                let i = tab_step(Some(self.tab as usize), TABS.len(), k.modifiers.shift);
                return self.switch(TABS[i].0, cx);
            }
            "escape"
                if self.artist.is_some()
                    || self.floating_lyrics.is_some()
                    || self.detail.is_some() && self.query.is_empty() =>
            {
                return self.go_back(cx);
            }
            "escape" if self.query.is_empty() => {
                self.editing = false;
                self.selected = false;
                self.cursor = None;
                self.notify_library(cx);
                return;
            }
            "escape" => {
                self.query.clear();
                self.editing = false;
            }
            "backspace" if self.editing => {
                if self.selected {
                    self.query.clear();
                } else {
                    self.query.pop();
                }
            }
            "enter" if self.editing => {
                if let Some(&i) = self.visible.get(self.cursor.unwrap_or(0)) {
                    self.editing = false;
                    self.selected = false;
                    if k.modifiers.shift && !self.is_songs() && self.tab != Tab::Queue {
                        return self.inspect(self.tab, i, cx);
                    }
                    self.open_item(i, cx);
                }
                self.notify_library(cx);
                return;
            }
            "/" if !self.editing => {
                self.editing = true;
                self.selected = !self.query.is_empty();
                cx.notify();
                return;
            }
            _ => {
                let Some(text) = &k.key_char else {
                    return;
                };
                if text
                    .chars()
                    .any(|ch| ch.is_control() || ('\u{f700}'..='\u{f8ff}').contains(&ch))
                {
                    return;
                }
                if self.selected || self.artist.is_some() && !self.editing {
                    self.query.clear();
                }
                self.editing = true;
                self.query.push_str(text);
            }
        }
        self.query_changed(cx);
    }

    fn track_uri(&self, index: usize) -> Option<&str> {
        if let Some(page) = &self.artist {
            return page.songs()?.get_index(index).map(|(id, _)| id.as_str());
        }
        if self.searching() {
            return self.search.ids.get(index).map(String::as_str);
        }
        if self.tab == Tab::Queue {
            self.queue.get(index).map(|t| t.uri.as_str())
        } else if let Some(detail) = &self.detail {
            detail.record.items.get(index).map(String::as_str)
        } else {
            let lib = self.library.as_ref()?;
            if self.source == Source::Likes {
                lib.likes.get(index).map(String::as_str)
            } else {
                lib.song_search
                    .get_index(index)
                    .map(|(uri, _)| uri.as_str())
            }
        }
    }

    fn open_item(&mut self, index: usize, cx: &mut Context<Self>) {
        let uri = if self.tab == Tab::Queue || self.is_songs() {
            self.track_uri(index)
        } else {
            let Some(record) = self.collection().get(index) else {
                return;
            };
            if !record.can_play() {
                return self.inspect(self.tab, index, cx);
            }
            Some(record.uri.as_str())
        };
        if let Some(uri) = uri.map(str::to_owned) {
            if self.is_songs() && self.song(&uri).is_none_or(|t| t.name.is_empty()) {
                self.notice("Unavailable on Spotify".into(), cx);
            } else if uri.starts_with("spotify:local:") {
                self.notice("Local file unavailable on this Mac".into(), cx);
            } else {
                self.play_or_toggle(&uri, cx);
            }
        }
    }
    fn play_if_needed(&mut self, uri: &str, cx: &mut Context<Self>) {
        if !self.active(uri) {
            self.play_or_toggle(uri, cx);
        }
    }

    fn play_or_toggle(&mut self, uri: &str, cx: &mut Context<Self>) {
        if self.playback.matches(uri) {
            self.toggle(cx);
        } else {
            self.play(uri.into(), cx);
        }
    }

    fn send(&mut self, cmd: Value, cx: &mut Context<Self>) {
        if self.audio.is_none() {
            self.note = Some("Reconnecting…");
            self.start(cx);
            cx.notify();
        }
        if self.audio.is_some() && self.commands.try_send(cmd).is_err() {
            self.notice("The audio player disconnected".into(), cx);
        }
    }

    fn play(&mut self, uri: String, cx: &mut Context<Self>) {
        self.send(json!({"command":"play","uri":uri}), cx);
        self.editing = false;
        self.notify_library(cx);
    }

    fn liked(&mut self, cx: &mut Context<Self>) {
        if let Some(lib) = &self.library {
            self.play(lib.liked.clone(), cx);
        }
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.send(
            json!({"command":if self.playback.playing {"pause"} else {"play"}}),
            cx,
        );
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if self.playback.volume > 0 {
            self.saved_volume = self.playback.volume;
            self.volume(0, cx);
        } else {
            self.volume(self.saved_volume, cx);
        }
    }

    fn shuffle(&mut self, cx: &mut Context<Self>) {
        self.send(
            json!({"command":"set_shuffle","enabled":!self.playback.shuffle}),
            cx,
        );
    }

    fn repeat(&mut self, cx: &mut Context<Self>) {
        if self.playback.repeat_track {
            self.send(json!({"command":"set_repeat_track","enabled":false}), cx);
        } else {
            self.send(
                json!({"command":"set_repeat_context","enabled":!self.playback.repeat}),
                cx,
            );
            if self.playback.repeat {
                self.send(json!({"command":"set_repeat_track","enabled":true}), cx);
            }
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.saves.picker {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                picker.append(text.lines().next().unwrap_or_default());
                cx.notify();
            }
            return;
        }
        if self.editing {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                if self.selected {
                    self.query.clear();
                    self.selected = false;
                }
                self.query.push_str(text.lines().next().unwrap_or_default());
                self.query_changed(cx);
            }
            return;
        }
        if let Some(uri) = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .and_then(|t| spotify::uri(&t))
        {
            self.play(uri, cx);
        } else {
            self.notice("No Spotify link on clipboard".into(), cx);
        }
    }

    fn seek(&mut self, offset: i32, cx: &mut Context<Self>) {
        let p = &self.playback;
        if p.duration > 0 {
            let ms = self
                .timeline
                .read(cx)
                .value()
                .saturating_add_signed(offset)
                .min(p.duration);
            self.send(json!({"command":"seek","position_ms":ms}), cx);
        }
    }

    fn volume(&mut self, percent: u8, cx: &mut Context<Self>) {
        self.send(
            json!({"command":"set_volume","volume":percent.min(100)}),
            cx,
        );
    }
}

fn row() -> Div {
    div().flex().items_center()
}

fn single_line() -> Div {
    // Remeasure once flex layout provides the actual width for the ellipsis.
    div()
        .min_w_0()
        .whitespace_normal()
        .text_ellipsis()
        .line_clamp(1)
}

// GPUI 0.2 truncates at twice the width before wrapping, so a word moved to
// line two can push the ellipsis offscreen. Measure the actual second line.
struct WrappedTitle(String);

impl IntoElement for WrappedTitle {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for WrappedTitle {
    type RequestLayoutState = (Rc<RefCell<WrappedLine>>, Pixels);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = w.text_style();
        let font_size = style.font_size.to_pixels(w.rem_size());
        let h = w.line_height();
        let text = std::mem::take(&mut self.0);
        let text: SharedString = if text.contains(['\r', '\n']) {
            text.replace(['\r', '\n'], " ")
        } else {
            text
        }
        .into();
        let line = Rc::new(RefCell::new(WrappedLine::default()));
        let measured = line.clone();
        let layout = w.request_measured_layout(Style::default(), move |known, available, w, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(x) => Some(x.max(px(1.))),
                _ => None,
            });
            let shape = |value: SharedString| {
                let run = style.to_run(value.len());
                w.text_system()
                    .shape_text(value, font_size, &[run], width, Some(3))
                    .ok()
                    .and_then(|mut lines| lines.pop())
                    .unwrap_or_default()
            };
            let mut title = shape(text.clone());
            if let Some(width) = width
                && title.wrap_boundaries().len() > 1
            {
                let suffix = "…";
                let dots = w.text_system().shape_line(
                    suffix.into(),
                    font_size,
                    &[style.to_run(suffix.len())],
                    None,
                );
                let end = title
                    .index_for_position(point(width - dots.width, h), h)
                    .unwrap_or_else(|end| end);
                title = shape(format!("{}{suffix}", text[..end].trim_end()).into());
            }
            let size = title.size(h);
            debug_assert!(size.height <= 2. * h);
            *measured.borrow_mut() = title;
            size
        });
        (layout, (line, h))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (line, h): &mut Self::RequestLayoutState,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        let _ = line
            .borrow()
            .paint(bounds.origin, *h, TextAlign::Left, None, w, cx);
    }
}

const HEADER: f32 = 54.;
const TAB_HEIGHT: f32 = 39.;
const WIDE_PLAYER: f32 = 740.;

fn filter_height(width: f32) -> f32 {
    if width < 520. { 43. } else { 46. }
}

fn library_height(size: Size<Pixels>) -> f32 {
    let tabs = if sidebar_width(size) > 0. {
        0.
    } else {
        TAB_HEIGHT
    };
    f32::from(size.height) - HEADER - tabs - deck_height(f32::from(size.width))
}

fn sidebar_width(size: Size<Pixels>) -> f32 {
    // Leave room for all four tabs, at least one playlist, and the settings row.
    if size.width >= px(840.) && size.height >= px(440.) {
        192.
    } else {
        0.
    }
}

fn gutter(width: f32) -> f32 {
    (width * 0.027).round().clamp(14., 30.)
}

fn deck_height(width: f32) -> f32 {
    if width < WIDE_PLAYER { 144. } else { 86. }
}

fn is_mini(w: &Window) -> bool {
    library_height(w.viewport_size()) < 126.
}

type Glyphs = HashMap<(&'static str, u32, bool), Arc<Image>>;
thread_local! {static GLYPHS: RefCell<Glyphs> = RefCell::default();}

fn icon(path: &'static str, side: f32, color: u32, filled: bool) -> impl IntoElement {
    let image=GLYPHS.with_borrow_mut(|cache| cache.entry((path,color,filled)).or_insert_with(||{
        // GPUI's in-memory SVG path sends RGBA bytes to the BGRA atlas.
        let color = color.swap_bytes() >> 8;
        let paint=if filled {format!("fill='#{color:06x}'")}
            else{format!("fill='none' stroke='#{color:06x}' stroke-width='1.85' stroke-linecap='round' stroke-linejoin='round'")};
        let svg=format!("<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64' viewBox='0 0 24 24'><path {paint} d='{path}'/></svg>");
        Arc::new(Image::from_bytes(ImageFormat::Svg,svg.into_bytes()))
    }).clone());
    img(image).size(px(side)).flex_none()
}

fn clock(ms: u32) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}

fn button_base(id: &'static str) -> Stateful<Div> {
    row()
        .id(id)
        .flex_none()
        .size(px(30.))
        .justify_center()
        .rounded(px(5.))
        .cursor_pointer()
}

fn button(id: &'static str) -> Stateful<Div> {
    button_base(id)
        .hover(|s| s.bg(rgba(0xffffff13)))
        .active(|s| s.bg(rgba(0xffffff23)))
}

struct Tip(SharedString);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(6.))
            .max_w(px(310.))
            .whitespace_normal()
            .font(ui_font())
            .bg(rgb(0x303030))
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(0x484848))
            .text_color(rgb(TEXT))
            .text_size(px(12.))
            .child(self.0.clone())
    }
}

fn hint(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

fn count(n: usize) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        format!("{},{:03}", count(n / 1000), n % 1000)
    }
}

fn track_count(n: usize) -> String {
    if n == 1 {
        "1 track".into()
    } else {
        format!("{} tracks", count(n))
    }
}

impl Player {
    fn reveal_library(&self, w: &mut Window) {
        if is_mini(w) {
            w.resize(self.restore);
        }
    }

    fn mini(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if w.is_fullscreen() {
            return;
        }
        let current = w.viewport_size();
        if is_mini(w) {
            w.resize(self.restore);
        } else {
            self.restore = current;
            self.editing = false;
            self.selected = false;
            w.resize(size(px(456.), px(208.)));
        }
        self.notify_library(cx);
    }

    fn titlebar(&self, mini: bool, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let width = f32::from(w.viewport_size().width);
        let full = w.is_fullscreen();
        let lyrics = self.lyrics.is_some() && !mini;
        let rail = if mini || lyrics {
            0.
        } else {
            sidebar_width(w.viewport_size())
        };
        let drag = || {
            row().h_full().on_mouse_down(MouseButton::Left, |e, w, _| {
                if e.click_count == 2 {
                    w.zoom_window()
                } else {
                    w.start_window_move()
                }
            })
        };
        let title = if self.artist.is_some() {
            "Artist"
        } else if self.searching() {
            "Search"
        } else {
            TABS[self.tab as usize].1
        };
        let settings = || {
            button("settings")
                .tooltip(hint("Settings   ⌘,"))
                .child(icon(settings::GEAR, 18., SECONDARY, false))
                .on_click(cx.listener(|p, _, w, cx| p.toggle_settings(w, cx)))
        };
        row().h(px(if mini {44.} else {HEADER})).flex_none()
            .when(mini, |d| d.bg(rgb(RAIL)))
            .pr(px(gutter(width).max(12.)-4.))
            .when(rail>0., |d| {
                let origin = self.page_detail().filter(|_|!self.searching()).and_then(|detail| match &detail.origin {
                    OpenedFrom::Page(location) => Some(location.tab),
                    OpenedFrom::Row(_) => None,
                });
                let heading = origin.map_or(title, |tab| TABS[tab as usize].1);
                d.child(drag().flex_none().w(px(rail)).bg(rgb(RAIL))
                    .border_r_1().border_color(rgb(SEAM)))
                .child(row().pl(px(gutter(width-rail))).gap(px(10.))
                    .when(origin.is_some(),|d| d.child(self.back_button(cx)))
                    .child(div().text_size(px(if origin.is_some(){15.}else{21.}))
                        .font_weight(FontWeight::BOLD).child(heading))
                    .when(origin.is_none() && self.artist.is_none() && self.library.is_some(),|d| d.child(
                        div().pt(px(5.)).font(number_font()).text_color(rgb(MUTED))
                            .text_size(px(13.)).child(count(self.visible.len())))))
            })
            .child(drag().flex_1().min_w(px(if rail == 0. && !full { 85. } else { 5. })))
            .when(lyrics, |d| d.child(
                row().id("close-lyrics").cursor_pointer().rounded(px(8.)).h(px(32.))
                    .px(px(9.)).gap(px(4.)).text_color(rgb(TEXT)).hover(|d|d.bg(rgba(0xffffff13)))
                    .tooltip(hint("Back to library   Esc")).child(icon(LEFT,15.,TEXT,false))
                    .child("Library").on_click(cx.listener(|p,_,_,cx|p.go_back(cx))))
                .child(self.fullscreen_button(full,cx)))
            .when(!mini&&!lyrics,|d| d.child(self.search(width,rail>0.,cx)).child(div().w(px(8.))))
            .when(!mini && rail==0. && !lyrics && (width>=490. || self.sync_warning.is_some()),|d| d.child(self.refresh_button(cx)))
            .when(!mini && rail==0. && (!lyrics || width>=420.), |d| d.child(settings()))
            .when(!full && !lyrics, |d| d.child(
                button("mini").tooltip(hint(if mini {"Show library   ⇧⌘M"}else{"Mini player   ⇧⌘M"}))
                    .child(icon(if mini {"M9 4H4V9M15 4H20V9M4 15V20H9M15 20H20V15"}
                        else {"M4 4H20Q22 4 22 6V18Q22 20 20 20H4Q2 20 2 18V6Q2 4 4 4ZM12 11H18V16H12Z"},18.,SECONDARY,false))
                    .on_click(cx.listener(|p,_,w,cx|p.mini(w,cx)))))
    }

    fn back_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        button("back")
            .tooltip(hint("Back   ⌘["))
            .rounded_full()
            .bg(rgb(PANEL))
            .child(icon(LEFT, 16., TEXT, false))
            .on_click(cx.listener(|p, _, _, cx| p.go_back(cx)))
    }

    fn refresh_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        button("refresh")
            .tooltip(hint(self.sync_warning.map_or_else(
                || "Refresh library   ⌘R".to_string(),
                |s| format!("{s} · Click to retry"),
            )))
            .child(icon(
                REFRESH,
                16.,
                if self.sync_warning.is_some() {
                    0xffbd6c
                } else if self.refreshing {
                    ACCENT
                } else {
                    SECONDARY
                },
                false,
            ))
            .on_click(cx.listener(|p, _, _, cx| p.refresh(cx)))
    }

    fn start_transition(&mut self) {
        self.tab_origin = self.tab_position();
        self.switch_time = Instant::now();
    }

    fn transition(&self) -> f32 {
        (1. - self.switch_time.elapsed().as_secs_f32() / 0.18)
            .max(0.)
            .powi(4)
    }

    fn tab_position(&self) -> f32 {
        let target = self.tab as usize as f32;
        target + (self.tab_origin - target) * self.transition()
    }

    fn navigation(&self, width: f32, side: bool, cx: &mut Context<Self>) -> Div {
        let step = if side { 38. } else { (width - 20.) / 4. };
        let pos = self.tab_position();
        let paths = [
            "M4 3H20Q21 3 21 4V20Q21 21 20 21H4Q3 21 3 20V4Q3 3 4 3ZM17.5 12A5.5 5.5 0 1 0 6.5 12A5.5 5.5 0 1 0 17.5 12ZM12 12H12.1",
            "M3 5H16M3 10H13M3 15H9M18 18V7L22 6M18 18A3 2.5 0 1 1 12 18A3 2.5 0 1 1 18 18",
            MUSIC,
            "M3 5H21M3 11H12M3 17H10M16 10L22 15L16 20Z",
        ];
        let mut container = div()
            .flex()
            .relative()
            .flex_none()
            .when(side, |d| d.flex_col().mx(px(9.)).mt(px(6.)))
            .when(!side, |d| d.mx(px(10.)).h(px(TAB_HEIGHT)));
        container = container.child(
            div()
                .absolute()
                .rounded(px(9.))
                .bg(rgb(PANEL))
                .when(side, |d| {
                    d.top(px(pos * step)).left_0().right_0().h(px(35.))
                })
                .when(!side, |d| {
                    d.left(px(pos * step)).top_0().w(px(step)).h(px(35.))
                }),
        );
        for (i, (tab, label)) in TABS.into_iter().enumerate() {
            let selected = self.tab == tab;
            let color = if selected { TEXT } else { SECONDARY };
            container = container.child(
                row()
                    .h(px(35.))
                    .mb(px(if side { 3. } else { 0. }))
                    .id(label)
                    .rounded(px(9.))
                    .when(side, |d| d.px(px(11.)))
                    .when(!side, |d| d.w(px(step)).justify_center())
                    .gap(px(if side { 12. } else { 6. }))
                    .when(!selected, |d| {
                        d.hover(|d| d.bg(rgba(0xffffff0b)).text_color(rgb(TEXT)))
                    })
                    .when(
                        self.artist.is_some()
                            || self.search.origin.is_some()
                            || !self.at_tab_root(tab),
                        |d| {
                            d.cursor_pointer()
                                .active(|d| d.bg(rgba(0xffffff15)))
                                .on_click(cx.listener(move |p, _, _, cx| p.switch(tab, cx)))
                        },
                    )
                    .text_color(rgb(color))
                    .text_size(px(if side { 14. } else { 13. }))
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .when(side || width >= 490., |d| {
                        d.child(icon(
                            paths[i],
                            if side { 18. } else { 16. },
                            if selected { ACCENT } else { color },
                            false,
                        ))
                    })
                    .child(label)
                    .when(side && tab == Tab::Queue && !self.queue.is_empty(), |d| {
                        d.child(div().flex_1()).child(
                            div()
                                .font(number_font())
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(count(self.queue.len())),
                        )
                    }),
            );
        }
        container
    }

    fn sidebar(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let total = self.shortcuts.len();
        let row_width = width - 21.;
        let list = uniform_list(
            "sidebar-lists",
            total,
            cx.processor(move |p, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        let i = *p.shortcuts.get(i)?;
                        let record = p.library.as_ref()?.playlists.get(i)?;
                        let active = p.showing_record(&record.uri);
                        let name = record.name.clone();
                        let playing = p.active(&record.uri);
                        Some(
                            row()
                                .id(("sidebar", i))
                                .w(px(row_width))
                                .h(px(33.))
                                .px(px(10.))
                                .gap(px(9.))
                                .rounded(px(7.))
                                .text_color(rgb(if active || playing { TEXT } else { SECONDARY }))
                                .when(active, |d| d.bg(rgb(PANEL)))
                                .when(!active, |d| d.hover(|d| d.bg(rgba(0xffffff0c))))
                                .cursor_pointer()
                                .child(icon(
                                    if playing {
                                        "M3 10V15M8 5V19M13 8V16M18 4V20M22 9V15"
                                    } else {
                                        "M4 6H20M4 11H15M4 16H12M18 14L22 17L18 20Z"
                                    },
                                    15.,
                                    if playing { ACCENT } else { MUTED },
                                    false,
                                ))
                                .child(
                                    div().flex_1().min_w_0().child(
                                        single_line()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(name.clone()),
                                    ),
                                )
                                .tooltip(hint(name))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    p.menu_handler(Target::Record(Tab::Playlists, i), cx),
                                )
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    p.click_record(Tab::Playlists, i, None, cx)
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.sidebar_scroll.clone())
        .min_h_0()
        .flex_1()
        .mx(px(10.));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .h_full()
            .bg(rgb(RAIL))
            .border_r_1()
            .border_color(rgb(SEAM))
            .child(self.navigation(width, true, cx))
            .child(
                div()
                    .mx(px(22.))
                    .my(px(10.))
                    .h(px(1.))
                    .bg(rgb(SEAM))
                    .flex_none(),
            )
            .when(total > 0, |d| {
                d.child(
                    row()
                        .id("toggle-playlists")
                        .mx(px(10.))
                        .px(px(10.))
                        .gap(px(6.))
                        .h(px(32.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .text_color(rgb(MUTED))
                        .hover(|d| d.text_color(rgb(TEXT)).bg(rgba(0xffffff0b)))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Your playlists")
                        .child(div().flex_1())
                        .child(div().font(number_font()).child(count(total)))
                        .child(icon(
                            if self.lists_collapsed {
                                "M9 5L16 12L9 19"
                            } else {
                                "M5 9L12 16L19 9"
                            },
                            13.,
                            SECONDARY,
                            false,
                        ))
                        .on_click(cx.listener(|p, _, _, cx| {
                            p.lists_collapsed = !p.lists_collapsed;
                            App::notify(cx, p.browser.entity_id());
                        })),
                )
            })
            .when(!self.lists_collapsed, |d| {
                let scroll = self.sidebar_scroll.0.borrow().base_handle.clone();
                d.child(list).child(scroll_edges(scroll, RAIL, false))
            })
            .when(self.lists_collapsed, |d| d.child(div().flex_1()))
            .child(self.sidebar_footer(cx))
    }

    fn sidebar_footer(&self, cx: &Context<Self>) -> Div {
        row()
            .flex_none()
            .h(px(54.))
            .mx(px(10.))
            .border_t_1()
            .border_color(rgb(SEAM))
            .child(
                row()
                    .id("settings")
                    .h(px(36.))
                    .px(px(9.))
                    .gap(px(10.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_color(rgb(SECONDARY))
                    .hover(|d| d.bg(rgba(0xffffff0b)).text_color(rgb(TEXT)))
                    .child(icon(settings::GEAR, 18., SECONDARY, false))
                    .child("Settings")
                    .on_click(cx.listener(|p, _, w, cx| p.toggle_settings(w, cx))),
            )
            .child(div().flex_1())
            .child(
                button("statistics")
                    .tooltip(hint("Listening stats   ⌘I"))
                    .child(icon("M5 20V12M12 20V4M19 20V8", 17., SECONDARY, false))
                    .on_click(cx.listener(|p, _, w, cx| p.open_stats(w, cx))),
            )
            .child(self.refresh_button(cx))
    }

    fn search(&self, width: f32, wide: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let field_width = if wide {
            (width * 0.34).round().clamp(220., 410.)
        } else {
            (width - 206.).min(286.)
        };
        let collapsed = field_width < 170.;
        let empty = self.query.is_empty();
        row()
            .id("search")
            .cursor_text()
            .gap(px(6.))
            .px(px(8.))
            .h(px(30.))
            .min_w_0()
            .w(px(field_width))
            .text_size(px(13.))
            .flex_none()
            .rounded(px(8.))
            .border_1()
            .bg(rgb(RAIL))
            .border_color(rgb(if self.editing { ACCENT } else { BORDER }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, e: &MouseDownEvent, _, cx| {
                    p.editing = true;
                    p.cursor = None;
                    p.selected = e.click_count > 1;
                    p.notify_library(cx);
                }),
            )
            .on_mouse_down_out(cx.listener(|p, _, _, cx| {
                if p.editing {
                    p.editing = false;
                    p.selected = false;
                    p.notify_library(cx);
                }
            }))
            .child(icon(
                SEARCH,
                15.,
                if self.editing { ACCENT } else { MUTED },
                false,
            ))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .justify_end()
                    .when(!self.editing && !empty, |d| {
                        d.child(single_line().flex_1().child(self.query.clone()))
                    })
                    .when(self.editing || empty, |d| {
                        d.child(
                            row()
                                .min_w_full()
                                .flex_none()
                                .when(self.editing && empty, |d| {
                                    d.child(div().w(px(1.)).h(px(14.)).bg(rgb(TEXT)))
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(rgb(if empty { MUTED } else { TEXT }))
                                        .when(self.selected && !empty, |d| d.bg(rgb(0x125e30)))
                                        .child(if empty {
                                            if collapsed {
                                                "Search".into()
                                            } else {
                                                "Search music".into()
                                            }
                                        } else {
                                            self.query.clone()
                                        }),
                                )
                                .when(self.editing && !empty && !self.selected, |d| {
                                    d.child(div().w(px(1.)).h(px(14.)).bg(rgb(TEXT)))
                                }),
                        )
                    }),
            )
            .when(!collapsed && empty, |d| {
                d.child(div().text_color(rgb(MUTED)).child("⌘ F"))
            })
            .when(!empty, |d| {
                d.child(
                    button("clear")
                        .size(px(16.))
                        .child(icon(saves::CLOSE, 13., SECONDARY, false))
                        .on_click(cx.listener(|p, _, _, cx| p.reset_filter(cx))),
                )
            })
    }

    fn subbar(
        &mut self,
        width: f32,
        height: f32,
        wide: bool,
        grid_fits: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.artist.is_some() {
            return self.artist_header(width, height, cx);
        }
        let inset = gutter(width);
        let mut bar = row()
            .px(px(inset))
            .flex_none()
            .gap(px(if width < 520. { 6. } else { 12. }))
            .h(px(filter_height(width)))
            .text_size(px(13.))
            .text_color(rgb(SECONDARY));
        if self.search.origin.is_some() {
            let scope = if self.page_detail().is_some() {
                "This list"
            } else {
                match self.tab {
                    Tab::Albums => "Albums",
                    Tab::Playlists => "Playlists",
                    Tab::Queue => "Queue",
                    Tab::Songs if self.source == Source::Likes => "Liked songs",
                    Tab::Songs => "Library",
                }
            };
            for (local, label) in [(false, "All music"), (true, scope)] {
                let active = local == self.search.scoped;
                bar = bar.child(
                    row()
                        .id(("search-scope", local as usize))
                        .h(px(30.))
                        .px(px(8.))
                        .rounded(px(8.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(active, |d| d.bg(rgb(PANEL)).text_color(rgb(TEXT)))
                        .when(!active, |d| {
                            d.cursor_pointer()
                                .hover(|d| d.text_color(rgb(TEXT)))
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    p.search.scoped = local;
                                    p.editing = true;
                                    p.query_changed(cx);
                                }))
                        })
                        .child(label),
                );
            }
            if self.searching()
                && let Some((uri, song)) = self.search.hits.first()
                && !song.artist.is_empty()
            {
                bar = bar.child(
                    self.artist_link("artist-result", Some(uri.clone()), song.artist.clone(), cx)
                        .flex_1()
                        .min_w_0()
                        .text_right()
                        .text_color(rgb(ACCENT)),
                );
            } else {
                bar = bar.child(div().flex_1());
            }
            if self.searching() && !self.visible.is_empty() {
                if self.search.task.is_some() {
                    bar = bar.child(div().text_size(px(12.)).child("Searching…"));
                } else if self.search.error.is_some() {
                    bar = bar.child(
                        button("retry-search")
                            .child(icon(REFRESH, 16., ACCENT, false))
                            .tooltip(hint("Retry Spotify"))
                            .on_click(cx.listener(|p, _, _, cx| p.query_changed(cx))),
                    );
                }
            }
            return bar;
        }
        if let Some(detail) = self.page_detail() {
            let a = &detail.record;
            let tracks = track_count(a.tracks);
            let duration = *detail.duration.get_or_init(|| {
                a.items
                    .iter()
                    .try_fold(0u64, |ms, id| Some(ms + self.song(id)?.duration as u64))
            });
            let mut caption = tracks;
            if let Some(ms) = duration
                && ms > 0
                && width > 480.
            {
                let minutes = ms.div_ceil(60_000);
                if minutes >= 60 {
                    caption.push_str(&format!("   ·   {} hr {} min", minutes / 60, minutes % 60))
                } else {
                    caption.push_str(&format!("   ·   {minutes} min"))
                }
            }
            let compact = width < 640. || height < 300.;
            let small = height < 210.;
            let narrow = width < 420.;
            let side = if small {
                44.
            } else if narrow {
                62.
            } else if compact {
                72.
            } else {
                (width * 0.16).clamp(108., 142.).round()
            };
            let uri = a.uri.clone();
            let cover = a.cover.clone();
            let title = a.name.clone();
            let artist = a.artist.clone();
            let artist_seed = a.uri.clone();
            if detail.loading {
                caption = "Loading tracks…".into();
            }
            let error = detail.error;
            let playable = a.can_play();
            let active = self.active(&uri);
            let art = self.art(&cover, side, cx);
            let tint = self.artwork.swatch(&cover).map_or(rgb(PANEL), |mut c| {
                c.a = 0.075;
                rgb(BG).blend(c)
            });
            let size = if small || narrow {
                16.
            } else if compact {
                18.
            } else {
                (width * 0.039).clamp(25., 34.)
            };
            let play = button_base("play-record")
                .h(px(if compact { 36. } else { 38. }))
                .w(px(if compact { 36. } else { 102. }))
                .rounded_full()
                .gap(px(6.))
                .bg(rgb(ACCENT))
                .text_color(rgb(BG))
                .hover(|d| d.bg(rgb(ACCENT_HOVER)))
                .active(|d| d.bg(rgb(ACCENT_PRESSED)))
                .tooltip(hint(if active { "Pause" } else { "Play" }))
                .font_weight(FontWeight::BOLD)
                .child(icon(if active { PAUSE } else { PLAY }, 16., BG, true))
                .when(!compact, |d| d.child(if active { "Pause" } else { "Play" }))
                .on_click(cx.listener(move |p, _, _, cx| p.play_or_toggle(&uri, cx)));
            return bar
                .on_mouse_down(MouseButton::Right, self.menu_handler(Target::Detail, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|p, e: &MouseDownEvent, _, cx| {
                        if e.click_count == 2
                            && let Some(d) = p.page_detail()
                            && d.record.can_play()
                        {
                            let uri = d.record.uri.clone();
                            cx.stop_propagation();
                            p.play_if_needed(&uri, cx);
                        }
                    }),
                )
                .gap(px(if narrow {
                    8.
                } else if compact {
                    11.
                } else {
                    21.
                }))
                .h(px(side
                    + if small {
                        22.
                    } else if compact {
                        30.
                    } else {
                        40.
                    }))
                .bg(linear_gradient(
                    98.,
                    linear_color_stop(tint, 0.),
                    linear_color_stop(rgb(BG), 1.),
                ))
                .border_b_1()
                .border_color(rgb(SEAM))
                .when(!wide, |d| d.child(self.back_button(cx)))
                .child(art.shadow_md())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .id("record-title")
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(TEXT))
                                .text_size(px(size))
                                .line_height(px(size * 1.13))
                                .tooltip(hint(title.clone()))
                                .child(WrappedTitle(title)),
                        )
                        .when(!artist.is_empty(), |d| {
                            d.child(
                                self.artist_link(
                                    "record-artist",
                                    artist_seed
                                        .starts_with("spotify:album:")
                                        .then_some(artist_seed),
                                    artist,
                                    cx,
                                )
                                .mt(px(if compact { 2. } else { 5. }))
                                .text_size(px(if compact { 13. } else { 16. }))
                                .text_color(rgb(TEXT))
                                .font_weight(FontWeight::MEDIUM),
                            )
                        })
                        .when(!small, |d| {
                            d.child(
                                single_line()
                                    .mt(px(if compact { 2. } else { 5. }))
                                    .text_size(px(if compact { 12. } else { 13. }))
                                    .child(caption),
                            )
                        }),
                )
                .when_some(error, |d, msg| {
                    d.child(
                        button("retry")
                            .child(icon(REFRESH, 17., ACCENT, false))
                            .tooltip(hint(format!("{msg}. Retry")))
                            .on_click(cx.listener(|p, _, _, cx| p.load_tracks(cx))),
                    )
                })
                .when(playable, |d| d.child(play));
        }
        let Some(lib) = self.library.as_ref() else {
            return div();
        };
        let short = width < 600.;
        let filters: &[(_, _, _)] = match self.tab {
            Tab::Albums => &[
                (Source::All, "All", lib.albums.len()),
                (Source::Saved, "Saved", lib.saved),
                (
                    Source::Likes,
                    if short { "Liked" } else { "From likes" },
                    lib.from_likes - lib.saved,
                ),
                (
                    Source::Lists,
                    if short { "Playlists" } else { "From playlists" },
                    lib.albums.len() - lib.from_likes,
                ),
            ],
            Tab::Songs => &[
                (Source::Likes, "Liked songs", lib.likes.len()),
                (Source::All, "All tracks", lib.song_search.len()),
            ],
            _ => &[],
        };
        for &(source, label, total) in filters {
            let active = self.source == source;
            bar = bar.child(
                row()
                    .id(("source", source as usize))
                    .h(px(30.))
                    .flex_none()
                    .px(px(if short { 5. } else { 2. }))
                    .gap(px(6.))
                    .border_b_2()
                    .border_color(if active { rgb(ACCENT) } else { rgba(0) })
                    .cursor_pointer()
                    .tooltip(hint(format!("{label}  ·  {}", count(total))))
                    .text_color(rgb(if active { TEXT } else { SECONDARY }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(if width < 420. { 12. } else { 13. }))
                    .when(!active, |d| {
                        d.hover(|d| d.text_color(rgb(TEXT)).border_color(rgb(BORDER)))
                    })
                    .when(self.tab == Tab::Songs && source == Source::Likes, |d| {
                        d.child(icon(
                            "M12 21L3 12C-4 4 7 -1 12 6C17 -1 28 4 21 12Z",
                            14.,
                            ACCENT,
                            true,
                        ))
                    })
                    .child(label)
                    .on_click(cx.listener(move |p, _, _, cx| {
                        if source != p.source {
                            p.start_transition();
                            p.source = source;
                            p.filter();
                            p.scroll = UniformListScrollHandle::new();
                            p.notify_library(cx);
                        }
                    })),
            );
        }
        if !wide && (self.tab == Tab::Playlists || self.tab == Tab::Queue) {
            let label = if self.tab == Tab::Playlists {
                "Your playlists"
            } else {
                "Coming up"
            };
            bar = bar.child(
                div()
                    .text_color(rgb(TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .child(label),
            );
            bar = bar.child(count(self.visible.len()));
        }
        if wide && self.tab == Tab::Queue {
            return div();
        }
        bar = bar.child(div().flex_1());
        if self.tab == Tab::Songs && self.source == Source::Likes && self.query.is_empty() {
            let active = self.active(&lib.liked);
            let uri = lib.liked.clone();
            bar = bar.child(
                button_base("play-liked")
                    .w(px(if active { 88. } else { 76. }))
                    .gap(px(6.))
                    .rounded_full()
                    .bg(rgb(ACCENT))
                    .text_color(rgb(BG))
                    .hover(|d| d.bg(rgb(ACCENT_HOVER)))
                    .active(|d| d.bg(rgb(ACCENT_PRESSED)))
                    .font_weight(FontWeight::BOLD)
                    .child(icon(if active { PAUSE } else { PLAY }, 13., BG, true))
                    .child(if active { "Pause" } else { "Play" })
                    .on_click(cx.listener(move |p, _, _, cx| p.play_or_toggle(&uri, cx))),
            );
        }
        if self.tab == Tab::Albums || self.tab == Tab::Playlists {
            let order = if self.tab == Tab::Playlists {
                self.prefs.playlist_sort
            } else {
                self.prefs.sort
            };
            let (sort, next) = match order {
                Sort::Library => ("Library order", Sort::Title),
                Sort::Title if self.tab == Tab::Albums => ("Title", Sort::Artist),
                Sort::Title => ("Title", Sort::Library),
                Sort::Artist => ("Artist", Sort::Library),
            };
            bar = bar.child(
                row()
                    .id(("sort", order as usize))
                    .h(px(30.))
                    .when(width < 597. && order != Sort::Library, |d| d.bg(rgb(PANEL)))
                    .rounded(px(7.))
                    .gap(px(6.))
                    .px(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL)).text_color(rgb(TEXT)))
                    .tooltip(hint(format!(
                        "Sorted by {} · Click to change",
                        sort.to_lowercase()
                    )))
                    .child(icon(
                        "M4 6H13M4 11H10M4 16H7M18 4V20M14 16L18 20L22 16",
                        16.,
                        SECONDARY,
                        false,
                    ))
                    .when(width >= 597., |d| d.child(sort))
                    .on_click(cx.listener(move |p, _, _, cx| p.set_sort(p.tab, next, cx))),
            );
            if grid_fits {
                let mut layouts = row().gap(px(2.));
                for (list, path, label) in [
                    (
                        false,
                        "M4 4H10V10H4ZM14 4H20V10H14ZM4 14H10V20H4ZM14 14H20V20H14Z",
                        "Grid view",
                    ),
                    (
                        true,
                        "M3 5H5M9 5H21M3 12H5M9 12H21M3 19H5M9 19H21",
                        "List view",
                    ),
                ] {
                    let selected = self.list_layout() == list;
                    layouts = layouts.child(
                        button(label)
                            .h(px(26.))
                            .w(px(30.))
                            .rounded(px(6.))
                            .when(selected, |d| d.bg(rgb(PANEL)))
                            .tooltip(hint(label))
                            .child(icon(path, 15., if selected { TEXT } else { MUTED }, false))
                            .on_click(cx.listener(move |p, _, _, cx| p.set_layout(list, cx))),
                    );
                }
                bar = bar.child(layouts);
            }
        }
        bar
    }

    fn active(&self, uri: &str) -> bool {
        self.playback.playing && self.playback.matches(uri)
    }

    fn album_tile(&mut self, index: usize, side: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let a = &self.collection()[index];
        let active = self.active(&a.uri);
        let focused = self.focused_result(index);
        let playable = a.can_play();
        let show_play = active || focused || self.hovered_tile == Some(index);
        let title = a.name.clone();
        let caption = if self.tab == Tab::Playlists {
            track_count(a.tracks)
        } else {
            a.artist.clone()
        };
        let seed = (self.tab == Tab::Albums).then(|| a.uri.clone());
        let cover = self.art(&a.cover.clone(), side, cx);
        div()
            .id(("album", index))
            .group("tile")
            .on_hover(cx.listener(move |p, over: &bool, _, cx| {
                if *over || p.hovered_tile == Some(index) {
                    p.hovered_tile = over.then_some(index);
                    App::notify(cx, p.browser.entity_id());
                }
            }))
            .w(px(side))
            .flex_none()
            .cursor_pointer()
            .child(
                div()
                    .relative()
                    .size(px(side))
                    .child(cover)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(if active || focused {
                                rgb(ACCENT)
                            } else {
                                rgba(0xffffff13)
                            })
                            .when(focused, |d| d.border_2())
                            .group_hover("tile", |d| {
                                d.bg(rgba(0x0000001b)).border_color(rgba(0xffffff40))
                            }),
                    )
                    .when(playable, |d| {
                        // Keep the hit target mounted even before the first hover frame.
                        let play = if show_play {
                            self.play_disc(index, active, true, cx).shadow_md()
                        } else {
                            Self::play_target(index, cx)
                        };
                        d.child(play.absolute().right(px(9.)).bottom(px(9.)).size(px(34.)))
                    }),
            )
            .child(
                div()
                    .id(("inspect", index))
                    .mt(px(7.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .text_color(rgb(if active { ACCENT } else { TEXT }))
                    .tooltip(hint(title.clone()))
                    .child(WrappedTitle(title)),
            )
            .child(
                self.artist_link(("caption", index), seed, caption, cx)
                    .text_color(rgb(SECONDARY))
                    .text_size(px(12.5))
                    .line_height(px(18.)),
            )
            .on_mouse_down(
                MouseButton::Right,
                self.menu_handler(Target::Record(self.tab, index), cx),
            )
            .on_click(cx.listener(move |p, _, _, cx| p.click_record(p.tab, index, None, cx)))
    }

    fn play_target(index: usize, cx: &Context<Self>) -> Stateful<Div> {
        row()
            .id(("play-tile", index))
            // A pending press on the parent suppresses its hover on the next mouse move.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |p, e: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if e.click_count() == 1 {
                    p.open_item(index, cx);
                }
            }))
    }

    fn play_disc(
        &self,
        index: usize,
        active: bool,
        lit: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let solid = active || lit;
        Self::play_target(index, cx)
            .flex_none()
            .size(px(28.))
            .justify_center()
            .rounded_full()
            .bg(rgb(if solid { ACCENT } else { 0x303030 }))
            .hover(|d| d.bg(rgb(ACCENT_HOVER)))
            .active(|d| d.opacity(0.72))
            .tooltip(hint(if active { "Pause" } else { "Play" }))
            .map(|d| {
                let glyph = move |size| {
                    icon(
                        if active { PAUSE } else { PLAY },
                        size,
                        if solid { BG } else { TEXT },
                        true,
                    )
                };
                if lit {
                    d.child(row().with_animation(
                        ("play-enter", index),
                        Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()),
                        move |d, t| d.child(glyph(11. + t * 3.)),
                    ))
                } else {
                    d.child(glyph(13.))
                }
            })
    }

    fn line_height(&self) -> f32 {
        if !self.searching() && self.tab == Tab::Albums && self.page_detail().is_some() {
            46.
        } else {
            54.
        }
    }

    fn line_item(&mut self, slot: usize, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let expanded = self.expanded();
        let (position, nested) = library_row(slot, expanded);
        let opened = expanded.is_some_and(|(at, _)| at == slot);
        let index = if nested {
            position
        } else {
            self.visible[position]
        };
        let song = nested || self.is_songs();
        let album = !self.searching() && self.tab == Tab::Albums && song;
        let queue = self.showing_queue();
        let uri = song.then(|| self.track_uri(index).unwrap_or_default());
        let separate_album = (song || queue) && !album && width >= 670.;
        let compact = width < 480.;
        let (title, mut artist, cover, detail, active) = if queue {
            let t = &self.queue[index];
            (
                t.title.clone(),
                t.artist.clone(),
                t.cover.clone(),
                clock(t.duration),
                false,
            )
        } else if let Some(uri) = uri {
            if let Some(t) = self.song(uri) {
                let artist = if album
                    && self
                        .detail
                        .as_ref()
                        .is_some_and(|d| d.record.artist == t.artist)
                {
                    String::new()
                } else if album
                    || separate_album
                    || compact
                    || t.album_name.is_empty()
                    || t.album_name == t.name
                {
                    t.artist.clone()
                } else {
                    format!("{}  ·  {}", t.artist, t.album_name)
                };
                (
                    if t.name.is_empty() {
                        if uri.starts_with("spotify:episode:") {
                            "Unavailable episode".into()
                        } else {
                            "Unavailable track".into()
                        }
                    } else {
                        t.name.clone()
                    },
                    artist,
                    t.cover.clone(),
                    if t.name.is_empty() {
                        String::new()
                    } else if uri.starts_with("spotify:local:") {
                        "Local file".into()
                    } else {
                        clock(t.duration)
                    },
                    self.active(uri),
                )
            } else {
                (
                    if self.detail.as_ref().is_some_and(|d| d.loading) {
                        "Loading track…".into()
                    } else if uri.starts_with("spotify:episode:") {
                        "Unavailable episode".into()
                    } else {
                        "Unavailable track".into()
                    },
                    String::new(),
                    String::new(),
                    String::new(),
                    false,
                )
            }
        } else {
            let a = &self.collection()[index];
            (
                a.name.clone(),
                a.artist.clone(),
                a.cover.clone(),
                track_count(a.tracks),
                self.active(&a.uri),
            )
        };
        let playable = uri.is_none_or(|id| {
            !id.starts_with("spotify:local:") && self.song(id).is_some_and(|s| !s.name.is_empty())
        });
        let queue_track = uri
            .filter(|id| playable && id.starts_with("spotify:track:"))
            .map(str::to_owned);
        let target = if queue {
            Some(self.queue[index].uri.as_str())
        } else {
            queue_track.as_deref()
        };
        let focused = !nested && self.focused_result(index);
        let actions = target.map(|uri| self.song_actions(uri, Some(index), compact, focused, cx));
        let queued = queue_track
            .as_ref()
            .is_some_and(|id| self.queue.iter().any(|t| t.queued && &t.uri == id));
        let collection = !song && !queue;
        let play_record = collection && self.collection()[index].can_play();
        let credits =
            (album && width >= 640. && !artist.is_empty()).then(|| std::mem::take(&mut artist));
        let record_label = separate_album.then(|| {
            if queue {
                self.queue[index].album_name.clone()
            } else {
                uri.and_then(|id| self.song(id))
                    .map(|t| t.album_name.clone())
                    .unwrap_or_default()
            }
        });
        let profile_id = if collection && self.tab == Tab::Albums {
            Some(self.collection()[index].uri.clone())
        } else {
            target
                .filter(|id| id.starts_with("spotify:track:"))
                .map(str::to_owned)
        };
        let leading = if album {
            row()
                .w(px(30.))
                .h(px(36.))
                .justify_center()
                .font(number_font())
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .when(!active, |d| d.child((index + 1).to_string()))
        } else {
            self.art(&cover, 40., cx)
        };
        row()
            .id((if nested { "inside" } else { "song" }, index))
            .group("track")
            .on_mouse_down(
                MouseButton::Right,
                self.menu_handler(
                    if collection {
                        Target::Record(self.tab, index)
                    } else {
                        Target::Song(index)
                    },
                    cx,
                ),
            )
            .h(px(self.line_height()))
            .px(px(gutter(width)))
            .gap(px(if width < 520. { 6. } else { 12. }))
            .w_full()
            .rounded(px(6.))
            .when(playable, |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL)))
                    .active(|d| d.bg(rgb(0x343434)))
            })
            .when(nested || opened, |d| d.bg(rgb(RAIL)))
            .when(nested, |d| {
                let enter = self.transition();
                d.opacity(1. - enter)
            })
            .when(nested && width >= 520., |d| d.pl(px(gutter(width) + 28.)))
            .when(focused, |d| d.bg(rgb(0x11291a)))
            .when(!playable, |d| d.opacity(0.6))
            .child(leading.relative().flex_none().id("row-cover").when(
                playable && !collection,
                |d| {
                    d.on_click(cx.listener(move |p, e: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if e.click_count() == 1
                            && let Some(id) = p.track_uri(index).map(str::to_owned)
                        {
                            p.play_or_toggle(&id, cx);
                        }
                    }))
                    .child(
                        row()
                            .absolute()
                            .inset_0()
                            .justify_center()
                            .bg(if album { rgba(0) } else { rgba(0x060606c0) })
                            .rounded(px(5.))
                            .opacity(if active { 1. } else { 0. })
                            .group_hover("track", |d| {
                                d.opacity(1.)
                                    .bg(if album { rgb(PANEL) } else { rgba(0x060606c0) })
                            })
                            .child(icon(
                                if active { PAUSE } else { PLAY },
                                16.,
                                if active { ACCENT } else { TEXT },
                                true,
                            )),
                    )
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        single_line()
                            .id("row-title")
                            .tooltip(hint(title.clone()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(rgb(if active { ACCENT } else { TEXT }))
                            .map(|d| {
                                if artist.is_empty() {
                                    d.child(WrappedTitle(title))
                                } else {
                                    d.child(title)
                                }
                            }),
                    )
                    .when(!artist.is_empty(), |d| {
                        d.child(
                            self.artist_link("row-artist", profile_id.clone(), artist, cx)
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .text_color(rgb(SECONDARY)),
                        )
                    }),
            )
            .when_some(credits, |d, artist| {
                d.child(
                    div().w(px(width * 0.25)).child(
                        self.artist_link("credit", profile_id, artist, cx)
                            .text_color(rgb(SECONDARY)),
                    ),
                )
            })
            .when(queue && self.queue[index].queued, |d| {
                d.child(
                    row()
                        .id("queued")
                        .flex_none()
                        .gap(px(5.))
                        .tooltip(hint("Added to queue"))
                        .child(div().size(px(6.)).rounded_full().bg(rgb(ACCENT)))
                        .when(separate_album, |d| {
                            d.text_size(px(12.)).text_color(rgb(ACCENT)).child("Queued")
                        }),
                )
            })
            .when_some(record_label, |d, label| {
                d.child(
                    div().w(px(width * 0.265)).child(
                        single_line()
                            .id("track-album")
                            .text_color(rgb(SECONDARY))
                            .tooltip(hint(label.clone()))
                            .child(label),
                    ),
                )
            })
            .when_some(actions, |d, a| d.child(a))
            .when_some(queue_track.filter(|_| !compact), |d, id| {
                d.child(
                    button("add")
                        .size(px(26.))
                        .opacity(if queued || focused { 1. } else { 0. })
                        .group_hover("track", |d| d.opacity(1.))
                        .tooltip(hint(if queued {
                            "In queue · Add again"
                        } else {
                            "Add to queue"
                        }))
                        .child(icon(
                            if queued {
                                saves::CHECK
                            } else {
                                context_menu::ADD_TO_QUEUE
                            },
                            17.,
                            if queued { ACCENT } else { SECONDARY },
                            false,
                        ))
                        .on_click(cx.listener(move |p, _, _, cx| {
                            cx.stop_propagation();
                            p.add_to_queue(&id, cx);
                        })),
                )
            })
            .when(!play_record || !compact, |d| {
                d.child(
                    div()
                        .text_color(rgb(SECONDARY))
                        .text_size(px(12.))
                        .flex_none()
                        .when(!collection, |d| {
                            d.font(number_font()).w(px(42.)).text_right()
                        })
                        .child(detail),
                )
            })
            .when(play_record, |d| {
                d.child(self.play_disc(index, active, opened, cx)).when(
                    self.tab == Tab::Albums && !self.collection()[index].items.is_empty(),
                    |d| {
                        d.child(icon(
                            if opened {
                                "M5 15L12 8L19 15"
                            } else {
                                "M5 9L12 16L19 9"
                            },
                            15.,
                            SECONDARY,
                            false,
                        ))
                    },
                )
            })
            .when(
                opened && self.detail.as_ref().is_some_and(|d| d.error.is_some()),
                |d| {
                    d.child(
                        button("retry-tracks")
                            .child(icon(REFRESH, 16., ACCENT, false))
                            .tooltip(hint("Retry loading tracks"))
                            .on_click(cx.listener(|p, _, _, cx| {
                                cx.stop_propagation();
                                p.load_tracks(cx)
                            })),
                    )
                },
            )
            .when(playable, |d| {
                d.on_click(cx.listener(move |p, e: &ClickEvent, _, cx| {
                    if collection {
                        p.click_record(
                            p.tab,
                            index,
                            (p.tab == Tab::Albums).then_some(position),
                            cx,
                        );
                    } else if e.click_count() == 1
                        && let Some(id) = p.track_uri(index).map(str::to_owned)
                    {
                        p.play_if_needed(&id, cx);
                    }
                }))
            })
    }

    fn content(
        &mut self,
        width: f32,
        height: f32,
        grid: Option<Rows>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(body) = self.artist_body(width, cx) {
            return body;
        }
        if self.visible.is_empty() {
            let message = if self.searching() && self.search.task.is_some() {
                "Searching…"
            } else if let Some(error) = self.search.error.filter(|_| self.searching()) {
                error
            } else if !self.query.is_empty() {
                "No matches"
            } else if self.tab == Tab::Queue {
                "Nothing queued"
            } else if self.refreshing {
                "Loading library…"
            } else if self.library.is_some() {
                match self.tab {
                    Tab::Playlists if self.detail.is_none() => "No saved playlists",
                    Tab::Albums if self.detail.is_none() => "No albums here",
                    _ => "No tracks here",
                }
            } else {
                self.sync_warning.unwrap_or("Couldn’t load your library")
            };
            let failed = self.query.is_empty()
                && self.library.is_none()
                && !self.refreshing
                && self.tab != Tab::Queue;
            return row()
                .flex_col()
                .justify_center()
                .gap(px(if height < 160. { 4. } else { 12. }))
                .flex_1()
                .text_size(px(15.))
                .text_color(rgb(SECONDARY))
                .when(height >= 260., |d| {
                    d.child(icon(
                        if self.query.is_empty() { MUSIC } else { SEARCH },
                        32.,
                        MUTED,
                        false,
                    ))
                })
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT))
                        .child(message),
                )
                .when(self.searching() && self.search.error.is_some(), |d| {
                    d.child(
                        button("search-again")
                            .w(px(90.))
                            .px(px(12.))
                            .child("Retry")
                            .on_click(cx.listener(|p, _, _, cx| p.query_changed(cx))),
                    )
                })
                .when(
                    !self.query.is_empty() && (!self.searching() || self.search.task.is_none()),
                    |d| {
                        d.child(
                            button("reset-search")
                                .w(px(114.))
                                .bg(rgb(PANEL))
                                .text_size(px(13.))
                                .child("Clear search")
                                .on_click(cx.listener(|p, _, _, cx| p.reset_filter(cx))),
                        )
                    },
                )
                .when(failed, |d| {
                    let login = self.sync_warning == Some(library::SIGN_IN);
                    d.child(
                        button("retry-library")
                            .w(px(if login { 158. } else { 84. }))
                            .gap(px(6.))
                            .bg(rgb(PANEL))
                            .text_size(px(13.))
                            .text_color(rgb(TEXT))
                            .child(icon(REFRESH, 15., ACCENT, false))
                            .child(if login {
                                "Sign in with Spotify"
                            } else {
                                "Retry"
                            })
                            .on_click(cx.listener(move |p, _, _, cx| p.refresh_library(login, cx))),
                    )
                })
                .into_any_element();
        }
        let inset = gutter(width);
        let gap = tile_gap(width);
        let rows = grid.unwrap_or(Rows {
            columns: 1,
            height: self.line_height(),
        });
        let cols = rows.columns;
        if self.rows != rows {
            let state = self.scroll.0.borrow();
            let offset = -f32::from(state.base_handle.offset().y);
            if offset > 0. && state.last_item_size.is_some() {
                state
                    .base_handle
                    .set_offset(point(px(0.), -px(rows.reflow(self.rows, offset))));
            }
            self.rows = rows;
        }
        let count = self.visible.len().div_ceil(cols) + self.expanded().map_or(0, |(_, n)| n);
        // GPUI measures row zero twice. Skip building covers and event handlers when
        // the viewport is tall enough that 0..1 can only be a measurement.
        let probe = count > 1
            && self.page_detail().is_none()
            && height - filter_height(width) > rows.height + 1.;
        let list = uniform_list(
            "library",
            count,
            cx.processor(move |p, range: std::ops::Range<usize>, _, cx| {
                if probe && range == (0..1) {
                    return vec![div().w(px(width)).h(px(rows.height)).into_any_element()];
                }
                let items = range
                    .clone()
                    .map(|r| {
                        if cols == 1 {
                            return p.line_item(r, width, cx).into_any_element();
                        }
                        let mut group = row()
                            .h(px(rows.height))
                            .px(px(inset))
                            .gap(px(gap))
                            .items_start();
                        for i in r * cols..((r + 1) * cols).min(p.visible.len()) {
                            group = group.child(p.album_tile(
                                p.visible[i],
                                rows.height - TILE_CAPTION,
                                cx,
                            ));
                        }
                        group.into_any_element()
                    })
                    .collect::<Vec<_>>();
                if range != (0..1) || count == 1 {
                    p.warm_nearby(range, cols, cx);
                }
                items
            }),
        )
        .track_scroll(self.scroll.clone())
        .min_h_0()
        .flex_1();
        list.into_any_element()
    }
}

fn disclosure_offset(y: f32, row: usize, tracks: usize, height: f32, opening: Option<f32>) -> f32 {
    let top = row as f32 * height;
    if let Some(viewport) = opening {
        // Keep the heading and as many as two tracks together, moving only if necessary.
        let preview = tracks
            .min(2)
            .min(((viewport / height) as usize).saturating_sub(1));
        let bottom = top + (preview + 1) as f32 * height;
        y.max(bottom - viewport).min(top)
    } else {
        // Pin the heading if the top of the viewport was inside the collapsed tracks.
        y.min(top.max(y - tracks as f32 * height))
    }
}

fn scroll_fraction(pointer: Pixels, grab: Pixels, travel: Pixels) -> f32 {
    ((pointer - grab) / travel.max(px(1.))).clamp(0., 1.)
}

// Draw over the scroll viewport only, leaving the first and last rows clear at rest.
fn paint_edge_fades(
    bounds: Bounds<Pixels>,
    surface: u32,
    above: Pixels,
    below: Pixels,
    window: &mut Window,
) {
    let h = px(18.).min(bounds.size.height / 3.);
    let color = Hsla::from(rgb(surface));
    for (distance, top, angle) in [
        (above, bounds.top(), 0.),
        (below, bounds.bottom() - h, 180.),
    ] {
        if distance > px(0.) && h > px(0.) {
            let area = Bounds::new(point(bounds.left(), top), size(bounds.size.width, h));
            let fade = linear_gradient(
                angle,
                linear_color_stop(color.opacity(0.), 0.),
                linear_color_stop(color.opacity((distance / h).min(1.)), 1.),
            );
            window.paint_quad(fill(area, fade));
        }
    }
}

fn scroll_edges(scroll: ScrollHandle, surface: u32, interactive: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            let bounds = scroll.bounds();
            let y = -scroll.offset().y;
            paint_edge_fades(bounds, surface, y, scroll.max_offset().height - y, window);
            let height = bounds.size.height;
            let max = scroll.max_offset().height;
            if !interactive || max <= px(0.) || height <= px(28.) {
                return;
            }
            let length = (height * (height / (height + max))).max(px(28.));
            let travel = height - length;
            let top = bounds.top() + travel * (y / max).clamp(0., 1.);
            let grab = window.use_state(cx, |_, _| None::<Pixels>);
            let dragging = grab.read(cx).is_some();
            let thumb = Bounds::new(point(bounds.right() - px(8.), top), size(px(4.), length));
            window.paint_quad(
                fill(thumb, rgba(if dragging { 0xffffffab } else { 0xffffff48 }))
                    .corner_radii(px(2.)),
            );

            let view = window.current_view();
            let jump = move |y: Pixels, offset: Pixels, cx: &mut App| {
                let fraction = scroll_fraction(y - bounds.top(), offset, travel);
                scroll.set_offset(point(px(0.), -(max * fraction)));
                cx.notify(view);
                cx.stop_propagation();
            };
            let start = grab.clone();
            let seek = jump.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && e.button == MouseButton::Left
                    && bounds.contains(&e.position)
                    && e.position.x >= bounds.right() - px(12.)
                {
                    let delta = e.position.y - top;
                    let offset = if (px(0.)..=length).contains(&delta) {
                        delta
                    } else {
                        length / 2.
                    };
                    start.update(cx, |grab, _| *grab = Some(offset));
                    seek(e.position.y, offset, cx);
                }
            });
            let moving = grab.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && let Some(offset) = *moving.read(cx)
                {
                    if e.dragging() {
                        jump(e.position.y, offset, cx);
                    } else {
                        moving.update(cx, |grab, _| *grab = None);
                        cx.notify(view);
                    }
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && e.button == MouseButton::Left
                    && grab.read(cx).is_some()
                {
                    grab.update(cx, |grab, _| *grab = None);
                    cx.notify(view);
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

// Reuse the library's layout and paint across playback and overlay updates.
struct Browser(WeakEntity<Player>);

impl Render for Browser {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = w.viewport_size();
        let width = f32::from(size.width);
        let height = library_height(size);
        self.0
            .update(cx, |p, cx| {
                let scroll = p.scroll.0.borrow().base_handle.clone();
                let rail = sidebar_width(size);
                let area = width - rail;
                let grid = Rows::grid(area, height - filter_height(area));
                let tiles =
                    grid.filter(|_| !p.list_layout() && !p.is_songs() && p.tab != Tab::Queue);
                let shift = p.transition();
                if shift > 0. {
                    w.request_animation_frame();
                }
                let shift = if p.expanded().is_some() { 0. } else { shift };
                let interactive =
                    !p.settings.open() && p.saves.picker.is_none() && p.menu.is_none();
                let results = div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .opacity(1. - 0.3 * shift)
                    .child(p.subbar(area, height, rail > 0., grid.is_some(), cx))
                    .child(p.content(area, height, tiles, cx))
                    .when(!p.visible.is_empty(), |d| {
                        d.child(scroll_edges(scroll, BG, interactive))
                    });
                let pane = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .overflow_hidden()
                    .when(rail == 0., |d| d.child(p.navigation(width, false, cx)))
                    .child(results);
                row()
                    .size_full()
                    .when(rail > 0., |d| d.child(p.sidebar(rail, cx)))
                    .child(pane)
            })
            .unwrap_or_else(|_| div())
    }
}

impl Render for Player {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(w.viewport_size().width);
        let mini = is_mini(w);
        if mini {
            self.editing = false;
        }
        if !self.settings.open() && !self.focus.is_focused(w) {
            w.focus(&self.focus);
        }
        let backdrop = if self.lyrics.is_some() && !mini {
            self.artwork
                .backdrop(&self.playback.cover, self.playback.playing, cx)
        } else {
            None
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .font(ui_font())
            .whitespace_nowrap()
            .text_size(px(13.))
            .text_color(rgb(TEXT))
            .bg(rgb(if self.lyrics.is_some() && !mini {
                LYRIC_BG
            } else {
                BG
            }))
            .relative()
            .track_focus(&self.focus)
            // The first click can replace the entire grid before macOS sends the second one.
            .capture_any_mouse_down(cx.listener(|p, e: &MouseDownEvent, _, cx| {
                if let Some(uri) = p.clicked_record.take()
                    && e.button == MouseButton::Left
                    && e.click_count == 2
                    && !e.modifiers.control
                    && p.menu.is_none()
                    && !p.settings.open()
                    && p.saves.picker.is_none()
                {
                    cx.stop_propagation();
                    p.play_if_needed(&uri, cx);
                }
            }))
            .when(
                self.settings.open() || self.saves.picker.is_some() || self.menu.is_some(),
                |d| d.key_context("Modal"),
            )
            .on_action(cx.listener(|p, _: &Statistics, w, cx| p.open_stats(w, cx)))
            .on_action(cx.listener(|p, _: &Settings, w, cx| {
                p.menu = None;
                p.toggle_settings(w, cx)
            }))
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|p, _: &GoBack, _, cx| p.go_back(cx)))
            .when(
                !self.settings.open() && self.menu.is_none() && self.saves.picker.is_none(),
                |d| {
                    d.on_action(
                        cx.listener(|p, _: &LikeSong, _, cx| p.like(p.playback.uri.clone(), cx)),
                    )
                    .on_action(cx.listener(|p, _: &AddToPlaylist, w, cx| {
                        p.pick_playlist(p.playback.uri.clone(), w, cx)
                    }))
                    .on_action(cx.listener(|p, _: &ToggleLyrics, w, cx| p.toggle_lyrics(w, cx)))
                    .on_action(
                        cx.listener(|p, _: &FullscreenLyrics, w, cx| p.fullscreen_lyrics(w, cx)),
                    )
                    .on_action(cx.listener(|p, _: &CoverStyle, _, cx| p.cycle_finish(cx)))
                    .on_action(cx.listener(|p, _: &Layout, _, cx| {
                        if !p.is_songs() && p.tab != Tab::Queue {
                            p.set_layout(!p.list_layout(), cx);
                        }
                    }))
                    .on_action(cx.listener(|p, _: &Browse, w, cx| {
                        p.reveal_library(w);
                        p.switch(Tab::Albums, cx)
                    }))
                    .on_action(cx.listener(|p, _: &Queue, w, cx| {
                        p.reveal_library(w);
                        p.switch(Tab::Queue, cx)
                    }))
                    .on_action(cx.listener(|p, _: &Playlists, w, cx| {
                        p.reveal_library(w);
                        p.switch(Tab::Playlists, cx)
                    }))
                    .on_action(cx.listener(|p, _: &Songs, w, cx| {
                        p.reveal_library(w);
                        p.switch(Tab::Songs, cx)
                    }))
                    .on_action(cx.listener(|p, _: &Find, w, cx| {
                        if p.settings.open() || p.saves.picker.is_some() {
                            return;
                        }
                        p.reveal_library(w);
                        p.lyrics = None;
                        p.editing = true;
                        p.cursor = None;
                        p.selected = !p.query.is_empty();
                        p.notify_library(cx);
                    }))
                    .on_action(cx.listener(|p, _: &Mini, w, cx| p.mini(w, cx)))
                    .on_action(cx.listener(|p, _: &Refresh, _, cx| p.refresh(cx)))
                    .on_action(cx.listener(|p, _: &Liked, _, cx| p.liked(cx)))
                    .when(!self.editing, |d| {
                        d.on_action(cx.listener(|p, _: &Shuffle, _, cx| p.shuffle(cx)))
                            .on_action(cx.listener(|p, _: &RepeatMode, _, cx| p.repeat(cx)))
                            .on_action(cx.listener(|p, _: &Mute, _, cx| p.toggle_mute(cx)))
                    })
                    .on_action(
                        cx.listener(|p, _: &Next, _, cx| {
                            p.send(json!({"command":"skip_next"}), cx)
                        }),
                    )
                    .on_action(cx.listener(|p, _: &Previous, _, cx| {
                        p.send(json!({"command":"skip_prev"}), cx)
                    }))
                },
            )
            .when(!self.settings.open() && self.menu.is_none(), |d| {
                d.on_action(cx.listener(|p, _: &Paste, _, cx| p.paste(cx)))
                    .on_action(cx.listener(|p, _: &Toggle, _, cx| {
                        if let Some(picker) = &mut p.saves.picker {
                            picker.append(" ");
                            cx.notify();
                        } else if p.editing {
                            if p.selected {
                                p.query.clear();
                                p.selected = false;
                            }
                            p.query.push(' ');
                            p.query_changed(cx);
                        } else {
                            p.toggle(cx);
                        }
                    }))
                    .on_action(cx.listener(|p, _: &Louder, _, cx| {
                        if p.saves.picker.is_some() {
                            p.step_playlist(false, cx)
                        } else if p.editing {
                            p.move_result(false, true, cx)
                        } else {
                            p.volume(p.playback.volume.saturating_add(5), cx)
                        }
                    }))
                    .on_action(cx.listener(|p, _: &Quieter, _, cx| {
                        if p.saves.picker.is_some() {
                            p.step_playlist(true, cx)
                        } else if p.editing {
                            p.move_result(true, true, cx)
                        } else {
                            p.volume(p.playback.volume.saturating_sub(5), cx)
                        }
                    }))
                    .on_action(cx.listener(|p, _: &Forward, _, cx| {
                        if p.saves.picker.is_some() {
                            return;
                        }
                        if p.editing {
                            p.move_result(true, false, cx)
                        } else {
                            p.seek(10000, cx)
                        }
                    }))
                    .on_action(cx.listener(|p, _: &Back, _, cx| {
                        if p.saves.picker.is_some() {
                            return;
                        }
                        if p.editing {
                            p.move_result(false, false, cx)
                        } else {
                            p.seek(-10000, cx)
                        }
                    }))
            })
            .when_some(backdrop, |d, view| {
                d.child(div().absolute().inset_0().child(view))
            })
            .child(self.titlebar(mini, w, cx))
            .when(!mini, |d| {
                if let Some(view) = self.lyrics.clone() {
                    d.child(self.lyrics_stage(view, w, cx).with_animation(
                        "lyrics-open",
                        Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                        |d, t| d.opacity(0.35 + 0.65 * t),
                    ))
                } else {
                    d.child(self.browser.clone())
                }
            })
            .child(self.deck(width, mini, w, cx))
            .when(!mini, |d| {
                d.when_some(self.floating_lyrics.clone(), |d, view| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(self.floating_lyrics_panel(view, w, cx))
                            .with_animation(
                                "lyrics-popover",
                                Animation::new(Duration::from_millis(155))
                                    .with_easing(ease_out_quint()),
                                |d, t| d.opacity(t).top(px(8. * (1. - t))),
                            ),
                    )
                })
            })
            .when(self.saves.picker.is_some(), |d| {
                d.child(self.playlist_picker(w, cx))
            })
            .when(self.settings.open(), |d| {
                d.child(self.settings_panel(w, cx))
            })
            .when_some(self.save_notice(width, mini), |d, notice| d.child(notice))
            .when_some(self.context_menu(w, cx), |d, menu| d.child(menu))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Rows, disclosure_offset, filter_height, library_height, library_row, scroll_fraction,
        sidebar_width,
    };
    use gpui::{px, size};

    #[test]
    fn catalog_preserves_instant_rows_and_promotes_matches_without_duplicates() {
        use super::{Arc, Search, Song};
        let mut search = Search {
            ids: ["a", "b", "c", "d", "e", "f"].map(String::from).to_vec(),
            ..Default::default()
        };
        let hits = ["b", "new", "f"]
            .into_iter()
            .map(|id| (id.to_owned(), Song::default()))
            .collect();
        search.merge(Arc::new(hits));
        assert_eq!(search.ids, ["a", "b", "c", "d", "new", "f", "e"]);
    }

    #[test]
    fn tabs_and_menus_wrap_in_both_directions() {
        use super::tab_step;
        for n in [1, 4, 6] {
            assert_eq!(tab_step(None, n, true), n - 1);
            assert_eq!(tab_step(None, n, false), 0);
            for i in 0..n {
                let previous = tab_step(Some(i), n, true);
                assert_eq!(tab_step(Some(previous), n, false), i);
            }
        }
    }

    #[test]
    fn short_windows_keep_settings_in_the_top_bar() {
        let width = px(912.);
        assert_eq!(sidebar_width(size(width, px(324.))), 0.);
        assert!(sidebar_width(size(width, px(640.))) > 0.);
    }

    #[test]
    fn grid_needs_room_for_art_and_both_caption_lines() {
        let grid = |width, height| {
            let window = size(px(width), px(height));
            let area = width - sidebar_width(window);
            Rows::grid(area, library_height(window) - filter_height(area))
        };
        assert!(grid(520., 410.).is_none());
        assert!(grid(700., 440.).is_none());
        assert!(grid(840., 440.).is_some());
        assert_eq!(grid(1080., 780.).unwrap().columns, 5);
    }

    #[test]
    fn disclosure_keeps_the_album_visible_and_preserves_scroll_below_it() {
        let offset = |y, viewport| disclosure_offset(y, 2, 4, 54., viewport);
        assert_eq!(offset(60., Some(108.)), 108.);
        assert_eq!(offset(80., Some(82.)), 80.);
        assert_eq!(offset(128., Some(240.)), 108.);
        assert_eq!(offset(0., Some(300.)), 0.);
        assert_eq!(offset(94., None), 94.);
        assert_eq!(offset(230., None), 108.);
        assert_eq!(offset(430.5, None), 214.5);
    }

    #[test]
    fn expanding_a_release_keeps_the_neighbors_in_order() {
        let slots: Vec<_> = (0..6).map(|slot| library_row(slot, Some((1, 3)))).collect();
        assert_eq!(
            slots,
            [
                (0, false),
                (1, false),
                (0, true),
                (1, true),
                (2, true),
                (2, false)
            ]
        );
        assert_eq!(library_row(4, Some((2, 0))), (4, false));
        assert_eq!(library_row(4, None), (4, false));
    }

    #[test]
    fn dragging_preserves_the_grab_point_and_stops_at_both_ends() {
        let drag = |y| scroll_fraction(px(y), px(13.), px(510.));
        assert_eq!(drag(268.), 0.5);
        assert_eq!(drag(-70.), 0.);
        assert_eq!(drag(544.), 1.);
    }

    #[test]
    fn arrows_follow_filtered_results_and_stop_at_the_last_tile() {
        let grid = Rows {
            columns: 4,
            height: 190.,
        };
        assert_eq!(grid.step(None, 0, true, true), None);
        assert_eq!(grid.step(None, 6, true, true), Some(0));
        assert_eq!(grid.step(Some(3), 6, true, true), Some(5));
        assert_eq!(grid.step(Some(5), 6, false, true), Some(1));
        assert_eq!(grid.step(Some(1), 6, false, false), Some(0));
    }

    #[test]
    fn resizing_and_list_view_keep_the_first_record_in_view() {
        let grid = Rows {
            columns: 6,
            height: 190.,
        };
        let narrow = Rows {
            columns: 4,
            height: 218.,
        };
        let list = Rows {
            columns: 1,
            height: 55.,
        };
        let top = grid.height * 5.;
        assert_eq!(list.reflow(grid, top), 30. * 55.);
        assert_eq!(narrow.reflow(grid, top), 7. * 218.);
        assert_eq!(grid.reflow(list, list.reflow(grid, top)), top);
    }
}
