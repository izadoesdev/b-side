use futures_util::{StreamExt, stream};
use http::{
    HeaderMap, Method,
    header::{ACCEPT, CONTENT_TYPE, HeaderValue},
};
use indexmap::IndexMap;
use librespot_core::{FileId, Session, SpotifyId, cache::Cache};
use librespot_protocol::{
    extended_metadata::{BatchedEntityRequest, EntityRequest, ExtensionQuery},
    extension_kind::ExtensionKind,
    metadata,
    playlist4_external::{MetaItem, SelectedListContent},
};
use prost::Message;
use protobuf::Message as _;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

mod actions;
mod catalog;
pub use actions::{Edit, edit};
pub use catalog::{Catalog, Hits, Profile, Query, Release};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize, Serialize, Default, Clone, PartialEq)]
pub struct Album {
    pub uri: String,
    pub name: String,
    pub artist: String,
    pub cover: String,
    pub tracks: usize,
    pub items: Vec<String>,
    pub revision: Vec<u8>,
    #[serde(default)]
    pub writable: bool,
}

impl Album {
    pub fn can_play(&self) -> bool {
        // Newly liked albums can have credits before the first track-list sync.
        self.tracks > 0
            || !self.items.is_empty()
            || self.uri.starts_with("spotify:album:") && !self.artist.is_empty()
    }
}

#[derive(Deserialize, Serialize, Default, Clone, PartialEq)]
pub struct Song {
    pub name: String,
    pub artist: String,
    pub duration: u32,
    pub album: String,
    pub album_name: String,
    pub album_artist: String,
    pub cover: String,
}
#[derive(Deserialize, Serialize, Default, Clone, PartialEq)]
pub struct Library {
    pub albums: Vec<Album>,
    pub saved: usize,
    pub from_likes: usize,
    pub playlists: Vec<Album>,
    pub liked: String,
    pub likes: Vec<String>,
    #[serde(skip)]
    liked_count: usize,
    pub songs: HashMap<String, Song>,
    checked: u64,
    #[serde(default)]
    pub partial: bool,
    #[serde(skip)]
    pub song_search: IndexMap<String, String>,
    #[serde(skip)]
    pub liked_rows: Vec<usize>,
    #[serde(skip)]
    pub playlist_search: Vec<String>,
    #[serde(skip)]
    pub album_search: Vec<String>,
    #[serde(skip)]
    pub by_title: Vec<usize>,
    #[serde(skip)]
    pub by_artist: Vec<usize>,
}
// librespot ships collection2v2.proto but does not export its generated types.
#[derive(Message)]
struct Request {
    #[prost(string, tag = "1")]
    user: String,
    #[prost(string, tag = "2")]
    set: String,
    #[prost(string, tag = "3")]
    token: String,
    #[prost(int32, tag = "4")]
    limit: i32,
}
#[derive(Message)]
struct Page {
    #[prost(message, repeated, tag = "1")]
    items: Vec<Item>,
    #[prost(string, tag = "2")]
    next: String,
}
#[derive(Message)]
struct Item {
    #[prost(string, tag = "1")]
    uri: String,
    #[prost(int64, tag = "2")]
    added: i64,
    #[prost(bool, tag = "3")]
    removed: bool,
}

fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn image(data: &metadata::Album, width: i32) -> String {
    data.cover_group
        .get_or_default()
        .image
        .iter()
        .chain(&data.cover)
        .filter(|c| !c.file_id().is_empty())
        .min_by_key(|c| (c.width() - width).abs())
        .map(|c| format!("https://i.scdn.co/image/{}", FileId::from(c)))
        .unwrap_or_default()
}
fn artists(data: &[metadata::Artist]) -> String {
    data.iter().map(|a| a.name()).collect::<Vec<_>>().join(", ")
}
fn album(uri: String, data: metadata::Album) -> Album {
    let items: Vec<_> = data
        .disc
        .iter()
        .flat_map(|disc| &disc.track)
        .filter_map(|t| SpotifyId::from_raw(t.gid()).ok())
        .map(|id| format!("spotify:track:{}", id.to_base62()))
        .collect();
    Album {
        uri,
        name: data.name().into(),
        artist: artists(&data.artist),
        cover: image(&data, 640),
        tracks: items.len(),
        items,
        ..Default::default()
    }
}
fn song(t: metadata::Track) -> Song {
    let a = t.album.get_or_default();
    Song {
        name: t.name().into(),
        artist: artists(&t.artist),
        duration: t.duration().max(0) as u32,
        album: SpotifyId::from_raw(a.gid())
            .map(|id| format!("spotify:album:{}", id.to_base62()))
            .unwrap_or_default(),
        album_name: a.name().into(),
        album_artist: artists(&a.artist),
        cover: image(a, 300),
    }
}

fn episode(t: metadata::Episode) -> Song {
    let show = t.show.get_or_default();
    let cover = t
        .cover_image
        .get_or_default()
        .image
        .iter()
        .chain(&show.cover_image.get_or_default().image)
        .filter(|i| !i.file_id().is_empty())
        .min_by_key(|i| (i.width() - 300).abs())
        .map(|i| format!("https://i.scdn.co/image/{}", FileId::from(i)))
        .unwrap_or_default();
    Song {
        name: t.name().into(),
        artist: show.name().into(),
        duration: t.duration().max(0) as u32,
        cover,
        ..Default::default()
    }
}

