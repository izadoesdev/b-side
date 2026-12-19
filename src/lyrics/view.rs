use super::{Cache, ErrorKind, Line, Sheet};
use crate::{ACCENT, Player, SECONDARY, Slider, TEXT, button, hint, icon, row, single_line};
use gpui::{prelude::*, *};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

const TOOLS: f32 = 44.;
const PANEL_EDGE: f32 = 14.;
const PANEL_GAP: f32 = 8.;
const SYNC_ICON: &str = "M3 10V14M7.5 6V18M12 3V21M16.5 8V16M21 10V14";
fn panel_size(window: Size<Pixels>) -> Size<Pixels> {
    let deck = crate::deck_height(f32::from(window.width));
    size(
        (window.width - px(2. * PANEL_EDGE)).min(px(376.)),
        (window.height - px(crate::HEADER + deck + 2. * PANEL_GAP)).min(px(340.)),
    )
}

struct Layout {
    margin: f32,
    column: f32,
    sleeve: f32,
    height: f32,
    inset: f32,
    font: f32,
    width: f32,
}

impl Layout {
    fn new(w: &Window, zoom: i8) -> Self {
        let size = w.viewport_size();
        let width = f32::from(size.width);
        let height = f32::from(size.height) - crate::HEADER - crate::deck_height(width);
        Self::fit(width, height, w.is_fullscreen(), zoom)
    }

    fn floating(window: Size<Pixels>) -> Self {
        let panel = panel_size(window);
        let inset = 22.;
        let height = f32::from(panel.height) - 2.;
        Self {
            margin: 0.,
            column: 0.,
            sleeve: 0.,
            inset,
            width: f32::from(panel.width) - 2. - inset - 16.,
            height,
            font: (height / 15.).round().clamp(16., 20.),
        }
    }

    fn fit(width: f32, height: f32, full: bool, zoom: i8) -> Self {
        let stage = width.min((height * 2.55).clamp(780., 2080.));
        let cover = stage >= 720. && height >= 336.;
        let gutter = if cover {
            stage * 0.053
        } else {
            (stage * 0.045).max(14.)
        };
        let margin = ((width - stage) * 0.5 + gutter).round();
        let column = if cover { (stage * 0.393).round() } else { 0. };
        let sleeve = (column * 0.775).min(height * 0.62).floor();
        let inset = (stage * 0.034).clamp(22., 54.).round();
        let width = (width - 2. * margin - column - inset).max(1.);
        let base = (width * if full { 0.087 } else { 0.081 })
            .clamp(24., 76.)
            .min((height / 7.8).max(21.));
        let font = (base * (1. + 0.12 * f32::from(zoom)))
            .round()
            .clamp(16., 92.);
        Self {
            margin,
            column,
            sleeve,
            height,
            inset,
            font,
            width,
        }
    }
}

