//! What a song samples, what samples it and who covered it, read over the
//! playback session from the lists Spotify's own SongDNA card shows.
//!
//! The lists are playlists in all but name. Songs in them are
//! `spotify:track:` links, read like any other song. What a song samples is
//! a `spotify:sample:` link instead, which stands for the borrowed recording
//! and names the Spotify track it is on, where there is one.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::time::Duration;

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
use tokio::time::{Instant, timeout_at};

use super::{List, Query, Related};
use crate::session_reads::{self, Songs};

/// The most entries shown of one list. A famous break is sampled by
/// thousands of songs, and each needs its details read.
const MOST: usize = 500;
/// How many samples are asked about in one request.
const SAMPLES_AT_ONCE: usize = 100;
/// How long the lists, then the samples' identities, then the songs' details
/// may take. What came by then is shown.
const LISTS_WITHIN: Duration = Duration::from_secs(10);
const IDENTITIES_WITHIN: Duration = Duration::from_secs(10);
const SONGS_WITHIN: Duration = Duration::from_secs(15);
/// Play counts only add to the songs, so they get less time.
const PLAYS_WITHIN: Duration = Duration::from_secs(6);

/// Spotify's answer for one song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Links {
    /// The song itself, which may say more than the row it was opened from.
    pub own: Option<Related>,
    pub samples: List,
    pub sampled_by: List,
    pub covers: List,
}

impl Links {
    pub fn lists(&self) -> [&List; 3] {
        [&self.samples, &self.sampled_by, &self.covers]
    }

    fn rows_mut(&mut self) -> impl Iterator<Item = &mut Related> {
        [&mut self.samples, &mut self.sampled_by, &mut self.covers]
            .into_iter()
            .flat_map(|list| &mut list.rows)
    }

    /// The answer when no list could be read.
    pub fn unread() -> Self {
        let unread = || List {
            unread: true,
            ..Default::default()
        };
        Self {
            own: None,
            samples: unread(),
            sampled_by: unread(),
            covers: unread(),
        }
    }

    /// Whether part of the answer could not be read.
    pub fn incomplete(&self) -> bool {
        self.lists().into_iter().any(|list| list.unread)
    }

    /// This newer answer, with what only the `shown` one could read.
    pub fn over(self, shown: Self) -> Self {
        let list = |new: List, shown: List| {
            if new.unread && (!shown.unread || shown.rows.len() > new.rows.len()) {
                shown
            } else {
                new
            }
        };
        Self {
            own: self.own.or(shown.own),
            samples: list(self.samples, shown.samples),
            sampled_by: list(self.sampled_by, shown.sampled_by),
            covers: list(self.covers, shown.covers),
        }
    }
}

/// Reads a song's lists together, then the details of all they name.
pub async fn links(session: &Session, uri: &str) -> Result<Links> {
    let id = uri
        .strip_prefix("spotify:track:")
        .filter(|id| is_id(id))
        .context("Not a Spotify song")?;
    let deadline = Instant::now() + LISTS_WITHIN;
    let (samples, sampled_by, covers) = tokio::join!(
        list(session, "track-samples", id, deadline),
        list(session, "track-sampled-in", id, deadline),
        list(session, "track-covers", id, deadline),
    );
    let answers = Answers::new([samples, sampled_by, covers])?;
    let borrowed: Vec<_> = answers.borrowed().map(str::to_owned).collect();
    let requests = borrowed.chunks(SAMPLES_AT_ONCE).map(|uris| async move {
        let request = entity_request(
            uris.iter().map(String::as_str),
            &[
                ExtensionKind::IDENTITY_TRAIT,
                ExtensionKind::VISUAL_IDENTITY_TRAIT,
            ],
        );
        Ok(session.spclient().get_extended_metadata(request).await?)
    });
    let mut identities = Identities::default();
    for response in session_reads::answered(requests, Instant::now() + IDENTITIES_WITHIN).await {
        identities.read(&response);
    }
    let wanted = answers.songs(uri, &identities);
    let deadline = Instant::now() + SONGS_WITHIN;
    let (songs, plays) = tokio::join!(
        session_reads::songs(session, &wanted, deadline),
        plays(session, &wanted),
    );
    let mut links = answers.assemble(uri, &identities, &songs);
    for related in links.rows_mut() {
        related.plays = related
            .song
            .as_ref()
            .and_then(|song| plays.get(&song.uri))
            .copied();
    }
    Ok(links)
}

