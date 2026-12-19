use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Popular,
    Releases,
    About,
    Collaborators,
    Album(usize),
}

pub(super) struct ArtistPage {
    seed: String,
    data: Option<library::Profile>,
    releases: Option<Vec<library::Release>>,
    tracks: library::Hits,
    section: Section,
    error: Option<&'static str>,
    task: Option<Task<()>>,
    origin: (UniformListScrollHandle, Rows, Option<usize>),
    albums_scroll: UniformListScrollHandle,
    kind: Option<&'static str>,
}

#[derive(Default)]
pub(super) struct History {
    recent: indexmap::IndexMap<String, (Instant, ArtistPage)>,
    trail: Vec<String>,
}

impl History {
    fn keep(&mut self, page: ArtistPage) {
        if page.data.is_none() || page.task.is_some() || page.error.is_some() {
            return;
        }
        self.recent
            .insert(page.seed.clone(), (Instant::now(), page));
        if self.recent.len() > 8 {
            self.recent.shift_remove_index(0);
        }
    }

    fn take(&mut self, seed: &str) -> Option<ArtistPage> {
        let (at, page) = self.recent.shift_remove(seed)?;
        (at.elapsed() < Duration::from_secs(300)).then_some(page)
    }
}

impl ArtistPage {
    pub(super) fn songs(&self) -> Option<&library::Hits> {
        if self.error.is_some() || self.task.is_some() {
            return None;
        }
        match self.section {
            Section::Popular => Some(&self.data.as_ref()?.top),
            Section::Album(_) => Some(&self.tracks),
            _ => None,
        }
    }
}

enum Loaded {
    Profile(library::Profile),
    Albums(Vec<library::Release>),
    Tracks(library::Hits),
}

impl Player {
    pub(super) fn artist_link(
        &self,
        id: impl Into<ElementId>,
        seed: Option<String>,
        label: String,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        single_line()
            .id(id)
            .when_some(seed, |d, seed| {
                d.cursor_pointer()
                    .tooltip(hint(format!("View artist · {label}")))
                    .hover(|d| d.text_color(rgb(TEXT)).underline())
                    .on_click(cx.listener(move |p, _, w, cx| {
                        cx.stop_propagation();
                        p.reveal_library(w);
                        p.open_artist(seed.clone(), cx)
                    }))
            })
            .child(label)
    }

    pub(super) fn open_artist(&mut self, seed: String, cx: &mut Context<Self>) {
        if self.artist.as_ref().is_some_and(|a| a.seed == seed) {
            return;
        }
        self.lyrics = None;
        self.editing = false;
        self.selected = false;
        let history = &mut self.search.artists;
        let cached = history.take(&seed);
        let origin = if let Some(page) = self.artist.take() {
            let origin = page.origin.clone();
            if page.task.is_none() && page.data.is_some() {
                history.trail.push(page.seed.clone());
                if history.trail.len() > 8 {
                    history.trail.remove(0);
                }
                history.keep(page);
            }
            origin
        } else {
            (self.scroll.clone(), self.rows, self.cursor)
        };
        if let Some(mut page) = cached {
            page.origin = origin;
            self.artist = Some(page);
            self.artist_section(Section::Popular, cx);
            return;
        }
        self.artist = Some(ArtistPage {
            kind: None,
            seed,
            data: None,
            releases: None,
            tracks: Default::default(),
            section: Section::Popular,
            error: None,
            task: None,
            origin,
            albums_scroll: UniformListScrollHandle::new(),
        });
        self.artist_section(Section::Popular, cx);
    }

    pub(super) fn close_artist(&mut self) {
        if let Some(a) = self.artist.take() {
            (self.scroll, self.rows, self.cursor) = a.origin.clone();
            self.search.artists.trail.clear();
            self.search.artists.keep(a);
            let cursor = self.cursor;
            self.filter();
            self.cursor = cursor.filter(|&i| i < self.visible.len());
        }
    }

    pub(super) fn artist_back(&mut self, cx: &mut Context<Self>) {
        if self
            .artist
            .as_ref()
            .is_some_and(|a| matches!(a.section, Section::Album(_)))
        {
            self.artist_section(Section::Releases, cx);
        } else if let Some(page) = self
            .search
            .artists
            .trail
            .pop()
            .and_then(|seed| self.search.artists.take(&seed))
        {
            if let Some(current) = self.artist.replace(page) {
                self.search.artists.keep(current);
            }
            self.scroll = UniformListScrollHandle::new();
            self.filter();
            self.notify_library(cx);
        } else {
            self.close_artist();
            self.notify_library(cx);
        }
    }