impl Lyrics {
    fn timing(&self, cx: &Context<Self>) -> Div {
        let shift = self.offset;
        let control = |id: &'static str, label: String, tip: &'static str, step: i32| {
            button(id)
                .w(px(if step == 0 { 50. } else { 26. }))
                .font(crate::number_font())
                .text_size(px(if step == 0 { 13. } else { 18. }))
                .tooltip(hint(tip))
                .text_color(rgb(if step == 0 && shift != 0 {
                    ACCENT
                } else {
                    TEXT
                }))
                .child(label)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.offset = if step == 0 {
                        0
                    } else {
                        (v.offset + step).clamp(-5000, 5000)
                    };
                    v.manual = false;
                    cx.notify();
                }))
        };
        let label = if shift == 0 {
            "0.0 s".to_string()
        } else {
            format!("{:+.1} s", shift as f32 / 1000.)
        };
        row()
            .flex_none()
            .rounded(px(8.))
            .bg(rgba(0xffffff10))
            .child(control(
                "later",
                "−".into(),
                "Show lyrics 0.1 s later",
                -100,
            ))
            .child(control("reset", label, "Reset lyrics timing", 0))
            .child(control(
                "earlier",
                "+".into(),
                "Show lyrics 0.1 s earlier",
                100,
            ))
    }

    fn tools(&self, sheet: &Sheet, layout: &Layout, cx: &Context<Self>) -> Div {
        let timed = sheet.sync > 0;
        let provider = sheet
            .provider
            .as_ref()
            .map(|s| s.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Spotify");
        let zoom = |id: &'static str, label: &'static str, step: i8| {
            let next = (self.zoom + step).clamp(-2, 3);
            button(id)
                .tooltip(hint(label))
                .text_size(px(if step < 0 { 12. } else { 18. }))
                .font_weight(FontWeight::SEMIBOLD)
                .child("A")
                .when(next == self.zoom, |d| d.opacity(0.35).cursor_default())
                .when(next != self.zoom, |d| {
                    d.on_click(cx.listener(move |v, _, _, cx| {
                        v.zoom = next;
                        cx.notify();
                    }))
                })
        };
        row()
            .h(px(TOOLS))
            .w_full()
            .flex_none()
            .gap(px(if layout.width < 360. { 6. } else { 12. }))
            .text_size(px(12.))
            .text_color(rgb(SECONDARY))
            .when(timed, |d| {
                let (label, tip) = if self.manual {
                    ("Follow song", "Return to the current line")
                } else {
                    (
                        if sheet.sync == 2 {
                            "Word sync"
                        } else {
                            "Line sync"
                        },
                        "Read at your own pace",
                    )
                };
                d.child(
                    row()
                        .id(("follow", self.manual as usize))
                        .h(px(30.))
                        .px(px(7.))
                        .gap(px(6.))
                        .flex_none()
                        .rounded(px(7.))
                        .cursor_pointer()
                        .tooltip(hint(tip))
                        .text_color(rgb(if self.manual { ACCENT } else { TEXT }))
                        .hover(|d| d.bg(rgba(0xffffff15)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(icon(
                            if self.manual {
                                "M4 11H20M4 6H14M4 16H14M17 14L21 11L17 8"
                            } else {
                                SYNC_ICON
                            },
                            16.,
                            ACCENT,
                            false,
                        ))
                        .child(label)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.manual = !v.manual;
                            v.scroll = Motion::new(v.scroll.sample());
                            cx.notify();
                        })),
                )
            })
            .child(
                single_line()
                    .flex_1()
                    .when(!timed || layout.width >= 365., |d| {
                        d.child(provider.to_owned())
                    }),
            )
            .child(
                row()
                    .flex_none()
                    .child(zoom("smaller", "Smaller lyrics", -1))
                    .child(zoom("larger", "Larger lyrics", 1)),
            )
            .when(timed, |d| d.child(self.timing(cx)))
    }
}

// A static, grooved record slips out from behind the jacket. No animation timer.
fn vinyl(side: f32) -> impl IntoElement {
    let diameter = px((side * 0.985).round());
    canvas(
        |_, _, _| (),
        |bounds, _, w, _| {
            let radius = bounds.size.width / 2.;
            let vinyl = linear_gradient(
                164.,
                linear_color_stop(rgb(0x55565b), 0.23),
                linear_color_stop(rgb(0x080809), 0.55),
            );
            w.paint_quad(
                fill(bounds, vinyl)
                    .corner_radii(radius)
                    .border_widths(px(1.))
                    .border_color(rgba(0xffffff43)),
            );
            for i in 0..24 {
                let inset = radius * (0.021 + i as f32 * 0.017);
                w.paint_quad(
                    outline(
                        bounds.inset(inset),
                        rgba(if i % 5 == 0 { 0xffffff25 } else { 0xffffff10 }),
                        BorderStyle::Solid,
                    )
                    .corner_radii(radius - inset)
                    .border_widths(px(0.75)),
                );
            }
        },
    )
    .absolute()
    .size(diameter)
    .right_0()
    .top((px(side) - diameter) / 2.)
}

impl Player {
    pub(crate) fn floating_lyrics_panel(
        &self,
        view: Entity<Lyrics>,
        w: &Window,
        cx: &mut Context<Player>,
    ) -> impl IntoElement + use<> {
        let window = w.viewport_size();
        let panel = panel_size(window);
        div()
            .id("lyrics-panel")
            .absolute()
            .right(px(PANEL_EDGE))
            .bottom(px(crate::deck_height(f32::from(window.width)) + PANEL_GAP))
            .w(panel.width)
            .h(panel.height)
            .occlude()
            .overflow_hidden()
            .rounded(px(15.))
            .bg(rgb(crate::PANEL))
            .shadow_lg()
            .border_1()
            .border_color(rgba(0xffffff24))
            .child(AnyView::from(view).cached(StyleRefinement::default().size_full()))
            .child(
                row()
                    .absolute()
                    .right(px(8.))
                    .top(px((TOOLS - 30.) / 2.))
                    .child(
                        button("lyrics-stage")
                            .tooltip(hint("Expand lyrics in this window"))
                            .child(icon(
                                "M5 4H19Q21 4 21 6V18Q21 20 19 20H5Q3 20 3 18V6Q3 4 5 4ZM3 9H21",
                                17.,
                                SECONDARY,
                                false,
                            ))
                            .on_click(cx.listener(|p, _, w, cx| p.open_lyrics_stage(w, cx))),
                    )
                    .child(self.fullscreen_button(false, cx))
                    .child(
                        button("close-lyrics-panel")
                            .tooltip(hint("Close lyrics   Esc"))
                            .child(icon(crate::saves::CLOSE, 15., SECONDARY, false))
                            .on_click(cx.listener(|p, _, w, cx| p.toggle_lyrics(w, cx))),
                    ),
            )
    }

