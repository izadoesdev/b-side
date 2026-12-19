use crate::{
    ACCENT, BG, Library, MUTED, Player, SECONDARY, Song, TEXT, button, deck_height, hint, icon,
    library::{self, Edit},
    row,
    settings::{SHEET_INSET_Y, sheet},
    single_line, spotify, track_count,
};
use gpui::{prelude::*, *};
use std::{collections::VecDeque, sync::Arc, time::Duration};

pub(crate) const HEART: &str =
    "M12 21S2 14.8 2 8.3C2 2.7 9 1.4 12 6C15 1.4 22 2.7 22 8.3C22 14.8 12 21 12 21Z";
const MORE: &str = "M2 12a2 2 0 1 0 4 0a2 2 0 1 0-4 0M10 12a2 2 0 1 0 4 0a2 2 0 1 0-4 0M18 12a2 2 0 1 0 4 0a2 2 0 1 0-4 0";
const PENDING: &str = "M3 12H5M11 12H13M19 12H21";
pub(crate) const PLUS: &str = "M12 3A9 9 0 1 1 12 21A9 9 0 1 1 12 3M8 12H16M12 8V16";
pub(crate) const CHECK: &str = "M4 12L10 18L20 6";
pub(crate) const CLOSE: &str = "M5 5L19 19M5 19L19 5";

#[derive(Default)]
pub struct Picker {
    uri: String,
    song: Song,
    query: String,
    select_all: bool,
    selected: usize,
    scroll: UniformListScrollHandle,
}

impl Picker {
    pub fn append(&mut self, text: &str) {
        if self.select_all {
            self.query.clear();
        }
        self.query.push_str(text);
        self.reset_selection();
    }

    fn backspace(&mut self, whole: bool) {
        if whole || self.select_all {
            self.query.clear();
        } else {
            self.query.pop();
        }
        self.reset_selection();
    }

    // Scrolling with the mouse can leave the keyboard selection offscreen.
    fn selection_visible(&self, count: usize) -> bool {
        let state = self.scroll.0.borrow();
        let Some(size) = state.last_item_size else {
            return false;
        };
        let height = size.contents.height / count.max(1) as f32;
        let top = height * self.selected + state.base_handle.offset().y;
        self.selected < count && top >= px(0.) && top + height <= size.item.height
    }

    fn reset_selection(&mut self) {
        self.select_all = false;
        self.selected = 0;
        self.scroll = UniformListScrollHandle::new();
    }
}

struct PickerLayout {
    compact: bool,
    footer: bool,
    row_h: f32,
    list_h: f32,
}

