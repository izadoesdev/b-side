use super::{Item, Result, collection_headers, connect, timestamp};
use http::{Method, StatusCode};
use librespot_core::{Session, SpotifyId, http_client::HttpClientError, spclient::RequestStrategy};
use librespot_protocol::playlist4_external::{self as playlist, ListChanges, SelectedListContent};
use prost::Message;
use protobuf::Message as _;
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Like(bool),
    AddToPlaylist(String),
}

// The same collection2v2.proto used for paging defines WriteRequest.
#[derive(Message)]
struct WriteRequest {
    #[prost(string, tag = "1")]
    user: String,
    #[prost(string, tag = "2")]
    set: String,
    #[prost(message, repeated, tag = "3")]
    items: Vec<Item>,
}

fn like_change(user: String, track: &str, liked: bool) -> WriteRequest {
    WriteRequest {
        user,
        set: "collection".into(),
        items: vec![Item {
            uri: track.into(),
            added: if liked { timestamp() as i64 } else { 0 },
            removed: !liked,
        }],
    }
}

fn append_change(user: String, track: &str, revision: Vec<u8>) -> Result<ListChanges> {
    if revision.is_empty() {
        return Err("Couldn’t read the playlist revision");
    }
    let mut item = playlist::Item::new();
    item.set_uri(track.into());
    let mut op = playlist::Op::new();
    op.set_kind(playlist::op::Kind::ADD);
    let add = op.add.mut_or_insert_default();
    add.set_add_last(true);
    add.items.push(item);
    let mut delta = playlist::Delta::new();
    let info = delta.info.mut_or_insert_default();
    info.set_user(user);
    info.set_timestamp(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
    );
    delta.ops.push(op);
    let mut changes = ListChanges::new();
    changes.set_base_revision(revision);
    changes.deltas.push(delta);
    Ok(changes)
}

fn edit_error(error: librespot_core::Error) -> &'static str {
    match error.error.downcast_ref::<HttpClientError>() {
        Some(HttpClientError::StatusCode(StatusCode::CONFLICT)) => {
            "Playlist changed. Refresh and try again"
        }
        Some(HttpClientError::StatusCode(StatusCode::FORBIDDEN)) => {
            "Spotify denied permission to make this change"
        }
        Some(HttpClientError::StatusCode(StatusCode::NOT_FOUND)) => {
            "Spotify couldn’t find this song or playlist"
        }
        Some(HttpClientError::StatusCode(StatusCode::UNAUTHORIZED)) => {
            "Sign in again to edit your library"
        }
        Some(HttpClientError::StatusCode(StatusCode::TOO_MANY_REQUESTS)) => {
            "Too many requests. Try again later"
        }
        _ => "Couldn’t confirm the change. Refresh your library",
    }
}

fn valid_id<'a>(uri: &'a str, prefix: &str) -> Option<&'a str> {
    uri.strip_prefix(prefix)
        .filter(|id| SpotifyId::from_base62(id).is_ok())
}

async fn playlist_revision(session: &Session, path: &str) -> Result<Vec<u8>> {
    let url = format!("{path}?from=0&length=1");
    let bytes = session
        .spclient()
        .request(&Method::GET, &url, None, None)
        .await
        .map_err(edit_error)?;
    Ok(SelectedListContent::parse_from_bytes(&bytes)
        .map_err(|_| "Couldn’t read playlist")?
        .take_revision())
}

