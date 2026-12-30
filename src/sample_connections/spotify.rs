//! What a song samples, what samples it and who covered it, read over the
//! playback session from the lists Spotify's own SongDNA card shows.
//!
//! The lists are playlists in all but name. Songs in them are
//! `spotify:track:` links, read like any other song. What a song samples is
//! a `spotify:sample:` link instead, which stands for the borrowed recording
//! and names the Spotify track it is on, where there is one.

use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result, bail};
use librespot_core::Session;
use librespot_core::error::ErrorKind;
use librespot_protocol::extended_metadata::{
    BatchedEntityRequest, BatchedExtensionResponse, EntityRequest, ExtensionQuery,
};
use librespot_protocol::extension_kind::ExtensionKind;
use librespot_protocol::playlist4_external::{Item, SelectedListContent};
use protobuf::well_known_types::empty::Empty;
use protobuf::{EnumOrUnknown, Message as _, UnknownValueRef};

use super::{List, Query, Related};
use crate::session_reads::{self, DatedSong};

/// The most entries shown of one list. A famous break is sampled by
/// thousands of songs, and each needs its details read.
const MOST: usize = 500;
/// How many samples are asked about in one request.
const SAMPLES_AT_ONCE: usize = 100;

/// Spotify's answer for one song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Links {
    /// The song itself, which may say more than the row it was opened from.
    pub own: Option<Related>,
    pub samples: List,
    pub sampled_by: List,
    pub covers: List,
    /// Part of the answer could not be read.
    pub incomplete: bool,
}

/// Reads a song's lists together, then the details of all they name.
pub async fn links(session: &Session, uri: &str) -> Result<Links> {
    let id = uri
        .strip_prefix("spotify:track:")
        .filter(|id| is_id(id))
        .context("Not a Spotify song")?;
    let (samples, sampled_by, covers) = tokio::join!(
        list(session, "track-samples", id),
        list(session, "track-sampled-in", id),
        list(session, "track-covers", id),
    );
    let mut answers = Answers::new([samples, sampled_by, covers])?;
    let borrowed: Vec<_> = answers.borrowed().map(str::to_owned).collect();
    let mut identities = HashMap::new();
    for uris in borrowed.chunks(SAMPLES_AT_ONCE) {
        match session
            .spclient()
            .get_extended_metadata(identity_request(uris))
            .await
        {
            Ok(response) => identities.extend(read_identities(&response)),
            Err(error) => {
                log::debug!("sample connections: samples have no details: {error}");
                answers.incomplete = true;
            }
        }
    }
    let songs = session_reads::songs(session, &answers.songs(uri, &identities))
        .await
        .map_err(|failure| match failure {
            session_reads::Failure::Definitive(error) => error.into(),
            session_reads::Failure::Retry(error) => error,
        })?;
    Ok(answers.assemble(uri, &identities, &songs))
}

/// One of a song's lists. Spotify not having it means nothing is listed.
async fn list(session: &Session, name: &str, id: &str) -> Result<Rows> {
    let endpoint = format!("/playlist/v2/list/{name}/{id}");
    match session
        .spclient()
        .request(&reqwest::Method::GET, &endpoint, None, None)
        .await
    {
        Ok(bytes) => Rows::parse(&bytes).with_context(|| name.to_owned()),
        Err(error) if error.kind == ErrorKind::NotFound => Ok(Rows::default()),
        Err(error) => bail!("{name}: {error}"),
    }
}

/// An entry of a list, before its details are read.
#[derive(Clone, Debug, Default, PartialEq)]
struct Row {
    uri: String,
    interpolation: bool,
    part: Option<String>,
    starts: Option<u32>,
}

