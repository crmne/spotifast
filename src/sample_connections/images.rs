//! Portraits resolved by MusicBrainz identity, never by an ambiguous name search.

use anyhow::Result;
use serde_json::Value;

use super::{Provider, valid_id};

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Picture {
    pub url: String,
    pub source: String,
    pub credit: String,
}

impl Provider {
    /// A contributor's photo, by their MusicBrainz ID.
    pub async fn portrait(&self, id: &str) -> Result<Option<Picture>> {
        if !valid_id(id) {
            return Ok(None);
        }
        let value = self
            .get(
                &format!("artist/{id}"),
                &[("inc", "url-rels".into()), ("fmt", "json".into())],
            )
            .await?;
        if value.get("id").and_then(Value::as_str) != Some(id) {
            return Ok(None);
        }
        if let Some(artist) = spotify_artist_page(&value)
            && let Some(picture) = self.spotify_preview(&artist).await
        {
            return Ok(Some(picture));
        }
        // Only follow a verified Wikidata relationship for this artist.
        let Some(entity) = wikidata_entity(&value) else {
            return Ok(None);
        };
        let url = format!("https://www.wikidata.org/wiki/Special:EntityData/{entity}.json");
        let value = self.get_url(url.parse()?).await?;
        let Some(filename) = portrait_filename(&value, &entity) else {
            return Ok(None);
        };
        let mut url = reqwest::Url::parse("https://commons.wikimedia.org/w/api.php")?;
        url.query_pairs_mut().extend_pairs([
            ("action", "query"),
            ("prop", "imageinfo"),
            ("titles", &format!("File:{filename}")),
            ("iiprop", "url|extmetadata"),
            ("iiurlwidth", "256"),
            ("format", "json"),
            ("formatversion", "2"),
        ]);
        Ok(commons_picture(&self.get_url(url).await?))
    }

    /// The thumbnail of a Spotify page, through Spotify's documented
    /// link-preview API, which needs no grant or browser. Only the thumbnail
    /// is read; the returned embed HTML is never rendered.
    async fn spotify_preview(&self, page: &str) -> Option<Picture> {
        let mut url = reqwest::Url::parse("https://open.spotify.com/oembed").ok()?;
        url.query_pairs_mut().append_pair("url", page);
        spotify_picture(&self.get_url(url).await.ok()?, page)
    }
}

/// Spotify's image ID prefix for an artist photo.
const ARTIST_PHOTO: &str = "ab676161";

/// The Spotify artist page an artist's streaming relationship names.
pub(super) fn spotify_artist_page(value: &Value) -> Option<String> {
    value.get("relations")?.as_array()?.iter().find_map(|r| {
        if r.get("target-type").and_then(Value::as_str) != Some("url")
            || !matches!(
                r.get("type").and_then(Value::as_str),
                Some("free streaming" | "streaming")
            )
        {
            return None;
        }
        artist_page(r.pointer("/url/resource")?.as_str()?)
    })
}

/// `url` in its plain form, if it is a Spotify artist page.
fn artist_page(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    let id = url.path().strip_prefix("/artist/")?;
    (url.host_str() == Some("open.spotify.com")
        && matches!(url.scheme(), "https" | "http")
        && id.len() == 22
        && id.bytes().all(|b| b.is_ascii_alphanumeric()))
    .then(|| format!("https://open.spotify.com/artist/{id}"))
}

fn spotify_picture(value: &Value, page: &str) -> Option<Picture> {
    let url = reqwest::Url::parse(value.get("thumbnail_url")?.as_str()?).ok()?;
    // Artist link previews sometimes use an album cover when no portrait exists.
    // Accept only an artist photo, not that album fallback.
    if !url
        .path()
        .strip_prefix("/image/")?
        .starts_with(ARTIST_PHOTO)
    {
        return None;
    }
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some(
                "i.scdn.co"
                    | "image-cdn-ak.spotifycdn.com"
                    | "image-cdn-fa.spotifycdn.com"
                    | "image-cdn-ev.spotifycdn.com"
            )
        )
    {
        return None;
    }
    Some(Picture {
        url: url.into(),
        source: page.into(),
        credit: "Spotify".into(),
    })
}

fn wikidata_entity(value: &Value) -> Option<String> {
    value.get("relations")?.as_array()?.iter().find_map(|r| {
        if r.get("type").and_then(Value::as_str) != Some("wikidata")
            || r.get("target-type").and_then(Value::as_str) != Some("url")
        {
            return None;
        }
        let url = reqwest::Url::parse(r.pointer("/url/resource")?.as_str()?).ok()?;
        if url.host_str() != Some("www.wikidata.org") || !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let id = url.path().strip_prefix("/wiki/")?;
        (id.starts_with('Q') && id.len() > 1 && id[1..].bytes().all(|b| b.is_ascii_digit()))
            .then(|| id.to_owned())
    })
}

fn portrait_filename<'a>(value: &'a Value, entity: &str) -> Option<&'a str> {
    value
        .get("entities")?
        .get(entity)?
        .pointer("/claims/P18")?
        .as_array()?
        .iter()
        .filter(|claim| claim.get("rank").and_then(Value::as_str) != Some("deprecated"))
        .filter_map(|claim| {
            let snak = claim.get("mainsnak")?;
            if snak.get("snaktype").and_then(Value::as_str) != Some("value")
                || snak.get("datatype").and_then(Value::as_str) != Some("commonsMedia")
            {
                return None;
            }
            let file = snak.pointer("/datavalue/value")?.as_str()?.trim();
            (!file.is_empty() && !file.contains('|')).then_some((claim, file))
        })
        .min_by_key(|(claim, _)| claim.get("rank").and_then(Value::as_str) != Some("preferred"))
        .map(|(_, filename)| filename)
}

