use super::*;

pub type Hits = IndexMap<String, Song>;

#[derive(Default)]
pub struct Catalog {
    session: tokio::sync::Mutex<Option<Session>>,
}

#[derive(Default)]
pub struct Query {
    similar: bool,
    terms: String,
    fields: Vec<(String, String)>,
}

impl Query {
    pub fn parse(input: &str) -> Self {
        let mut q = Self::default();
        let input = search_key(input.trim().to_owned());
        let seed = ["songs like ", "music like ", "similar to ", "like:"]
            .into_iter()
            .find_map(|prefix| input.strip_prefix(prefix));
        q.similar = seed.is_some();
        let input = seed.unwrap_or(&input);
        // Keep ordinary song titles intact. Only discard filler in discovery requests.
        let input = [
            "songs by ",
            "music by ",
            "tracks by ",
            "songs from ",
            "songs for ",
        ]
        .into_iter()
        .find_map(|prefix| input.strip_prefix(prefix))
        .unwrap_or(input);
        for word in input.split_whitespace() {
            let (key, value) = word.split_once(':').unwrap_or(("", word));
            let field = match key {
                "band" | "artist" => "artist",
                "title" | "song" | "track" => "track",
                "album" | "genre" | "year" | "label" | "isrc" | "explicit" => key,
                _ => "",
            };
            if !field.is_empty() {
                q.fields
                    .push((field.into(), value.trim_matches('"').into()));
            } else {
                let dest = q.fields.last_mut().map_or(&mut q.terms, |(_, s)| s);
                if !dest.is_empty() {
                    dest.push(' ');
                }
                dest.push_str(word.trim_matches('"'));
            }
        }
        q
    }

    fn context(&self) -> String {
        let mut words = vec![self.terms.as_str()];
        for (key, value) in &self.fields {
            if !matches!(key.as_str(), "explicit" | "year" | "label")
                || self.terms.is_empty() && self.fields.len() == 1
            {
                words.push(value);
            }
        }
        // Spotify search is a form-encoded URI nested in the resolver's URL path.
        let text = words.join(" ");
        let encoded =
            reqwest::Url::parse_with_params("https://spotify.com", &[("q", text.trim())]).unwrap();
        let path = encoded
            .query()
            .unwrap()
            .trim_start_matches("q=")
            .replace('%', "%25");
        format!("spotify:search:{path}")
    }

    fn accepts(&self, t: &metadata::Track) -> bool {
        let album = t.album.get_or_default();
        self.fields.iter().all(|(key, value)| {
            let contains = |text: String| matcher(value)(&search_key(text));
            match key.as_str() {
                "artist" => contains(artists(&t.artist)),
                "track" => contains(t.name().into()),
                "album" => contains(album.name().into()),
                "label" => contains(album.label().into()),
                "isrc" => t.external_id.iter().any(|id| id.id().eq_ignore_ascii_case(value)),
                "explicit" => match value.as_str() {
                    "true" | "yes" => t.explicit(),
                    "false" | "no" => !t.explicit(),
                    _ => false,
                },
                "year" => {
                    let (a,b) = value.split_once('-').unwrap_or((value,value));
                    let year = album.date.year();
                    matches!((a.parse::<i32>(), b.parse::<i32>()), (Ok(start), Ok(end)) if (start..=end).contains(&year))
                }
                // Spotify ranks genres but omits them from individual tracks.
                "genre" => true,
                _ => false,
            }
        })
    }

