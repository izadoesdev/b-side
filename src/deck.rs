use super::*;

// The cover tint follows the current record, including when playback changes mid-fade.
fn wash(tint: Option<Rgba>, playing: bool) -> impl IntoElement {
    let base = rgb(0x17191d);
    let next = base.blend(Rgba {
        a: if playing { 0.14 } else { 0.05 },
        ..tint.unwrap_or(rgb(0x758fb4))
    });
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let now = Instant::now();
            let fade = window.use_state(cx, |_, _| (next, next, now));
            let (from, to, start) = *fade.read(cx);
            let t = (now.duration_since(start).as_secs_f32() / 0.22).min(1.);
            let color = from.blend(Rgba {
                a: ease_in_out(t),
                ..to
            });
            if next != to {
                fade.update(cx, |state, _| *state = (color, next, now));
            }
            if next != to || (from != to && t < 1.) {
                window.request_animation_frame();
            }
            window.paint_quad(fill(
                bounds,
                linear_gradient(
                    90.,
                    linear_color_stop(color, 0.),
                    linear_color_stop(base, 1.),
                ),
            ));
        },
    )
    .absolute()
    .inset_0()
}

fn compact_gap(width: f32) -> f32 {
    ((width - 340.) / 18. + 3.).min(10.)
}

fn compact_volume(width: f32) -> f32 {
    let transport = 40. + 4. * (28. + compact_gap(width));
    let wing = (width - transport) / 2. - gutter(width);
    (wing - 30. - 8.).clamp(32., 96.)
}