pub async fn edit(dir: &Path, track: &str, action: &Edit) -> Result<()> {
    valid_id(track, "spotify:track:").ok_or("Choose a Spotify song")?;
    let mut path = match action {
        Edit::Like(_) => "/collection/v2/write".to_owned(),
        Edit::AddToPlaylist(uri) => {
            let id = valid_id(uri, "spotify:playlist:").ok_or("Invalid playlist")?;
            format!("/playlist/v2/playlist/{id}")
        }
    };
    let session = connect(dir).await?;
    let client = session.spclient();
    // A lost response can mean Spotify already applied the append. Never replay it.
    client.set_strategy(RequestStrategy::TryTimes(1));
    let result = async {
        let (headers, body) = match action {
            Edit::Like(liked) => (
                Some(collection_headers()),
                like_change(session.username(), track, *liked).encode_to_vec(),
            ),
            Edit::AddToPlaylist(_) => {
                let revision = playlist_revision(&session, &path).await?;
                let change = append_change(session.username(), track, revision)?;
                path.push_str("/changes");
                (
                    None,
                    change
                        .write_to_bytes()
                        .map_err(|_| "Couldn’t prepare playlist change")?,
                )
            }
        };
        client
            .request(&Method::POST, &path, headers, Some(&body))
            .await
            .map_err(edit_error)?;
        Ok(())
    }
    .await;
    session.shutdown();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACK: &str = "spotify:track:0000000000000000000001";

    #[tokio::test]
    #[ignore = "Reads playlist permissions and revision using the saved Spotify session"]
    async fn read_editable_playlist_revision() {
        let session = connect(&crate::spotify::directory()).await.unwrap();
        let (lists, _) = crate::library::list(&session, None).await.unwrap();
        let mut editable = lists.iter().filter(|p| p.writable);
        eprintln!(
            "{} editable of {} playlists",
            editable.clone().count(),
            lists.len()
        );
        if let Some(list) = editable.next() {
            let id = valid_id(&list.uri, "spotify:playlist:").unwrap();
            let path = format!("/playlist/v2/playlist/{id}");
            let revision = playlist_revision(&session, &path).await.unwrap();
            assert!(!revision.is_empty());
        }
        session.shutdown();
    }

    #[test]
    fn like_and_unlike_write_one_collection_item_with_the_right_timestamp() {
        for liked in [true, false] {
            let payload = like_change("me".into(), TRACK, liked).encode_to_vec();
            let request = WriteRequest::decode(payload.as_slice()).unwrap();
            assert_eq!(request.user, "me");
            assert_eq!(request.set, "collection");
            assert_eq!(request.items.len(), 1);
            let item = &request.items[0];
            assert_eq!(item.uri, TRACK);
            assert_eq!(item.removed, !liked);
            assert_eq!(item.added > 0, liked);
            assert!(item.added <= timestamp() as i64);
        }
    }

    #[test]
    fn append_requires_a_revision_and_adds_one_song_at_the_end() {
        assert!(append_change("me".into(), TRACK, Vec::new()).is_err());
        let changes = append_change("me".into(), TRACK, vec![1, 2]).unwrap();
        let request = ListChanges::parse_from_bytes(&changes.write_to_bytes().unwrap()).unwrap();
        assert_eq!(request.base_revision(), &[1, 2]);
        assert_eq!(request.deltas.len(), 1);
        let delta = &request.deltas[0];
        assert_eq!(delta.info.get_or_default().user(), "me");
        assert_eq!(delta.ops.len(), 1);
        assert_eq!(delta.ops[0].kind(), playlist::op::Kind::ADD);
        let add = delta.ops[0].add.get_or_default();
        assert!(add.add_last());
        assert_eq!(add.items.len(), 1);
        assert_eq!(add.items[0].uri(), TRACK);
    }

    #[tokio::test]
    async fn rejects_other_types_and_malformed_ids_before_connecting() {
        let dir = Path::new("unused");
        for track in [
            "spotify:local:artist:album:song",
            "spotify:track:invalid",
            "spotify:album:0000000000000000000001",
        ] {
            assert_eq!(
                edit(dir, track, &Edit::Like(true)).await,
                Err("Choose a Spotify song")
            );
        }
        for uri in [TRACK, "spotify:playlist:0000000000000000000001/changes"] {
            assert_eq!(
                edit(dir, TRACK, &Edit::AddToPlaylist(uri.into())).await,
                Err("Invalid playlist")
            );
        }
    }
}