fn local_song(uri: &str) -> Option<Song> {
    let librespot_core::SpotifyUri::Local {
        artist,
        album_title,
        track_title,
        duration,
    } = librespot_core::SpotifyUri::from_uri(uri).ok()?
    else {
        return None;
    };
    let label = |s: String| s.replace('+', " ");
    Some(Song {
        name: label(track_title),
        artist: label(artist),
        album_name: label(album_title),
        duration: duration.as_millis().min(u32::MAX as u128) as u32,
        ..Default::default()
    })
}

fn collection_headers() -> HeaderMap {
    let content_type = HeaderValue::from_static("application/vnd.collection-v2.spotify.proto");
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, content_type.clone());
    headers.insert(CONTENT_TYPE, content_type);
    headers
}

async fn collection(session: &Session) -> Result<Vec<Item>> {
    let mut query = Request {
        user: session.username(),
        set: "collection".into(),
        token: String::new(),
        limit: 500,
    };
    let headers = collection_headers();
    let mut items = Vec::new();
    let mut tokens = HashSet::new();
    loop {
        let bytes = session
            .spclient()
            .request(
                &Method::POST,
                "/collection/v2/paging",
                Some(headers.clone()),
                Some(&query.encode_to_vec()),
            )
            .await
            .map_err(|_| "Couldn’t refresh your collection")?;
        let page = Page::decode(bytes).map_err(|_| "Couldn’t read the library page")?;
        items.extend(page.items.into_iter().filter(|i| !i.removed));
        if page.next.is_empty() {
            break;
        }
        if !tokens.insert(page.next.clone()) {
            return Err("Incomplete Spotify collection");
        }
        query.token = page.next;
    }
    items.sort_by_key(|i| std::cmp::Reverse(i.added));
    Ok(items)
}

fn playlist(uri: String, meta: &MetaItem, user: &str) -> Album {
    let attr = meta.attributes.get_or_default();
    #[cfg(test)]
    if attr.name().is_empty() {
        eprintln!("Missing playlist name, status {}", meta.status_code());
    }
    let cover = attr
        .picture_size
        .iter()
        .filter(|s| s.url().starts_with("https://"))
        .min_by_key(|s| match s.target_name() {
            "large" => 0,
            "default" => 1,
            _ => 2,
        })
        .map(|s| s.url().to_owned())
        .or_else(|| {
            (attr.picture().len() == 20).then(|| {
                format!(
                    "https://i.scdn.co/image/{}",
                    FileId::from_raw(attr.picture())
                )
            })
        })
        .unwrap_or_default();
    Album {
        uri,
        name: if attr.name().is_empty() {
            "Unavailable playlist".into()
        } else {
            attr.name().into()
        },
        cover,
        tracks: meta.length().max(0) as usize,
        revision: meta.revision().to_vec(),
        writable: !attr.deleted_by_owner()
            && matches!(meta.status_code(), 0 | 200..=299)
            && meta
                .capabilities
                .get_or_default()
                .can_edit_items
                .unwrap_or(!user.is_empty() && user == meta.owner_username()),
        ..Default::default()
    }
}

async fn list(session: &Session, id: Option<&str>) -> Result<(Vec<Album>, Vec<String>)> {
    let user = session.username();
    let mut tracks = Vec::new();
    let mut offset = 0;
    let mut revision = None;
    let mut rows = Vec::new();
    loop {
        let bytes = if let Some(id) = id {
            session
                .spclient()
                .request(
                    &Method::GET,
                    &format!("/playlist/v2/playlist/{id}?from={offset}&length=1000"),
                    None,
                    None,
                )
                .await
        } else {
            session.spclient().get_rootlist(offset, Some(500)).await
        }
        .map_err(|_| "Couldn’t refresh playlists")?;
        let page =
            SelectedListContent::parse_from_bytes(&bytes).map_err(|_| "Couldn’t read playlist")?;
        if revision
            .as_ref()
            .is_some_and(|old: &Vec<u8>| old != page.revision())
        {
            return Err("Playlist changed during sync");
        }
        revision = Some(page.revision().to_vec());
        let data = page.contents.get_or_default();
        if data.pos() as usize != offset {
            return Err("Playlist page out of order");
        }
        for (i, item) in data.items.iter().enumerate() {
            if id.is_some() {
                tracks.push(item.uri().into());
            } else if let Some(uri) =
                crate::spotify::uri(item.uri()).filter(|s| s.starts_with("spotify:playlist:"))
            {
                let meta = data.meta_items.get(i).ok_or("Missing playlist details")?;
                rows.push(playlist(uri, meta, &user));
            }
        }
        offset += data.items.len();
        if !data.truncated() && offset >= page.length().max(0) as usize {
            break;
        }
        if data.items.is_empty() {
            return Err("Incomplete playlist");
        }
    }
    Ok((rows, tracks))
}

