pub(crate) mod stats;
use crate::{
    ACCENT, BG, BORDER, PANEL, Player, SECONDARY, Sort, TEXT,
    artwork::{self, Finish},
    hint, icon, library, row, spotify,
    storage::{self, Action, Kind, Usage},
};
use gpui::{prelude::*, *};
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub const GEAR: &str = "M10 2H14L14.6 4.6L16.7 5.9L19.2 5.1L21.2 8.6L19.3 10.5V13.5L21.2 15.4L19.2 18.9L16.7 18.1L14.6 19.4L14 22H10L9.4 19.4L7.3 18.1L4.8 18.9L2.8 15.4L4.7 13.5V10.5L2.8 8.6L4.8 5.1L7.3 5.9L9.4 4.6ZM15.5 12A3.5 3.5 0 1 1 8.5 12A3.5 3.5 0 1 1 15.5 12";
const DAY: Duration = Duration::from_secs(86400);
const FINISHES: [(Finish, &str); 3] = [
    (Finish::Color, "Color dither"),
    (Finish::Ink, "Ink"),
    (Finish::Original, "Original"),
];

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub finish: Finish,
    pub listening: bool,
    pub list: bool,
    pub sort: Sort,
    pub playlist_sort: Sort,
    pub preload: bool,
    pub preload_lyrics: bool,
    days: u32,
    audio_mb: u16,
    pub clear_audio: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            finish: Finish::default(),
            listening: true,
            list: false,
            sort: Sort::default(),
            playlist_sort: Sort::default(),
            preload: true,
            preload_lyrics: true,
            days: 30,
            audio_mb: 100,
            clear_audio: false,
        }
    }
}

impl Preferences {
    pub fn load() -> Self {
        std::fs::read(spotify::directory().join("appearance.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), &'static str> {
        library::save_json(&spotify::directory().join("appearance.json"), self)
    }

    pub fn audio_mb(&self) -> u16 {
        self.audio_mb.clamp(100, 500)
    }
}

#[derive(Default, Copy, Clone, PartialEq)]
enum Page {
    #[default]
    Closed,
    Stats,
    Storage,
    Audio,
    Player,
    Confirm(Option<Kind>),
}

#[derive(Default)]
pub struct SettingsState {
    page: Page,
    scroll: [ScrollHandle; 5],
    output: Option<crate::audio::Output>,
    reading_audio: bool,
    usage: Option<Usage>,
    busy: bool,
    last_prune: Option<Instant>,
    message: Option<String>,
    save_failed: bool,
    animate_toggle: Option<&'static str>,
    previews: Vec<Arc<RenderImage>>,
}

impl SettingsState {
    fn scroll(&self) -> &ScrollHandle {
        &self.scroll[match self.page {
            Page::Closed | Page::Player => 0,
            Page::Storage => 1,
            Page::Confirm(_) => 2,
            Page::Stats => 4,
            Page::Audio => 3,
        }]
    }

    pub fn open(&self) -> bool {
        self.page != Page::Closed
    }
}

impl Player {
    pub fn save_preferences(&mut self, cx: &mut Context<Self>) {
        self.settings.save_failed = self.prefs.save().is_err();
        if self.settings.save_failed && !self.settings.open() {
            self.notice("Couldn’t save settings".into(), cx);
        }
        self.notify_library(cx);
    }

    pub fn set_sort(&mut self, tab: crate::Tab, sort: Sort, cx: &mut Context<Self>) {
        let current = if tab == crate::Tab::Playlists {
            &mut self.prefs.playlist_sort
        } else {
            &mut self.prefs.sort
        };
        if *current == sort {
            return;
        }
        *current = sort;
        if self.tab == tab && !self.is_songs() {
            self.start_transition();
            self.filter();
            self.scroll = UniformListScrollHandle::new();
        }
        self.save_preferences(cx);
    }

    pub fn toggle_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.settings.open() {
            self.close_settings(cx);
            return;
        }
        self.open_settings(Page::Player, w, cx);
    }

    pub fn open_audio(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Page::Audio, w, cx);
    }