    pub fn local<'a>(&'a self, lib: &'a Library) -> impl Iterator<Item = &'a String> {
        let matches = matcher(&self.terms);
        let local = !self.similar
            && self
                .fields
                .iter()
                .all(|(k, _)| matches!(k.as_str(), "artist" | "album" | "track"));
        let fields: Vec<_> = self
            .fields
            .iter()
            .map(|(k, v)| (k.as_str(), matcher(v)))
            .collect();
        lib.song_search
            .iter()
            .take(if local { lib.song_search.len() } else { 0 })
            .filter_map(move |(uri, text)| {
                (matches(text)
                    && fields.iter().all(|&(key, ref accepts)| {
                        if !accepts(text) {
                            return false;
                        }
                        let Some(song) = lib.songs.get(uri) else {
                            return false;
                        };
                        let field = match key {
                            "artist" => &song.artist,
                            "album" => &song.album_name,
                            "track" => &song.name,
                            _ => return false,
                        };
                        accepts(&search_key(field.clone()))
                    }))
                .then_some(uri)
            })
    }
}

impl Catalog {
    pub(super) async fn session(&self, dir: &Path) -> Result<Session> {
        let mut guard = self.session.lock().await;
        if let Some(session) = guard.as_ref().filter(|session| !session.is_invalid()) {
            return Ok(session.clone());
        }
        let session = connect(dir).await?;
        *guard = Some(session.clone());
        Ok(session)
    }

