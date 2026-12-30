//! Who made a song: the credits Spotify's own apps list for it, read over
//! the playback session, with the photos of those who have an artist page.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use librespot_core::Session;
use librespot_protocol::extended_metadata::BatchedExtensionResponse;
use librespot_protocol::extension_kind::ExtensionKind;
use protobuf::Message as _;
use tokio::time::{Instant, timeout};

use super::spotify::{after, entity_request, fields, image, is_id};
use crate::api::models::Image;
use crate::session_reads;

const CREDITS_WITHIN: Duration = Duration::from_secs(10);
/// Photos only add to the names, so they get less time.
const PHOTOS_WITHIN: Duration = Duration::from_secs(5);
const ARTISTS_AT_ONCE: usize = 50;
/// Covers a portrait at twice its size.
const PHOTO_WIDTH: u32 = 160;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contributor {
    pub name: String,
    /// What they did, as Spotify words it, in its order.
    pub roles: Vec<String>,
    /// Their `spotify:artist:` URI, for those with an artist page.
    pub uri: Option<String>,
    pub photo: Option<String>,
}

/// The people Spotify credits on a song, in its order.
pub async fn credits(session: &Session, uri: &str) -> Result<Vec<Contributor>> {
    let request = entity_request([uri], &[ExtensionKind::CREDITS_V2_TRAIT]);
    let response = timeout(
        CREDITS_WITHIN,
        session.spclient().get_extended_metadata(request),
    )
    .await
    .context("Spotify took too long to answer")??;
    let mut people = read(&response)?;
    let mut photos = photos(
        session,
        &people.iter().filter_map(|p| p.uri.clone()).collect(),
    )
    .await;
    for person in &mut people {
        person.photo = person.uri.as_ref().and_then(|uri| photos.remove(uri));
    }
    Ok(people)
}

fn read(response: &BatchedExtensionResponse) -> Result<Vec<Contributor>> {
    let array = response
        .extended_metadata
        .iter()
        .find(|array| array.extension_kind.enum_value() == Ok(ExtensionKind::CREDITS_V2_TRAIT))
        .context("Spotify answered no credits")?;
    let provider = array.header.provider_error_status;
    if !matches!(provider, 0 | 200) {
        bail!("credits provider answered {provider}");
    }
    let data = array
        .extension_data
        .first()
        .context("Spotify answered no credits")?;
    match data.header.status_code {
        0 | 200 => people(&data.extension_data.value),
        // Nobody is listed.
        404 | 451 => Ok(Vec::new()),
        status => bail!("credits answered {status}"),
    }
}