impl PickerLayout {
    fn new(height: f32, available: usize) -> Self {
        // Reserve the sheet border, padding, header and search before fitting whole rows.
        let inner = height - 2. * SHEET_INSET_Y - 2.;
        let normal = inner - (17. + 12. + 48. + 60.);
        let compact = normal < 2. * 54.;
        let footer = normal >= 4. * 54. + 39.;
        let row_h = if compact { 46. } else { 54. };
        let room = if compact {
            inner - (9. + 12. + 30. + 56.)
        } else if footer {
            normal - 39.
        } else {
            normal
        };
        let rows = (room / row_h)
            .floor()
            .clamp(1., available.clamp(2, 7) as f32);
        Self {
            compact,
            footer,
            row_h,
            list_h: rows * row_h,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Destination {
    Available,
    Pending,
    Saved,
}

#[derive(Default)]
pub struct Saves {
    pub picker: Option<Picker>,
    pending: VecDeque<(String, Edit, Song)>,
    notice: Option<(String, bool, Task<()>)>,
    pub revision: u64,
    write: Option<Task<()>>,
}

impl Saves {
    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(crate) fn liking(&self, uri: &str) -> Option<bool> {
        self.pending.iter().find_map(|(id, edit, _)| match edit {
            Edit::Like(on) if id == uri => Some(*on),
            _ => None,
        })
    }

    fn destination(&self, uri: &str, list: &crate::Album) -> Destination {
        if self.adding(uri, Some(&list.uri)) {
            Destination::Pending
        } else if list.items.iter().any(|item| item == uri) {
            Destination::Saved
        } else {
            Destination::Available
        }
    }

    fn adding(&self, uri: &str, playlist: Option<&str>) -> bool {
        self.pending.iter().any(|(id, edit, _)| {
            id == uri
                && matches!(edit, Edit::AddToPlaylist(list) if playlist.is_none_or(|p| p == list))
        })
    }
}

fn commit(lib: &mut Library, uri: String, edit: &Edit, song: Song) -> String {
    lib.songs.entry(uri.clone()).or_insert(song);
    let message = match edit {
        Edit::Like(true) => {
            if !lib.is_liked(&uri) {
                lib.likes.insert(0, uri)
            }
            "Added to Liked Songs".into()
        }
        Edit::Like(false) => {
            lib.likes.retain(|id| id != &uri);
            "Removed from Liked Songs".into()
        }
        Edit::AddToPlaylist(list) => {
            let Some(p) = lib.playlists.iter_mut().find(|p| &p.uri == list) else {
                return "Added to playlist".into();
            };
            if !p.items.contains(&uri) {
                p.items.push(uri);
                p.tracks += 1;
            }
            p.revision.clear();
            format!("Added to {}", p.name)
        }
    };
    lib.reindex_after_edit();
    message
}

impl Player {
    pub fn save_library(&mut self, cx: &mut Context<Self>) {
        let Some(lib) = self.library.clone() else {
            return;
        };
        let previous = self.saves.write.take();
        let executor = cx.background_executor().clone();
        self.saves.write = Some(cx.spawn(async move |this, cx| {
            if let Some(task) = previous {
                task.await
            }
            if executor
                .spawn(async move { lib.save(&spotify::directory()) })
                .await
                .is_err()
            {
                let _ = this.update(cx, |p, cx| {
                    p.notice("Couldn’t update the library cache".into(), cx)
                });
            }
        }));
    }

    pub(crate) fn notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.show_notice(text, false, cx);
    }

    pub(crate) fn show_notice(&mut self, text: String, confirmed: bool, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_secs(3)).await;
            let _ = this.update(cx, |p, cx| {
                p.saves.notice = None;
                cx.notify();
            });
        });
        self.saves.notice = Some((text, confirmed, task));
        cx.notify();
    }

    pub fn save_notice(&self, width: f32, mini: bool) -> Option<Div> {
        let (text, glyph) = if let Some((text, confirmed, _)) = &self.saves.notice {
            (
                text.as_str(),
                if *confirmed {
                    CHECK
                } else {
                    "M12 5V13M12 18V19"
                },
            )
        } else if self.saves.busy() {
            ("Saving to Spotify…", PENDING)
        } else {
            return None;
        };
        Some(
            row()
                .absolute()
                .when(mini, |d| d.top_0().h(px(44.)).pl(px(84.)).pr(px(48.)))
                .when(!mini, |d| {
                    d.bottom(px(if self.saves.picker.is_some() {
                        10.
                    } else {
                        deck_height(width) + 10.
                    }))
                })
                .w_full()
                .justify_center()
                .child(
                    row()
                        .max_w(px(width - if mini { 132. } else { 32. }))
                        .gap(px(if mini { 6. } else { 9. }))
                        .when(mini, |d| d.text_size(px(12.)))
                        .when(!mini, |d| {
                            d.bg(rgb(0x303030))
                                .border_1()
                                .border_color(rgba(0xffffff22))
                                .rounded(px(12.))
                                .px(px(13.))
                                .py(px(9.))
                                .shadow_md()
                        })
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT))
                        .child(icon(glyph, 17., ACCENT, false))
                        .child(
                            div()
                                .min_w_0()
                                .line_height(px(if mini { 15. } else { 18. }))
                                .child(crate::WrappedTitle(text.to_owned())),
                        )
                        .with_animation(
                            ("save-feedback", (glyph != PENDING) as usize),
                            Animation::new(Duration::from_millis(130))
                                .with_easing(ease_out_quint()),
                            |d, t| d.opacity(t).relative().top(px(5. * (1. - t))),
                        ),
                ),
        )
    }

    fn track_info(&self, uri: &str) -> Option<Song> {
        if !uri.starts_with("spotify:track:") {
            return None;
        }
        if let Some(s) = self.song(uri) {
            return Some(s.clone());
        }
        let t = std::iter::once(&self.playback)
            .chain(&self.queue)
            .find(|t| t.uri == uri)?;
        Some(Song {
            name: t.title.clone(),
            album: t.album.clone(),
            album_name: t.album_name.clone(),
            artist: t.artist.clone(),
            album_artist: t.artist.clone(),
            cover: t.cover.clone(),
            duration: t.duration,
        })
    }

    pub(crate) fn is_liked(&self, uri: &str) -> bool {
        self.library.as_ref().is_some_and(|lib| lib.is_liked(uri))
    }

    pub fn like(&mut self, id: String, cx: &mut Context<Self>) {
        if self.saves.liking(&id).is_some() {
            return;
        }
        let liked = self.is_liked(&id);
        let Some(song) = self.track_info(&id) else {
            return self.notice("Select a Spotify song first".into(), cx);
        };
        self.edit_track(id, Edit::Like(!liked), song, cx)
    }

    fn edit_track(&mut self, uri: String, edit: Edit, song: Song, cx: &mut Context<Self>) {
        let Some(lib) = self.library.as_ref() else {
            return self.notice("Load your library first".into(), cx);
        };
        if let Edit::AddToPlaylist(list) = &edit {
            let Some(p) = lib.playlists.iter().find(|p| p.writable && p.uri == *list) else {
                return self.notice("This playlist is no longer editable".into(), cx);
            };
            match self.saves.destination(&uri, p) {
                Destination::Saved => return self.notice("Already in this playlist".into(), cx),
                Destination::Pending => return,
                Destination::Available => {}
            }
        }
        self.saves.notice = None;
        self.saves.pending.push_back((uri, edit, song));
        if self.saves.pending.len() == 1 {
            self.write_next(cx)
        }
        self.notify_library(cx);
    }

    fn write_next(&mut self, cx: &mut Context<Self>) {
        let Some((uri, edit, song)) = self.saves.pending.front().cloned() else {
            return;
        };
        let Some(mut lib) = self.library.clone() else {
            return;
        };
        self.saves.revision += 1;
        let task = self.runtime.spawn(async move {
            tokio::time::timeout(
                Duration::from_secs(18),
                library::edit(&spotify::directory(), &uri, &edit),
            )
            .await
            .map_err(|_| "Spotify didn’t confirm the change. Refresh to check.")??;
            tokio::task::spawn_blocking(move || {
                let text = commit(Arc::make_mut(&mut lib), uri, &edit, song);
                (lib, text)
            })
            .await
            .map_err(|_| "Refresh to see your changes")
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or(Err("Refresh to check your changes"));
            let _ = this.update(cx, |p, cx| {
                p.saves.pending.pop_front();
                match result {
                    Ok((lib, message)) => {
                        p.replace_library(lib, cx);
                        p.save_library(cx);
                        p.show_notice(message, true, cx);
                    }
                    Err(err) => {
                        p.notify_library(cx);
                        p.notice(err.into(), cx);
                    }
                }
                p.write_next(cx);
            });
        })
        .detach();
    }

    pub fn song_actions(
        &self,
        uri: &str,
        index: Option<usize>,
        compact: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if !uri.starts_with("spotify:track:") {
            return div();
        }
        let pending = self.saves.liking(uri);
        let liked = pending.unwrap_or_else(|| self.is_liked(uri));
        let adding = self.saves.adding(uri, None);
        let like = uri.to_owned();
        let action = |name: &'static str, visible: bool| {
            crate::button_base(name)
                .size(px(if index.is_some() { 26. } else { 28. }))
                .rounded_full()
                .hover(|d| d.bg(rgba(0xffffff1a)))
                .active(|d| d.bg(Hsla::from(rgb(ACCENT)).opacity(0.22)))
                .when(!focused && !visible, |d| {
                    d.opacity(if name == "more" { 0.55 } else { 0. })
                        .group_hover("track", |d| d.opacity(1.))
                })
        };
        let color = if liked { ACCENT } else { SECONDARY };
        row()
            .flex_none()
            .gap(px(2.))
            .child(
                action("like", liked || pending.is_some())
                    .tooltip(hint(match (pending, liked, index) {
                        (Some(_), _, _) => "Saving to Spotify…",
                        (_, true, None) => "Remove from Liked Songs   ⌘S",
                        (_, false, None) => "Add to Liked Songs   ⌘S",
                        (_, true, _) => "Remove from Liked Songs",
                        (_, false, _) => "Add to Liked Songs",
                    }))
                    .when(pending.is_none(), |d| {
                        d.child(icon(HEART, 17., color, liked))
                    })
                    .when(pending.is_some(), |d| {
                        d.cursor_default()
                            .bg(Hsla::from(rgb(ACCENT)).opacity(0.10))
                            .child(
                                row().with_animation(
                                    "heart-press",
                                    Animation::new(Duration::from_millis(200))
                                        .with_easing(bounce(ease_in_out)),
                                    move |d, t| d.child(icon(HEART, 17. + 3. * t, color, liked)),
                                ),
                            )
                    })
                    .on_click(cx.listener(move |p, _, _, cx| {
                        cx.stop_propagation();
                        p.like(like.clone(), cx)
                    })),
            )
            .child(if let Some(i) = index.filter(|_| compact) {
                action("more", false)
                    .tooltip(hint("More options"))
                    .child(icon(MORE, 18., SECONDARY, true))
                    .on_click(cx.listener(move |p, e: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        p.open_menu(crate::Target::Song(i), e.position(), cx);
                    }))
            } else {
                let add = uri.to_owned();
                action("playlist", adding)
                    .tooltip(hint(if adding {
                        "Adding to playlist…"
                    } else if index.is_none() {
                        "Add to playlist   ⇧⌘P"
                    } else {
                        "Add to playlist"
                    }))
                    .child(icon(
                        if adding { PENDING } else { PLUS },
                        18.,
                        if adding { ACCENT } else { SECONDARY },
                        false,
                    ))
                    .on_click(cx.listener(move |p, _, w, cx| {
                        cx.stop_propagation();
                        p.pick_playlist(add.clone(), w, cx)
                    }))
            })
    }

    pub fn pick_playlist(&mut self, uri: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(song) = self.track_info(&uri) else {
            return self.notice("Select a Spotify song first".into(), cx);
        };
        self.reveal_library(w);
        self.editing = false;
        self.selected = false;
        self.saves.picker = Some(Picker {
            uri,
            song,
            ..Picker::default()
        });
        self.notify_library(cx);
    }

    fn choices(&self) -> (usize, Vec<usize>) {
        let (Some(picker), Some(lib)) = (&self.saves.picker, &self.library) else {
            return (0, vec![]);
        };
        let q = library::search_key(picker.query.trim().to_owned());
        let mut choices: Vec<_> = lib
            .playlists
            .iter()
            .enumerate()
            .filter(|(_, p)| p.writable)
            .map(|(i, _)| i)
            .collect();
        // Keep the search field still as the results narrow.
        let available = choices.len();
        if !q.is_empty() {
            let matches = library::matcher(&q);
            choices.retain(|&i| matches(&lib.playlist_search[i]));
        }
        (available, choices)
    }

    pub fn step_playlist(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.choices().1.len();
        if let Some(p) = &mut self.saves.picker {
            p.selected = if down {
                (p.selected + 1).min(count.saturating_sub(1))
            } else {
                p.selected.saturating_sub(1)
            };
            p.scroll.scroll_to_item(
                p.selected,
                if down {
                    ScrollStrategy::Bottom
                } else {
                    ScrollStrategy::Top
                },
            );
            cx.notify();
        }
    }

    fn choose(&mut self, list: String, cx: &mut Context<Self>) {
        if let Some(p) = self.saves.picker.take() {
            self.edit_track(p.uri, Edit::AddToPlaylist(list), p.song, cx);
            self.notify_library(cx)
        }
    }

    pub fn picker_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let Some(p) = &mut self.saves.picker else {
            return;
        };
        if key.modifiers.platform {
            match key.key.as_str() {
                "a" => p.select_all = !p.query.is_empty(),
                "backspace" => p.backspace(true),
                _ => return,
            }
            cx.notify();
            return;
        }
        if key.modifiers.control {
            return;
        }
        match key.key.as_str() {
            "escape" => {
                self.saves.picker = None;
                self.notify_library(cx);
                return;
            }
            "enter" => {
                let selected = p.selected;
                let (_, choices) = self.choices();
                if let Some(&index) = choices.get(selected) {
                    let picker = self.saves.picker.as_ref().unwrap();
                    if !picker.selection_visible(choices.len()) {
                        picker
                            .scroll
                            .scroll_to_item(selected, ScrollStrategy::Center);
                        cx.notify();
                        return;
                    }
                    let list = &self.library.as_ref().unwrap().playlists[index];
                    match self.saves.destination(&picker.uri, list) {
                        Destination::Available => self.choose(list.uri.clone(), cx),
                        Destination::Saved => self.notice("Already in this playlist".into(), cx),
                        Destination::Pending => {
                            self.notice("Already saving to this playlist".into(), cx)
                        }
                    }
                }
            }
            "backspace" => p.backspace(false),
            _ => {
                if let Some(s) = &key.key_char
                    && s.chars()
                        .all(|c| !c.is_control() && !('\u{f700}'..='\u{f8ff}').contains(&c))
                {
                    p.append(s)
                } else {
                    return;
                }
            }
        }
        cx.notify()
    }

    pub fn playlist_picker(&self, w: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picker = self.saves.picker.as_ref().unwrap();
        let (available, choices) = self.choices();
        let viewport = w.viewport_size();
        let width = (f32::from(viewport.width) - 24.).min(432.);
        let PickerLayout {
            compact,
            footer,
            row_h,
            list_h,
        } = PickerLayout::new(f32::from(viewport.height), available);
        let empty = if available > 0 {
            "No matching playlists"
        } else if self.refreshing {
            "Checking your playlists…"
        } else if self.library.is_none() {
            "Refresh your library to see playlists"
        } else {
            "No editable playlists found"
        };
        let selected = picker.selected;
        let track = picker.uri.clone();
        let count = choices.len();
        let scrollable = count as f32 * row_h > list_h;
        let enter = choices.get(selected).filter(|_| footer).and_then(|&i| {
            let scroll = picker.scroll.0.borrow();
            if scrollable
                && scroll.last_item_size.is_some()
                && scroll.deferred_scroll_to_item.is_none()
                && !picker.selection_visible(count)
            {
                return Some("↵  Show");
            }
            let list = &self.library.as_ref()?.playlists[i];
            (self.saves.destination(&track, list) == Destination::Available).then_some("↵  Add")
        });
        let list = if choices.is_empty() {
            row()
                .h(px(list_h))
                .justify_center()
                .text_color(rgb(SECONDARY))
                .text_size(px(14.))
                .child(empty)
                .into_any_element()
        } else {
            let probe = count > 1 && list_h > row_h;
            uniform_list(
                "save-targets",
                count,
                cx.processor(move |p, range: std::ops::Range<usize>, _, cx| {
                    if probe && range == (0..1) {
                        return vec![div().w_full().h(px(row_h)).into_any_element()];
                    }
                    range
                        .map(|i| {
                            let a = &p.library.as_ref().unwrap().playlists[choices[i]];
                            let destination = p.saves.destination(&track, a);
                            let id = a.uri.clone();
                            let name = SharedString::from(a.name.clone());
                            let (detail, glyph) = match destination {
                                Destination::Pending => ("Saving…".into(), PENDING),
                                Destination::Saved => ("Already added".into(), CHECK),
                                Destination::Available => (track_count(a.tracks), PLUS),
                            };
                            let cover = a.cover.clone();
                            row()
                                .id(("save-list", i))
                                .h(px(row_h))
                                .w_full()
                                .pl(px(10.))
                                .pr(px(if scrollable { 18. } else { 10. }))
                                .gap(px(11.))
                                .rounded(px(9.))
                                .when(i == selected, |d| {
                                    d.bg(Hsla::from(rgb(ACCENT)).opacity(0.12))
                                })
                                .on_mouse_move(cx.listener(move |p, _, _, cx| {
                                    if let Some(picker) = &mut p.saves.picker
                                        && picker.selected != i
                                    {
                                        picker.selected = i;
                                        cx.notify();
                                    }
                                }))
                                .child(p.art(&cover, if compact { 32. } else { 38. }, cx))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            single_line()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_size(px(14.))
                                                .line_height(px(20.))
                                                .child(name.clone()),
                                        )
                                        .child(
                                            single_line()
                                                .text_size(px(12.))
                                                .line_height(px(17.))
                                                .text_color(rgb(SECONDARY))
                                                .child(detail),
                                        ),
                                )
                                .child(icon(
                                    glyph,
                                    18.,
                                    if i == selected || destination != Destination::Available {
                                        ACCENT
                                    } else {
                                        SECONDARY
                                    },
                                    false,
                                ))
                                .tooltip(hint(name))
                                .when(destination == Destination::Available, |d| {
                                    d.cursor_pointer()
                                        .active(|s| s.bg(Hsla::from(rgb(ACCENT)).opacity(0.23)))
                                        .on_click(cx.listener(move |p, _, _, cx| {
                                            cx.stop_propagation();
                                            p.choose(id.clone(), cx)
                                        }))
                                })
                                .into_any_element()
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(picker.scroll.clone())
            .w_full()
            .h(px(list_h))
            .into_any_element()
        };
        let close = |p: &mut Player, _: &ClickEvent, _: &mut Window, cx: &mut Context<Player>| {
            p.saves.picker = None;
            p.notify_library(cx)
        };
        let subtitle = if picker.song.artist.is_empty() {
            picker.song.name.clone()
        } else {
            format!("{}  ·  {}", picker.song.name, picker.song.artist)
        };
        let header = row()
            .gap(px(10.))
            .mx(px(6.))
            .flex_none()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(21.))
                            .line_height(px(27.))
                            .font_weight(FontWeight::BOLD)
                            .child("Add to playlist"),
                    )
                    .when(!compact, |d| {
                        d.child(
                            single_line()
                                .mt(px(3.))
                                .line_height(px(18.))
                                .text_size(px(13.))
                                .text_color(rgb(SECONDARY))
                                .child(subtitle),
                        )
                    }),
            )
            .child(
                button("close-picker")
                    .rounded_full()
                    .tooltip(hint("Close   Esc"))
                    .child(icon(CLOSE, 16., SECONDARY, false))
                    .on_click(cx.listener(close)),
            );
        let searching = !picker.query.is_empty();
        let search = row()
            .mx(px(5.))
            .my(px(if compact { 10. } else { 12. }))
            .h(px(36.))
            .flex_none()
            .cursor_text()
            .bg(rgb(BG))
            .border_1()
            .border_color(Hsla::from(rgb(ACCENT)).opacity(if searching { 0.8 } else { 0.46 }))
            .rounded(px(9.))
            .gap(px(8.))
            .px(px(10.))
            .child(icon(crate::SEARCH, 16., SECONDARY, false))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .justify_end()
                    .child(
                        row()
                            .min_w_full()
                            .flex_none()
                            .when(searching, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .when(picker.select_all, |d| d.bg(rgb(0x125e30)))
                                        .child(picker.query.clone()),
                                )
                            })
                            .when(!picker.select_all, |d| {
                                d.child(div().flex_none().w(px(1.)).h(px(15.)).bg(rgb(ACCENT)))
                            })
                            .when(!searching, |d| {
                                d.child(div().text_color(rgb(MUTED)).child("Find a playlist"))
                            }),
                    ),
            )
            .when(searching, |d| {
                d.child(
                    button("clear-playlist-search")
                        .size(px(22.))
                        .rounded_full()
                        .tooltip(hint("Clear search"))
                        .child(icon(CLOSE, 13., SECONDARY, false))
                        .on_click(cx.listener(|p, _, _, cx| {
                            if let Some(picker) = &mut p.saves.picker {
                                picker.backspace(true);
                                cx.notify();
                            }
                        })),
                )
            });
        let content = div()
            .px(px(13.))
            .pt(px(if compact { 9. } else { 17. }))
            .pb(px(12.))
            .child(header)
            .child(search)
            .child(list)
            .when(scrollable, |d| {
                let scroll = picker.scroll.0.borrow().base_handle.clone();
                d.child(crate::scroll_edges(scroll, crate::PANEL, true))
            })
            .when(footer, |d| {
                d.child(
                    row()
                        .flex_none()
                        .mt(px(10.))
                        .pt(px(10.))
                        .px(px(5.))
                        .border_t_1()
                        .border_color(rgb(crate::BORDER))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(rgb(SECONDARY))
                        .gap(px(15.))
                        .when(count > 1, |d| d.child("↑ ↓  Navigate"))
                        .when_some(enter, |d, label| d.child(label))
                        .when(count == 0 && searching, |d| d.child("⌘⌫  Clear search"))
                        .child(div().flex_1())
                        .child("Esc  Close"),
                )
            });
        sheet("picker-shade", width, viewport, content, cx.listener(close))
    }
}