/// How often each song was played, where Spotify says in time. A count
/// missing is no failure: the song shows without one.
async fn plays(session: &Session, songs: &BTreeSet<String>) -> HashMap<String, u64> {
    let songs: Vec<_> = songs.iter().map(String::as_str).collect();
    let requests = songs.chunks(SAMPLES_AT_ONCE).map(|uris| async move {
        let kinds = [ExtensionKind::ON_PLATFORM_REPUTATION_TRAIT];
        let request = entity_request(uris.iter().copied(), &kinds);
        Ok(session.spclient().get_extended_metadata(request).await?)
    });
    session_reads::answered(requests, Instant::now() + PLAYS_WITHIN)
        .await
        .iter()
        .flat_map(read_plays)
        .collect()
}

fn read_plays(response: &BatchedExtensionResponse) -> Vec<(String, u64)> {
    response
        .extended_metadata
        .iter()
        .filter(|array| {
            array.extension_kind.enum_value() == Ok(ExtensionKind::ON_PLATFORM_REPUTATION_TRAIT)
        })
        .flat_map(|array| &array.extension_data)
        .filter(|data| matches!(data.header.status_code, 0 | 200))
        .filter_map(|data| {
            // librespot does not define the trait; field 3 is a song's plays.
            let message = Empty::parse_from_bytes(&data.extension_data.value).ok()?;
            let plays = message
                .special_fields
                .unknown_fields()
                .iter()
                .find_map(|field| match field {
                    (3, UnknownValueRef::Varint(plays)) => Some(plays),
                    _ => None,
                })
                .filter(|plays| *plays > 0)?;
            Some((data.entity_uri.clone(), plays))
        })
        .collect()
}

/// One of a song's lists.
async fn list(session: &Session, name: &str, id: &str, deadline: Instant) -> Result<Rows> {
    let get = |from: usize| async move {
        // The first page is asked for the way Spotify's own clients do.
        let page = if from == 0 {
            String::new()
        } else {
            format!("?from={from}&length={MOST}")
        };
        let endpoint = format!("/playlist/v2/list/{name}/{id}{page}");
        session
            .spclient()
            .request(&reqwest::Method::GET, &endpoint, None, None)
            .await
    };
    pages(get, deadline)
        .await
        .with_context(|| format!("{name} unread"))
}

