use crate::{ACCENT, BG, Player, SECONDARY, TEXT, artwork, clock, row};
use gpui::{prelude::*, *};
use serde_json::json;
use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

pub struct Slider {
    parent: WeakEntity<Player>,
    seek: bool,
    waveform: Option<(Arc<RenderImage>, [u8; artwork::COLUMNS])>,
    value: u32,
    max: u32,
    started: Option<Instant>,
    dragging: Option<u32>,
    remaining: bool,
    last_send: Option<(u32, Instant)>,
    emphasis: f32,
    frame: Option<Instant>,
    tick: Option<Task<()>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

fn sample(x: Pixels, bounds: Bounds<Pixels>, max: u32) -> u32 {
    let part = (x - bounds.left()) / bounds.size.width.max(px(1.));
    (part.clamp(0., 1.) * max as f32).round() as u32
}

fn preview_left(width: Pixels, bubble: Pixels, at: f32) -> Pixels {
    (width * at - bubble / 2.).clamp(px(0.), (width - bubble).max(px(0.)))
}

fn end_label(value: u32, max: u32, remaining: bool) -> String {
    if remaining {
        format!("−{}", clock(max.saturating_sub(value)))
    } else {
        clock(max)
    }
}

fn tick_delay(value: u32, max: u32, remaining: bool, physical_width: f32) -> u32 {
    let pixel_ms = (max as f32 / physical_width.max(1.)).max(60.) as u32;
    let left = max.saturating_sub(value);
    let mut delay = pixel_ms.min(1000 - value % 1000).min(left);
    if remaining {
        delay = delay.min(left % 1000 + 1);
    }
    delay.max(16)
}

fn should_send_volume(
    last: Option<(u32, Instant)>,
    value: u32,
    release: bool,
    now: Instant,
) -> bool {
    last.is_none_or(|(sent, at)| {
        sent != value && (release || now - at >= Duration::from_millis(40))
    })
}

impl Slider {
    pub fn timeline(
        parent: WeakEntity<Player>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_window_activation(window, |s, _, cx| {
            s.tick = None;
            cx.notify();
        })
        .detach();
        Self::new(parent, true)
    }

    pub fn new(parent: WeakEntity<Player>, seek: bool) -> Self {
        Self {
            parent,
            seek,
            waveform: None,
            value: 0,
            max: if seek { 0 } else { 100 },
            started: None,
            dragging: None,
            remaining: false,
            last_send: None,
            emphasis: 0.,
            frame: None,
            tick: None,
            bounds: Default::default(),
        }
    }

    pub fn update_cues(&mut self, peaks: [u8; artwork::COLUMNS], cx: &mut Context<Self>) {
        if let Some((_, previous)) = &self.waveform
            && *previous != peaks
        {
            self.reset_waveform(cx);
        }
    }

    pub fn reset_waveform(&mut self, cx: &mut Context<Self>) {
        if let Some((old, _)) = self.waveform.take() {
            cx.defer(move |cx| cx.drop_image(old, None));
        }
        cx.notify();
    }

    pub fn value(&self) -> u32 {
        let delta = self.started.map_or(0, |t| t.elapsed().as_millis() as u32);
        self.dragging
            .unwrap_or_else(|| self.value.saturating_add(delta).min(self.max))
    }

    pub fn running(&self) -> bool {
        self.started.is_some() && self.dragging.is_none() && self.value() < self.max
    }

    pub fn sync(&mut self, value: u32, max: u32, playing: bool, cx: &mut Context<Self>) {
        let changed = self.max != max
            || self.started.is_some() != playing
            || self.value().abs_diff(value) > if playing { 200 } else { 0 };
        if !changed {
            return;
        }
        if self.max != max {
            self.dragging = None;
            self.last_send = None;
        }
        self.max = max;
        self.value = value;
        self.started = playing.then(Instant::now);
        self.tick = None;
        cx.notify();
    }

