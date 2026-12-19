use crate::{ACCENT, PANEL, PAUSE, PLAY, Player, SECONDARY, TEXT, Tab, icon, row, saves, spotify};
use gpui::{prelude::*, *};

pub(super) const ADD_TO_QUEUE: &str = "M4 5H17M4 10H14M4 15H10M17 13V21M13 17H21";
const OPEN: &str = "M14 4H20V10M20 4L10 14M10 5H6Q4 5 4 7V18Q4 20 6 20H17Q19 20 19 18V14";
const LINK: &str = "M10 14L14 10M8 11L6 13A4 4 0 0 0 12 19L14 17M10 7L12 5A4 4 0 0 1 18 11L16 13";

#[derive(Clone, Copy)]
pub(super) enum Target {
    Record(Tab, usize),
    Detail,
    Song(usize),
    Playing,
}

enum Choice {
    Play,
    Queue,
    Like,
    Playlist,
    Open(Tab, String),
    Copy,
}

pub(super) struct Menu {
    position: Point<Pixels>,
    uri: String,
    items: Vec<Choice>,
    selected: Option<usize>,
}

impl Player {
    fn menu_for(&self, target: Target, position: Point<Pixels>) -> Option<Menu> {
        // Resolve indices once. Queue and library updates can reorder the rows under an open menu.
        let (uri, album, playable): (&str, _, _) = match target {
            Target::Record(tab, i) => {
                let record = self.records_for(tab).get(i)?;
                (&record.uri, None, record.can_play())
            }
            Target::Detail => {
                let record = &self.detail.as_ref()?.record;
                (&record.uri, None, record.can_play())
            }
            Target::Song(i) if self.tab == Tab::Queue => {
                let track = self.queue.get(i)?;
                (&track.uri, Some(&track.album), true)
            }
            Target::Song(i) => {
                let uri = self.track_uri(i)?;
                let song = self.song(uri).filter(|s| !s.name.is_empty());
                (uri, song.map(|s| &s.album), song.is_some())
            }
            Target::Playing => (&self.playback.uri, Some(&self.playback.album), true),
        };
        let uri = spotify::uri(uri)?;
        let mut items = Vec::with_capacity(6);
        if playable {
            items.push(Choice::Play);
            if uri.starts_with("spotify:track:") {
                items.push(Choice::Queue);
                if self.library.is_some() {
                    if self.saves.liking(&uri).is_none() {
                        items.push(Choice::Like);
                    }
                    items.push(Choice::Playlist);
                }
            }
        }
        if let Target::Record(tab, _) = target {
            items.push(Choice::Open(tab, uri.clone()));
        } else if let Some(album) = album
            && self
                .records_for(Tab::Albums)
                .iter()
                .any(|a| a.uri == *album)
        {
            items.push(Choice::Open(Tab::Albums, album.clone()));
        }
        items.push(Choice::Copy);
        Some(Menu {
            position,
            uri,
            items,
            selected: None,
        })
    }