#[cfg(test)]
mod tests {
    use super::{Destination, Edit, Library, PickerLayout, Saves, Song, commit};
    use crate::Album;

    #[test]
    fn typing_or_deleting_a_selected_query_resets_the_playlist_cursor() {
        let mut picker = super::Picker {
            query: "road trip".into(),
            selected: 4,
            select_all: true,
            ..Default::default()
        };
        picker.append("work");
        assert_eq!(picker.query, "work");
        assert_eq!(picker.selected, 0);
        picker.backspace(false);
        assert_eq!(picker.query, "wor");
        picker.select_all = true;
        picker.backspace(false);
        assert!(picker.query.is_empty() && !picker.select_all);
        picker.append("new");
        picker.backspace(true);
        assert!(picker.query.is_empty());
    }

    #[test]
    fn confirm_requires_a_visible_playlist_after_scrolling_or_filtering() {
        use gpui::{ItemSize, point, px, size};

        let mut picker = super::Picker::default();
        assert!(!picker.selection_visible(6));
        picker.scroll.0.borrow_mut().last_item_size = Some(ItemSize {
            item: size(px(288.), px(108.)),
            contents: size(px(288.), px(324.)),
        });
        let scroll = picker.scroll.0.borrow().base_handle.clone();
        assert!(picker.selection_visible(6));
        scroll.set_offset(point(px(0.), px(-135.)));
        assert!(!picker.selection_visible(6));
        picker.selected = 3;
        assert!(picker.selection_visible(6));
        picker.selected = 4;
        assert!(!picker.selection_visible(6));
        picker.append("sleep");
        assert!(!picker.selection_visible(1));
        assert!(!picker.selection_visible(0));
    }