    fn artist_section(&mut self, section: Section, cx: &mut Context<Self>) {
        let Some(a) = self.artist.as_mut() else {
            return;
        };
        a.section = section;
        a.task = None;
        a.error = None;
        self.scroll = UniformListScrollHandle::new();
        let catalog = self.search.catalog.clone();
        let job = match section {
            Section::Popular if a.data.is_none() => {
                let seed = a.seed.clone();
                Some(
                    self.runtime
                        .spawn(async move { catalog.profile(&seed).await.map(Loaded::Profile) }),
                )
            }
            Section::Releases if a.releases.is_none() => {
                let ids = a.data.as_ref().unwrap().releases.clone();
                Some(
                    self.runtime
                        .spawn(async move { catalog.releases(&ids).await.map(Loaded::Albums) }),
                )
            }
            Section::Album(i) => {
                let ids = a.releases.as_ref().unwrap()[i].record.items.clone();
                Some(self.runtime.spawn(async move {
                    catalog.track_details(&ids, None).await.map(Loaded::Tracks)
                }))
            }
            _ => None,
        };
        if let Some(job) = job {
            a.task = Some(cx.spawn(async move |this, cx| {
                let result = smol::future::or(
                    async { job.await.unwrap_or(Err("Couldn’t load artist")) },
                    async {
                        smol::Timer::after(Duration::from_secs(15)).await;
                        Err("Request timed out")
                    },
                )
                .await;
                let _ = this.update(cx, |p, cx| {
                    let Some(a) = p.artist.as_mut() else { return };
                    a.task = None;
                    match result {
                        Ok(Loaded::Profile(data)) => a.data = Some(data),
                        Ok(Loaded::Albums(albums)) => a.releases = Some(albums),
                        Ok(Loaded::Tracks(tracks)) => a.tracks = tracks,
                        Err(error) => a.error = Some(error),
                    }
                    p.filter();
                    p.notify_library(cx);
                });
            }));
        }
        self.filter();
        self.notify_library(cx);
    }