    pub(super) fn menu_handler(
        &self,
        target: Target,
        cx: &Context<Self>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |p, e: &MouseDownEvent, _, cx| {
            p.open_menu(target, e.position, cx);
        })
    }

    pub(super) fn open_menu(
        &mut self,
        target: Target,
        point: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.menu = self.menu_for(target, point);
        cx.stop_propagation();
        self.notify_library(cx);
    }

    pub(super) fn add_to_queue(&mut self, uri: &str, cx: &mut Context<Self>) {
        self.send(serde_json::json!({"command":"add_to_queue","uri":uri}), cx);
        self.request_queue();
    }

    fn choose_menu_item(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        self.notify_library(cx);
        let Some(choice) = menu.items.get(i) else {
            return;
        };
        match choice {
            Choice::Play => self.play_or_toggle(&menu.uri, cx),
            Choice::Queue => self.add_to_queue(&menu.uri, cx),
            Choice::Like => self.like(menu.uri, cx),
            Choice::Playlist => self.pick_playlist(menu.uri, w, cx),
            Choice::Open(tab, uri) => {
                if let Some(index) = self.records_for(*tab).iter().position(|a| &a.uri == uri) {
                    self.reveal_library(w);
                    self.inspect(*tab, index, cx);
                } else {
                    self.notice("No longer in your library".into(), cx);
                }
            }
            Choice::Copy => {
                cx.write_to_clipboard(ClipboardItem::new_string(share_link(&menu.uri)));
                self.show_notice("Link copied".into(), true, cx);
            }
        }
    }

    pub(super) fn menu_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = &mut self.menu else {
            return false;
        };
        let n = menu.items.len();
        match key.key.as_str() {
            "escape" => {
                self.menu = None;
                self.notify_library(cx);
                return true;
            }
            "down" | "up" | "tab" => {
                let reverse = key.key == "up" || (key.key == "tab" && key.modifiers.shift);
                menu.selected = Some(crate::tab_step(menu.selected, n, reverse));
            }
            "enter" | "space" => {
                let index = menu.selected.unwrap_or(0);
                self.choose_menu_item(index, w, cx);
            }
            _ => return true,
        }
        cx.notify();
        true
    }

    pub(super) fn context_menu(
        &self,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let menu = self.menu.as_ref()?;
        let mut panel = div()
            .occlude()
            .w(px(198.))
            .p(px(4.))
            .rounded(px(11.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgba(0xffffff22))
            .shadow_lg()
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .on_mouse_down_out(cx.listener(|p, e: &MouseDownEvent, _, cx| {
                p.menu = None;
                if e.button != MouseButton::Right {
                    cx.stop_propagation();
                }
                p.notify_library(cx);
            }));
        let liked = self.is_liked(&menu.uri);
        let playing = self.active(&menu.uri);
        for (i, item) in menu.items.iter().enumerate() {
            let (label, path) = match item {
                Choice::Play if playing => ("Pause", PAUSE),
                Choice::Play => ("Play", PLAY),
                Choice::Queue => ("Add to queue", ADD_TO_QUEUE),
                Choice::Like if liked => ("Unlike song", saves::HEART),
                Choice::Like => ("Like song", saves::HEART),
                Choice::Playlist => ("Add to playlist…", saves::PLUS),
                Choice::Open(Tab::Playlists, _) => ("Open playlist", OPEN),
                Choice::Open(_, _) => ("Open album", OPEN),
                Choice::Copy => ("Copy Spotify link", LINK),
            };
            let heart = liked && matches!(item, Choice::Like);
            if i > 0 && matches!(item, Choice::Like | Choice::Copy) {
                panel = panel.child(div().h(px(1.)).my(px(2.)).mx(px(7.)).bg(rgba(0xffffff18)));
            }
            panel = panel.child(
                row()
                    .id(("menu-item", i))
                    .h(px(if w.viewport_size().height < px(250.) {
                        25.
                    } else {
                        30.
                    }))
                    .px(px(9.))
                    .gap(px(10.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .when(menu.selected == Some(i), |d| d.bg(rgba(0xffffff18)))
                    .active(|d| d.bg(rgba(0xffffff25)))
                    .child(icon(
                        path,
                        15.,
                        if heart { ACCENT } else { SECONDARY },
                        heart || matches!(item, Choice::Play),
                    ))
                    .child(label)
                    .on_hover(cx.listener(move |p, over: &bool, _, cx| {
                        if let Some(menu) = &mut p.menu
                            && (*over || menu.selected == Some(i))
                        {
                            menu.selected = over.then_some(i);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |p, _, w, cx| {
                        cx.stop_propagation();
                        p.choose_menu_item(i, w, cx)
                    })),
            );
        }
        Some(
            anchored()
                .position(menu.position)
                .snap_to_window_with_margin(px(6.))
                .child(panel),
        )
    }
}

fn share_link(uri: &str) -> String {
    let path = uri.trim_start_matches("spotify:").replace(':', "/");
    format!("https://open.spotify.com/{path}")
}

#[cfg(test)]
mod tests {
    use super::{share_link, spotify};

    #[test]
    fn copied_links_play_the_same_item_when_pasted() {
        for kind in ["album", "playlist", "track", "episode"] {
            let uri = format!("spotify:{kind}:60a0Rd6pjrkxjPbaKzXjfq");
            assert_eq!(spotify::uri(&share_link(&uri)), Some(uri));
        }
    }
}