    fn open_settings(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        self.reveal_library(w);
        self.saves.picker = None;
        self.selected = false;
        self.editing = false;
        self.switch_page(page, cx);
    }

    pub fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings.page = match self.settings.page {
            Page::Confirm(_) => Page::Storage,
            _ => Page::Closed,
        };
        if !self.settings.open() {
            self.settings.scroll = Default::default();
            for image in self.settings.previews.drain(..) {
                cx.defer(move |cx| cx.drop_image(image, None));
            }
        }
        self.notify_library(cx);
    }

    fn switch_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.settings.page == page {
            return;
        }
        self.settings.page = page;
        if page == Page::Stats {
            self.refresh_stats();
            self.load_rankings(cx);
        }
        self.settings.animate_toggle = None;
        if page == Page::Audio {
            self.refresh_audio(cx);
        }
        if page == Page::Storage {
            self.scan_storage(Action::Measure, cx);
        }
        if self.settings.previews.is_empty() && page == Page::Player {
            let current = artwork::key(&self.playback.cover);
            let sample = self
                .library
                .as_ref()
                .and_then(|lib| artwork::key(&lib.albums.first()?.cover));
            let work = cx.background_executor().spawn(async move {
                let bytes = current.into_iter().chain(sample).find_map(|id| {
                    let file = spotify::cache_dir().join("Covers").join(id);
                    let meta = file.symlink_metadata().ok()?;
                    if !meta.is_file() || meta.len() > artwork::MAX_BYTES as u64 {
                        return None;
                    }
                    std::fs::read(file).ok()
                });
                let Some(bytes) = bytes else {
                    return Vec::new();
                };
                FINISHES
                    .iter()
                    .filter_map(|&(finish, _)| artwork::decode(&bytes, finish))
                    .collect::<Vec<_>>()
            });
            cx.spawn(async move |this, cx| {
                let previews = work.await;
                let _ = this.update(cx, |p, cx| {
                    if p.settings.open() && p.settings.previews.is_empty() {
                        p.settings.previews = previews;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.notify_library(cx);
    }

    pub fn auto_clean(&mut self, cx: &mut Context<Self>) {
        if self.prefs.days == 0
            || self.settings.busy
            || (self.prefs.preload && self.library.is_none())
            || self
                .settings
                .last_prune
                .is_some_and(|last| last.elapsed() < DAY)
        {
            return;
        }
        self.settings.last_prune = Some(Instant::now());
        self.scan_storage(Action::Prune(DAY * self.prefs.days, Default::default()), cx);
    }

    fn scan_storage(&mut self, mut action: Action, cx: &mut Context<Self>) {
        if self.settings.busy {
            return;
        }
        self.settings.busy = true;
        self.settings.message = None;
        let library = if self.prefs.preload && matches!(action, Action::Prune(..)) {
            self.library.clone()
        } else {
            None
        };
        let clear = matches!(action, Action::Clear(_));
        let job = cx.background_executor().spawn(async move {
            if let (Some(lib), Action::Prune(_, pinned)) = (library, &mut action) {
                pinned.extend(lib.covers().filter_map(artwork::key));
                pinned.extend(
                    lib.albums
                        .iter()
                        .filter_map(|a| library::album_file(&a.uri)),
                );
            }
            storage::scan(&spotify::directory(), &spotify::cache_dir(), action)
        });
        cx.spawn(async move |this, cx| {
            let usage = job.await;
            let _ = this.update(cx, |p, cx| {
                let state = &mut p.settings;
                state.busy = false;
                state.usage = Some(usage);
                if usage.errors > 0 {
                    state.message =
                        Some("Some files were inaccessible. Refresh to try again.".into());
                } else if clear {
                    state.message = Some(format!("Cleared {}", size_label(usage.removed)));
                }
                if state.open() {
                    cx.notify();
                }
            });
        })
        .detach();
        if self.settings.open() {
            cx.notify();
        }
    }

    fn preload(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.prefs.preload = enabled;
        if enabled {
            if let Some(lib) = self.library.clone() {
                self.prefetch_library(lib);
            }
        } else {
            self.artwork.stop_preloading();
        }
        self.save_preferences(cx);
    }

    fn clear_cache(&mut self, target: Option<Kind>, cx: &mut Context<Self>) {
        if self.settings.busy {
            return;
        }
        self.settings.page = Page::Storage;
        let previous = self.prefs;
        if target.is_none() && self.settings.usage.is_some_and(|u| u.audio > 0) {
            self.prefs.clear_audio = true;
        }
        if target != Some(Kind::Lyrics) {
            self.prefs.preload = false;
            self.save_preferences(cx);
            if self.settings.save_failed {
                self.prefs = previous;
                return;
            }
            self.artwork.stop_preloading();
        }
        self.scan_storage(Action::Clear(target), cx);
    }
}

fn size_label(bytes: u64) -> String {
    match bytes {
        ..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

fn note(text: impl Into<SharedString>) -> Div {
    div()
        .whitespace_normal()
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(rgb(SECONDARY))
        .child(text.into())
}

fn controls(
    label: &'static str,
    detail: &'static str,
    control: impl IntoElement,
    stacked: bool,
) -> Div {
    row()
        .w_full()
        .py(px(13.))
        .gap(px(if stacked { 8. } else { 14. }))
        .when(stacked, |d| d.flex_col().items_start())
        .child(
            div()
                .min_w_0()
                .when(!stacked, |d| d.flex_1())
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .when(!detail.is_empty(), |d| d.child(note(detail).mt(px(3.)))),
        )
        .child(control)
}

fn focus_target(cx: &Context<Player>, id: impl Into<ElementId>) -> Stateful<Div> {
    let position = std::rc::Rc::new(std::cell::Cell::new(None));
    let capture = position.clone();
    row()
        .relative()
        .child(
            canvas(
                move |bounds, w, _| capture.set(Some((bounds, w.content_mask().bounds))),
                |_, _, _, _| (),
            )
            .absolute()
            .inset_0(),
        )
        .on_action(cx.listener(move |p, _: &crate::RevealSetting, _, cx| {
            let scroll = p.settings.scroll();
            let Some((item, clip)) = position.get() else {
                return;
            };
            let viewport = scroll.bounds();
            // Header and confirmation buttons live outside the scrolling body.
            if clip.top() < viewport.top() || clip.bottom() > viewport.bottom() {
                return;
            }
            let delta = if item.top() < viewport.top() + px(10.) {
                viewport.top() - item.top() + px(32.)
            } else if item.bottom() > viewport.bottom() - px(10.) {
                viewport.bottom() - item.bottom() - px(32.)
            } else {
                return;
            };
            scroll.set_offset(scroll.offset() + point(px(0.), delta));
            cx.notify();
        }))
        .flex_none()
        .justify_center()
        .id(id)
        .tab_index(0)
        .rounded(px(8.))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
        .border_1()
        .border_color(transparent_black())
        .focus(|s| s.border_color(rgb(TEXT)))
}

fn click_target(cx: &Context<Player>, id: impl Into<ElementId>) -> Stateful<Div> {
    focus_target(cx, id)
        .hover(|s| s.bg(rgba(0xffffff12)))
        .active(|s| s.bg(rgba(0xffffff20)))
}

fn action_base(
    cx: &Context<Player>,
    id: &'static str,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    focus_target(cx, id)
        .h(px(32.))
        .px(px(12.))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
}

fn action(cx: &Context<Player>, id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    action_base(cx, id, label)
        .bg(rgb(BORDER))
        .hover(|s| s.bg(rgb(0x454545)))
        .active(|s| s.bg(rgb(0x292929)))
}

fn segments<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    change: fn(&mut Player, T, &mut Context<Player>),
    cx: &Context<Player>,
) -> Div {
    row()
        .flex_none()
        .rounded(px(10.))
        .p(px(3.))
        .bg(rgb(BG))
        .text_size(px(12.))
        .gap(px(1.))
        .children(options.iter().enumerate().map(|(i, &(value, label))| {
            focus_target(cx, (id, i))
                .active(|s| s.bg(rgba(0xffffff20)))
                .when(value != selected, |d| d.hover(|s| s.bg(rgba(0xffffff12))))
                .h(px(27.))
                .px(px(if id == "panel" { 6. } else { 9. }))
                .text_color(rgb(SECONDARY))
                .when(value == selected, |d| {
                    d.bg(rgb(0x414141))
                        .hover(|d| d.bg(rgb(0x4a4a4a)))
                        .text_color(rgb(TEXT))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .child(label)
                .on_click(cx.listener(move |p, _, _, cx| change(p, value, cx)))
        }))
}

fn toggle(
    cx: &Context<Player>,
    id: &'static str,
    on: bool,
    animate: Option<&'static str>,
) -> Stateful<Div> {
    let knob = div()
        .size(px(16.))
        .rounded_full()
        .bg(rgb(if on { BG } else { TEXT }));
    click_target(cx, id)
        .w(px(48.))
        .h(px(32.))
        .rounded_full()
        .child(
            row()
                .w(px(38.))
                .h(px(22.))
                .px(px(3.))
                .rounded_full()
                .bg(rgb(if on { ACCENT } else { 0x595959 }))
                .map(|track| {
                    if animate == Some(id) {
                        track.child(
                            knob.with_animation(
                                (id, on as usize),
                                Animation::new(Duration::from_millis(145))
                                    .with_easing(ease_out_quint()),
                                move |d, t| d.ml(px(16. * if on { t } else { 1. - t })),
                            ),
                        )
                    } else {
                        track.when(on, |d| d.justify_end()).child(knob)
                    }
                }),
        )
}

fn line() -> Div {
    div().h(px(1.)).w_full().flex_none().bg(rgb(BORDER))
}

pub(crate) const SHEET_INSET_Y: f32 = 20.;

pub(crate) fn sheet(
    id: &'static str,
    width: f32,
    viewport: Size<Pixels>,
    content: Div,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    row()
        .id(id)
        .absolute()
        .inset_0()
        .size_full()
        .occlude()
        .justify_center()
        .bg(rgba(0x060606bf))
        .on_click(close)
        .child(
            content
                .id("sheet")
                .flex()
                .flex_col()
                .overflow_hidden()
                .w(px(width))
                .max_h(viewport.height - px(2. * SHEET_INSET_Y))
                .bg(rgb(PANEL))
                .rounded(px(18.))
                .shadow_lg()
                .border_1()
                .border_color(rgba(0xffffff27))
                .on_click(|_, _, cx| cx.stop_propagation())
                .with_animation(
                    "sheet-entry",
                    Animation::new(Duration::from_millis(165)).with_easing(ease_out_quint()),
                    |d, t| d.relative().top(px((1. - t) * 9.)),
                ),
        )
        .with_animation(
            "shade-entry",
            Animation::new(Duration::from_millis(130)).with_easing(ease_out_quint()),
            |d, t| d.opacity(t),
        )
}

impl Player {
    pub fn refresh_audio(&mut self, cx: &mut Context<Self>) {
        if self.settings.page != Page::Audio || self.settings.reading_audio {
            return;
        }
        self.settings.reading_audio = true;
        let job = cx
            .background_executor()
            .spawn(async { crate::audio::current() });
        cx.spawn(async move |this, cx| {
            let output = job.await;
            let _ = this.update(cx, |p, cx| {
                p.settings.reading_audio = false;
                p.settings.output = output;
                if p.settings.page == Page::Audio {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn audio_page(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let output = self.settings.output.as_ref();
        let reading = self.settings.reading_audio;
        let name = output.map(|o| o.name.clone()).unwrap_or_else(|| {
            if reading {
                "Checking output…".into()
            } else {
                "Output unavailable".into()
            }
        });
        let refresh = click_target(cx, "refresh-output")
            .size(px(30.))
            .tooltip(hint("Refresh output"))
            .child(icon(crate::REFRESH, 16., SECONDARY, false))
            .on_click(cx.listener(|p, _, _, cx| p.refresh_audio(cx)));
        let sound = action(cx, "sound-settings", "Change Mac output")
            .mt(px(14.))
            .on_click(|_, _, cx| {
                cx.open_url("x-apple.systempreferences:com.apple.Sound-Settings.extension")
            });
        let card = div()
            .mt(px(8.))
            .mb(px(if narrow { 4. } else { 16. }))
            .p(px(16.))
            .rounded(px(12.))
            .bg(rgb(BG))
            .child(
                div()
                    .text_size(px(18.))
                    .line_height(px(24.))
                    .whitespace_normal()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .when_some(output, |d, o| {
                d.child(note(o.format.clone()).mt(px(4.)).text_color(rgb(ACCENT)))
                    .child(note(o.advice).mt(px(12.)))
            })
            .child(sound);
        let midi = action(cx, "midi", "Audio MIDI Setup").on_click(|_, _, cx| {
            cx.open_url("file:///System/Applications/Utilities/Audio%20MIDI%20Setup.app")
        });
        let help = action(cx, "quality-help", "Quality guide").on_click(|_, _, cx| {
            cx.open_url("https://support.spotify.com/us/article/audio-quality/")
        });
        div()
            .child(row().justify_between()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Mac output"))
                .when(reading && output.is_some(), |d| d.child(note("Updating…")))
                .child(refresh))
            .child(card)
            .child(controls("Output format", "Check sample rates and channels.", midi, narrow))
            .child(line())
            .child(controls("Spotify quality", "In Spotify Connect, open B-Side’s device settings and choose Lossless if available.", help, narrow))
            .child(note("Soloist doesn’t report stream quality.").mt(px(6.)))
    }

    fn storage_page(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let state = &self.settings;
        let u = state.usage.unwrap_or_default();
        let total = u.covers + u.albums + u.lyrics + u.audio;
        let categories = [
            ("Cover art", u.covers, ACCENT, Some(Kind::Covers)),
            ("Track lists", u.albums, 0xf6c06c, Some(Kind::Albums)),
            ("Lyrics", u.lyrics, 0xb9afcb, Some(Kind::Lyrics)),
            ("Audio", u.audio, 0x7fb8ae, None),
        ];
        let ready = !state.busy && (total > u.audio || (u.audio > 0 && !self.prefs.clear_audio));
        let total_text = if state.usage.is_none() {
            "Measuring…".into()
        } else {
            size_label(total)
        };
        let accent = if state.busy { ACCENT } else { SECONDARY };
        let heading = row()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(if narrow { 21. } else { 28. }))
                    .font_weight(FontWeight::BOLD)
                    .child(total_text),
            )
            .when(!narrow, |d| d.child(note("on this Mac").mt(px(6.))))
            .child(div().flex_1())
            .child(
                click_target(cx, "scan-storage")
                    .size(px(28.))
                    .tooltip(hint("Recalculate cache size"))
                    .child(icon(crate::REFRESH, 15., accent, false))
                    .on_click(cx.listener(|p, _, _, cx| p.scan_storage(Action::Measure, cx))),
            )
            .child(
                action(
                    cx,
                    "clear-cache",
                    if narrow {
                        "Clear all…"
                    } else {
                        "Clear cache…"
                    },
                )
                .when(!ready, |d| d.opacity(0.45).cursor_default().tab_stop(false))
                .when(ready, |d| {
                    d.on_click(cx.listener(|p, _, _, cx| p.switch_page(Page::Confirm(None), cx)))
                }),
            );
        let bar = row()
            .h(px(8.))
            .w_full()
            .mt(px(13.))
            .mb(px(12.))
            .rounded_full()
            .bg(rgb(BORDER))
            .overflow_hidden()
            .children(categories.iter().filter(|(_, bytes, _, _)| *bytes > 0).map(
                |&(_, bytes, color, _)| {
                    div()
                        .h_full()
                        .bg(rgb(color))
                        .min_w(px(2.))
                        .w(relative(bytes as f32 / total as f32))
                },
            ));
        let mut result = div().child(heading).child(bar);
        for (name, bytes, color, kind) in categories {
            let pending = kind.is_none() && self.prefs.clear_audio;
            let enabled = !state.busy && (bytes > 0 || pending);
            let label = match kind {
                Some(_) => "Clear",
                None if pending => "Undo",
                None if narrow => "On restart",
                None => "Clear on restart",
            };
            let control = click_target(cx, name)
                .h(px(30.))
                .w(px(if narrow { 76. } else { 116. }))
                .text_color(rgb(if pending { ACCENT } else { SECONDARY }))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .child(label)
                .when(!enabled, |d| {
                    d.opacity(0.45).cursor_default().tab_stop(false)
                })
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |p, _, _, cx| {
                        if let Some(kind) = kind {
                            p.switch_page(Page::Confirm(Some(kind)), cx);
                        } else {
                            p.prefs.clear_audio = !p.prefs.clear_audio;
                            p.settings.message = None;
                            p.save_preferences(cx);
                            if p.settings.save_failed {
                                p.prefs.clear_audio = !p.prefs.clear_audio;
                            }
                        }
                    }))
                });
            result = result.child(
                row()
                    .h(px(if narrow { 38. } else { 46. }))
                    .gap(px(9.))
                    .child(div().size(px(8.)).rounded_full().bg(rgb(color)))
                    .child(div().flex_1().child(name))
                    .child(div().text_size(px(12.)).text_color(rgb(SECONDARY)).child(
                        if state.usage.is_some() {
                            size_label(bytes)
                        } else {
                            "—".into()
                        },
                    ))
                    .child(control),
            );
        }
        if self.prefs.clear_audio {
            result = result.child(
                note("Audio will clear when you restart the app.")
                    .text_color(rgb(ACCENT))
                    .mt(px(5.)),
            );
        }
        if let Some(message) = &state.message {
            result = result.child(
                note(message.clone())
                    .mt(px(5.))
                    .text_color(rgb(if u.errors > 0 { 0xffbf91 } else { TEXT })),
            );
        }
        result
            .child(line().mt(px(12.)))
            .child(controls(
                "Remove unused files",
                "",
                segments(
                    "retention",
                    &[
                        (7, "7 days"),
                        (30, "30 days"),
                        (90, "90 days"),
                        (0, "Never"),
                    ],
                    self.prefs.days,
                    |p, days, cx| {
                        p.prefs.days = days;
                        p.settings.last_prune = None;
                        p.save_preferences(cx);
                        p.auto_clean(cx);
                    },
                    cx,
                ),
                narrow,
            ))
            .child(
                note(if self.prefs.days == 0 {
                    "Only audio is cleaned automatically."
                } else if self.prefs.preload {
                    "Preloaded albums stay on this Mac. Audio has its own limit."
                } else {
                    "Covers, track lists and lyrics expire after the selected time."
                })
                .mt(px(-5.))
                .mb(px(12.)),
            )
            .child(line())
            .child(controls(
                "Audio cache limit",
                "Takes effect on restart.",
                segments(
                    "audio-size",
                    &[(100, "100 MB"), (250, "250 MB"), (500, "500 MB")],
                    self.prefs.audio_mb(),
                    |p, mb, cx| {
                        p.prefs.audio_mb = mb;
                        p.save_preferences(cx)
                    },
                    cx,
                ),
                narrow,
            ))
    }

    fn player_page(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let previews = row()
            .w_full()
            .mt(px(12.))
            .mb(px(18.))
            .gap(px(if narrow { 6. } else { 12. }))
            .children(FINISHES.iter().enumerate().map(|(i, &(finish, label))| {
                let selected = finish == self.prefs.finish;
                let side = if narrow { 68. } else { 96. };
                click_target(cx, ("cover-preview", i))
                    .flex_1()
                    .min_w_0()
                    .flex_col()
                    .rounded(px(12.))
                    .gap(px(9.))
                    .py(px(10.))
                    .bg(rgb(BG))
                    .text_size(px(12.))
                    .text_color(rgb(SECONDARY))
                    .when(selected, |d| {
                        d.border_color(rgb(ACCENT))
                            .text_color(rgb(ACCENT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(Hsla::from(rgb(ACCENT)).opacity(0.08))
                    })
                    .child(
                        div()
                            .size(px(side))
                            .rounded(px(6.))
                            .overflow_hidden()
                            .when_some(self.settings.previews.get(i), |d, image| {
                                d.child(img(image.clone()).size_full())
                            })
                            .when(self.settings.previews.get(i).is_none(), |d| {
                                d.child(artwork::placeholder(side))
                            }),
                    )
                    .child(label)
                    .on_click(cx.listener(move |p, _, _, cx| p.set_finish(finish, cx)))
            }));
        div()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Cover art"),
            )
            .child(previews)
            .child(line())
            .child(controls(
                "Library view",
                "",
                segments(
                    "view-mode",
                    &[(false, "Grid"), (true, "List")],
                    self.list_layout(),
                    Self::set_layout,
                    cx,
                ),
                false,
            ))
            .child(line())
            .child(controls(
                "Album order",
                "",
                segments(
                    "order",
                    &[
                        (Sort::Library, "Library"),
                        (Sort::Title, "Title"),
                        (Sort::Artist, "Artist"),
                    ],
                    self.prefs.sort,
                    |p, sort, cx| p.set_sort(crate::Tab::Albums, sort, cx),
                    cx,
                ),
                narrow,
            ))
            .child(line())
            .child(controls(
                "Preload lyrics",
                if self.prefs.preload_lyrics {
                    "Fetch lyrics for this song and the next three from LRCLIB."
                } else {
                    "Look up lyrics only when you open them."
                },
                toggle(
                    cx,
                    "preload-lyrics",
                    self.prefs.preload_lyrics,
                    self.settings.animate_toggle,
                )
                .on_click(cx.listener(|p, _, _, cx| {
                    p.settings.animate_toggle = Some("preload-lyrics");
                    p.prefs.preload_lyrics = !p.prefs.preload_lyrics;
                    p.sync_lyrics(cx);
                    p.save_preferences(cx);
                })),
                false,
            ))
            .child(line())
            .child(controls(
                "Preload albums",
                "Keep every cover and track list ready on this Mac.",
                toggle(
                    cx,
                    "preload",
                    self.prefs.preload,
                    self.settings.animate_toggle,
                )
                .on_click(cx.listener(|p, _, _, cx| {
                    p.settings.animate_toggle = Some("preload");
                    p.preload(!p.prefs.preload, cx)
                })),
                false,
            ))
    }

    fn confirm_page(&self, target: Option<Kind>) -> Div {
        let u = self.settings.usage.unwrap_or_default();
        let (what, bytes) = match target {
            Some(Kind::Covers) => ("cover art", u.covers),
            Some(Kind::Albums) => ("track lists", u.albums),
            Some(Kind::Lyrics) => ("lyrics", u.lyrics),
            None => ("all cached files", u.covers + u.albums + u.lyrics),
        };
        div()
            .child(
                div()
                    .whitespace_normal()
                    .text_size(px(21.))
                    .font_weight(FontWeight::BOLD)
                    .child(format!("Clear {what}?")),
            )
            .when(bytes > 0, |d| {
                d.child(
                    note(format!(
                        "This will remove {} from this Mac now.",
                        size_label(bytes)
                    ))
                    .mt(px(10.)),
                )
            })
            .child(note("Your Spotify library and sign-in will stay intact.").mt(px(6.)))
            .when(target != Some(Kind::Lyrics) && self.prefs.preload, |d| {
                d.child(
                    note("Library preloading will turn off. Albums will load as you browse.")
                        .mt(px(8.)),
                )
            })
            .when(target.is_none() && u.audio > 0, |d| {
                d.child(
                    note(format!(
                        "{} of audio will clear when you restart the app.",
                        size_label(u.audio)
                    ))
                    .mt(px(8.)),
                )
            })
    }

    pub fn settings_panel(&self, w: &Window, cx: &Context<Self>) -> impl IntoElement {
        let viewport = w.viewport_size();
        let page = self.settings.page;
        let confirming = matches!(page, Page::Confirm(_));
        let width = (f32::from(viewport.width) - 24.).min(if confirming { 418. } else { 540. });
        let narrow = width < 484.;
        let pad = if narrow { 16. } else { 24. };
        let body = match page {
            Page::Stats => self.stats_page(cx),
            Page::Audio => self.audio_page(narrow, cx),
            Page::Storage => self.storage_page(narrow, cx),
            Page::Player => self.player_page(narrow, cx),
            Page::Confirm(target) => self.confirm_page(target),
            Page::Closed => unreachable!(),
        };
        let header = row()
            .h(px(if narrow { 60. } else { 72. }))
            .flex_none()
            .gap(px(if narrow { 6. } else { 14. }))
            .mx(px(pad))
            .child(
                div()
                    .flex_1()
                    .text_size(px(if narrow { 19. } else { 22. }))
                    .font_weight(FontWeight::BOLD)
                    .child(if confirming {
                        "Storage"
                    } else if width < 430. {
                        ""
                    } else {
                        "Settings"
                    }),
            )
            .when(!confirming, |d| {
                d.child(segments(
                    "panel",
                    &[
                        (Page::Player, "Player"),
                        (Page::Audio, "Audio"),
                        (Page::Storage, "Storage"),
                        (Page::Stats, "Stats"),
                    ],
                    page,
                    Self::switch_page,
                    cx,
                ))
            })
            .child(
                click_target(cx, "close-settings")
                    .size(px(30.))
                    .rounded_full()
                    .tooltip(hint(if confirming {
                        "Cancel   Esc"
                    } else {
                        "Close   Esc"
                    }))
                    .child(icon(crate::saves::CLOSE, 16., SECONDARY, false))
                    .on_click(cx.listener(|p, _, _, cx| p.close_settings(cx))),
            );
        // Keep the tab switcher under the pointer while measurements and previews arrive.
        let content = div()
            .tab_group()
            .when(!confirming, |d| d.h(px(if narrow { 612. } else { 572. })))
            .child(header)
            .child(line())
            .child(
                div()
                    .id(match page {
                        Page::Stats => "stats-page",
                        Page::Player => "player-page",
                        Page::Audio => "audio-page",
                        Page::Storage => "storage-page",
                        _ => "confirm-page",
                    })
                    .overflow_y_scroll()
                    .track_scroll(self.settings.scroll())
                    .when(!confirming, |d| d.flex_1())
                    .min_h_0()
                    .when(self.settings.save_failed, |d| {
                        d.child(
                            note("Couldn’t save settings. Check available space.")
                                .text_color(rgb(0xffbf91))
                                .px(px(pad))
                                .pt(px(10.)),
                        )
                    })
                    .child(body.px(px(pad)).pt(px(18.)).pb(px(12.))),
            );
        let content = content.child(crate::scroll_edges(
            self.settings.scroll().clone(),
            PANEL,
            true,
        ));
        let content = if let Page::Confirm(target) = page {
            content.child(line()).child(
                row()
                    .flex_none()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(pad))
                    .py(px(12.))
                    .child(
                        action(cx, "cancel-clear", "Cancel")
                            .on_click(cx.listener(|p, _, _, cx| p.close_settings(cx))),
                    )
                    .child(
                        action_base(cx, "confirm-clear", "Clear cache")
                            .bg(rgb(ACCENT))
                            .text_color(rgb(BG))
                            .hover(|d| d.bg(rgb(crate::ACCENT_HOVER)))
                            .active(|d| d.bg(rgb(crate::ACCENT_PRESSED)))
                            .on_click(cx.listener(move |p, _, _, cx| p.clear_cache(target, cx))),
                    ),
            )
        } else {
            content
        };
        sheet(
            "settings-shade",
            width,
            viewport,
            content,
            cx.listener(|p, _, _, cx| p.close_settings(cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Finish, Preferences, Sort};
    #[test]
    fn saved_appearance_upgrades_and_new_options_round_trip() {
        let mut p: Preferences =
            serde_json::from_str(r#"{"finish":"Ink","list":true,"sort":"Title"}"#).unwrap();
        assert!(p.finish == Finish::Ink && p.list && p.sort == Sort::Title);
        assert!(p.preload && p.preload_lyrics && !p.clear_audio);
        assert!(p.playlist_sort == Sort::Library);
        p.playlist_sort = Sort::Title;
        p.sort = Sort::Artist;
        p.preload = false;
        p.days = 0;
        p.clear_audio = true;
        p.audio_mb = 250;
        let restored: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(restored.clear_audio && !restored.preload && restored.days == 0);
        assert!(restored.sort == Sort::Artist && restored.playlist_sort == Sort::Title);
        assert_eq!(restored.audio_mb(), 250);
    }
}