async fn metadata(
    session: &Session,
    uris: &[String],
    kind: ExtensionKind,
) -> Result<HashMap<String, Vec<u8>>> {
    let request = BatchedEntityRequest {
        entity_request: uris
            .iter()
            .map(|uri| EntityRequest {
                entity_uri: uri.clone(),
                query: vec![ExtensionQuery {
                    extension_kind: kind.into(),
                    ..Default::default()
                }],
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let data = session
        .spclient()
        .get_extended_metadata(request)
        .await
        .map_err(|_| "Couldn’t load Spotify details")?;
    Ok(data
        .extended_metadata
        .into_iter()
        .flat_map(|m| m.extension_data)
        .filter_map(|e| {
            // An unavailable episode is a valid, cacheable result, not a failed sync.
            if kind == ExtensionKind::EPISODE_V4
                && matches!(e.header.get_or_default().status_code, 403 | 404 | 451)
            {
                return Some((e.entity_uri, Vec::new()));
            }
            let bytes = e.extension_data.into_option()?;
            Some((e.entity_uri, bytes.value))
        })
        .collect())
}

fn tracks(entries: HashMap<String, Vec<u8>>) -> impl Iterator<Item = (String, Song)> {
    entries.into_iter().filter_map(|(uri, bytes)| {
        let track = metadata::Track::parse_from_bytes(&bytes).ok()?;
        Some((uri, song(track)))
    })
}

pub fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    // A foreground lookup and the background batch can finish together.
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = path.with_extension(format!("{}.{serial}.tmp", std::process::id()));
    let bytes = serde_json::to_vec(value).map_err(|_| "Couldn’t encode library")?;
    let result = std::fs::write(&file, bytes)
        .and_then(|()| std::fs::rename(&file, path))
        .map_err(|_| "Couldn’t save library");
    if result.is_err() {
        let _ = std::fs::remove_file(file);
    }
    result
}

pub(crate) fn search_key(mut text: String) -> String {
    if text.is_ascii() {
        text.make_ascii_lowercase();
        return text;
    }
    let nfd = icu_normalizer::DecomposingNormalizerBorrowed::new_nfd();
    nfd.normalize_iter(text.chars())
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            '’' | '‘' => '\'',
            '–' | '—' | '‑' => '-',
            _ => c,
        })
        .collect()
}

pub(crate) fn matcher(query: &str) -> impl Fn(&str) -> bool + '_ {
    let terms: Vec<_> = query
        .split_whitespace()
        .map(memchr::memmem::Finder::new)
        .collect();
    move |text| {
        terms
            .iter()
            .all(|word| word.find(text.as_bytes()).is_some())
    }
}

impl Song {
    pub fn search_key(&self) -> String {
        search_key(format!("{} {} {}", self.name, self.artist, self.album_name))
    }
}

impl Library {
    pub fn replaces(&self, old: Option<&Self>) -> bool {
        let Some(old) = old else { return true };
        if self.liked != old.liked {
            return true;
        }
        (!self.partial || old.partial) && self != old
    }

    pub(crate) fn index(&mut self) {
        self.index_albums();
        self.index_tracks();
    }

    fn index_albums(&mut self) {
        self.album_search = self
            .albums
            .iter()
            .map(|a| search_key(format!("{} {}", a.artist, a.name)))
            .collect();
        self.by_title = (0..self.albums.len()).collect();
        self.by_artist.clone_from(&self.by_title);
        self.by_title
            .sort_by_cached_key(|&i| self.albums[i].name.to_lowercase());
        self.by_artist
            .sort_by(|&i, &j| self.album_search[i].cmp(&self.album_search[j]));
    }

    pub fn is_liked(&self, uri: &str) -> bool {
        self.song_search
            .get_index_of(uri)
            .is_some_and(|row| row < self.liked_count)
    }

    fn index_tracks(&mut self) {
        self.playlist_search = self
            .playlists
            .iter()
            .map(|a| search_key(format!("{} {}", a.name, a.artist)))
            .collect();
        // Likes occupy the first unique rows. Repeated tracks share one key and one search string.
        self.song_search.clear();
        self.song_search.reserve(self.songs.len());
        let insert = |index: &mut IndexMap<String, String>, uri: &String| {
            let entry = index.entry(uri.clone());
            let row = entry.index();
            entry.or_insert_with(|| {
                self.songs
                    .get(uri)
                    .map(Song::search_key)
                    .unwrap_or_default()
            });
            row
        };
        self.liked_rows = self
            .likes
            .iter()
            .map(|uri| insert(&mut self.song_search, uri))
            .collect();
        self.liked_count = self.song_search.len();
        for album in self.playlists.iter().chain(&self.albums[..self.saved]) {
            for uri in &album.items {
                insert(&mut self.song_search, uri);
            }
        }
    }

    pub fn covers(&self) -> impl Iterator<Item = &str> {
        self.albums
            .iter()
            .take(12)
            .chain(&self.playlists)
            .chain(self.albums.iter().skip(12))
            .map(|a| &a.cover)
            .chain(self.songs.values().map(|s| &s.cover))
            .filter(|url| !url.is_empty())
            .map(String::as_str)
    }

    pub fn cached(dir: &Path) -> Option<Self> {
        let data = std::fs::read(dir.join("library.json")).ok()?;
        let mut value: Self = serde_json::from_slice(&data).ok()?;
        if value.saved > value.from_likes || value.from_likes > value.albums.len() {
            return None;
        }
        value.index();
        Some(value)
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        save_json(&dir.join("library.json"), self)
    }

    pub(crate) fn reindex_after_edit(&mut self) {
        if self.group_albums() {
            self.index_albums();
        }
        self.index_tracks();
    }