/// Reads a list page by page, up to [`MOST`] rows. Spotify not having it
/// means nothing is listed. A later page failing leaves the rows before it.
async fn pages<B: AsRef<[u8]>, F>(get: impl Fn(usize) -> F, deadline: Instant) -> Result<Rows>
where
    F: Future<Output = Result<B, librespot_core::Error>>,
{
    let mut list = Rows::default();
    let mut seen = HashSet::new();
    let mut from = 0;
    loop {
        let page = match timeout_at(deadline, get(from)).await {
            Ok(Ok(bytes)) => Page::parse(bytes.as_ref(), from),
            Ok(Err(error)) if from == 0 && error.kind == ErrorKind::NotFound => return Ok(list),
            // Spotify does not read this list by page, so trying again would
            // not get more of it.
            Ok(Err(error))
                if from > 0
                    && matches!(
                        error.kind,
                        ErrorKind::NotFound
                            | ErrorKind::InvalidArgument
                            | ErrorKind::OutOfRange
                            | ErrorKind::Unimplemented
                    ) =>
            {
                break;
            }
            Ok(Err(error)) => Err(error.into()),
            Err(_) => Err(anyhow::anyhow!("Spotify took too long to answer")),
        };
        let page = match page {
            Ok(page) => page,
            Err(error) if from == 0 => return Err(error),
            Err(error) => {
                log::debug!("sample connections: a list stops at {from}: {error:#}");
                list.unread = true;
                break;
            }
        };
        if page.rows.is_empty() {
            list.of = None;
            break;
        }
        from += page.rows.len();
        let before = list.rows.len();
        let mut cut = false;
        for row in page.rows {
            if !seen.insert(row.uri.clone()) {
                continue;
            }
            cut = list.rows.len() == MOST;
            if cut {
                break;
            }
            list.rows.push(row);
        }
        let more = page.truncated || page.length > from;
        list.of = (more || cut)
            .then_some(page.length.max(from))
            .filter(|whole| *whole > list.rows.len());
        if !more || list.rows.len() == MOST || list.rows.len() == before {
            break;
        }
    }
    Ok(list)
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

/// One answer about a list.
struct Page {
    rows: Vec<Row>,
    /// How many the whole list has, or 0 when Spotify does not say.
    length: usize,
    /// Spotify held back rows that follow these.
    truncated: bool,
}

impl Page {
    fn parse(bytes: &[u8], from: usize) -> Result<Self> {
        let answer = SelectedListContent::parse_from_bytes(bytes)?;
        let length = usize::try_from(answer.length()).unwrap_or_default();
        let truncated = answer.contents.truncated();
        let rows: Vec<_> = answer.contents.items.iter().map(Row::new).collect();
        // Not the same as a song nothing is listed for. Past the first page,
        // a length can count rows Spotify leaves out.
        if rows.is_empty() && (truncated || (from == 0 && length > 0)) {
            bail!("answered none of {length} rows at {from}");
        }
        Ok(Self {
            rows,
            length,
            truncated,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Rows {
    rows: Vec<Row>,
    /// How many Spotify has, when that is more than `rows`.
    of: Option<usize>,
    /// The list, or its end, could not be read.
    unread: bool,
}

/// The three lists as they came: samples, sampled by, and covers.
struct Answers([Rows; 3]);

impl Answers {
    /// One list failing leaves the others; all of them failing is an error.
    fn new(lists: [Result<Rows>; 3]) -> Result<Self> {
        let mut failed = Vec::new();
        let lists = lists.map(|list| {
            list.unwrap_or_else(|error| {
                failed.push(error);
                Rows {
                    unread: true,
                    ..Default::default()
                }
            })
        });
        for error in &failed {
            log::debug!("sample connections: {error:#}");
        }
        if failed.len() == lists.len()
            && let Some(error) = failed.pop()
        {
            return Err(error);
        }
        Ok(Self(lists))
    }

    fn uris(&self) -> impl Iterator<Item = &str> {
        self.0
            .iter()
            .flat_map(|list| &list.rows)
            .map(|row| row.uri.as_str())
    }

    fn borrowed(&self) -> impl Iterator<Item = &str> {
        self.uris().filter(|uri| is_sample(uri))
    }

    /// Every song whose details the view needs, `own` included.
    fn songs(&self, own: &str, identities: &Identities) -> BTreeSet<String> {
        self.uris()
            .filter(|uri| !is_sample(uri))
            .chain(identities.found.values().filter_map(|i| i.track.as_deref()))
            .chain([own])
            .map(str::to_owned)
            .collect()
    }

    fn assemble(self, own: &str, identities: &Identities, songs: &Songs) -> Links {
        let [samples, sampled_by, covers] = self.0.map(|list| {
            let mut rows = Vec::new();
            // Withdrawn songs are left out for good. Ones that could not be
            // read are only missing for now.
            let (mut unread, mut missing) = (list.unread, 0);
            for row in &list.rows {
                let (related, whole) = related(row, identities, songs);
                unread |= !whole;
                match related {
                    Some(related) => rows.push(related),
                    None if !whole => missing += 1,
                    None => {}
                }
            }
            List {
                total: list.of.unwrap_or(rows.len() + missing),
                rows,
                unread,
            }
        });
        let own = Row {
            uri: own.to_owned(),
            ..Default::default()
        };
        Links {
            own: related(&own, identities, songs).0,
            samples,
            sampled_by,
            covers,
        }
    }
}

/// What a row shows, or `None` when it cannot be shown, and whether all
/// there is to know about it was read.
fn related(row: &Row, identities: &Identities, songs: &Songs) -> (Option<Related>, bool) {
    let (identity, uri) = if is_sample(&row.uri) {
        match identities.found.get(&row.uri) {
            Some(identity) => (Some(identity), identity.track.as_ref()),
            None => return (None, identities.gone.contains(&row.uri)),
        }
    } else {
        (None, Some(&row.uri))
    };
    let song = uri.and_then(|uri| songs.found.get(uri));
    let mut whole = song.is_some() || uri.is_none_or(|uri| songs.gone.contains(uri));
    let query = song.and_then(|song| Query::from_track(&song.track));
    let (title, artist) = match (&query, identity) {
        (Some(query), _) => (query.title.clone(), query.artist.clone()),
        (None, Some(identity)) => (identity.title.clone(), identity.artist.clone()),
        (None, None) => return (None, whole),
    };
    if title.is_empty() {
        // A sample with neither a name nor a track was not understood.
        whole &= uri.is_some();
        return (None, whole);
    }
    let related = Related {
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
        plays: None,
    };
    (Some(related), whole)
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

/// What Spotify answered about some samples, by URI. One in neither was not
/// answered for.
#[derive(Debug, Default)]
struct Identities {
    found: HashMap<String, Identity>,
    gone: HashSet<String>,
}

/// One request for `kinds` of details of each URI.
pub(super) fn entity_request<'a>(
    uris: impl IntoIterator<Item = &'a str>,
    kinds: &[ExtensionKind],
) -> BatchedEntityRequest {
    let mut request = BatchedEntityRequest::new();
    request.entity_request = uris
        .into_iter()
        .map(|uri| EntityRequest {
            entity_uri: uri.to_owned(),
            query: kinds
                .iter()
                .map(|kind| ExtensionQuery {
                    extension_kind: EnumOrUnknown::new(*kind),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        })
        .collect();
    request
}

impl Identities {
    /// Reads both traits of each sample. librespot has no definition for
    /// either, so nothing here relies on their field numbers: links are found
    /// by how they are written, and the title and artist are the first two
    /// names. Those names only show for a sample on no Spotify track; any
    /// other takes them from the track.
    fn read(&mut self, response: &BatchedExtensionResponse) {
        let mut covers = Vec::new();
        for array in &response.extended_metadata {
            if !matches!(array.header.provider_error_status, 0 | 200) {
                continue;
            }
            let kind = array.extension_kind.enum_value();
            for data in &array.extension_data {
                let uri = &data.entity_uri;
                let status = data.header.status_code;
                if kind == Ok(ExtensionKind::IDENTITY_TRAIT) && matches!(status, 404 | 451) {
                    self.gone.insert(uri.clone());
                }
                let Some(any) = data
                    .extension_data
                    .as_ref()
                    .filter(|_| matches!(status, 0 | 200))
                else {
                    continue;
                };
                match kind {
                    Ok(ExtensionKind::IDENTITY_TRAIT) => {
                        let track = after(&any.value, "spotify:track:", is_id)
                            .map(|id| format!("spotify:track:{id}"));
                        let mut names = texts(&any.value)
                            .into_iter()
                            .filter(|text| !text.contains("://") && !text.starts_with("spotify:"));
                        let identity = Identity {
                            title: names.next().unwrap_or_default(),
                            artist: names.next().unwrap_or_default(),
                            cover: None,
                            track,
                        };
                        self.found.insert(uri.clone(), identity);
                    }
                    Ok(ExtensionKind::VISUAL_IDENTITY_TRAIT) => {
                        covers.push((uri, image(&any.value)));
                    }
                    _ => {}
                }
            }
        }
        for (uri, image) in covers {
            if let Some(identity) = self.found.get_mut(uri) {
                identity.cover = image;
            }
        }
    }
}

/// The first run of letters and digits that follows `prefix` and is `valid`.
pub(super) fn after(bytes: &[u8], prefix: &str, valid: fn(&str) -> bool) -> Option<String> {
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

fn is_sample(uri: &str) -> bool {
    uri.starts_with("spotify:sample:")
}

pub(super) fn is_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn is_image(id: &str) -> bool {
    id.len() == 40 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The first picture linked anywhere in a message of unknown layout.
pub(super) fn image(bytes: &[u8]) -> Option<String> {
    ["https://i.scdn.co/image/", "spotify:image:"]
        .iter()
        .find_map(|prefix| after(bytes, prefix, is_image))
        .map(|id| format!("https://i.scdn.co/image/{id}"))
}

/// The texts, bytes and nested messages in a protobuf message librespot has
/// no definition for, in the order of their field numbers. Values of one
/// field keep the order they came in.
pub(super) fn fields(bytes: &[u8]) -> Vec<(u32, Vec<u8>)> {
    let Ok(message) = Empty::parse_from_bytes(bytes) else {
        return Vec::new();
    };
    let mut fields: Vec<_> = message
        .special_fields
        .unknown_fields()
        .iter()
        .filter_map(|(number, value)| match value {
            UnknownValueRef::LengthDelimited(bytes) => Some((number, bytes.to_vec())),
            _ => None,
        })
        .collect();
    fields.sort_by_key(|(number, _)| *number);
    fields
}

/// Every text in a protobuf message of unknown layout, nested ones included,
/// in the order of their fields.
fn texts(bytes: &[u8]) -> Vec<String> {
    fields(bytes)
        .into_iter()
        .flat_map(|(_, bytes)| match std::str::from_utf8(&bytes) {
            // A nested message starts with a tag and a length, which are
            // rarely both printable.
            Ok(text) if !text.is_empty() && !text.chars().any(char::is_control) => {
                vec![text.to_owned()]
            }
            _ => texts(&bytes),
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
pub(super) mod tests {
    use super::*;
    use crate::api::models::{Album, ArtistRef, Image, Track};
    use crate::session_reads::DatedSong;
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
        let page = Page::parse(&list_bytes(items, length, false), 0).unwrap();
        Rows {
            rows: page.rows,
            ..Default::default()
        }
    }

    fn numbered(numbers: std::ops::Range<usize>) -> Vec<Item> {
        numbers
            .map(|n| item(&format!("spotify:track:{n:022}"), &[]))
            .collect()
    }

    /// A list read from `answer`, with where each page was asked for.
    async fn read(
        answer: impl Fn(usize) -> Result<Vec<u8>, librespot_core::Error>,
    ) -> (Result<Rows>, Vec<usize>) {
        let asked = std::cell::RefCell::new(Vec::new());
        let get = |from| {
            asked.borrow_mut().push(from);
            std::future::ready(answer(from))
        };
        let list = pages(get, Instant::now() + LISTS_WITHIN).await;
        (list, asked.into_inner())
    }

    fn refused(kind: ErrorKind) -> librespot_core::Error {
        librespot_core::Error::new(kind, "refused")
    }

    /// A length-delimited protobuf field.
    pub(crate) fn field(number: u8, value: &[u8]) -> Vec<u8> {
        let mut bytes = vec![number << 3 | 2, value.len() as u8];
        bytes.extend(value);
        bytes
    }

    pub(crate) fn trait_answer(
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

    fn identities() -> Identities {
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
                    ("spotify:sample:withdrawn", 404, Vec::new()),
                ],
            ),
            trait_answer(
                ExtensionKind::VISUAL_IDENTITY_TRAIT,
                vec![(ELSEWHERE, 0, picture)],
            ),
        ];
        let mut identities = Identities::default();
        identities.read(&response);
        identities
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

    #[tokio::test]
    async fn rows_say_how_a_song_was_used_and_repeats_count_once() {
        let items = vec![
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
        ];
        let bytes = list_bytes(items, 3, false);
        let (list, asked) = read(|_| Ok(bytes.clone())).await;
        assert_eq!(asked, [0], "a whole answer needs no second page");
        let list = list.unwrap();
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

    #[tokio::test]
    async fn a_long_list_is_cut_but_says_how_long_it_is() {
        let (list, asked) = read(|_| Ok(list_bytes(numbered(0..520), 520, false))).await;
        let list = list.unwrap();
        assert_eq!((list.rows.len(), list.of), (MOST, Some(520)));
        assert_eq!(asked, [0]);
        // Nothing listed is an answer. Rows held back are not, whether or not
        // Spotify says how many.
        let (list, _) = read(|_| Ok(list_bytes(Vec::new(), 0, false))).await;
        assert_eq!(list.unwrap(), Rows::default());
        let (list, _) = read(|_| Err(refused(ErrorKind::NotFound))).await;
        assert_eq!(list.unwrap(), Rows::default());
        assert!(Page::parse(&list_bytes(Vec::new(), 4, false), 0).is_err());
        assert!(Page::parse(&list_bytes(Vec::new(), 0, true), 0).is_err());
        assert!(Page::parse(b"\xff\xff not a list", 0).is_err());
    }

    #[tokio::test]
    async fn a_list_in_pages_is_read_until_enough_or_its_end() {
        let page = |from: usize, whole: usize| {
            let to = (from + 100).min(whole);
            Ok(list_bytes(numbered(from..to), whole as i32, to < whole))
        };
        let (list, asked) = read(|from| page(from, 3000)).await;
        let list = list.unwrap();
        assert_eq!((list.rows.len(), list.of), (MOST, Some(3000)));
        assert_eq!(asked, [0, 100, 200, 300, 400]);
        let (list, asked) = read(|from| page(from, 250)).await;
        let list = list.unwrap();
        assert_eq!((list.rows.len(), list.of, list.unread), (250, None, false));
        assert_eq!(asked, [0, 100, 200]);
        // A length that counts rows Spotify leaves out asks for nothing more.
        let (list, _) = read(|from| {
            let items = if from == 0 {
                numbered(0..8)
            } else {
                Vec::new()
            };
            Ok(list_bytes(items, 10, false))
        })
        .await;
        let list = list.unwrap();
        assert_eq!((list.rows.len(), list.of, list.unread), (8, None, false));
    }

    #[tokio::test]
    async fn a_later_page_failing_keeps_the_rows_before_it() {
        let read_with = |kind| {
            read(move |from| match from {
                0 => Ok(list_bytes(numbered(0..100), 3000, true)),
                _ => Err(refused(kind)),
            })
        };
        let list = read_with(ErrorKind::Unavailable).await.0.unwrap();
        assert_eq!(
            (list.rows.len(), list.of, list.unread),
            (100, Some(3000), true)
        );
        // Spotify not taking pages is no failure to try again after, and
        // neither is it answering the first page every time.
        let list = read_with(ErrorKind::InvalidArgument).await.0.unwrap();
        assert_eq!((list.rows.len(), list.unread), (100, false));
        let (list, asked) = read(|_| Ok(list_bytes(numbered(0..100), 3000, true))).await;
        let list = list.unwrap();
        assert_eq!(
            (list.rows.len(), list.of, list.unread),
            (100, Some(3000), false)
        );
        assert_eq!(asked, [0, 100]);
        let (list, _) = read(|_| Err(refused(ErrorKind::Unavailable))).await;
        assert!(list.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_page_ends_the_list_there() {
        let get = |from: usize| async move {
            if from > 0 {
                std::future::pending::<()>().await;
            }
            Ok(list_bytes(numbered(0..100), 3000, true))
        };
        let list = pages(get, Instant::now() + LISTS_WITHIN).await.unwrap();
        assert_eq!((list.rows.len(), list.unread), (100, true));
    }

    #[test]
    fn a_sample_is_read_whatever_the_layout_of_its_traits() {
        let identities = identities();
        assert_eq!(
            identities.found.len(),
            2,
            "a refused sample has no identity"
        );
        assert_eq!(
            identities.gone,
            HashSet::from(["spotify:sample:withdrawn".to_owned()])
        );
        assert_eq!(identities.found[ON_SPOTIFY].track.as_deref(), Some(LINKED));
        assert_eq!(
            identities.found[ELSEWHERE],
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

    const WITHDRAWN: &str = "spotify:track:0000000000000withdrawn";

    fn songs(found: Vec<(String, DatedSong)>) -> Songs {
        Songs {
            found: found.into_iter().collect(),
            gone: BTreeSet::from([WITHDRAWN.to_owned()]),
        }
    }

    #[test]
    fn play_counts_are_read_for_the_songs_that_have_one() {
        let kind = ExtensionKind::ON_PLATFORM_REPUTATION_TRAIT;
        let mut response = BatchedExtensionResponse::new();
        // Field 3 as a number: 300 plays, none, and an answer refused.
        response.extended_metadata = vec![trait_answer(
            kind,
            vec![
                (
                    LINKED,
                    200,
                    [&field(1, b"x")[..], &[0x18, 0xac, 0x02]].concat(),
                ),
                (SAMPLER, 200, vec![0x18, 0]),
                (OWN, 404, vec![0x18, 5]),
            ],
        )];
        assert_eq!(read_plays(&response), [(LINKED.to_owned(), 300)]);
    }

    #[test]
    fn songs_are_named_by_their_track_and_other_samples_by_their_identity() {
        let identities = identities();
        let answers = Answers::new([
            Ok(rows(vec![item(ON_SPOTIFY, &[]), item(ELSEWHERE, &[])])),
            Ok(rows(vec![item(SAMPLER, &[]), item(WITHDRAWN, &[])])),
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
        let songs = songs(vec![
            song(LINKED, "Sliced Tomatoes", "Just Brothers"),
            song(SAMPLER, "The Rockafeller Skank", "Fatboy Slim"),
        ]);
        let links = answers.assemble(OWN, &identities, &songs);
        assert!(!links.incomplete());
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
        let answers = Answers::new([
            failed(),
            Ok(rows(vec![item(SAMPLER, &[])])),
            Ok(Rows::default()),
        ])
        .unwrap();
        let songs = songs(vec![song(SAMPLER, "The Rockafeller Skank", "Fatboy Slim")]);
        let links = answers.assemble(OWN, &Identities::default(), &songs);
        assert!(links.samples.unread && links.incomplete());
        assert!(!links.sampled_by.unread && !links.covers.unread);
        assert_eq!(links.sampled_by.rows.len(), 1);
    }

    /// Details Spotify could not give now make a list unread, and are
    /// counted. Details it no longer has do neither, even for a whole list.
    #[test]
    fn details_missing_for_now_are_told_from_withdrawn_ones() {
        let assembled = |items: Vec<Item>| {
            let answers =
                Answers::new([Ok(rows(items)), Ok(Rows::default()), Ok(Rows::default())]).unwrap();
            let songs = songs(vec![song(SAMPLER, "The Rockafeller Skank", "Fatboy Slim")]);
            let list = answers.assemble(OWN, &identities(), &songs).samples;
            (list.rows.len(), list.total, list.unread)
        };
        let withdrawn = [item(WITHDRAWN, &[]), item("spotify:sample:withdrawn", &[])];
        assert_eq!(assembled(withdrawn.to_vec()), (0, 0, false));
        let unanswered = item("spotify:track:000000000000unanswered", &[]);
        assert_eq!(
            assembled(vec![item(SAMPLER, &[]), unanswered]),
            (1, 2, true)
        );
        let refused = item("spotify:sample:refused", &[]);
        assert_eq!(assembled(vec![refused]), (0, 1, true));
        // A sample whose track is unread shows by name, without its track.
        assert_eq!(assembled(vec![item(ON_SPOTIFY, &[])]), (1, 1, true));
    }

    /// A newer answer never loses rows only the shown one could read.
    #[test]
    fn a_newer_answer_keeps_what_it_could_not_read() {
        let list = |count: usize, unread| List {
            rows: vec![Related::default(); count],
            total: count,
            unread,
        };
        let shown = Links {
            samples: list(2, true),
            sampled_by: list(40, false),
            covers: list(3, true),
            ..Default::default()
        };
        let new = Links {
            samples: list(5, false),
            sampled_by: list(0, true),
            covers: list(1, true),
            ..Default::default()
        };
        let merged = new.over(shown);
        assert_eq!(merged.samples, list(5, false));
        assert_eq!(merged.sampled_by, list(40, false));
        assert_eq!(merged.covers, list(3, true));
    }
}