    #[test]
    fn taller_pickers_keep_whole_rows_when_the_header_and_shortcuts_appear() {
        let mut previous = 0.;
        for height in 208..=800 {
            let layout = PickerLayout::new(height as f32, 30);
            let rows = layout.list_h / layout.row_h;
            assert_eq!(rows.fract(), 0.);
            assert!(rows >= previous, "lost a row at {height}px");
            previous = rows;
        }
        let narrow = PickerLayout::new(395., 30);
        assert_eq!(narrow.list_h / narrow.row_h, 4.);
        let sparse = PickerLayout::new(800., 1);
        assert_eq!(sparse.list_h / sparse.row_h, 2.);
    }

    #[test]
    fn picker_disables_only_the_saved_or_pending_song_in_each_playlist() {
        let mut saves = Saves::default();
        let list = Album {
            uri: "rock".into(),
            items: vec!["a".into()],
            ..Default::default()
        };
        let other = Album {
            uri: "pop".into(),
            ..Default::default()
        };
        saves.pending.push_back((
            "b".into(),
            Edit::AddToPlaylist(list.uri.clone()),
            Song::default(),
        ));
        assert_eq!(saves.destination("a", &list), Destination::Saved);
        assert_eq!(saves.destination("b", &list), Destination::Pending);
        assert_eq!(saves.destination("b", &other), Destination::Available);
        saves.pending.clear();
        assert_eq!(saves.destination("b", &list), Destination::Available);
    }