impl Player {
    fn volume_control(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let volume = self.playback.volume;
        let speaker = match volume {
            0 => "M2 9H6L11 5V19L6 15H2ZM16 9L22 15M16 15L22 9",
            1..=49 => "M2 9H6L11 5V19L6 15H2ZM15 9Q18 12 15 15",
            _ => "M2 9H6L11 5V19L6 15H2ZM15 9Q18 12 15 15M18 6Q24 12 18 18",
        };
        row()
            .min_w_0()
            .gap(px(4.))
            .child(
                button("mute")
                    .tooltip(hint(if volume == 0 {
                        "Unmute   ⇧⌘↓"
                    } else {
                        "Mute   ⇧⌘↓"
                    }))
                    .size(px(26.))
                    .rounded_full()
                    .child(icon(speaker, 18., TEXT, false))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|p, _, w, cx| {
                            cx.stop_propagation();
                            p.open_audio(w, cx);
                        }),
                    )
                    .on_click(cx.listener(|p, _, _, cx| p.toggle_mute(cx))),
            )
            .child(div().min_w(px(32.)).w(px(width)).child(self.level.clone()))
    }

    fn transport(&self, width: f32, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = &self.playback;
        let playing = p.playing;
        let play_size = if compact { 40. } else { 36. };
        let side = if compact { 28. } else { 30. };
        let gap = if compact { compact_gap(width) } else { 10. };
        let key = |id: &'static str, title: &'static str| {
            button(id)
                .rounded_full()
                .size(px(side))
                .tooltip(hint(title))
        };
        let mode = |id, title, glyph: &'static str, active: bool| {
            key(id, title)
                .relative()
                .child(icon(
                    glyph,
                    16.,
                    if active { ACCENT } else { SECONDARY },
                    false,
                ))
                .when(active, |d| {
                    d.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .size(px(3.))
                            .rounded_full()
                            .bg(rgb(ACCENT)),
                    )
                })
        };
        let shuffle = mode("shuffle", "Shuffle   ⇧⌘S",
            "M3 6H5C11 6 13 18 19 18H21M18 15L21 18 18 21M3 18H5Q7 18 9 15M15 9Q17 6 19 6H21M18 3L21 6 18 9", p.shuffle)
            .on_click(cx.listener(|p, _, _, cx| p.shuffle(cx)));
        let previous = key("previous", "Previous track   ⌘←")
            .child(icon("M3 5Q3 4 4 4H5Q6 4 6 5V19Q6 20 5 20H4Q3 20 3 19ZM19 4Q21 3 21 5V19Q21 21 19 20L7 13Q5 12 7 11Z", 18., TEXT, true))
            .on_click(cx.listener(|p, _, _, cx| p.send(json!({"command":"skip_prev"}),cx)));
        let play = button_base("toggle")
            .tooltip(hint(if playing {
                "Pause   Space"
            } else {
                "Play   Space"
            }))
            .size(px(play_size))
            .rounded_full()
            .bg(rgb(ACCENT))
            .hover(|d| d.bg(rgb(ACCENT_HOVER)))
            .active(|d| d.bg(rgb(ACCENT_PRESSED)))
            .child(row().with_animation(
                ("transport", u32::from(playing)),
                Animation::new(Duration::from_millis(145)).with_easing(ease_out_quint()),
                move |d, t| {
                    d.opacity(0.7 + 0.3 * t).child(icon(
                        if playing { PAUSE } else { PLAY },
                        play_size * (0.36 + 0.1 * t),
                        BG,
                        true,
                    ))
                },
            ))
            .on_click(cx.listener(|p, _, _, cx| p.toggle(cx)));
        let next = key("next", "Next track   ⌘→")
            .child(icon("M18 5Q18 4 19 4H20Q21 4 21 5V19Q21 20 20 20H19Q18 20 18 19ZM5 4Q3 3 3 5V19Q3 21 5 20L17 13Q19 12 17 11Z", 18., TEXT, true))
            .on_click(cx.listener(|p, _, _, cx| p.send(json!({"command":"skip_next"}),cx)));
        let repeat = mode(
            "repeat",
            if p.repeat_track {
                "Repeat one   ⇧⌘R"
            } else {
                "Repeat   ⇧⌘R"
            },
            if p.repeat_track {
                "M4 10V8Q4 5 7 5H20L17 2M20 14V16Q20 19 17 19H4L7 22M11 10L13 9V15"
            } else {
                "M4 11V9Q4 5 8 5H20M17 2L20 5 17 8M20 13V15Q20 19 16 19H4M7 16L4 19 7 22"
            },
            p.repeat || p.repeat_track,
        )
        .on_click(cx.listener(|p, _, _, cx| p.repeat(cx)));
        row()
            .gap(px(gap))
            .flex_none()
            .child(shuffle)
            .child(previous)
            .child(play)
            .child(next)
            .child(repeat)
    }

    pub(super) fn album_link(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        row()
            .id("current-album")
            .on_mouse_down(MouseButton::Right, self.menu_handler(Target::Playing, cx))
            .when(!self.playback.album.is_empty(), |d| {
                d.cursor_pointer()
                    .tooltip(hint(format!(
                        "{}  ·  {}",
                        self.playback.title, self.playback.artist
                    )))
                    .on_click(cx.listener(|p, _, w, cx| {
                        p.clicked_record = Some(p.playback.uri.clone());
                        if let Some(i) = p.library.as_ref().and_then(|lib| {
                            lib.albums.iter().position(|a| a.uri == p.playback.album)
                        }) {
                            p.reveal_library(w);
                            p.inspect(Tab::Albums, i, cx);
                        } else {
                            p.notice("Album outside your library".into(), cx);
                        }
                    }))
            })
    }

    fn track_info_row(
        &mut self,
        width: f32,
        mini: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let compact = width < WIDE_PLAYER || mini;
        let side = if mini {
            58.
        } else if compact {
            44.
        } else {
            54.
        };
        let show_album =
            !mini && self.lyrics_cover_visible(w) && !self.playback.album_name.is_empty();
        let cover = (!show_album).then(|| self.art(&self.playback.cover.clone(), side, cx));
        let p = &self.playback;
        let title = if self.audio.is_none() && p.title.is_empty() {
            "Player offline"
        } else if p.title.is_empty() {
            "Choose an album"
        } else if show_album {
            &p.album_name
        } else {
            &p.title
        };
        let note = self.note;
        let byline = if let Some(note) = note {
            note.to_owned()
        } else if p.title.is_empty() {
            "Your library".to_owned()
        } else if show_album {
            "Album".to_owned()
        } else {
            p.artist.clone()
        };
        let metadata = self
            .album_link(cx)
            .id("deck-album")
            .min_w_0()
            .flex_1()
            .gap(px(if compact { 9. } else { 12. }))
            .when_some(cover, |d, cover| d.child(cover.shadow_sm()))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(if mini { 17. } else { 15. }))
                            .line_height(px(if mini { 20. } else { 18. }))
                            .child(crate::WrappedTitle(title.to_owned())),
                    )
                    .child(
                        self.artist_link(
                            "deck-artist",
                            (note.is_none() && !show_album && p.uri.starts_with("spotify:track:"))
                                .then(|| p.uri.clone()),
                            byline,
                            cx,
                        )
                        .text_color(rgb(if note.is_some() { 0xffbf91 } else { SECONDARY }))
                        .line_height(px(18.))
                        .text_size(px(13.)),
                    ),
            );
        row()
            .min_w_0()
            .gap(px(5.))
            .h(px(if mini { 58. } else { 54. }))
            .child(metadata)
            .when(compact, |d| {
                d.child(self.song_actions(&p.uri, None, false, true, cx))
            })
    }

    pub(super) fn deck(
        &mut self,
        width: f32,
        mini: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let compact = width < WIDE_PLAYER || mini;
        let stage = self.lyrics.is_some();
        let popover = self.floating_lyrics.is_some();
        let track = self.track_info_row(width, mini, w, cx);
        let words = row().id("deck-utilities").gap(px(2.)).flex_none()
            .child(button("lyrics")
                .size(px(28.))
                .tooltip(hint(if stage { "Close lyrics   ⌘Y" } else if popover { "Hide floating lyrics   ⌘Y" } else { "Floating lyrics   ⌘Y" }))
                .when(popover || stage, |d| d.bg(Hsla::from(rgb(ACCENT)).opacity(0.16)))
                .child(icon(if stage { "M6 6L18 18M18 6L6 18" } else {
                    "M5 3H19Q22 3 22 6V15Q22 18 19 18H11L6 22V18H5Q2 18 2 15V6Q2 3 5 3ZM7 8H17M7 13H14"
                }, 17., if popover || stage { ACCENT } else { TEXT }, false))
                .on_click(cx.listener(|p, _, w, cx| p.toggle_lyrics(w, cx))))
            .when(!mini && !stage, |d| d.child(self.fullscreen_button(false, cx)));
        let transport = self.transport(width, compact, cx);
        let base = div()
            .relative()
            .w_full()
            .flex()
            .when(!stage, |d| d.border_t_1().border_color(rgba(0xffffff26)))
            .on_mouse_down(MouseButton::Right, self.menu_handler(Target::Playing, cx))
            .when(!stage, |d| {
                d.child(wash(
                    self.artwork.swatch(&self.playback.cover),
                    self.playback.playing,
                ))
            })
            .when(
                self.prefs.finish != artwork::Finish::Original && !stage,
                |d| {
                    d.child(
                        img(artwork::deck_dither())
                            .absolute()
                            .left_0()
                            .top_0()
                            .w(px(184.))
                            .h_full()
                            .object_fit(ObjectFit::Fill),
                    )
                },
            );
        if compact {
            let wing = || row().flex_1().min_w_0();
            return base
                .flex_col()
                .justify_center()
                .px(px(gutter(width)))
                .when(mini, |d| d.flex_1())
                .when(!mini, |d| d.flex_none().h(px(deck_height(width))))
                .gap(px(if mini { 8. } else { 5. }))
                .child(track)
                .child(self.timeline.clone())
                .child(
                    row().child(wing().child(words)).child(transport).child(
                        wing()
                            .justify_end()
                            .child(self.volume_control(compact_volume(width), cx)),
                    ),
                );
        }

        let center = (width * 0.38).min(468.).min(width - 490.);
        let volume = (width * 0.18 - 92.).clamp(40., 98.);
        let wing = || row().min_w_0().flex_1();
        base.h(px(deck_height(width)))
            .flex_none()
            .items_center()
            .px(px(gutter(width)))
            .gap(px(14.))
            .child(wing().child(track.flex_1()))
            .child(
                row()
                    .flex_col()
                    .flex_none()
                    .w(px(center))
                    .gap(px(3.))
                    .pt(px(5.))
                    .child(transport)
                    .child(self.timeline.clone()),
            )
            .child(
                wing()
                    .justify_end()
                    .gap(px(if width < 840. { 6. } else { 12. }))
                    .child(self.song_actions(&self.playback.uri, None, false, true, cx))
                    .child(div().w(px(1.)).h(px(16.)).bg(rgba(0xffffff20)))
                    .child(words)
                    .child(self.volume_control(volume, cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{WIDE_PLAYER, compact_gap, compact_volume, gutter};

    #[test]
    fn compact_transport_has_room_for_equal_sides() {
        for width in 340..WIDE_PLAYER as usize {
            let w = width as f32;
            let transport = 4. * (28. + compact_gap(w)) + 40.;
            let side = (w - transport) / 2. - gutter(w);
            assert!(side >= 58. + 8.);
            assert!(side + 0.001 >= compact_volume(w) + 30. + 8.);
        }
    }
}