impl Row {
    fn new(item: &Item) -> Self {
        let attributes = &item.attributes.format_attributes;
        let value = |key: &str| {
            attributes
                .iter()
                .find(|attribute| attribute.key().eq_ignore_ascii_case(key))
                .map(|attribute| attribute.value().trim())
                .filter(|value| !value.is_empty())
        };
        Self {
            uri: item.uri().to_owned(),
            interpolation: value("sample-type")
                .is_some_and(|kind| kind.to_lowercase().contains("interpolation")),
            part: value("musical-part-sampled").map(readable),
            // The start is in seconds, under a key that names it so.
            starts: attributes
                .iter()
                .filter(|attribute| attribute.key().to_lowercase().contains("start"))
                .find_map(|attribute| attribute.value().trim().parse::<f64>().ok())
                .filter(|seconds| (0.0..86_400.0).contains(seconds))
                .map(|seconds| seconds as u32),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Rows {
    rows: Vec<Row>,
    /// How many Spotify has, when that is more than `rows`.
    of: Option<usize>,
}

impl Rows {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let answer = SelectedListContent::parse_from_bytes(bytes)?;
        let items = &answer.contents.items;
        let length = usize::try_from(answer.length()).unwrap_or_default();
        // Not the same as a song nothing is listed for.
        anyhow::ensure!(
            length == 0 || !items.is_empty(),
            "answered none of {length} rows"
        );
        let mut seen = HashSet::new();
        let rows: Vec<_> = items
            .iter()
            .take(MOST)
            .filter(|item| seen.insert(item.uri()))
            .map(Row::new)
            .collect();
        let whole = items.len().max(length);
        Ok(Self {
            of: (answer.contents.truncated() || items.len() > MOST)
                .then_some(whole)
                .filter(|whole| *whole > rows.len()),
            rows,
        })
    }
}

/// The three lists as they came: samples, sampled by, and covers.
struct Answers {
    lists: [Rows; 3],
    incomplete: bool,
}

impl Answers {
    /// One list failing leaves the others; all of them failing is an error.
    fn new(lists: [Result<Rows>; 3]) -> Result<Self> {
        let mut failed = Vec::new();
        let lists = lists.map(|list| {
            list.unwrap_or_else(|error| {
                failed.push(error);
                Rows::default()
            })
        });
        for error in &failed {
            log::debug!("sample connections: a list is unread: {error:#}");
        }
        let incomplete = !failed.is_empty();
        if failed.len() == lists.len()
            && let Some(error) = failed.pop()
        {
            return Err(error);
        }
        Ok(Self { lists, incomplete })
    }

    fn uris(&self) -> impl Iterator<Item = &str> {
        self.lists
            .iter()
            .flat_map(|list| &list.rows)
            .map(|row| row.uri.as_str())
    }

    fn borrowed(&self) -> impl Iterator<Item = &str> {
        self.uris().filter(|uri| uri.starts_with("spotify:sample:"))
    }

    /// Every song whose details the view needs, `own` included.
    fn songs(&self, own: &str, identities: &HashMap<String, Identity>) -> BTreeSet<String> {
        self.uris()
            .chain(identities.values().filter_map(|i| i.track.as_deref()))
            .chain([own])
            .filter(|uri| uri.starts_with("spotify:track:"))
            .map(str::to_owned)
            .collect()
    }

    fn assemble(
        self,
        own: &str,
        identities: &HashMap<String, Identity>,
        songs: &HashMap<String, DatedSong>,
    ) -> Links {
        let mut incomplete = self.incomplete;
        let [samples, sampled_by, covers] = self.lists.map(|list| {
            let rows: Vec<_> = list
                .rows
                .iter()
                .filter_map(|row| related(row, identities, songs))
                .filter(|related| !related.title.is_empty())
                .collect();
            // Withdrawn songs are left out, but not all of a list's at once.
            incomplete |= rows.is_empty() && !list.rows.is_empty();
            List {
                total: list.of.unwrap_or(rows.len()),
                rows,
            }
        });
        let own = Row {
            uri: own.to_owned(),
            ..Default::default()
        };
        Links {
            own: related(&own, identities, songs),
            samples,
            sampled_by,
            covers,
            incomplete,
        }
    }
}

fn related(
    row: &Row,
    identities: &HashMap<String, Identity>,
    songs: &HashMap<String, DatedSong>,
) -> Option<Related> {
    let identity = identities.get(&row.uri);
    let song = identity
        .map_or(Some(&row.uri), |identity| identity.track.as_ref())
        .and_then(|uri| songs.get(uri));
    let query = song.and_then(|song| Query::from_track(&song.track));
    let (title, artist) = match (&query, identity) {
        (Some(query), _) => (query.title.clone(), query.artist.clone()),
        (None, Some(identity)) => (identity.title.clone(), identity.artist.clone()),
        (None, None) => return None,
    };
    Some(Related {
        id: row.uri.clone(),
        title,
        artist,
        cover: query
            .as_ref()
            .and_then(|query| query.cover.clone())
            .or_else(|| identity?.cover.clone()),
        year: song.and_then(|song| song.year).map(|year| year.to_string()),
        playable: song.is_some_and(|song| song.track.is_playable != Some(false)),
        song: query,
        interpolation: row.interpolation,
        part: row.part.clone(),
        starts: row.starts,
    })
}

/// What Spotify says a sample is.
#[derive(Clone, Debug, Default, PartialEq)]
struct Identity {
    title: String,
    artist: String,
    cover: Option<String>,
    /// The `spotify:track:` URI the sample is on.
    track: Option<String>,
}

fn identity_request(uris: &[String]) -> BatchedEntityRequest {
    let query = |kind| ExtensionQuery {
        extension_kind: EnumOrUnknown::new(kind),
        ..Default::default()
    };
    let mut request = BatchedEntityRequest::new();
    request.entity_request = uris
        .iter()
        .map(|uri| EntityRequest {
            entity_uri: uri.clone(),
            query: vec![
                query(ExtensionKind::IDENTITY_TRAIT),
                query(ExtensionKind::VISUAL_IDENTITY_TRAIT),
            ],
            ..Default::default()
        })
        .collect();
    request
}

/// Reads both traits of each sample. librespot has no definition for either,
/// so nothing here relies on their field numbers: links are found by how
/// they are written, and the title and artist are the first two names. Those
/// names only show for a sample on no Spotify track; any other takes them
/// from the track.
fn read_identities(response: &BatchedExtensionResponse) -> HashMap<String, Identity> {
    let mut identities: HashMap<String, Identity> = HashMap::new();
    for array in &response.extended_metadata {
        for data in &array.extension_data {
            let Some(any) = data
                .extension_data
                .as_ref()
                .filter(|_| matches!(data.header.status_code, 0 | 200))
            else {
                continue;
            };
            let identity = identities.entry(data.entity_uri.clone()).or_default();
            match array.extension_kind.enum_value() {
                Ok(ExtensionKind::IDENTITY_TRAIT) => {
                    identity.track = after(&any.value, "spotify:track:", is_id)
                        .map(|id| format!("spotify:track:{id}"));
                    let mut names = texts(&any.value)
                        .into_iter()
                        .filter(|text| !text.contains("://") && !text.starts_with("spotify:"));
                    identity.title = names.next().unwrap_or_default();
                    identity.artist = names.next().unwrap_or_default();
                }
                Ok(ExtensionKind::VISUAL_IDENTITY_TRAIT) => {
                    identity.cover = ["https://i.scdn.co/image/", "spotify:image:"]
                        .iter()
                        .find_map(|prefix| after(&any.value, prefix, is_image))
                        .map(|id| format!("https://i.scdn.co/image/{id}"));
                }
                _ => {}
            }
        }
    }
    identities
}

/// The first run of letters and digits that follows `prefix` and is `valid`.
fn after(bytes: &[u8], prefix: &str, valid: fn(&str) -> bool) -> Option<String> {
    bytes
        .windows(prefix.len())
        .enumerate()
        .filter(|(_, window)| *window == prefix.as_bytes())
        .find_map(|(at, _)| {
            let rest = &bytes[at + prefix.len()..];
            // The next field's tag can itself be a letter, so the run is
            // read to the length an ID has.
            [22, 40].iter().find_map(|length| {
                let id = std::str::from_utf8(rest.get(..*length)?).ok()?;
                valid(id).then(|| id.to_owned())
            })
        })
}

fn is_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn is_image(id: &str) -> bool {
    id.len() == 40 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Every text in a protobuf message of unknown layout, nested ones included,
/// in the order of their fields.
fn texts(bytes: &[u8]) -> Vec<String> {
    let Ok(message) = Empty::parse_from_bytes(bytes) else {
        return Vec::new();
    };
    let mut fields: Vec<_> = message.special_fields.unknown_fields().iter().collect();
    fields.sort_by_key(|(number, _)| *number);
    fields
        .into_iter()
        .filter_map(|(_, value)| match value {
            UnknownValueRef::LengthDelimited(bytes) => Some(bytes),
            _ => None,
        })
        .flat_map(|bytes| match std::str::from_utf8(bytes) {
            // A nested message starts with a tag and a length, which are
            // rarely both printable.
            Ok(text) if !text.is_empty() && !text.chars().any(char::is_control) => {
                vec![text.to_owned()]
            }
            _ => texts(bytes),
        })
        .collect()
}

/// A value such as `MULTIPLE_ELEMENTS` or `drums` as words.
fn readable(value: &str) -> String {
    let mut words = value.replace('_', " ");
    if !words.chars().any(char::is_lowercase) {
        words = words.to_lowercase();
    }
    let mut letters = words.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::{Album, ArtistRef, Image, Track};
    use librespot_protocol::entity_extension_data::EntityExtensionData;
    use librespot_protocol::extended_metadata::EntityExtensionDataArray;
    use librespot_protocol::playlist4_external::FormatListAttribute;

    const OWN: &str = "spotify:track:0000000000000000000own";
    const LINKED: &str = "spotify:track:2gZUPNdnz5Y45eiGxpHGSc";
    const SAMPLER: &str = "spotify:track:00000000000000sampler1";
    const ON_SPOTIFY: &str = "spotify:sample:one";
    const ELSEWHERE: &str = "spotify:sample:two";
    const IMAGE: &str = "ab67616d00001e02d959dca6f179a6387de63066";

    fn item(uri: &str, attributes: &[(&str, &str)]) -> Item {
        let mut item = Item::new();
        item.set_uri(uri.into());
        for (key, value) in attributes {
            let mut attribute = FormatListAttribute::new();
            attribute.set_key((*key).into());
            attribute.set_value((*value).into());
            item.attributes
                .mut_or_insert_default()
                .format_attributes
                .push(attribute);
        }
        item
    }

    fn list_bytes(items: Vec<Item>, length: i32, truncated: bool) -> Vec<u8> {
        let mut answer = SelectedListContent::new();
        answer.set_length(length);
        let contents = answer.contents.mut_or_insert_default();
        contents.set_pos(0);
        contents.set_truncated(truncated);
        contents.items = items;
        answer.write_to_bytes().unwrap()
    }

    fn rows(items: Vec<Item>) -> Rows {
        let length = items.len() as i32;
        Rows::parse(&list_bytes(items, length, false)).unwrap()
    }

    /// A length-delimited protobuf field.
    fn field(number: u8, value: &[u8]) -> Vec<u8> {
        let mut bytes = vec![number << 3 | 2, value.len() as u8];
        bytes.extend(value);
        bytes
    }

    fn trait_answer(
        kind: ExtensionKind,
        answers: Vec<(&str, i32, Vec<u8>)>,
    ) -> EntityExtensionDataArray {
        let mut array = EntityExtensionDataArray::new();
        array.extension_kind = EnumOrUnknown::new(kind);
        for (uri, status, value) in answers {
            let mut data = EntityExtensionData::new();
            data.entity_uri = uri.into();
            data.header.mut_or_insert_default().status_code = status;
            data.extension_data.mut_or_insert_default().value = value;
            array.extension_data.push(data);
        }
        array
    }

    fn identities() -> HashMap<String, Identity> {
        let on_spotify = [
            field(1, b"Sliced Tomatoes"),
            field(3, &field(1, b"Just Brothers")),
            field(4, &field(4, LINKED.as_bytes())),
        ]
        .concat();
        let elsewhere = [
            field(3, &field(1, "Un chanteur oublié".as_bytes())),
            field(1, b"Hier"),
        ]
        .concat();
        let picture = field(
            1,
            &field(
                2,
                &field(1, format!("https://i.scdn.co/image/{IMAGE}").as_bytes()),
            ),
        );
        let mut response = BatchedExtensionResponse::new();
        response.extended_metadata = vec![
            trait_answer(
                ExtensionKind::IDENTITY_TRAIT,
                vec![
                    (ON_SPOTIFY, 200, on_spotify),
                    (ELSEWHERE, 200, elsewhere),
                    ("spotify:sample:refused", 500, field(1, b"Not an answer")),
                ],
            ),
            trait_answer(
                ExtensionKind::VISUAL_IDENTITY_TRAIT,
                vec![(ELSEWHERE, 0, picture)],
            ),
        ];
        read_identities(&response)
    }

    fn song(uri: &str, title: &str, artist: &str) -> (String, DatedSong) {
        let track = Track {
            uri: uri.into(),
            name: title.into(),
            artists: vec![ArtistRef {
                name: artist.into(),
                ..Default::default()
            }],
            album: Some(Album {
                images: vec![Image {
                    url: format!("https://i.scdn.co/image/{title}"),
                    width: Some(300),
                    height: Some(300),
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        (
            uri.into(),
            DatedSong {
                track,
                year: Some(1972),
            },
        )
    }

    #[test]
    fn rows_say_how_a_song_was_used_and_repeats_count_once() {
        let list = rows(vec![
            item(
                ON_SPOTIFY,
                &[
                    ("sample-type", "interpolation"),
                    ("musical-part-sampled", "MULTIPLE_ELEMENTS"),
                    ("start-time-seconds", "32.4"),
                ],
            ),
            item(ON_SPOTIFY, &[]),
            item(
                ELSEWHERE,
                &[
                    ("sample-type", "sample"),
                    ("musical-part-sampled", "Hook / Riff"),
                    ("start-time-seconds", "unknown"),
                ],
            ),
        ]);
        assert_eq!(
            list.rows,
            [
                Row {
                    uri: ON_SPOTIFY.into(),
                    interpolation: true,
                    part: Some("Multiple elements".into()),
                    starts: Some(32),
                },
                Row {
                    uri: ELSEWHERE.into(),
                    interpolation: false,
                    part: Some("Hook / Riff".into()),
                    starts: None,
                },
            ]
        );
        assert_eq!(list.of, None);
    }

    #[test]
    fn a_long_list_is_cut_but_says_how_long_it_is() {
        let items = |count: usize| {
            (0..count)
                .map(|n| item(&format!("spotify:track:{n:022}"), &[]))
                .collect()
        };
        let list = Rows::parse(&list_bytes(items(MOST + 20), 520, false)).unwrap();
        assert_eq!((list.rows.len(), list.of), (MOST, Some(MOST + 20)));
        let list = Rows::parse(&list_bytes(items(100), 3000, true)).unwrap();
        assert_eq!((list.rows.len(), list.of), (100, Some(3000)));
        // Nothing listed is an answer. Rows held back are not.
        assert_eq!(rows(Vec::new()), Rows::default());
        assert!(Rows::parse(&list_bytes(Vec::new(), 4, true)).is_err());
        assert!(Rows::parse(b"\xff\xff not a list").is_err());
    }

    #[test]
    fn a_sample_is_read_whatever_the_layout_of_its_traits() {
        let identities = identities();
        assert_eq!(identities.len(), 2, "a refused sample has no identity");
        assert_eq!(identities[ON_SPOTIFY].track.as_deref(), Some(LINKED));
        assert_eq!(
            identities[ELSEWHERE],
            Identity {
                title: "Hier".into(),
                artist: "Un chanteur oublié".into(),
                cover: Some(format!("https://i.scdn.co/image/{IMAGE}")),
                track: None,
            }
        );
        assert_eq!(after(b"spotify:track:short", "spotify:track:", is_id), None);
        assert!(texts(b"\x0a\xff").is_empty());
    }

    #[test]
    fn songs_are_named_by_their_track_and_other_samples_by_their_identity() {
        let identities = identities();
        let answers = Answers::new([
            Ok(rows(vec![item(ON_SPOTIFY, &[]), item(ELSEWHERE, &[])])),
            Ok(rows(vec![
                item(SAMPLER, &[]),
                item("spotify:track:0000000000000withdrawn", &[]),
            ])),
            Ok(Rows::default()),
        ])
        .unwrap();
        let asked = answers.songs(OWN, &identities);
        assert!(
            [OWN, LINKED, SAMPLER]
                .iter()
                .all(|uri| asked.contains(*uri))
        );
        assert_eq!(asked.len(), 4, "samples are not songs");
        let songs = HashMap::from([
            song(LINKED, "Sliced Tomatoes", "Just Brothers"),
            song(SAMPLER, "The Rockafeller Skank", "Fatboy Slim"),
        ]);
        let links = answers.assemble(OWN, &identities, &songs);
        assert!(!links.incomplete);
        assert_eq!(links.own, None);
        let [linked, unlinked] = links.samples.rows.as_slice() else {
            panic!("{:?}", links.samples)
        };
        assert_eq!(linked.artist, "Just Brothers");
        assert_eq!(linked.year.as_deref(), Some("1972"));
        assert_eq!(linked.song.as_ref().unwrap().uri, LINKED);
        assert!(linked.playable && linked.cover.is_some());
        assert_eq!(unlinked.title, "Hier");
        assert!(unlinked.song.is_none() && !unlinked.playable);
        assert_eq!(links.sampled_by.rows.len(), 1);
        assert_eq!(links.sampled_by.total, 1, "a withdrawn song is not counted");
        assert_eq!(links.covers, List::default());
    }

    /// One list failing keeps the rest, and is told from an empty one.
    #[test]
    fn unread_lists_are_not_taken_for_empty_ones() {
        let failed = || Err(anyhow::anyhow!("offline"));
        assert!(Answers::new([failed(), failed(), failed()]).is_err());
        let nothing = HashMap::new();
        let answers =
            Answers::new([failed(), Ok(rows(vec![item(SAMPLER, &[])])), failed()]).unwrap();
        let songs = HashMap::from([song(SAMPLER, "The Rockafeller Skank", "Fatboy Slim")]);
        let links = answers.assemble(OWN, &nothing, &songs);
        assert!(links.incomplete);
        assert_eq!(links.sampled_by.rows.len(), 1);
        // Rows whose details never came are not an empty list either.
        let answers = Answers::new([
            Ok(rows(vec![item(ON_SPOTIFY, &[])])),
            Ok(Rows::default()),
            Ok(Rows::default()),
        ])
        .unwrap();
        assert!(answers.assemble(OWN, &nothing, &songs).incomplete);
        let answers = Answers::new([
            Ok(Rows::default()),
            Ok(Rows::default()),
            Ok(Rows::default()),
        ])
        .unwrap();
        assert!(!answers.assemble(OWN, &nothing, &songs).incomplete);
    }
}