    pub async fn search(&self, query: &Query) -> Result<Hits> {
        if query.terms.is_empty() && query.fields.iter().all(|(_, v)| v.is_empty()) {
            return Ok(Hits::new());
        }
        let session = &self.session(&crate::spotify::directory()).await?;
        let context = session
            .spclient()
            .get_context(&query.context())
            .await
            .map_err(|_| "Couldn’t search Spotify")?;
        let mut seed = None;
        let context = if query.similar {
            let Some(id) = context
                .pages
                .iter()
                .flat_map(|p| &p.tracks)
                .map(|t| t.uri())
                .find(|id| id.starts_with("spotify:track:"))
            else {
                return Ok(Hits::new());
            };
            seed = Some(id.to_owned());
            session
                .spclient()
                .get_autoplay_context(
                    &librespot_protocol::autoplay_context_request::AutoplayContextRequest {
                        context_uri: seed.clone(),
                        recent_track_uri: vec![id.to_owned()],
                        ..Default::default()
                    },
                )
                .await
                .map_err(|_| "Couldn’t find similar songs")?
        } else {
            context
        };
        let ids: Vec<_> = context
            .pages
            .iter()
            .flat_map(|p| &p.tracks)
            .map(|t| t.uri())
            .filter(|id| id.starts_with("spotify:track:") && Some(*id) != seed.as_deref())
            .map(str::to_owned)
            .collect();
        if ids.is_empty() {
            return Ok(Hits::new());
        }
        let data = metadata(session, &ids, ExtensionKind::TRACK_V4).await?;
        if data.is_empty() {
            return Err("Couldn’t load Spotify tracks");
        }
        Ok(ids
            .into_iter()
            .filter_map(|uri| {
                let t = metadata::Track::parse_from_bytes(data.get(&uri)?).ok()?;
                (query.similar || query.accepts(&t)).then(|| (uri, song(t)))
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_filters() {
        let mut t = metadata::Track::new();
        t.set_name("Roads".into());
        t.album.mut_or_insert_default().set_name("Dummy".into());
        t.album
            .mut_or_insert_default()
            .date
            .mut_or_insert_default()
            .set_year(1994);
        assert!(Query::parse("song:Roads album:Dummy year:1990-1999").accepts(&t));
        assert!(!Query::parse("album:Roads").accepts(&t));
        assert!(!Query::parse("year:2000").accepts(&t));
        assert_eq!(
            Query::parse("Björk & AC/DC").context(),
            "spotify:search:bjork+%2526+ac%252Fdc"
        );
    }
    #[test]
    fn local_fields_distinguish_titles_from_artists() {
        let mut lib = Library::default();
        lib.likes.push("a".into());
        lib.songs.insert(
            "a".into(),
            Song {
                name: "Jóga".into(),
                artist: "Björk".into(),
                album_name: "Homogenic".into(),
                ..Default::default()
            },
        );
        lib.index();
        for q in [
            "joga bjork",
            "songs by Björk",
            "band:bjork album:Homogenic",
            "title:joga",
        ] {
            assert_eq!(Query::parse(q).local(&lib).count(), 1, "{q}");
        }
        for q in ["artist:joga", "songs like Joga", "genre:pop"] {
            assert_eq!(Query::parse(q).local(&lib).count(), 0, "{q}");
        }
    }
    #[tokio::test]
    #[ignore = "Uses the saved Spotify session"]
    async fn live_catalog() {
        let catalog = Catalog::default();
        let session = catalog.session(&crate::spotify::directory()).await.unwrap();
        for q in [
            "band:Portishead album:Dummy",
            "track:Numb artist:Linkin Park",
            "genre:jazz",
            "90s alternative rock",
            "songs like Numb Linkin Park",
        ] {
            let started = std::time::Instant::now();
            let hits = catalog.search(&Query::parse(q)).await.unwrap();
            assert!(!hits.is_empty(), "{q}");
            eprintln!(
                "{q} {} {} {:?}",
                hits.len(),
                hits[0].name,
                started.elapsed()
            );
            assert!(!session.is_invalid());
            assert!(hits.values().all(|s| !s.name.is_empty() && s.duration > 0));
        }
    }
}

#[derive(Default)]
pub struct Profile {
    pub name: String,
    pub portrait: String,
    pub bio: String,
    pub top: Hits,
    pub releases: Vec<String>,
    pub credits: IndexMap<String, (String, String)>,
}

pub struct Release {
    pub record: Album,
    pub kind: &'static str,
    pub date: (i32, i32, i32),
}

impl Release {
    fn new(id: String, data: metadata::Album) -> Self {
        use metadata::album::Type;
        let kind = match data.type_.and_then(|kind| kind.enum_value().ok()) {
            Some(Type::ALBUM) => "Album",
            Some(Type::SINGLE) => "Single",
            Some(Type::EP) => "EP",
            Some(Type::COMPILATION) => "Compilation",
            _ => "Release",
        };
        let date = (data.date.year(), data.date.month(), data.date.day());
        Self {
            record: album(id, data),
            kind,
            date,
        }
    }
}

// Spotify biographies contain inline artist links. Render just the link text.
fn biography(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, link)) = rest.split_once("<a ") {
        let Some((_, after)) = link.split_once('>') else {
            break;
        };
        plain.push_str(before);
        rest = after;
    }
    plain.push_str(rest);
    plain
        .replace("</a>", "")
        .replace("<br/>", "\n")
        .replace("<br>", "\n")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

#[test]
fn biography_keeps_link_names() {
    assert_eq!(
        biography("A <a href=\"spotify:artist:1\">band</a> &amp; <a href=\"x\">friends</a>."),
        "A band & friends."
    );
}

fn spotify_id(kind: &str, gid: &[u8]) -> Option<String> {
    Some(format!(
        "spotify:{kind}:{}",
        SpotifyId::from_raw(gid).ok()?.to_base62()
    ))
}

fn credits(artists: &[metadata::Artist]) -> Vec<(String, String)> {
    artists
        .iter()
        .filter_map(|a| Some((spotify_id("artist", a.gid())?, a.name().to_owned())))
        .collect()
}

impl Catalog {
    pub async fn profile(&self, seed: &str) -> Result<Profile> {
        let s = self.session(&crate::spotify::directory()).await?;
        let one = async |kind| {
            let mut m = metadata(&s, &[seed.to_owned()], kind).await?;
            m.remove(seed).ok_or("Artist unavailable")
        };
        let (artists, source) = if seed.starts_with("spotify:track:") {
            let track = metadata::Track::parse_from_bytes(&one(ExtensionKind::TRACK_V4).await?)
                .map_err(|_| "Track unavailable")?;
            (credits(&track.artist), track.name().to_owned())
        } else if seed.starts_with("spotify:album:") {
            let album = metadata::Album::parse_from_bytes(&one(ExtensionKind::ALBUM_V4).await?)
                .map_err(|_| "Album unavailable")?;
            (credits(&album.artist), album.name().to_owned())
        } else {
            (vec![(seed.to_owned(), String::new())], String::new())
        };
        let (uri, _) = artists.first().ok_or("Artist unavailable")?;
        let m = metadata(&s, std::slice::from_ref(uri), ExtensionKind::ARTIST_V4).await?;
        let artist = metadata::Artist::parse_from_bytes(m.get(uri).ok_or("Artist unavailable")?)
            .map_err(|_| "Artist unavailable")?;
        let portrait = artist
            .portrait_group
            .image
            .iter()
            .chain(&artist.portrait)
            .filter(|i| !i.file_id().is_empty())
            .min_by_key(|i| (i.width() - 300).abs())
            .map(|i| format!("https://i.scdn.co/image/{}", FileId::from(i)))
            .unwrap_or_default();
        let releases = artist
            .album_group
            .iter()
            .chain(&artist.single_group)
            .chain(&artist.compilation_group)
            .filter_map(|g| spotify_id("album", g.album.first()?.gid()))
            .collect();
        let ids = artist
            .top_track
            .first()
            .into_iter()
            .flat_map(|t| &t.track)
            .filter_map(|t| spotify_id("track", t.gid()))
            .collect::<Vec<_>>();
        let mut collaborators: IndexMap<_, _> = artists
            .iter()
            .skip(1)
            .map(|(id, name)| (id.clone(), (name.clone(), source.clone())))
            .collect();
        let top = self.track_details(&ids, Some(&mut collaborators)).await?;
        collaborators.shift_remove(&artists[0].0);
        collaborators.retain(|_, (name, _)| !name.is_empty());
        Ok(Profile {
            name: artist.name().into(),
            portrait,
            bio: artist
                .biography
                .first()
                .map(|b| biography(b.text()))
                .unwrap_or_default(),
            top,
            releases,
            credits: collaborators,
        })
    }

    pub async fn track_details(
        &self,
        ids: &[String],
        mut collaborators: Option<&mut IndexMap<String, (String, String)>>,
    ) -> Result<Hits> {
        if ids.is_empty() {
            return Ok(Hits::new());
        }
        let s = self.session(&crate::spotify::directory()).await?;
        let data = metadata(&s, ids, ExtensionKind::TRACK_V4).await?;
        let mut hits = Hits::new();
        for id in ids {
            if let Some(track) = data
                .get(id)
                .and_then(|b| metadata::Track::parse_from_bytes(b).ok())
            {
                if let Some(artists) = collaborators.as_deref_mut() {
                    for (uri, name) in credits(&track.artist) {
                        artists
                            .entry(uri)
                            .or_insert_with(|| (name, track.name().to_owned()));
                    }
                }
                hits.insert(id.clone(), song(track));
            }
        }
        Ok(hits)
    }

    pub async fn releases(&self, ids: &[String]) -> Result<Vec<Release>> {
        let s = self.session(&crate::spotify::directory()).await?;
        let mut albums = Vec::new();
        for batch in ids.chunks(100) {
            let data = metadata(&s, batch, ExtensionKind::ALBUM_V4).await?;
            for id in batch {
                if let Some(a) = data
                    .get(id)
                    .and_then(|bytes| metadata::Album::parse_from_bytes(bytes).ok())
                {
                    albums.push(Release::new(id.clone(), a));
                }
            }
        }
        albums.sort_by_key(|a| std::cmp::Reverse(a.date));
        Ok(albums)
    }
}

#[tokio::test]
#[ignore = "Uses the saved Spotify session"]
async fn live_artist_profile() {
    let catalog = Catalog::default();
    for name in ["portishead", "bjork"] {
        let hits = catalog.search(&Query::parse(name)).await.unwrap();
        let profile = catalog.profile(hits.first().unwrap().0).await.unwrap();
        assert_eq!(search_key(profile.name.clone()), name);
        assert!(!profile.top.is_empty() && !profile.portrait.is_empty());
        for (collaborator, title) in profile.credits.values() {
            assert_ne!(collaborator, &profile.name);
            assert!(!title.is_empty());
        }
        let albums = catalog.releases(&profile.releases).await.unwrap();
        assert!(albums.windows(2).all(|r| r[0].date >= r[1].date));
        assert!(albums.iter().any(|r| r.kind == "Album" && r.date.0 > 0));
        let album = &albums
            .iter()
            .find(|a| !a.record.items.is_empty())
            .unwrap()
            .record;
        eprintln!(
            "{} collaborators, {} albums",
            profile.credits.len(),
            albums.iter().filter(|a| a.kind == "Album").count()
        );
        let tracks = catalog.track_details(&album.items, None).await.unwrap();
        eprintln!(
            "{} {} top tracks, {} releases, {} tracks on {}",
            profile.name,
            profile.top.len(),
            albums.len(),
            tracks.len(),
            album.name
        );
        assert!(tracks.values().all(|t| t.album == album.uri));
        assert!(!tracks.is_empty());
    }
}

impl Catalog {
    pub async fn rankings(
        &self,
    ) -> std::result::Result<[Vec<(String, String)>; 2], (&'static str, u64)> {
        const UNAVAILABLE: (&str, u64) = ("Spotify rankings are unavailable right now.", 60);
        let session = self
            .session(&crate::spotify::directory())
            .await
            .map_err(|_| UNAVAILABLE)?;
        let token = session
            .login5()
            .auth_token()
            .await
            .map_err(|_| UNAVAILABLE)?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| UNAVAILABLE)?;
        let mut rankings = [Vec::new(), Vec::new()];
        for (rows, kind) in rankings.iter_mut().zip(["artists", "tracks"]) {
            let res = client
                .get(format!(
                    "https://api.spotify.com/v1/me/top/{kind}?time_range=short_term&limit=5"
                ))
                .bearer_auth(&token.access_token)
                .send()
                .await
                .map_err(|_| UNAVAILABLE)?;
            match res.status().as_u16() {
                429 => {
                    return Err((
                        "Spotify is limiting requests. Try again later.",
                        res.headers()
                            .get("retry-after")
                            .and_then(|v| v.to_str().ok()?.parse().ok())
                            .unwrap_or(300)
                            .max(60),
                    ));
                }
                401 | 403 => return Err(("Spotify didn’t grant access to your top items.", 600)),
                200 => {}
                _ => return Err(UNAVAILABLE),
            }
            let data: serde_json::Value =
                serde_json::from_slice(&res.bytes().await.map_err(|_| UNAVAILABLE)?)
                    .map_err(|_| UNAVAILABLE)?;
            for item in data["items"].as_array().ok_or(UNAVAILABLE)? {
                let Some(uri) = item["uri"].as_str() else {
                    continue;
                };
                let Some(name) = item["name"].as_str() else {
                    continue;
                };
                if !uri.starts_with(if kind == "artists" {
                    "spotify:artist:"
                } else {
                    "spotify:track:"
                }) {
                    continue;
                }
                let label = item["artists"][0]["name"]
                    .as_str()
                    .map_or_else(|| name.to_owned(), |a| format!("{name} · {a}"));
                rows.push((uri.to_owned(), label));
            }
        }
        Ok(rankings)
    }
}

#[cfg(test)]
#[tokio::test]
#[ignore = "Uses the saved Spotify session"]
async fn live_rankings() {
    match Catalog::default().rankings().await {
        Ok(rows) => assert!(rows.iter().all(|r| r.len() <= 5)),
        Err((reason, delay)) => panic!("{reason} Retry after {delay}s"),
    }
}