    fn animate(&mut self, target: f32, window: &Window) -> f32 {
        if !window.is_window_active() {
            self.emphasis = 0.;
        } else if self.emphasis != target {
            let now = Instant::now();
            let dt = self.frame.map_or(0., |last| (now - last).as_secs_f32());
            self.emphasis = target + (self.emphasis - target) * (-34. * dt).exp();
            if (self.emphasis - target).abs() > 0.01 {
                self.frame = Some(now);
                window.request_animation_frame();
                return self.emphasis;
            }
            self.emphasis = target;
        }
        self.frame = None;
        self.emphasis
    }

    fn scrub(&mut self, x: Pixels, release: bool, cx: &mut Context<Self>) {
        let value = sample(x, self.bounds.get(), self.max);
        if self.max == 0 || (!release && self.dragging == Some(value)) {
            return;
        }
        self.tick = None;
        self.dragging = (!release).then_some(value);
        let now = Instant::now();
        let send = if self.seek {
            release
        } else {
            should_send_volume(self.last_send, value, release, now)
        };
        if send || release {
            self.value = value;
            self.started = self.started.map(|_| now);
            self.last_send = (!release).then_some((value, now));
        }
        if send {
            let _ = self.parent.update(cx, |p, cx| {
                if self.seek {
                    p.send(json!({"command":"seek","position_ms":value}), cx);
                } else {
                    p.volume(value as u8, cx);
                }
            });
        }
        cx.notify();
    }
}

impl Render for Slider {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let value = self.value();
        let seek = self.seek;
        let max = self.max;
        if self.tick.is_none() && self.running() {
            // Wake for the next visible pixel or clock change, never a continuous animation.
            let width = f32::from(self.bounds.get().size.width);
            let delay = if window.is_window_active() {
                tick_delay(value, max, self.remaining, width * window.scale_factor()) as u64
            } else {
                8_000
            };
            self.tick = Some(cx.spawn(async move |this, cx| {
                smol::Timer::after(Duration::from_millis(delay)).await;
                let _ = this.update(cx, |s, cx| {
                    s.tick = None;
                    cx.notify();
                });
            }));
        }
        if seek
            && max > 0
            && self.waveform.is_none()
            && let Some(parent) = self.parent.upgrade()
        {
            let p = parent.read(cx);
            let uri = &p.playback.uri;
            let peaks = artwork::accents(max, p.lyric_cache.read(cx).cues(uri));
            self.waveform = Some((artwork::waveform(uri, &peaks), peaks));
        }
        let waveform = self
            .waveform
            .as_ref()
            .filter(|_| max > 0)
            .map(|(image, _)| image.clone());
        let active = self.dragging.is_some();
        let bounds = self.bounds.clone();
        let pointer = window.mouse_position();
        let rail_bounds = bounds.get();
        let hover = max > 0
            && window.is_window_hovered()
            && rail_bounds.size.width > px(0.)
            && rail_bounds.contains(&pointer);
        let emphasis = self.animate(
            if active {
                1.
            } else if hover {
                0.72
            } else {
                0.
            },
            window,
        );
        let highlight = (emphasis / 0.72).min(1.);
        let preview = (seek && hover && !active).then(|| sample(pointer.x, rail_bounds, max));
        let fraction = value as f32 / max.max(1) as f32;
        let drag = cx.listener(|s, e: &MouseMoveEvent, _, cx| {
            if s.dragging.is_some() {
                if e.dragging() {
                    s.scrub(e.position.x, false, cx);
                } else {
                    // Lost mouse-up, e.g. on an app switch. Do not seek on re-entry.
                    s.dragging = None;
                    s.last_send = None;
                    cx.notify();
                }
            }
        });
        let track = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                bounds.set(b);
                // Capture outside the rail without starting a GPUI drag-and-drop session,
                // which would refresh the entire window for every pointer movement.
                if active {
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                        if phase == DispatchPhase::Capture {
                            drag(e, w, cx);
                        }
                    });
                }
                let accent = rgb(if active || hover { ACCENT } else { TEXT });
                let width = b.size.width;
                let y = b.center().y;
                let x = b.left() + width * fraction;
                if let Some(wave) = &waveform {
                    let height = px(20. + highlight * 4.);
                    let rect = Bounds::new(point(b.left(), y - height / 2.), size(width, height));
                    let mut segment = |left: Pixels, right: Pixels, layer, grayscale| {
                        if right <= left {
                            return;
                        }
                        let mask = ContentMask {
                            bounds: Bounds::new(
                                point(left, b.top()),
                                size(right - left, b.size.height),
                            ),
                        };
                        window.with_content_mask(Some(mask), |window| {
                            let _ = window.paint_image(
                                rect,
                                Default::default(),
                                wave.clone(),
                                layer,
                                grayscale,
                            );
                        });
                    };
                    let target =
                        preview.map_or(x, |ms| b.left() + width * (ms as f32 / max as f32));
                    segment(b.left(), target.min(x), 1, false);
                    segment(x.max(target), b.right(), 0, false);
                    segment(target.min(x), target.max(x), 1, true);
                    let mark = |at, thickness: Pixels, color: Rgba| {
                        fill(
                            Bounds::new(
                                point(at - thickness / 2., y - height / 2.),
                                size(thickness, height),
                            ),
                            color,
                        )
                        .corner_radii(thickness / 2.)
                    };
                    if preview.is_some() {
                        window.paint_quad(mark(target, px(1.), rgb(TEXT)));
                    }
                    window.paint_quad(mark(x, px(4. + highlight), rgba(0x00000099)));
                    window.paint_quad(mark(x, px(2. + highlight), rgb(TEXT)));
                    return;
                }
                let h = px(3. + 2. * highlight);
                let bar = |left, length, color: Rgba| {
                    fill(Bounds::new(point(left, y - h / 2.), size(length, h)), color)
                        .corner_radii(h / 2.)
                };
                let dot = |center: Pixels, r: Pixels, color: Rgba| {
                    fill(
                        Bounds::new(point(center - r, y - r), size(r * 2., r * 2.)),
                        color,
                    )
                    .corner_radii(r)
                };
                window.paint_quad(bar(
                    b.left(),
                    width,
                    Rgba {
                        a: 0.21 + 0.08 * highlight,
                        ..rgb(TEXT)
                    },
                ));
                if fraction > 0. {
                    window.paint_quad(bar(b.left(), width * fraction, accent));
                }
                if emphasis > 0. {
                    let radius = px(3. + 3. * emphasis);
                    let thumb = Rgba {
                        a: highlight,
                        ..accent
                    };
                    window.paint_quad(dot(
                        x,
                        radius + px(1.),
                        Rgba {
                            a: 0.25 * highlight,
                            ..rgb(BG)
                        },
                    ));
                    window.paint_quad(dot(x, radius, thumb));
                }
            },
        )
        .size_full();
        // Both labels reserve the width of the longest time and the minus sign.
        let label_width = px(32. + (max / 60_000).max(1).ilog10() as f32 * 6.);
        let label = |text: String| {
            div()
                .flex_none()
                .w(label_width)
                .h(px(24.))
                .line_height(px(24.))
                .whitespace_nowrap()
                .font(crate::number_font())
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(SECONDARY))
                .child(text)
        };
        let release = || {
            cx.listener(|s, e: &MouseUpEvent, _, cx| {
                if s.dragging.is_some() {
                    s.scrub(e.position.x, true, cx);
                }
            })
        };
        let rail = div()
            .id(if seek { "timeline" } else { "volume" })
            .flex_1()
            .relative()
            .h(px(24.))
            .when(max > 0, |d| d.cursor_pointer())
            .child(track)
            .when(!seek && max > 0 && (active || hover), |d| {
                let target = value;
                let width = px(42.).min(rail_bounds.size.width);
                let left = preview_left(rail_bounds.size.width, width, target as f32 / max as f32);
                d.child(
                    div()
                        .absolute()
                        .left(left)
                        .top(px(-17. - 4. * highlight))
                        .w(width)
                        .h(px(22.))
                        .line_height(px(20.))
                        .font(crate::number_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_center()
                        .text_size(px(11.))
                        .text_color(rgb(TEXT))
                        .bg(rgb(BG))
                        .border_1()
                        .border_color(rgba(0xffffff26))
                        .rounded(px(6.))
                        .shadow_sm()
                        .opacity(highlight)
                        .child(format!("{target}%")),
                )
            })
            .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
            .when(!active && max > 0, |d| {
                d.on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                    if s.dragging.is_some() && e.dragging() {
                        s.scrub(e.position.x, false, cx);
                    } else if seek && e.position.x != pointer.x {
                        cx.notify();
                    }
                }))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, _, cx| s.scrub(e.position.x, false, cx)),
            )
            .on_mouse_up(MouseButton::Left, release())
            .on_mouse_up_out(MouseButton::Left, release());
        row()
            .w_full()
            .h(px(24.))
            .gap(px(4.))
            .when(seek, |d| {
                d.child(
                    label(clock(preview.unwrap_or(value)))
                        .when(active || preview.is_some(), |label| {
                            label.text_color(rgb(ACCENT))
                        }),
                )
            })
            .child(rail)
            .when(seek, |d| {
                d.child(
                    label(end_label(value, max, self.remaining))
                        .id("duration")
                        .text_right()
                        .cursor_pointer()
                        .tooltip(crate::hint(if self.remaining {
                            "Show duration"
                        } else {
                            "Show time remaining"
                        }))
                        .hover(|d| d.text_color(rgb(TEXT)))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.remaining = !s.remaining;
                            s.tick = None;
                            cx.notify();
                        })),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{end_label, preview_left, sample, should_send_volume, tick_delay};
    use gpui::{Bounds, point, px, size};
    use std::time::{Duration, Instant};

    #[test]
    fn redraw_follows_pixels_and_visible_time_boundaries() {
        assert_eq!(tick_delay(0, 180_000, false, 600.), 300);
        assert_eq!(tick_delay(920, 180_000, false, 600.), 80);
        assert_eq!(tick_delay(500, 180_600, true, 600.), 101);
        assert_eq!(tick_delay(500, 180_600, false, 600.), 301);
        assert_eq!(tick_delay(999, 180_000, false, 600.), 16);
    }

    #[test]
    fn volume_flushes_the_last_drag_value_once() {
        let now = Instant::now();
        let last = Some((30, now));
        assert!(should_send_volume(None, 30, false, now));
        assert!(!should_send_volume(last, 31, false, now));
        assert!(should_send_volume(last, 31, true, now));
        assert!(!should_send_volume(last, 30, true, now));
        assert!(should_send_volume(
            last,
            31,
            false,
            now + Duration::from_millis(40)
        ));
    }

    #[test]
    fn pointer_is_relative_to_the_actual_rail_and_clamped_outside() {
        let rect = Bounds::new(point(px(91.), px(25.)), size(px(180.), px(22.)));
        assert_eq!(sample(px(181.), rect, 175_000), 87_500);
        assert_eq!(sample(px(300.), rect, 100), 100);
        assert_eq!(sample(px(26.), rect, 100), 0);
    }

    #[test]
    fn seek_preview_tracks_the_pointer_and_stays_inside_the_rail() {
        let w = px(320.);
        let tag = px(52.);
        assert_eq!(preview_left(w, tag, 0.01), px(0.));
        assert_eq!(preview_left(w, tag, 0.5), px(134.));
        assert_eq!(preview_left(w, tag, 1.), px(268.));
        assert_eq!(preview_left(px(32.), tag, 1.), px(0.));
    }

    #[test]
    fn remaining_time_crosses_minutes_and_stops_at_zero() {
        assert_eq!(end_label(60_500, 120_000, false), "2:00");
        assert_eq!(end_label(60_500, 120_000, true), "−0:59");
        assert_eq!(end_label(120_500, 120_000, true), "−0:00");
    }
}