fn commons_picture(value: &Value) -> Option<Picture> {
    let info = value
        .pointer("/query/pages")?
        .as_array()?
        .first()?
        .get("imageinfo")?
        .as_array()?
        .first()?;
    let url = info.get("thumburl").or_else(|| info.get("url"))?.as_str()?;
    let mut url = reqwest::Url::parse(url).ok()?;
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("upload.wikimedia.org" | "thumb.wikimedia.org")
        )
    {
        return None;
    }
    // The API can append campaign parameters. They are not needed to load a photo.
    url.set_query(None);
    url.set_fragment(None);
    let source = info.get("descriptionurl")?.as_str()?;
    let source_url = reqwest::Url::parse(source).ok()?;
    if source_url.scheme() != "https" || source_url.host_str() != Some("commons.wikimedia.org") {
        return None;
    }
    let metadata = info.get("extmetadata")?;
    let author = crate::util::strip_html(metadata.pointer("/Artist/value")?.as_str()?);
    let license = crate::util::strip_html(metadata.pointer("/LicenseShortName/value")?.as_str()?);
    if author.trim().is_empty() || license.trim().is_empty() {
        return None;
    }
    Some(Picture {
        url: url.into(),
        source: source.into(),
        credit: format!("{} · {} · Wikimedia Commons", author.trim(), license.trim()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spotify_portraits_use_the_linked_artist_and_ignore_embed_html() {
        let artist = "https://open.spotify.com/artist/4Y7tXHSEejGu1vQ9bwDdXW";
        let linked = |url| json!({"relations":[{"type":"free streaming","target-type":"url","url":{"resource":url}}]});
        assert_eq!(
            spotify_artist_page(&linked(artist)).as_deref(),
            Some(artist)
        );
        for bad in [
            "https://example.com/artist/4Y7tXHSEejGu1vQ9bwDdXW",
            "https://open.spotify.com/artist/invalid",
            "https://open.spotify.com/track/4Y7tXHSEejGu1vQ9bwDdXW",
        ] {
            assert!(spotify_artist_page(&linked(bad)).is_none());
        }
        let preview = json!({"thumbnail_url":"https://image-cdn-fa.spotifycdn.com/image/ab67616100005174c20ed3229eeced918966a009", "html":"<iframe>never rendered</iframe>"});
        let photo = spotify_picture(&preview, artist).unwrap();
        assert_eq!(photo.source, artist);
        assert_eq!(photo.credit, "Spotify");
        assert!(
            spotify_picture(
                &json!({"html":"<img src='https://example.com/photo'>"}),
                artist
            )
            .is_none()
        );
        assert!(
            spotify_picture(
                &json!({"thumbnail_url":"https://example.com/photo"}),
                artist
            )
            .is_none()
        );
        // An album cover stands in for a missing artist photo.
        let cover = json!({"thumbnail_url":"https://i.scdn.co/image/ab67616d00001e02d959dca6f179a6387de63066"});
        assert!(spotify_picture(&cover, artist).is_none());
    }

    #[test]
    fn portraits_follow_only_the_linked_entity_and_skip_deprecated_images() {
        let link = |url| json!({"relations":[{"type":"wikidata","target-type":"url","url":{"resource":url}}]});
        assert_eq!(
            wikidata_entity(&link("https://www.wikidata.org/wiki/Q272619")),
            Some("Q272619".into())
        );
        for bad in [
            "https://example.com/wiki/Q1",
            "https://www.wikidata.org/wiki/Q1/../../Q2",
            "https://www.wikidata.org/wiki/Q1x",
        ] {
            assert!(wikidata_entity(&link(bad)).is_none());
        }
        let image = |rank, file| json!({"rank":rank,"mainsnak":{"snaktype":"value","datatype":"commonsMedia","datavalue":{"value":file}}});
        let value = json!({"entities":{"Q1":{"claims":{"P18":[image("deprecated","Wrong.jpg"),image("normal","Old.jpg"),image("preferred","Portrait.jpg")]}}}});
        assert_eq!(portrait_filename(&value, "Q1"), Some("Portrait.jpg"));
        assert_eq!(portrait_filename(&value, "Q2"), None);
    }

    #[test]
    fn portrait_keeps_attribution_and_rejects_untrusted_hosts_or_missing_credits() {
        let mut value = json!({"query":{"pages":[{"imageinfo":[{
            "thumburl":"https://upload.wikimedia.org/wikipedia/commons/thumb/a/ab/Artist.jpg/256px-Artist.jpg?utm_source=test",
            "descriptionurl":"https://commons.wikimedia.org/wiki/File:Artist.jpg",
            "extmetadata":{"Artist":{"value":"<a href='url'>A &amp; B</a>"},"LicenseShortName":{"value":"CC BY 2.0"}}
        }]}]}});
        let picture = commons_picture(&value).unwrap();
        assert_eq!(picture.credit, "A & B · CC BY 2.0 · Wikimedia Commons");
        assert!(!picture.url.contains('?'));
        value["query"]["pages"][0]["imageinfo"][0]["thumburl"] =
            json!("https://example.com/face.jpg");
        assert!(commons_picture(&value).is_none());
        value["query"]["pages"][0]["imageinfo"][0]["extmetadata"] = Value::Null;
        assert!(commons_picture(&value).is_none());
    }
}