    pub(super) fn artist_header(&mut self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let a = self.artist.as_ref().unwrap();
        let section = a.section;
        let compact = height < 290. || width < 460.;
        let inset = gutter(width);
        let header = div()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(inset))
            .py(px(if compact { 5. } else { 12. }))
            .gap(px(8.));
        let Some(profile) = &a.data else {
            return header.child(self.back_button(cx));
        };
        let album = if let Section::Album(i) = section {
            a.releases
                .as_ref()
                .and_then(|albums| albums.get(i))
                .map(|r| &r.record)
        } else {
            None
        };
        let (name, cover) = album
            .map(|r| (&r.name, &r.cover))
            .unwrap_or((&profile.name, &profile.portrait));
        let side = if compact { 42. } else { 82. };
        let mut info = div().min_w_0().flex_1().child(
            single_line()
                .text_size(px(if compact { 18. } else { 28. }))
                .font_weight(FontWeight::BOLD)
                .id("artist-name")
                .tooltip(hint(name.clone()))
                .child(name.clone()),
        );
        if album.is_some() {
            info = info.child(
                single_line()
                    .text_color(rgb(SECONDARY))
                    .child(profile.name.clone()),
            );
        } else if !profile.releases.is_empty() {
            info = info.child(
                single_line()
                    .text_size(px(13.))
                    .text_color(rgb(SECONDARY))
                    .child({
                        let mut label = format!("{} releases", profile.releases.len());
                        if let Some(time) = self.stats.artist_time(&profile.name) {
                            label.push_str(&format!(" · {time} listened in 30 days"));
                        }
                        label
                    }),
            );
        }
        let mut tabs = row()
            .gap(px(if compact { 12. } else { 20. }))
            .text_size(px(if compact { 12. } else { 13. }));
        for (i, (tab, label, show)) in [
            (Section::Popular, "Popular", true),
            (Section::Releases, "Releases", !profile.releases.is_empty()),
            (
                Section::Collaborators,
                "Collaborators",
                !profile.credits.is_empty(),
            ),
            (Section::About, "About", !profile.bio.is_empty()),
        ]
        .into_iter()
        .enumerate()
        {
            if !show {
                continue;
            }
            let selected = section == tab;
            tabs = tabs.child(
                row()
                    .id(("artist-tab", i))
                    .h(px(30.))
                    .cursor_pointer()
                    .font_weight(FontWeight::SEMIBOLD)
                    .border_b_2()
                    .border_color(if selected { rgb(ACCENT) } else { rgba(0) })
                    .text_color(rgb(if selected { TEXT } else { SECONDARY }))
                    .hover(|d| d.text_color(rgb(TEXT)))
                    .child(label)
                    .on_click(cx.listener(move |p, _, _, cx| {
                        if !selected {
                            p.artist_section(tab, cx)
                        }
                    })),
            );
        }
        let mut filters = row().gap(px(5.)).text_size(px(12.));
        if section == Section::Releases
            && let Some(releases) = &a.releases
        {
            for (i, (kind, label)) in [
                (None, "All"),
                (Some("Album"), "Albums"),
                (Some("Single"), "Singles"),
                (Some("EP"), "EPs"),
                (Some("Compilation"), "Compilations"),
            ]
            .into_iter()
            .enumerate()
            {
                if kind.is_some_and(|k| !releases.iter().any(|r| r.kind == k)) {
                    continue;
                }
                filters = filters.child(
                    row()
                        .id(("kind", i))
                        .h(px(25.))
                        .px(px(if compact { 4. } else { 9. }))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(a.kind == kind, |d| d.bg(rgb(PANEL)).text_color(rgb(TEXT)))
                        .when(a.kind != kind, |d| {
                            d.text_color(rgb(SECONDARY))
                                .hover(|d| d.text_color(rgb(TEXT)))
                        })
                        .child(label)
                        .on_click(cx.listener(move |p, _, _, cx| {
                            if let Some(page) = &mut p.artist
                                && page.kind != kind
                            {
                                page.kind = kind;
                                page.albums_scroll = UniformListScrollHandle::new();
                                p.notify_library(cx);
                            }
                        })),
                );
            }
        }
        let target = album
            .map(|r| r.uri.clone())
            .or_else(|| a.songs()?.first().map(|(id, _)| id.clone()));
        let active = target.as_ref().is_some_and(|id| self.active(id));
        let show_tabs = album.is_none();
        let cover = cover.clone();
        let portrait = self.art(&cover, side, cx);
        header
            .child(
                row()
                    .gap(px(12.))
                    .child(self.back_button(cx))
                    .child(portrait)
                    .child(info)
                    .when_some(target, |d, id| {
                        d.child(
                            button("play-artist")
                                .size(px(36.))
                                .rounded_full()
                                .bg(rgb(ACCENT))
                                .child(icon(if active { PAUSE } else { PLAY }, 16., BG, true))
                                .tooltip(hint(if active {
                                    "Pause"
                                } else if show_tabs {
                                    "Play first track"
                                } else {
                                    "Play album"
                                }))
                                .on_click(
                                    cx.listener(move |p, _, _, cx| p.play_or_toggle(&id, cx)),
                                ),
                        )
                    }),
            )
            .when(show_tabs && height > 150., |d| d.child(tabs))
            .when(section == Section::Releases && height > 205., |d| {
                d.child(filters)
            })
    }

    pub(super) fn artist_body(&self, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.artist.as_ref()?;
        let section = a.section;
        let inset = gutter(width);
        if let Some(error) = a.error {
            return Some(
                row()
                    .flex_1()
                    .justify_center()
                    .gap(px(10.))
                    .child(error)
                    .child(
                        button("retry-artist")
                            .child(icon(REFRESH, 16., ACCENT, false))
                            .on_click(
                                cx.listener(move |p, _, _, cx| p.artist_section(section, cx)),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if a.task.is_some()
            || a.songs().is_some_and(|hits| hits.is_empty())
            || section == Section::Releases && a.releases.as_ref().is_some_and(Vec::is_empty)
        {
            return Some(
                row()
                    .flex_1()
                    .justify_center()
                    .text_color(rgb(SECONDARY))
                    .child(if a.task.is_some() {
                        "Loading…"
                    } else {
                        "No tracks available"
                    })
                    .into_any_element(),
            );
        }
        match section {
            Section::Collaborators => Some(
                div()
                    .id("contributors")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(inset))
                    .children(a.data.as_ref()?.credits.iter().enumerate().map(
                        |(i, (uri, (name, track)))| {
                            let uri = uri.clone();
                            row()
                                .id(("contributor", i))
                                .w_full()
                                .h(px(56.))
                                .px(px(10.))
                                .gap(px(10.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .hover(|d| d.bg(rgb(PANEL)))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            single_line()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(name.clone()),
                                        )
                                        .child(
                                            single_line()
                                                .text_size(px(12.))
                                                .text_color(rgb(SECONDARY))
                                                .child(track.clone()),
                                        ),
                                )
                                .child(icon("M9 5L16 12L9 19", 14., SECONDARY, false))
                                .on_click(
                                    cx.listener(move |p, _, _, cx| p.open_artist(uri.clone(), cx)),
                                )
                        },
                    ))
                    .into_any_element(),
            ),
            Section::About => Some(
                div()
                    .id("bio")
                    .whitespace_normal()
                    .w(px(width))
                    .max_w(px(740.))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(inset))
                    .pb(px(24.))
                    .text_size(px(15.))
                    .line_height(px(24.))
                    .child(a.data.as_ref()?.bio.clone())
                    .into_any_element(),
            ),
            Section::Releases => {
                let rows: Vec<_> = a
                    .releases
                    .as_ref()?
                    .iter()
                    .enumerate()
                    .filter_map(|(i, r)| a.kind.is_none_or(|k| k == r.kind).then_some(i))
                    .collect();
                Some(
                    uniform_list(
                        "artist-albums",
                        rows.len(),
                        cx.processor(move |p, range: std::ops::Range<usize>, _, cx| {
                            range
                                .filter_map(|i| {
                                    let i = *rows.get(i)?;
                                    let release = p.artist.as_ref()?.releases.as_ref()?.get(i)?;
                                    let album = &release.record;
                                    let caption = if release.date.0 > 0 {
                                        format!("{}  ·  {}", release.date.0, release.kind)
                                    } else {
                                        release.kind.into()
                                    };
                                    let name = album.name.clone();
                                    let cover = album.cover.clone();
                                    let count = track_count(album.items.len());
                                    Some(
                                        row()
                                            .id(("release", i))
                                            .w(px(width))
                                            .h(px(58.))
                                            .px(px(inset))
                                            .gap(px(12.))
                                            .cursor_pointer()
                                            .hover(|d| d.bg(rgb(PANEL)))
                                            .child(p.art(&cover, 44., cx))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        single_line()
                                                            .id("release-name")
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .tooltip(hint(name.clone()))
                                                            .child(name),
                                                    )
                                                    .child(
                                                        single_line()
                                                            .text_size(px(12.))
                                                            .text_color(rgb(SECONDARY))
                                                            .child(caption),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .text_size(px(12.))
                                                    .text_color(rgb(MUTED))
                                                    .child(count),
                                            )
                                            .on_click(cx.listener(move |p, _, _, cx| {
                                                p.artist_section(Section::Album(i), cx)
                                            })),
                                    )
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(a.albums_scroll.clone())
                    .flex_1()
                    .min_h_0()
                    .into_any_element(),
                )
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ArtistPage, Duration, History, Rows, Section, UniformListScrollHandle};
    #[test]
    fn profile_history_reuses_complete_pages_and_rejects_expired_results() {
        let mut history = History::default();
        let mut page = ArtistPage {
            seed: "artist".into(),
            data: Some(Default::default()),
            releases: Some(Vec::new()),
            tracks: Default::default(),
            section: Section::Releases,
            error: None,
            task: None,
            kind: Some("Album"),
            origin: (UniformListScrollHandle::new(), Rows::default(), None),
            albums_scroll: UniformListScrollHandle::new(),
        };
        history.keep(page);
        page = history.take("artist").unwrap();
        assert_eq!(page.kind, Some("Album"));
        assert!(page.releases.is_some());
        history.keep(page);
        history.recent["artist"].0 -= Duration::from_secs(301);
        assert!(history.take("artist").is_none());
    }
}