    pub(crate) fn lyrics_cover_visible(&self, w: &Window) -> bool {
        self.lyrics.is_some() && Layout::new(w, 0).column > 0.
    }

    pub(crate) fn lyrics_stage(
        &mut self,
        view: Entity<Lyrics>,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let layout = Layout::new(w, 0);
        row()
            .flex_1()
            .min_h_0()
            .px(px(layout.margin))
            .overflow_hidden()
            .when(layout.column > 0., |d| {
                let side = layout.sleeve;
                let title = (side * 0.096).clamp(19., 42.).round();
                let artist = (title * 0.67).clamp(14., 23.).round();
                let sleeve_width = px((side * 1.205).round());
                let cover = self
                    .art(&self.playback.cover.clone(), side, cx)
                    .rounded(px((side * 0.027).clamp(6., 14.)))
                    .shadow_xl();
                d.child(
                    div()
                        .w(px(layout.column))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .child(
                            self.album_link(cx)
                                .block()
                                .w(sleeve_width)
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .h(px(side))
                                        .flex_none()
                                        .child(vinyl(side))
                                        .child(cover),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .mt(px((side * 0.068).clamp(14., 30.)))
                                        .text_size(px(title))
                                        .line_height(px((title * 1.17).round()))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(TEXT))
                                        .child(crate::WrappedTitle(self.playback.title.clone())),
                                )
                                .child(
                                    single_line()
                                        .w_full()
                                        .mt(px(4.))
                                        .text_size(px(artist))
                                        .line_height(px((artist * 1.3).round()))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgba(0xffffffd4))
                                        .child(self.playback.artist.clone()),
                                ),
                        ),
                )
            })
            .child(
                AnyView::from(view).cached(StyleRefinement::default().flex_1().min_w_0().h_full()),
            )
    }
}

struct Row {
    text: Rc<WrappedLine>,
    words: Option<Words>,
    top: f32,
    height: f32,
}

impl Row {
    fn follow(&self, line: &Line, ms: u32, viewport: f32, h: f32) -> (f32, Option<u32>) {
        let center = viewport * 0.42;
        if self.height <= viewport {
            let padding = ((viewport - self.height) * 0.5).min(6.);
            return (self.top + (self.height * 0.5 - center).min(-padding), None);
        }
        // A cue can span several screens at large zoom. Follow the sung word,
        // or advance one wrapped line at a time for line-synced lyrics.
        let (y, wake) = if let Some(words) = &self.words {
            let n = line.spans.partition_point(|s| s.start <= ms);
            (f32::from(words.edges[n.saturating_sub(1)].y), None)
        } else {
            let count = (self.height / h).round() as u64;
            let duration = u64::from(line.end.saturating_sub(line.start).max(1));
            let i = (u64::from(ms.saturating_sub(line.start)) * count / duration).min(count - 1);
            let next = (i + 1 < count).then(|| {
                line.start
                    .saturating_add(((i + 1) * duration).div_ceil(count) as u32)
            });
            (i as f32 * h, next)
        };
        let scroll = (y + h * 0.5 - center).clamp(-6., self.height - viewport + 6.);
        (self.top + scroll, wake)
    }
}

struct Words {
    edges: Vec<Point<Pixels>>,
}

struct Motion {
    from: f32,
    to: f32,
    since: Instant,
}
impl Motion {
    fn new(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            since: Instant::now(),
        }
    }
    fn sample(&self) -> f32 {
        let t = (self.since.elapsed().as_secs_f32() / 0.46).min(1.);
        // Start and settle at rest, with most of the travel early in the cue.
        self.to + (self.from - self.to) * (1. + 4. * t) * (1. - t).powi(4)
    }
}

pub struct Lyrics {
    player: WeakEntity<Player>,
    clock: Entity<Slider>,
    offset: i32,
    zoom: i8,
    floating: bool,
    cache: Entity<Cache>,
    uri: String,
    wake: Option<Task<()>>,
    rows: Vec<Row>,
    measured: (f32, f32),
    scroll: Motion,
    manual: bool,
    last_tick: (Instant, u32, bool),
}