    #[test]
    fn confirmed_changes_update_search_likes_and_playlist_only_once() {
        let mut lib = Library::default();
        lib.playlists.push(Album {
            uri: "list".into(),
            revision: vec![2],
            ..Default::default()
        });
        let song = Song {
            name: "Two words".into(),
            album: "release".into(),
            ..Default::default()
        };
        let apply = |lib: &mut Library, e: Edit| {
            commit(lib, "song".to_owned(), &e, song.clone());
        };
        apply(&mut lib, Edit::Like(true));
        assert_eq!(lib.from_likes, 1);
        lib.albums[0].items = vec!["song".into(), "bonus".into()];
        assert!(lib.song_search["song"].contains("two words"));
        assert!(lib.is_liked("song"));
        for _ in 0..2 {
            apply(&mut lib, Edit::AddToPlaylist("list".into()))
        }
        apply(&mut lib, Edit::Like(false));
        assert_eq!(lib.from_likes, 0);
        assert_eq!(lib.albums[0].items, ["song", "bonus"]);
        assert!(lib.likes.is_empty() && !lib.is_liked("song"));
        assert!(lib.playlists[0].revision.is_empty());
        assert_eq!(lib.playlists[0].items, ["song"]);
        assert!(lib.song_search.keys().map(String::as_str).eq(["song"]));
    }
}