/// The people in a `CreditsTrait`, which librespot does not define. Its field
/// 1 repeats: one role of one person each, with the name in field 1, the
/// role in 2 and, for those who have one, their artist page in 3.
fn people(bytes: &[u8]) -> Result<Vec<Contributor>> {
    let rows: Vec<_> = fields(bytes)
        .into_iter()
        .filter(|(number, _)| *number == 1)
        .collect();
    let mut people: Vec<Contributor> = Vec::new();
    for (_, row) in &rows {
        let row = fields(row);
        let field = |wanted: u32| {
            row.iter()
                .find(|(number, _)| *number == wanted)
                .map(|(_, value)| value.as_slice())
        };
        let text = |wanted| {
            field(wanted)
                .and_then(|value| std::str::from_utf8(value).ok())
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        let Some(name) = text(1) else { continue };
        let uri = field(3)
            .and_then(|value| after(value, "spotify:artist:", is_id))
            .map(|id| format!("spotify:artist:{id}"));
        let same = |person: &&mut Contributor| match (&person.uri, &uri) {
            (Some(known), Some(uri)) => known == uri,
            // A second role may come without the page the first one had.
            _ => person.name.to_lowercase() == name.to_lowercase(),
        };
        let person = match people.iter_mut().find(same) {
            Some(person) => person,
            None => {
                people.push(Contributor {
                    name: name.to_owned(),
                    ..Default::default()
                });
                people.last_mut().expect("just added")
            }
        };
        person.uri = person.uri.take().or(uri);
        if let Some(role) = text(2)
            && !person.roles.iter().any(|known| known == role)
        {
            person.roles.push(role.to_owned());
        }
    }
    if people.is_empty() && !rows.is_empty() {
        // Told from a song nobody is credited on, should the layout change.
        bail!("credits not understood");
    }
    Ok(people)
}

/// The photos of `artists`, by URI, as far as they come in time. One missing
/// leaves a placeholder, never an error.
async fn photos(session: &Session, artists: &BTreeSet<String>) -> HashMap<String, String> {
    let deadline = Instant::now() + PHOTOS_WITHIN;
    let mut photos = HashMap::new();
    // The first answer is small. An artist's whole record is not, so it is
    // only asked for when the first has no photo.
    for kind in [
        ExtensionKind::VISUAL_IDENTITY_TRAIT,
        ExtensionKind::ARTIST_V4,
    ] {
        let missing: Vec<_> = artists
            .iter()
            .filter(|uri| !photos.contains_key(*uri))
            .collect();
        let requests = missing.chunks(ARTISTS_AT_ONCE).map(|uris| async move {
            let request = entity_request(uris.iter().map(|uri| uri.as_str()), &[kind]);
            Ok(session.spclient().get_extended_metadata(request).await?)
        });
        for response in session_reads::answered(requests, deadline).await {
            photos.extend(read_photos(&response));
        }
    }
    photos
}

fn read_photos(response: &BatchedExtensionResponse) -> HashMap<String, String> {
    let mut photos = HashMap::new();
    for array in &response.extended_metadata {
        for data in &array.extension_data {
            if !matches!(data.header.status_code, 0 | 200) {
                continue;
            }
            let bytes = &data.extension_data.value;
            let photo = match array.extension_kind.enum_value() {
                Ok(ExtensionKind::VISUAL_IDENTITY_TRAIT) => image(bytes),
                Ok(ExtensionKind::ARTIST_V4) => portrait(bytes),
                _ => None,
            };
            if let Some(photo) = photo {
                photos.insert(data.entity_uri.clone(), photo);
            }
        }
    }
    photos
}

fn portrait(bytes: &[u8]) -> Option<String> {
    let artist = librespot_protocol::metadata::Artist::parse_from_bytes(bytes).ok()?;
    let images: Vec<_> = artist
        .portrait_group
        .image
        .iter()
        .chain(&artist.portrait)
        .filter(|image| !image.file_id().is_empty())
        .map(|image| Image {
            url: format!(
                "https://i.scdn.co/image/{}",
                librespot_core::FileId::from(image.file_id())
            ),
            width: u32::try_from(image.width()).ok().filter(|width| *width > 0),
            height: None,
        })
        .collect();
    crate::api::models::pick_image(&images, PHOTO_WIDTH).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::super::spotify::tests::{field, trait_answer};
    use super::*;

    const LINKED: &str = "spotify:artist:4Y7tXHSEejGu1vQ9bwDdXW";
    const NAMESAKE: &str = "spotify:artist:0000000000000000000002";
    const PHOTO: &str = "ab6761610000e5ebc20ed3229eeced918966a009";

    /// A row as Spotify writes it, with fields this app does not read.
    fn row(name: &str, role: &str, uri: Option<&str>) -> Vec<u8> {
        let mut row = [field(1, name.as_bytes()), field(2, role.as_bytes())].concat();
        if let Some(uri) = uri {
            row.extend(field(3, uri.as_bytes()));
            row.extend(field(4, &field(1, uri.as_bytes())));
        }
        row.extend(field(6, &field(1, b"Performers")));
        field(1, &row)
    }

    fn answer(status: i32, value: Vec<u8>) -> BatchedExtensionResponse {
        let mut response = BatchedExtensionResponse::new();
        response.extended_metadata = vec![trait_answer(
            ExtensionKind::CREDITS_V2_TRAIT,
            vec![("spotify:track:x", status, value)],
        )];
        response
    }

    #[test]
    fn a_persons_roles_are_put_together_in_spotifys_order() {
        let value = [
            row("Fatboy Slim", "Main Artist", Some(LINKED)),
            row("Winifred Terry", "Composer", None),
            row("Fatboy Slim", "Producer", Some(LINKED)),
            // A role without the page, and a repeated one.
            row("fatboy slim", "Mixer", None),
            row("Fatboy Slim", "Producer", Some(LINKED)),
            // Somebody else of that name.
            row("Fatboy Slim", "Lyricist", Some(NAMESAKE)),
            field(2, b"A label"),
        ]
        .concat();
        let person = |name: &str, roles: &[&str], uri: Option<&str>| Contributor {
            name: name.into(),
            roles: roles.iter().map(|role| (*role).into()).collect(),
            uri: uri.map(str::to_owned),
            photo: None,
        };
        assert_eq!(
            read(&answer(200, value)).unwrap(),
            [
                person(
                    "Fatboy Slim",
                    &["Main Artist", "Producer", "Mixer"],
                    Some(LINKED)
                ),
                person("Winifred Terry", &["Composer"], None),
                person("Fatboy Slim", &["Lyricist"], Some(NAMESAKE)),
            ]
        );
    }

    /// Nobody credited is an answer. A refusal, silence, or a layout that is
    /// not understood is not taken for it.
    #[test]
    fn no_credits_are_told_from_unread_ones() {
        assert!(read(&answer(200, Vec::new())).unwrap().is_empty());
        assert!(read(&answer(200, field(2, b"A label"))).unwrap().is_empty());
        assert!(read(&answer(404, Vec::new())).unwrap().is_empty());
        assert!(read(&answer(503, Vec::new())).is_err());
        assert!(read(&BatchedExtensionResponse::new()).is_err());
        assert!(read(&answer(200, field(1, &field(9, b"moved")))).is_err());
    }

    #[test]
    fn photos_come_from_either_answer_about_an_artist() {
        use librespot_protocol::metadata::{Artist, Image};
        let mut artist = Artist::new();
        for (width, id) in [(640, 1), (160, 2), (64, 3)] {
            let mut image = Image::new();
            image.set_file_id(vec![id; 20]);
            image.set_width(width);
            artist
                .portrait_group
                .mut_or_insert_default()
                .image
                .push(image);
        }
        let link = field(
            1,
            &field(1, format!("https://i.scdn.co/image/{PHOTO}").as_bytes()),
        );
        let mut response = BatchedExtensionResponse::new();
        response.extended_metadata = vec![
            trait_answer(
                ExtensionKind::VISUAL_IDENTITY_TRAIT,
                vec![(LINKED, 200, link), ("refused", 404, Vec::new())],
            ),
            trait_answer(
                ExtensionKind::ARTIST_V4,
                vec![(NAMESAKE, 200, artist.write_to_bytes().unwrap())],
            ),
        ];
        assert_eq!(
            read_photos(&response),
            HashMap::from([
                (LINKED.into(), format!("https://i.scdn.co/image/{PHOTO}")),
                (
                    NAMESAKE.into(),
                    format!("https://i.scdn.co/image/{}", "02".repeat(20))
                ),
            ])
        );
    }
}