impl Lyrics {
    pub(crate) fn expand(&mut self, cx: &mut Context<Self>) {
        self.floating = false;
        cx.notify();
    }

    pub fn floating(
        parent: WeakEntity<Player>,
        player: &Player,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            floating: true,
            ..Self::new(parent, player, w, cx)
        }
    }

    pub fn new(
        player: WeakEntity<Player>,
        p: &Player,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        p.lyric_cache
            .update(cx, |cache, cx| cache.refresh(p, true, cx));
        cx.observe(&p.lyric_cache, |v, cache, cx| {
            let uri = cache.read(cx).uri();
            if v.uri != uri {
                v.uri = uri.to_owned();
                v.manual = false;
                v.offset = 0;
            }
            v.rows.clear();
            v.wake = None;
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(w, |v, _, cx| {
            v.wake = None;
            cx.notify()
        })
        .detach();
        cx.observe(&p.timeline, |v, clock, cx| {
            // The slider paints on its own cadence. Only reschedule on seek, pause or resume.
            let clock = clock.read(cx);
            let (at, pos, running) = v.last_tick;
            let expected = pos.saturating_add(if running {
                at.elapsed().as_millis() as u32
            } else {
                0
            });
            let drift = expected.abs_diff(clock.value());
            if clock.running() != running || drift > if running { 30 } else { 0 } {
                if drift > 1000 {
                    v.manual = false;
                }
                v.wake = None;
                cx.notify();
            }
        })
        .detach();
        Self {
            player,
            clock: p.timeline.clone(),
            offset: 0,
            zoom: 0,
            floating: false,
            cache: p.lyric_cache.clone(),
            uri: p.lyric_cache.read(cx).uri().to_owned(),
            wake: None,
            rows: Vec::new(),
            measured: (0., 0.),
            scroll: Motion::new(0.),
            manual: false,
            last_tick: (Instant::now(), 0, false),
        }
    }

    fn measure(&mut self, sheet: &Sheet, layout: &Layout, w: &Window) {
        let mut top = 0.;
        let mut run = w.text_style().to_run(0);
        run.font = crate::ui_font();
        run.font.weight = FontWeight::BOLD;
        let h = px(line_height(layout.font));
        self.rows.clear();
        for line in &sheet.lines {
            let value = SharedString::from(line.text.replace(['\r', '\n'], " "));
            run.len = value.len();
            run.color = rgb(TEXT).into();
            let text = w
                .text_system()
                .shape_text(
                    value,
                    px(layout.font),
                    std::slice::from_ref(&run),
                    Some(px(layout.width)),
                    None,
                )
                .ok()
                .and_then(|mut lines| lines.pop())
                .unwrap_or_default();
            let height = f32::from(text.size(h).height);
            // Cache the byte-to-screen positions once. Playback only interpolates the mask.
            let words = if line.spans.is_empty() {
                None
            } else {
                line.spans
                    .iter()
                    .map(|s| text.position_for_index(s.chars as usize, h))
                    .collect::<Option<Vec<_>>>()
                    .map(|edges| Words { edges })
            };
            self.rows.push(Row {
                text: Rc::new(text),
                words,
                top,
                height,
            });
            top += height + (layout.font * if self.floating { 0.51 } else { 0.72 }).round();
        }
        self.measured = (layout.width, layout.font);
    }

    fn seek(&mut self, ms: u32, cx: &mut Context<Self>) {
        self.manual = false;
        let _ = self.player.update(cx, |p, cx| {
            if p.playback.duration >= ms && self.uri == p.playback.uri {
                p.send(serde_json::json!({"command":"seek","position_ms":ms}), cx);
                p.timeline.update(cx, |s, cx| {
                    s.sync(ms, p.playback.duration, p.playback.playing, cx)
                });
            }
        });
        cx.notify();
    }

    fn message(&self, text: &'static str, retry: bool, cx: &mut Context<Self>) -> Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap(px(16.))
            .text_size(px(16.))
            .text_color(rgb(SECONDARY))
            .child(text)
            .when(retry, |d| {
                d.child(
                    row()
                        .id("retry-lyrics")
                        .cursor_pointer()
                        .gap(px(6.))
                        .text_color(rgb(ACCENT))
                        .child(icon(crate::REFRESH, 16., ACCENT, false))
                        .child("Try again")
                        .on_click(cx.listener(|v, _, _, cx| {
                            let _ = v.player.update(cx, |p, cx| {
                                p.lyric_cache.update(cx, |cache, cx| cache.retry(p, cx));
                            });
                        })),
                )
            })
    }
}

fn line_height(font: f32) -> f32 {
    (font * 1.19).round()
}

impl Words {
    fn edge(&self, line: &Line, index: usize, ms: u32) -> Point<Pixels> {
        let span = &line.spans[index];
        let fraction = (ms.saturating_sub(span.start) as f32
            / span.end.saturating_sub(span.start).max(1) as f32)
            .min(1.);
        let end = self.edges[index];
        let start = index
            .checked_sub(1)
            .map(|i| self.edges[i])
            .filter(|p| p.y == end.y)
            .map_or(px(0.), |p| p.x);
        point(
            start + (end.x - start) * (0.7 * fraction + 0.3 * smooth(fraction)),
            end.y,
        )
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// Finish the fade in the line's leading, before the edge cuts through the glyphs.
fn line_fade(y: f32, height: f32, viewport: f32) -> f32 {
    let margin = y.min(viewport - y - height);
    smooth((margin / height + 0.08) / 0.5)
}

fn verse(
    row: &Row,
    h: Pixels,
    y: f32,
    viewport: f32,
    fade_edges: bool,
    edge: Option<Point<Pixels>>,
) -> Div {
    let line = f32::from(h);
    let layer = div().absolute().inset_0();
    if !fade_edges || y >= line && y + row.height <= viewport - line {
        return layer.child(painted(row.text.clone(), h, edge));
    }
    if row.height <= line {
        return layer.opacity(line_fade(y, line, viewport)).child(painted(
            row.text.clone(),
            h,
            edge,
        ));
    }
    let first = (-y / line).floor().max(0.) as usize;
    let last = ((viewport - y) / line).ceil() as usize;
    layer.children(
        (first..last.min(row.text.wrap_boundaries().len() + 1)).filter_map(|i| {
            let offset = h * i as f32;
            let alpha = line_fade(y + f32::from(offset), line, viewport);
            if alpha == 0. {
                return None;
            }
            Some(
                div()
                    .absolute()
                    .w_full()
                    .top(offset)
                    .h(h)
                    .overflow_hidden()
                    .opacity(alpha)
                    .child(
                        div()
                            .absolute()
                            .w_full()
                            .top(-offset)
                            .h(px(row.height))
                            .child(painted(row.text.clone(), h, edge)),
                    ),
            )
        }),
    )
}

fn painted(text: Rc<WrappedLine>, h: Pixels, edge: Option<Point<Pixels>>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, w, cx| {
            let mut draw = |w: &mut Window| {
                let _ = text.paint(bounds.origin, h, TextAlign::Left, None, w, cx);
            };
            if let Some(edge) = edge {
                // Only the active line gets a second, clipped pass over the same shaped glyphs.
                for rect in [
                    Bounds::new(bounds.origin, size(bounds.size.width, edge.y)),
                    Bounds::new(bounds.origin + point(px(0.), edge.y), size(edge.x, h)),
                ] {
                    if rect.size.width > px(0.) && rect.size.height > px(0.) {
                        w.with_content_mask(Some(ContentMask { bounds: rect }), &mut draw);
                    }
                }
            } else {
                draw(w)
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

impl Lyrics {
    fn content(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let clock = self.clock.read(cx);
        let (ms, running) = (clock.value(), clock.running());
        self.last_tick = (Instant::now(), ms, running);
        self.wake = None;
        let Some(current) = self.cache.read(cx).slots.first() else {
            return self.message("Play a song to see lyrics", false, cx);
        };
        let sheet = match current.result.as_ref() {
            None => return self.message("Loading lyrics…", false, cx),
            Some(Err(ErrorKind::NotFound)) => {
                return self.message("No lyrics for this track", true, cx);
            }
            Some(Err(_)) => return self.message("Couldn’t load lyrics", true, cx),
            Some(Ok(s)) if s.lines.is_empty() => return self.message("Instrumental", false, cx),
            Some(Ok(s)) => s.clone(),
        };
        let clock_ms = ms;
        let ms = clock_ms.saturating_add_signed(self.offset);
        let layout = if self.floating {
            Layout::floating(w.viewport_size())
        } else {
            Layout::new(w, self.zoom)
        };
        let timed = sheet.sync > 0;
        let viewport = (layout.height - TOOLS).max(1.);
        let changed = self.rows.is_empty() || self.measured != (layout.width, layout.font);
        if changed {
            // Keep the same verse in view while resizing a manually scrolled page.
            let position = self.scroll.sample();
            let anchor = self.rows.partition_point(|r| r.top + r.height <= position);
            let within = self
                .rows
                .get(anchor)
                .map(|r| (position - r.top) / r.height.max(1.));
            let initial = self.rows.is_empty();
            self.measure(&sheet, &layout, w);
            if let Some(fraction) = within {
                let row = &self.rows[anchor];
                self.scroll = Motion::new(row.top + fraction * row.height);
            } else if initial {
                self.scroll = Motion::new(-20.);
            }
        }
        let active = clock_ms
            .checked_add_signed(self.offset)
            .and_then(|time| sheet.active(time));
        let at = active.unwrap_or(0);
        let selected = &self.rows[at];
        let center = viewport * 0.42;
        let follow = timed && !self.manual;
        let height = px(line_height(layout.font));
        let (target, next_wrap) = if follow {
            selected.follow(&sheet.lines[at], ms, viewport, f32::from(height))
        } else {
            (-20., None)
        };
        let last = self.rows.last().unwrap();
        let min = if timed {
            (-center + self.rows[0].height * 0.5).min(-20.)
        } else {
            -20.
        };
        let mut max = (last.top + last.height - viewport + 20.).max(min);
        if timed {
            max = max.max(last.top + last.height * 0.5 - center);
        }
        let live = timed && running && w.is_window_active();
        let animate = follow && live;
        if !follow {
            self.scroll = Motion::new(self.scroll.sample().clamp(min, max));
        } else if changed || !animate {
            self.scroll = Motion::new(target);
        } else if target != self.scroll.to {
            let from = self.scroll.sample();
            self.scroll = if (from - target).abs() > viewport {
                Motion::new(target)
            } else {
                Motion {
                    from,
                    to: target,
                    since: Instant::now(),
                }
            };
        }
        let offset = self.scroll.sample();
        // Let neighboring lines open out slightly in transit, without changing their layout.
        let travel = self.scroll.to - self.scroll.from;
        let spread = if travel.abs() > 1. {
            let t = (offset - self.scroll.from) / travel;
            t * (1. - t) * layout.font * 0.62
        } else {
            0.
        };
        let mut wake_at = sheet
            .lines
            .get(active.map_or(0, |i| i + 1))
            .map(|l| l.start)
            .into_iter()
            .chain(next_wrap)
            .min();
        let mut animating = (offset - self.scroll.to).abs() > 0.25;
        let mut body = div()
            .relative()
            .w_full()
            .h(px(viewport))
            .overflow_hidden()
            .id("verse")
            .on_scroll_wheel(cx.listener(move |v, e: &ScrollWheelEvent, _, cx| {
                let delta = f32::from(e.delta.pixel_delta(px(34.)).y);
                if delta != 0. {
                    v.manual = timed;
                    v.scroll = Motion::new((v.scroll.sample() - delta).clamp(min, max));
                    cx.notify();
                }
            }));
        if follow && active.is_none() && !self.floating {
            let first = sheet.lines[0].start;
            let left = first.saturating_sub(ms);
            let top = -offset - 48.;
            if top >= 0. && left > 0 {
                let seek = first.saturating_add_signed(-self.offset);
                let next = ms + (left - 1) % 1000 + 1;
                wake_at = Some(next);
                body = body.child(
                    row()
                        .absolute()
                        .id("intro")
                        .left(px(layout.inset))
                        .top(px(top))
                        .gap(px(8.))
                        .h(px(32.))
                        .cursor_pointer()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ACCENT))
                        .hover(|d| d.text_color(rgb(TEXT)))
                        .tooltip(hint("Jump to the first lyric"))
                        .child(icon("M5 5L15 12L5 19ZM18 5V19", 16., ACCENT, false))
                        .child(format!(
                            "Skip intro · {}",
                            crate::clock(left.div_ceil(1000).saturating_mul(1000))
                        ))
                        .on_click(cx.listener(move |v, _, _, cx| v.seek(seek, cx))),
                );
            }
        }
        let start = self.rows.partition_point(|r| r.top + r.height < offset);
        for (index, r) in self.rows.iter().enumerate().skip(start) {
            let midpoint = if r.height > viewport {
                (center + offset - r.top).clamp(0., r.height)
            } else {
                r.height * 0.5
            };
            let distance = r.top - offset + midpoint - center;
            let y = r.top - offset + spread * (distance / (layout.font * 2.)).clamp(-1., 1.);
            if y > viewport {
                break;
            }
            let line = &sheet.lines[index];
            let playing = Some(index) == active;
            let words = r.words.as_ref().filter(|_| playing && follow);
            let progress = words.and_then(|words| {
                let n = line.spans.partition_point(|span| span.start <= ms);
                if animate {
                    if n > 0 && ms < line.spans[n - 1].end {
                        animating = true;
                    } else if let Some(next) = line.spans.get(n) {
                        wake_at = Some(wake_at.map_or(next.start, |at| at.min(next.start)));
                    }
                }
                let i = n.checked_sub(1)?;
                Some(words.edge(line, i, ms))
            });
            let fade = line_fade(
                y + midpoint - f32::from(height) / 2.,
                f32::from(height),
                viewport,
            );
            let focus = if follow {
                1. - smooth(distance.abs() / (r.height * 0.5 + layout.font * 1.18))
            } else {
                0.
            };
            let alpha = if !follow {
                0.91
            } else {
                // Keep the upcoming phrase readable while completed lines recede.
                let near = 1. - smooth(distance.abs() / (viewport * 0.56));
                let resting = 0.16 + near * if distance < 0. { 0.19 } else { 0.47 };
                let peak = if words.is_some() || active.is_none() {
                    0.52
                } else {
                    1.
                };
                resting + (peak - resting) * focus
            };
            let inset = layout.inset - focus * (layout.font * 0.24).min(layout.inset * 0.35);
            let seek = line.start.saturating_add_signed(-self.offset);
            let fade_edges =
                !(self.floating || playing && follow && y >= 0. && y + r.height <= viewport);
            let base = div()
                .size_full()
                .opacity(alpha)
                .when(timed && !playing, |d| {
                    d.group_hover("cue", |d| d.opacity(1.))
                })
                .child(verse(r, height, y, viewport, fade_edges, None));
            let item = div()
                .id(("lyric", index))
                .absolute()
                .left(px(inset.round()))
                .top(px(y.round()))
                .w(px(layout.width))
                .h(px(r.height))
                .group("cue")
                .when(timed, |d| {
                    d.cursor_pointer()
                        .tooltip(move |w, cx| {
                            hint(format!("Jump to {}", crate::clock(seek)))(w, cx)
                        })
                        .on_click(cx.listener(move |v, _, _, cx| v.seek(seek, cx)))
                })
                .child(base)
                .when(timed, |d| {
                    d.child(
                        row()
                            .absolute()
                            .left(-px(inset))
                            .w(px(inset))
                            .top(px(midpoint) - height / 2.)
                            .h(height)
                            .justify_center()
                            .when(playing, |d| {
                                d.child(
                                    row()
                                        .gap(px(2.))
                                        .children([0.38, 0.78, 0.54].into_iter().map(|scale| {
                                            div()
                                                .w(px(2.))
                                                .h(px(layout.font * scale))
                                                .rounded_full()
                                                .bg(rgb(ACCENT))
                                        }))
                                        .opacity(if follow { focus * fade } else { 0.82 }),
                                )
                            })
                            .when(!playing, |d| {
                                d.opacity(0.)
                                    .group_hover("cue", |d| d.opacity(1.))
                                    .child(icon(crate::PLAY, 13., ACCENT, true))
                            }),
                    )
                })
                .when_some(progress, |d, edge| {
                    d.child(verse(r, height, y, viewport, fade_edges, Some(edge)))
                });
            body = body.child(item);
        }
        if self.floating {
            // The popover has a solid surface, so one gradient pair can mask every line.
            body = body.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        crate::paint_edge_fades(
                            bounds,
                            crate::PANEL,
                            px(offset - min),
                            px(max - offset),
                            w,
                        );
                    },
                )
                .absolute()
                .inset_0(),
            );
        }
        if animate && animating {
            w.request_animation_frame()
        } else if live && let Some(at) = wake_at {
            let next = at.saturating_add_signed(-self.offset);
            let delay = Duration::from_millis(next.saturating_sub(clock_ms).max(1) as u64);
            self.wake = Some(cx.spawn(async move |this, cx| {
                smol::Timer::after(delay).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .when(!self.floating, |d| d.child(self.tools(&sheet, &layout, cx)))
    }
}

impl Render for Lyrics {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.content(w, cx);
        if !self.floating {
            return content;
        }
        let header = row()
            .h(px(TOOLS))
            .flex_none()
            .pl(px(15.))
            .pr(px(104.))
            .gap(px(7.))
            .border_b_1()
            .border_color(rgba(0xffffff12))
            .child(icon(SYNC_ICON, 16., ACCENT, false))
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(14.))
                    .child("Lyrics"),
            )
            .when(self.manual, |d| {
                d.child(
                    row()
                        .id("follow-floating")
                        .cursor_pointer()
                        .h(px(28.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ACCENT))
                        .hover(|d| d.bg(rgba(0xffffff0e)))
                        .child("Follow song")
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.manual = false;
                            cx.notify();
                        })),
                )
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex_1().min_h_0().child(content))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Layout, Line, PANEL_EDGE, PANEL_GAP, Row, TOOLS, Words, panel_size, point, px, size,
    };

    #[test]
    fn clipped_wraps_fade_symmetrically_without_dimming_the_center() {
        let fade = |top| super::line_fade(top, 30., 120.);
        assert_eq!(fade(-25.), 0.);
        assert_eq!(fade(15.), 1.);
        for cut in 3..=30 {
            assert_eq!(fade(-(cut as f32)), 0.);
            assert_eq!(fade(90. + cut as f32), 0.);
        }
        assert!(fade(0.) < 0.1 && fade(0.) < fade(6.) && fade(6.) < fade(15.));
        assert_eq!(fade(6.), fade(84.));
    }

    #[test]
    fn zoomed_cues_keep_the_current_wrap_in_view() {
        let mut row = Row {
            text: Default::default(),
            words: None,
            top: 360.,
            height: 120.,
        };
        let mut line = Line {
            start: 1000,
            end: 9000,
            ..Default::default()
        };
        let viewport = 124.;
        let (scroll, _) = row.follow(&line, 1000, viewport, 30.);
        assert!(scroll <= row.top && row.top + row.height <= scroll + viewport);

        row.height = 240.;
        for i in 0..8 {
            let (scroll, wake) = row.follow(&line, 1000 + 1000 * i, viewport, 30.);
            let top = row.top + 30. * i as f32;
            assert!(scroll <= top && top + 30. <= scroll + viewport);
            assert_eq!(wake, (i < 7).then_some(2000 + i * 1000));
        }
        line.spans = vec![super::super::Span {
            start: 1100,
            ..Default::default()
        }];
        row.words = Some(Words {
            edges: vec![point(px(30.), px(210.))],
        });
        let (scroll, wake) = row.follow(&line, 1200, viewport, 30.);
        assert!(scroll + viewport >= row.top + row.height);
        assert!(wake.is_none());
    }

    #[test]
    fn floating_lyrics_clear_the_player_and_keep_the_current_phrase_visible() {
        for (width, height) in [(340., 395.), (440., 540.), (740., 520.), (1010., 720.)] {
            let window = size(px(width), px(height));
            let panel = panel_size(window);
            let layout = Layout::floating(window);
            assert!(f32::from(panel.width) + 2. * PANEL_EDGE <= width);
            assert!(
                f32::from(panel.height)
                    + crate::HEADER
                    + crate::deck_height(width)
                    + 2. * PANEL_GAP
                    <= height
            );
            assert!(layout.height - TOOLS >= layout.font * 5.);
            assert!(layout.width >= 260.);
            assert!(panel.width <= px(376.) && panel.height <= px(340.));
        }
    }

    #[test]
    fn lyric_sizes_reflow_without_shifting_the_jacket() {
        for (w, h) in [
            (340., 160.),
            (438., 420.),
            (720., 336.),
            (920., 600.),
            (1920., 920.),
        ] {
            let compact = Layout::fit(w, h, false, -2);
            let large = Layout::fit(w, h, true, 3);
            assert!(large.font > compact.font);
            assert_eq!(compact.width, large.width);
            assert_eq!(compact.sleeve, large.sleeve);
            assert!(large.width >= 270.);
            assert!(large.sleeve * 1.205 <= large.column);
            assert!(large.width + large.inset + large.column + 2. * large.margin <= w);
        }
        assert_eq!(Layout::fit(438., 720., false, 0).sleeve, 0.);
        assert!(Layout::fit(920., 600., false, 0).sleeve > 0.);
    }

    #[test]
    fn word_sweep_restarts_at_the_left_edge_after_a_wrap() {
        let line = Line {
            spans: vec![
                super::super::Span::default(),
                super::super::Span {
                    start: 400,
                    end: 800,
                    chars: 7,
                },
            ],
            ..Default::default()
        };
        let words = Words {
            edges: vec![point(px(180.), px(0.)), point(px(90.), px(36.))],
        };
        assert_eq!(words.edge(&line, 1, 400), point(px(0.), px(36.)));
        assert_eq!(words.edge(&line, 1, 600), point(px(45.), px(36.)));
        assert_eq!(words.edge(&line, 1, 900), point(px(90.), px(36.)));
    }
}