    // Reusing a release at the same position also preserves its search and sort keys.
    fn group_albums(&mut self) -> bool {
        let mut changed = self.album_search.len() != self.albums.len();
        let mut previous: HashMap<_, _> = self
            .albums
            .drain(self.saved..)
            .zip(self.saved..)
            .map(|(a, i)| (a.uri.clone(), (i, a)))
            .collect();
        let mut seen: HashSet<String> = self.albums.iter().map(|a| a.uri.clone()).collect();
        let mut add = |albums: &mut Vec<Album>, uri: &String| {
            let Some(t) = self.songs.get(uri) else { return };
            if t.album.is_empty() || !seen.insert(t.album.clone()) {
                return;
            }
            if let Some((before, release)) = previous.remove(&t.album) {
                changed |= before != albums.len();
                albums.push(release);
                return;
            }
            changed = true;
            albums.push(Album {
                uri: t.album.clone(),
                name: t.album_name.clone(),
                artist: if t.album_artist.is_empty() {
                    t.artist.clone()
                } else {
                    t.album_artist.clone()
                },
                cover: t.cover.clone(),
                ..Default::default()
            });
        };
        for uri in &self.likes {
            add(&mut self.albums, uri)
        }
        self.from_likes = self.albums.len();
        for p in &mut self.playlists {
            for uri in &p.items {
                add(&mut self.albums, uri)
            }
            if p.cover.is_empty() {
                p.cover = p
                    .items
                    .iter()
                    .filter_map(|uri| self.songs.get(uri))
                    .find(|t| !t.cover.is_empty())
                    .map(|t| t.cover.clone())
                    .unwrap_or_default();
            }
        }
        changed || !previous.is_empty()
    }
}

pub const SIGN_IN: &str = "Sign in to Spotify to access your library";

pub async fn sign_in(dir: &Path) -> Result<()> {
    let client = librespot_oauth::DeviceAuthClientBuilder::new(
        &librespot_core::SessionConfig::default().client_id,
        vec![
            "streaming",
            "user-library-read",
            "user-top-read",
            "user-library-modify",
            "playlist-read-private",
            "playlist-read-collaborative",
            "playlist-modify-public",
            "playlist-modify-private",
        ],
    )
    .build()
    .map_err(|_| SIGN_IN)?;
    let auth = client
        .request_device_code_async()
        .await
        .map_err(|_| SIGN_IN)?;
    let url = auth
        .verification_uri_complete()
        .filter(|u| {
            u.starts_with("https://spotify.com/pair?")
                || u.starts_with("https://www.spotify.com/pair?")
        })
        .ok_or(SIGN_IN)?;
    if !std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .is_ok_and(|s| s.success())
    {
        return Err(SIGN_IN);
    }
    let token = client
        .poll_for_token_async(&auth)
        .await
        .map_err(|_| SIGN_IN)?;
    let session = connect_with(
        dir,
        Some(librespot_core::authentication::Credentials::with_access_token(token.access_token)),
    )
    .await?;
    session.shutdown();
    Ok(())
}

pub(crate) async fn connect(dir: &Path) -> Result<Session> {
    connect_with(dir, None).await
}

async fn connect_with(
    dir: &Path,
    supplied: Option<librespot_core::authentication::Credentials>,
) -> Result<Session> {
    let cache =
        Cache::new(Some(dir.join("session")), None, None, None).map_err(|_| "Cache unavailable")?;
    let credentials = supplied.or_else(|| cache.credentials()).ok_or(SIGN_IN)?;
    let session = Session::new(Default::default(), Some(cache));
    session
        .connect(credentials, true)
        .await
        .map_err(|_| "Couldn’t connect to your library")?;
    Ok(session)
}

// Album.items owns disc order. Supplemental songs never enter the user's saved library.
struct TrackList {
    file: PathBuf,
    extra: HashMap<String, Song>,
    missing: Vec<String>,
}
pub(crate) fn album_file(uri: &str) -> Option<String> {
    let id = uri
        .strip_prefix("spotify:album:")
        .and_then(|id| SpotifyId::from_base62(id).ok())?;
    Some(format!("{}.json", id.to_base16()))
}
fn track_list(dir: &Path, album: &Album, library: &Library) -> Result<TrackList> {
    let file = dir
        .join("albums")
        .join(album_file(&album.uri).ok_or("Invalid album ID")?);
    let mut needed: HashSet<_> = album
        .items
        .iter()
        .filter(|uri| !library.songs.contains_key(*uri))
        .collect();
    let mut extra = HashMap::new();
    if !needed.is_empty()
        && let Ok(bytes) = std::fs::read(&file)
    {
        extra = serde_json::from_slice(&bytes).unwrap_or_default();
        extra.retain(|uri: &String, t: &mut Song| {
            t.album == album.uri && !t.name.is_empty() && needed.remove(uri)
        });
    }
    Ok(TrackList {
        file,
        extra,
        missing: needed.into_iter().cloned().collect(),
    })
}

async fn fill_tracks(session: &Session, albums: &mut HashMap<String, TrackList>) -> Result<usize> {
    let ids: Vec<_> = albums
        .values()
        .flat_map(|a| a.missing.iter().cloned())
        .collect();
    let mut batches = stream::iter(
        ids.chunks(100)
            .map(|batch| metadata(session, batch, ExtensionKind::TRACK_V4))
            .collect::<Vec<_>>(),
    )
    .buffer_unordered(3);
    let mut added = 0;
    while let Some(result) = batches.next().await {
        for (uri, song) in tracks(result?) {
            if !song.name.is_empty()
                && let Some(album) = albums.get_mut(&song.album)
                && album.missing.contains(&uri)
            {
                album.extra.insert(uri, song);
                added += 1;
            }
        }
    }
    Ok(added)
}

pub async fn album_tracks(
    dir: &Path,
    album: &Album,
    library: &Library,
) -> Result<HashMap<String, Song>> {
    let list = track_list(dir, album, library)?;
    if list.missing.is_empty() {
        return Ok(list.extra);
    }
    let session = connect(dir).await?;
    let mut pending = HashMap::from([(album.uri.clone(), list)]);
    let result = fill_tracks(&session, &mut pending).await;
    session.shutdown();
    result?;
    let list = pending.remove(&album.uri).unwrap();
    if std::fs::create_dir_all(dir.join("albums")).is_ok() {
        let _ = save_json(&list.file, &list.extra);
    }
    Ok(list.extra)
}

// Keep just one batch of supplemental metadata resident. A cancelled warmup
// resumes from the last atomic per-album save on the next run.
pub async fn warm_albums(dir: &Path, library: &Arc<Library>) -> Result<usize> {
    std::fs::create_dir_all(dir.join("albums")).map_err(|_| "Couldn’t cache track lists")?;
    let mut session: Option<Session> = None;
    let mut added = 0;
    let result = async {
        for start in (0..library.albums.len()).step_by(64) {
            // Keep disk reads and JSON parsing off the single playback event worker.
            let library = library.clone();
            let root = dir.to_owned();
            let mut pending = tokio::task::spawn_blocking(move || {
                let mut pending = HashMap::new();
                for record in library.albums[start..].iter().take(64) {
                    let list = track_list(&root, record, &library)?;
                    if !list.missing.is_empty() {
                        pending.insert(record.uri.clone(), list);
                    }
                }
                Result::Ok(pending)
            })
            .await
            .map_err(|_| "Couldn’t read cached track lists")??;
            if pending.is_empty() {
                continue;
            }
            if session.is_none() {
                session = Some(connect(dir).await?);
            }
            added += fill_tracks(session.as_ref().unwrap(), &mut pending).await?;
            for list in pending.values() {
                save_json(&list.file, &list.extra)?;
            }
        }
        Ok(added)
    }
    .await;
    if let Some(session) = session {
        session.shutdown();
    }
    result
}

pub async fn load(catalog: &Catalog, dir: &Path, old: Option<&Library>) -> Result<Library> {
    sync(&catalog.session(dir).await?, old).await
}

async fn sync(session: &Session, old: Option<&Library>) -> Result<Library> {
    let liked = format!("spotify:user:{}:collection", session.username());
    let old = old.filter(|o| o.liked == liked);
    let (items, (mut playlists, _)) = tokio::try_join!(collection(session), list(session, None))?;
    let mut library = Library {
        liked,
        ..Default::default()
    };
    let mut album_uris = Vec::new();
    for i in items {
        if i.uri.starts_with("spotify:album:") {
            album_uris.push(i.uri)
        } else if i.uri.starts_with("spotify:track:") || i.uri.starts_with("spotify:local:") {
            library.likes.push(i.uri)
        }
    }
    for batch in album_uris.chunks(100) {
        let mut details = metadata(session, batch, ExtensionKind::ALBUM_V4).await?;
        for uri in batch {
            let release = details
                .remove(uri)
                .and_then(|v| metadata::Album::parse_from_bytes(&v).ok())
                .map(|data| album(uri.clone(), data))
                .unwrap_or_else(|| {
                    library.partial = true;
                    old.and_then(|o| o.albums.iter().find(|a| &a.uri == uri))
                        .cloned()
                        .unwrap_or_else(|| Album {
                            uri: uri.clone(),
                            name: "Unavailable album".into(),
                            ..Default::default()
                        })
                });
            library.albums.push(release);
        }
    }
    library.saved = library.albums.len();
    let prior = old
        .map(|o| {
            o.playlists
                .iter()
                .map(|p| (p.uri.as_str(), p))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    let mut requests = stream::iter(
        playlists
            .iter_mut()
            .map(|p| {
                let previous = prior.get(p.uri.as_str()).copied();
                async move {
                    if let Some(cached) = previous
                        && !p.revision.is_empty()
                        && p.revision == cached.revision
                        && p.tracks == cached.items.len()
                    {
                        p.items = cached.items.clone();
                        return true;
                    }
                    if p.tracks == 0 {
                        return true;
                    }
                    match list(session, p.uri.strip_prefix("spotify:playlist:")).await {
                        Ok((_, tracks)) => {
                            p.items = tracks;
                            p.tracks = p.items.len();
                            true
                        }
                        Err(_) => {
                            if let Some(cached) = previous {
                                p.items = cached.items.clone();
                            }
                            p.revision.clear();
                            false
                        }
                    }
                }
            })
            .collect::<Vec<_>>(),
    )
    .buffer_unordered(4);
    while let Some(ok) = requests.next().await {
        library.partial |= !ok
    }
    drop(requests);
    library.playlists = playlists;
    let mut needed = HashSet::new();
    let mut missing = Vec::new();
    let mut episodes = Vec::new();
    let fresh = old.is_some_and(|o| !o.partial && timestamp().saturating_sub(o.checked) < 86400);
    for uri in library.likes.iter().chain(
        library
            .albums
            .iter()
            .chain(&library.playlists)
            .flat_map(|a| &a.items),
    ) {
        if !needed.insert(uri.as_str()) {
            continue;
        }
        if let Some(song) = old.and_then(|o| o.songs.get(uri)) {
            library.songs.insert(uri.clone(), song.clone());
            if fresh {
                continue;
            }
        }
        if uri.starts_with("spotify:track:") {
            missing.push(uri.clone());
        } else if uri.starts_with("spotify:episode:") {
            episodes.push(uri.clone());
        } else if let Some(song) = local_song(uri) {
            library.songs.insert(uri.clone(), song);
        }
    }
    #[cfg(test)]
    eprintln!(
        "{} saved, {} liked, {} playlists ({} entries vs {} expected), {} unique, {} to resolve",
        library.saved,
        library.likes.len(),
        library.playlists.len(),
        library
            .playlists
            .iter()
            .map(|p| p.items.len())
            .sum::<usize>(),
        library.playlists.iter().map(|p| p.tracks).sum::<usize>(),
        needed.len(),
        missing.len()
    );
    for batch in episodes.chunks(100) {
        let Ok(entries) = metadata(session, batch, ExtensionKind::EPISODE_V4).await else {
            library.partial = true;
            continue;
        };
        for (uri, bytes) in entries {
            if bytes.is_empty() {
                library.songs.insert(uri, Song::default());
            } else if let Ok(data) = metadata::Episode::parse_from_bytes(&bytes) {
                library.songs.insert(uri, episode(data));
            }
        }
    }
    let mut batches = stream::iter(
        missing
            .chunks(100)
            .map(|batch| metadata(session, batch, ExtensionKind::TRACK_V4))
            .collect::<Vec<_>>(),
    )
    .buffer_unordered(4);
    while let Some(batch) = batches.next().await {
        let Ok(entries) = batch else {
            library.partial = true;
            continue;
        };
        library.songs.extend(tracks(entries));
    }
    if library.songs.is_empty() && !needed.is_empty() {
        return Err("Couldn’t load track details");
    }
    library.partial |= library.songs.len() < needed.len();
    library.checked = if fresh {
        old.unwrap().checked
    } else {
        timestamp()
    };
    library.group_albums();
    // Resolve album credits, artwork and disc order once, even for albums
    // discovered through more than one track or playlist.
    let prior: HashMap<_, _> = old
        .into_iter()
        .flat_map(|o| &o.albums)
        .filter(|a| fresh && a.tracks > 0)
        .map(|a| (a.uri.as_str(), a))
        .collect();
    let mut lookup = HashMap::new();
    let mut pending = Vec::new();
    for (index, a) in library.albums.iter_mut().enumerate().skip(library.saved) {
        if let Some(cached) = prior.get(a.uri.as_str()) {
            *a = (*cached).clone();
        } else {
            lookup.insert(a.uri.clone(), index);
            pending.push(a.uri.clone());
        }
    }
    let mut album_batches = stream::iter(
        pending
            .chunks(100)
            .map(|batch| metadata(session, batch, ExtensionKind::ALBUM_V4))
            .collect::<Vec<_>>(),
    )
    .buffer_unordered(3);
    while let Some(batch) = album_batches.next().await {
        let Ok(entries) = batch else {
            library.partial = true;
            continue;
        };
        for (uri, bytes) in entries {
            if let Some(&i) = lookup.get(&uri)
                && let Ok(data) = metadata::Album::parse_from_bytes(&bytes)
                && !data.name().is_empty()
            {
                let cover = image(&data, 300);
                let mut release = album(uri, data);
                if !cover.is_empty() {
                    release.cover = cover
                }
                library.albums[i] = release;
            }
        }
    }
    for a in &mut library.albums {
        if a.name.is_empty() {
            a.name = "Unavailable album".into();
        }
    }
    tokio::task::spawn_blocking(move || {
        library.index();
        library
    })
    .await
    .map_err(|_| "Couldn’t index library")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_collections_have_no_play_action_but_partial_metadata_stays_playable() {
        let mut list = Album {
            uri: "spotify:playlist:empty".into(),
            name: "Road trip".into(),
            writable: true,
            ..Album::default()
        };
        assert!(!list.can_play());
        list.tracks = 1;
        assert!(list.can_play());
        list.tracks = 0;
        list.items.push("spotify:track:one".into());
        assert!(list.can_play());

        let mut album = Album {
            uri: "spotify:album:one".into(),
            ..Album::default()
        };
        assert!(!album.can_play());
        album.artist = "Band".into();
        assert!(album.can_play());
    }

    #[test]
    fn song_index_keeps_like_order_and_searches_alternate_spellings() {
        let mut lib = Library {
            likes: vec!["two".into(), "one".into(), "two".into()],
            ..Library::default()
        };
        lib.playlists.push(Album {
            items: vec!["one".into(), "three".into()],
            ..Album::default()
        });
        lib.songs.insert(
            "two".into(),
            Song {
                name: "Déjà vu".into(),
                artist: "D’Angelo".into(),
                ..Song::default()
            },
        );
        lib.index();
        assert!(
            lib.song_search
                .keys()
                .map(String::as_str)
                .eq(["two", "one", "three"])
        );
        assert!(lib.is_liked("one") && !lib.is_liked("three"));
        assert_eq!(lib.liked_rows, [0, 1, 0]);
        assert!(matcher("d'angelo deja")(&lib.song_search[0]));
        assert!(!matcher("deja missing")(&lib.song_search[0]));
        assert_eq!(search_key("de\u{301}ja\u{300}".into()), "deja");
        assert_eq!(
            search_key("أغنية – محمد".into()),
            search_key("أغنية - محمد".into())
        );
        lib.likes.clear();
        lib.index_tracks();
        assert!(lib.liked_rows.is_empty() && !lib.song_search.contains_key("two"));
        assert!(lib.song_search.contains_key("one") && !lib.is_liked("one"));
    }

    #[test]
    fn album_indexes_follow_library_reordering_and_removal() {
        let mut lib = Library::default();
        for (artist, name) in [("Arlo", "Blue"), ("beth", "Alone"), ("Arlo", "again")] {
            lib.albums.push(Album {
                artist: artist.into(),
                name: name.into(),
                ..Album::default()
            });
        }
        lib.index();
        assert_eq!(lib.by_artist, [2, 0, 1]);
        assert_eq!(lib.by_title, [2, 1, 0]);
        lib.albums.swap_remove(0);
        lib.index();
        assert_eq!(lib.album_search, ["arlo again", "beth alone"]);
        assert_eq!(lib.by_artist, [0, 1]);
        assert_eq!(lib.by_title, [0, 1]);
    }

    #[test]
    fn regrouping_detects_reordered_or_removed_albums() {
        let mut lib = Library::default();
        for key in ["a", "b"] {
            lib.likes.push(key.into());
            lib.songs.insert(
                key.into(),
                Song {
                    album: key.into(),
                    album_name: key.into(),
                    ..Song::default()
                },
            );
        }
        lib.reindex_after_edit();
        assert!(!lib.group_albums());
        lib.likes.reverse();
        lib.reindex_after_edit();
        assert_eq!(lib.by_title, [1, 0]);
        assert!(!lib.group_albums());
        lib.likes.pop();
        lib.reindex_after_edit();
        assert_eq!(lib.album_search, [" b"]);
        assert_eq!(lib.by_title, [0]);
    }

    #[test]
    fn playlist_permissions_override_ownership_and_old_caches_are_read_only() {
        let mut meta = MetaItem::new();
        meta.attributes
            .mut_or_insert_default()
            .set_name("Road trip".into());
        meta.set_owner_username("me".into());
        let row = |meta: &MetaItem| {
            playlist("spotify:playlist:0000000000000000000001".into(), meta, "me")
        };
        assert!(row(&meta).writable);
        meta.capabilities
            .mut_or_insert_default()
            .set_can_edit_items(false);
        assert!(!row(&meta).writable);
        meta.set_owner_username("other".into());
        assert!(!row(&meta).writable);
        meta.capabilities
            .mut_or_insert_default()
            .set_can_edit_items(true);
        assert!(row(&meta).writable);
        let mut old = serde_json::to_value(row(&meta)).unwrap();
        old.as_object_mut().unwrap().remove("writable");
        assert!(!serde_json::from_value::<Album>(old).unwrap().writable);
        meta.attributes
            .mut_or_insert_default()
            .set_deleted_by_owner(true);
        assert!(!row(&meta).writable);
    }

    #[tokio::test]
    async fn album_cache_fills_only_missing_songs_in_disc_order_offline() {
        let dir = std::env::temp_dir().join(format!("needle-album-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("albums")).unwrap();
        let id = SpotifyId { id: 42 };
        let disc = |ids: &[u128]| metadata::Disc {
            track: ids
                .iter()
                .map(|id| {
                    let mut t = metadata::Track::new();
                    t.set_gid(id.to_be_bytes().to_vec());
                    t
                })
                .collect(),
            ..Default::default()
        };
        let release = album(
            format!("spotify:album:{}", id.to_base62()),
            metadata::Album {
                disc: vec![disc(&[2, 1]), disc(&[3, 2])],
                ..Default::default()
            },
        );
        let song = |name: &str| Song {
            name: name.into(),
            album: release.uri.clone(),
            ..Default::default()
        };
        let uri = |id| format!("spotify:track:{}", SpotifyId { id }.to_base62());
        let mut library = Library {
            likes: vec![uri(1)],
            songs: HashMap::from([(uri(1), song("Liked"))]),
            ..Default::default()
        };
        library.index();
        let file = dir.join("albums").join(format!("{}.json", id.to_base16()));
        let mut cached = HashMap::from([
            (uri(1), song("Stale")),
            (uri(2), song("Intro")),
            (uri(3), song("Finale")),
            (uri(4), song("Removed")),
        ]);
        save_json(&file, &cached).unwrap();
        library.albums = vec![release.clone()];
        let mut library = Arc::new(library);
        assert_eq!(warm_albums(&dir, &library).await.unwrap(), 0);
        let library = Arc::get_mut(&mut library).unwrap();
        let extra = album_tracks(&dir, &release, library).await.unwrap();
        assert_eq!(extra.len(), 2);
        let names: Vec<_> = release
            .items
            .iter()
            .map(|uri| {
                library
                    .songs
                    .get(uri)
                    .or_else(|| extra.get(uri))
                    .unwrap()
                    .name
                    .as_str()
            })
            .collect();
        assert_eq!(names, ["Intro", "Liked", "Finale", "Intro"]);
        assert!(library.song_search.keys().eq([&uri(1)]));
        cached.get_mut(&uri(2)).unwrap().album.clear();
        save_json(&file, &cached).unwrap();
        assert!(album_tracks(&dir, &release, library).await.is_err());
        library.songs.extend(extra);
        assert!(
            album_tracks(&dir, &release, library)
                .await
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn albums_are_unique_but_playlists_keep_their_order_and_repeats() {
        let mut lib = Library {
            albums: vec![Album {
                uri: "a".into(),
                ..Default::default()
            }],
            saved: 1,
            likes: vec!["live".into(), "studio".into()],
            playlists: vec![Album {
                uri: "list".into(),
                items: vec!["studio".into(), "bonus".into(), "studio".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        for (id, album) in [("live", "a"), ("studio", "b"), ("bonus", "c")] {
            lib.songs.insert(
                id.into(),
                Song {
                    name: id.into(),
                    album: album.into(),
                    artist: "Band".into(),
                    ..Default::default()
                },
            );
        }
        lib.group_albums();
        lib.index();
        assert_eq!((lib.saved, lib.from_likes, lib.albums.len()), (1, 2, 3));
        assert_eq!(lib.albums[2].uri, "c");
        assert!(
            lib.song_search
                .keys()
                .map(String::as_str)
                .eq(["live", "studio", "bonus"])
        );
        assert_eq!(lib.playlists[0].items, ["studio", "bonus", "studio"]);
        assert!(lib.song_search["bonus"].contains("bonus band"));
    }

    #[tokio::test]
    async fn cached_library_survives_failed_and_incomplete_refreshes() {
        let dir = std::env::temp_dir().join(format!("needle-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut lib = Library {
            liked: "user".into(),
            likes: vec!["track".into()],
            ..Default::default()
        };
        lib.save(&dir).unwrap();
        let cached = Library::cached(&dir).unwrap();
        assert!(cached.is_liked("track"));
        assert!(
            load(&Catalog::default(), &dir, Some(&cached))
                .await
                .is_err()
        );
        lib.partial = true;
        lib.likes.clear();
        assert!(!lib.replaces(Some(&cached)));
        assert!(Library::cached(&dir).unwrap().is_liked("track"));
        lib.partial = false;
        assert!(lib.replaces(Some(&cached)));
        lib.save(&dir).unwrap();
        let refreshed = Library::cached(&dir).unwrap();
        assert!(refreshed.song_search.is_empty());
        assert!(!refreshed.is_liked("track"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[tokio::test]
    #[ignore = "Needs a signed-in library with a partially known release"]
    async fn opening_an_album_fills_the_track_list_and_reuses_it_offline() {
        let dir = crate::spotify::directory();
        let lib = Library::cached(&dir).unwrap();
        let record = lib
            .albums
            .iter()
            .find(|a| a.items.len() >= 8 && a.items.iter().any(|id| !lib.songs.contains_key(id)))
            .unwrap();
        let start = std::time::Instant::now();
        let extra = album_tracks(&dir, record, &lib).await.unwrap();
        eprintln!(
            "Album opened in {:?}, {} supplemental tracks",
            start.elapsed(),
            extra.len()
        );
        assert!(record.items.iter().all(|id| {
            lib.songs
                .get(id)
                .or_else(|| extra.get(id))
                .is_some_and(|s| !s.name.is_empty())
        }));
        let start = std::time::Instant::now();
        assert!(album_tracks(&dir, record, &lib).await.unwrap() == extra);
        eprintln!("Album reopened in {:?}", start.elapsed());
    }

    #[tokio::test]
    #[ignore = "Prefetches all album track lists for the current library"]
    async fn warm_album_details() {
        let dir = crate::spotify::directory();
        let lib = Arc::new(Library::cached(&dir).unwrap());
        let start = std::time::Instant::now();
        let added = warm_albums(&dir, &lib).await.unwrap();
        let missing: usize = lib
            .albums
            .iter()
            .map(|a| track_list(&dir, a, &lib).unwrap().missing.len())
            .sum();
        eprintln!(
            "Album cache added {added} tracks, {missing} unresolved, {:?}",
            start.elapsed()
        );
        assert!(
            missing < lib.albums.iter().map(|a| a.items.len()).sum::<usize>()
                || lib.albums.is_empty()
        );
    }

    #[tokio::test]
    #[ignore = "Prefetches the current user's library artwork"]
    async fn warm_library_art() {
        let lib = Library::cached(&crate::spotify::directory()).expect("Read cached library");
        let start = std::time::Instant::now();
        let (ok, failed) = crate::artwork::warm_disk(lib.covers()).await;
        eprintln!(
            "Cover prefetch {ok} stored, {failed} unavailable in {:?}",
            start.elapsed()
        );
        assert!(ok > 0 || lib.covers().next().is_none());
    }
    #[tokio::test]
    #[ignore = "Needs B-Side's saved Spotify session"]
    async fn read_albums() {
        let dir = crate::spotify::directory();
        let start = std::time::Instant::now();
        let cached = Library::cached(&dir);
        eprintln!("local library read {:?}", start.elapsed());
        let lib = tokio::time::timeout(
            std::time::Duration::from_secs(180),
            load(&Catalog::default(), &dir, cached.as_ref()),
        )
        .await
        .unwrap()
        .unwrap();
        eprintln!(
            "sync {:?}, {} albums ({} saved, {} liked, {} playlist), {} songs, {} missing playlists, {} missing covers, partial {}",
            start.elapsed(),
            lib.albums.len(),
            lib.saved,
            lib.from_likes - lib.saved,
            lib.albums.len() - lib.from_likes,
            lib.songs.len(),
            lib.playlists
                .iter()
                .filter(|a| a.tracks != a.items.len())
                .count(),
            lib.albums.iter().filter(|a| a.cover.is_empty()).count(),
            lib.partial
        );
        assert!(lib.liked.ends_with(":collection"));
        assert!(
            lib.albums
                .iter()
                .all(|a| a.uri.starts_with("spotify:album:") && !a.name.is_empty())
        );
        assert!(lib.partial || lib.playlists.iter().all(|p| p.items.len() == p.tracks));
    }
}
