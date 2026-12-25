//! Spotify links as they arrive from outside: the desktop's URL handler,
//! the command line, and a second launch handing one to the running
//! instance.
//!
//! Every shape Spotify hands out comes back as the one canonical URI,
//! `spotify:<kind>:<id>` or `spotify:search:<encoded query>`, or nothing
//! when it is not something the app can open.

/// Resource pages. Search links carry text instead of a resource id.
const KINDS: [&str; 7] = [
    "track",
    "album",
    "artist",
    "playlist",
    "show",
    "episode",
    "prerelease",
];

/// The canonical form of a context URI Spotify reports as playing.
/// Personalized playlists report their context with the owner embedded,
/// `spotify:user:NAME:playlist:ID`, while the app's models hold the plain
/// `spotify:playlist:ID`; strict comparisons need the one shape.
pub fn canonical_context_uri(uri: &str) -> String {
    if let Some(rest) = uri.strip_prefix("spotify:user:") {
        // The collection context reports the account id raw, while the app compares
        // it against the encoded URI it plays. Return the encoded form so both match.
        if let Some(name) = rest.strip_suffix(":collection")
            && !name.is_empty()
            && !name.contains(':')
        {
            let decoded = percent_encoding::percent_decode_str(name).decode_utf8_lossy();
            return liked_songs_uri(&decoded);
        }
        const PLAYLIST: &str = ":playlist:";
        if let Some(at) = rest.find(PLAYLIST) {
            let id = &rest[at + PLAYLIST.len()..];
            if !id.is_empty() && !id.contains(':') {
                return format!("spotify:playlist:{id}");
            }
        }
    }
    uri.to_owned()
}

/// What a user id keeps readable where Spotify wants it percent-encoded.
const USER_ID: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// A user id as a segment of a request path. Spotify answers a raw `zoé`
/// with 400 there, as it does in a context URI. An id that arrives encoded
/// already, from a URI, stays as it is.
pub(crate) fn user_id_segment(user_id: &str) -> String {
    const SEGMENT: &percent_encoding::AsciiSet = &USER_ID.remove(b'%');
    percent_encoding::utf8_percent_encode(user_id, SEGMENT).to_string()
}

/// The `spotify:user:<id>:collection` URI of an account's Liked Songs.
///
/// Spotify expects the user id percent-encoded in a context URI: an account
/// whose id has an accent, such as `zoé`, must be sent as `zo%C3%A9`, or the
/// Web API answers 400 `Invalid context uri` and the collection will not play.
/// Unreserved characters stay as they are, so an alphanumeric id is unchanged.
pub fn liked_songs_uri(user_id: &str) -> String {
    format!("spotify:user:{}:collection", encode_user_id(user_id))
}

/// An account id as Spotify writes it in a URI or a link: percent-encoded,
/// unreserved characters as they are.
pub fn encode_user_id(user_id: &str) -> String {
    let id = percent_encoding::utf8_percent_encode(user_id, USER_ID);
    id.to_string()
}

/// An account id kept encoded, as people read it: `zo%C3%A9` reads `zoé`.
/// An id of unreserved characters is unchanged.
pub fn shown_user_id(id: &str) -> std::borrow::Cow<'_, str> {
    percent_encoding::percent_decode_str(id).decode_utf8_lossy()
}

/// The account id a URI or link segment names, in the encoded form the app
/// keeps it in, or `None` when it is not one. The segment is decoded once,
/// so `a%2Elistener` is `a.listener` and `zo%C3%A9` stays as it is.
pub fn user_id(segment: &str) -> Option<String> {
    let id = percent_encoding::percent_decode_str(segment)
        .decode_utf8()
        .ok()?;
    valid_user_id(&id).then(|| encode_user_id(&id))
}

/// The canonical `spotify:<kind>:<id>` behind `text`, or `None` when it is
/// not a link to a track, album, artist, playlist, show, episode, prerelease, or search.
///
/// Accepted: `spotify:track:ID`, the old `spotify:user:NAME:playlist:ID`,
/// `spotify://track/ID`, and `https://open.spotify.com/track/ID` with or
/// without a locale segment (`/intl-de/`), a query string, or the old
/// `/user/NAME/playlist/ID` shape.
pub fn parse(text: &str) -> Option<String> {
    if let Some(query) = search_query(text) {
        return Some(format!(
            "spotify:search:{}",
            percent_encoding::utf8_percent_encode(&query, percent_encoding::NON_ALPHANUMERIC)
        ));
    }
    let text = text.trim();
    let mut segments: Vec<&str> = if let Some(rest) = text.strip_prefix("spotify://") {
        // The URL shape of the URI: `spotify://track/ID`, or the web
        // address with its scheme swapped.
        let mut segments = path_segments(rest);
        if segments.first().is_some_and(|host| is_web_host(host)) {
            segments.remove(0);
        }
        segments
    } else if let Some(rest) = text.strip_prefix("spotify:") {
        rest.split(':').filter(|part| !part.is_empty()).collect()
    } else {
        let rest = text
            .strip_prefix("https://")
            .or_else(|| text.strip_prefix("http://"))?;
        let mut segments = path_segments(rest);
        if !segments.first().is_some_and(|host| is_web_host(host)) {
            return None;
        }
        segments.remove(0);
        segments
    };
    // Old playlist links carry the owner: spotify:user:NAME:playlist:ID.
    if segments.len() >= 4 && segments[0] == "user" && segments[2] == "playlist" {
        segments.drain(..2);
    }
    // The web address may start with a locale: open.spotify.com/intl-de/…
    if segments
        .first()
        .is_some_and(|first| first.starts_with("intl-"))
    {
        segments.remove(0);
    }
    let [kind, id, ..] = segments.as_slice() else {
        return None;
    };
    let kind = kind.to_ascii_lowercase();
    if kind == "user" && segments.len() == 2 {
        return user_id(id).map(|id| format!("spotify:user:{id}"));
    }
    if !KINDS.contains(&kind.as_str()) || !is_id(id) {
        return None;
    }
    Some(format!("spotify:{kind}:{id}"))
}

/// Decodes a search link once. A path's `+` is literal, not a form-encoded
/// space. Canonical links encode the whole query so delimiters and Unicode
/// survive command-line, D-Bus, Apple Event and line-based socket delivery.
pub fn search_query(text: &str) -> Option<String> {
    let text = text.trim();
    let encoded = if text.starts_with("spotify:") && !text.starts_with("spotify://") {
        let (kind, query) = text.strip_prefix("spotify:")?.split_once(':')?;
        if !kind.eq_ignore_ascii_case("search") {
            return None;
        }
        query
    } else {
        let path = if let Some(rest) = text.strip_prefix("spotify://") {
            match rest.split_once('/') {
                Some((host, path)) if is_web_host(host) => path,
                _ => rest,
            }
        } else {
            let rest = text
                .strip_prefix("https://")
                .or_else(|| text.strip_prefix("http://"))?;
            let (host, path) = rest.split_once('/')?;
            if !is_web_host(host) {
                return None;
            }
            path
        };
        let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
        let path = if path.starts_with("intl-") {
            path.split_once('/')?.1
        } else {
            path
        };
        let (kind, query) = path.split_once('/').unwrap_or((path, ""));
        if !kind.eq_ignore_ascii_case("search") {
            return None;
        }
        query
    };
    let query = percent_encoding::percent_decode_str(encoded)
        .decode_utf8()
        .ok()?;
    (!query.chars().any(char::is_control)).then(|| query.into_owned())
}

/// The path of a web address split at slashes, its query and fragment
/// dropped, empty segments (a trailing slash) with them.
fn path_segments(rest: &str) -> Vec<&str> {
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    rest[..end]
        .split('/')
        .filter(|part| !part.is_empty())
        .collect()
}

fn is_web_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "open.spotify.com" | "play.spotify.com"
    )
}

/// A decoded account id. Older accounts chose their own, so it can hold any
/// letter, but nothing that would split a URI, a saved route or a request
/// path, and no `%` that a second decoding would read.
fn valid_user_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id != "."
        && id != ".."
        && !id
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '?' | '#' | '%'))
}

fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_id_in_a_path_is_encoded_once() {
        assert_eq!(user_id_segment("jürgen"), "j%C3%BCrgen");
        assert_eq!(user_id_segment("j%C3%BCrgen"), "j%C3%BCrgen");
        assert_eq!(user_id_segment("a b/c?d"), "a%20b%2Fc%3Fd");
        assert_eq!(user_id_segment("user.name-1_2~3"), "user.name-1_2~3");
    }

    #[test]
    fn liked_songs_uri_percent_encodes_a_non_ascii_user_id() {
        // #given / #when / #then
        assert_eq!(liked_songs_uri("zoé"), "spotify:user:zo%C3%A9:collection");
        // Unreserved characters stay readable
        assert_eq!(
            liked_songs_uri("user.name-1_2~3"),
            "spotify:user:user.name-1_2~3:collection"
        );
        // A plain alphanumeric id is byte-for-byte unchanged
        assert_eq!(liked_songs_uri("demo"), "spotify:user:demo:collection");
        assert_eq!(liked_songs_uri("a b"), "spotify:user:a%20b:collection");
    }

    #[test]
    fn a_reported_collection_context_canonicalizes_to_the_encoded_uri() {
        // #given / #when / #then
        assert_eq!(
            canonical_context_uri("spotify:user:zoé:collection"),
            "spotify:user:zo%C3%A9:collection"
        );
        assert_eq!(
            canonical_context_uri("spotify:user:zo%C3%A9:collection"),
            "spotify:user:zo%C3%A9:collection"
        );
        assert_eq!(
            canonical_context_uri("spotify:user:demo:collection"),
            "spotify:user:demo:collection"
        );
        // Playlist contexts keep their existing canonical form
        assert_eq!(
            canonical_context_uri("spotify:user:carmine:playlist:37i9dQZF1DXcBWIGoYBM5M"),
            "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M"
        );
    }

    #[test]
    fn prerelease_web_and_protocol_links_keep_the_prerelease_id() {
        for link in [
            "spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL",
            "spotify://prerelease/0kRaNkRxpO16BjxJU0IQAL",
            "https://open.spotify.com/prerelease/0kRaNkRxpO16BjxJU0IQAL?si=ignored&go=1",
            "https://open.spotify.com/intl-ru/prerelease/0kRaNkRxpO16BjxJU0IQAL",
        ] {
            assert_eq!(
                parse(link).as_deref(),
                Some("spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL")
            );
        }
        assert!(parse("https://open.spotify.com/prerelease/invalid-id").is_none());
    }

    /// Every shape Spotify's own apps and site hand out lands on the one
    /// URI the app navigates by.
    #[test]
    fn every_link_shape_becomes_the_one_uri() {
        // #given / #when / #then
        for (link, uri) in [
            (
                "spotify:track:4uLU6hMCjMI75M1A2tKUQC",
                "spotify:track:4uLU6hMCjMI75M1A2tKUQC",
            ),
            (
                "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
                "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
            ),
            (
                "spotify:user:carmine:playlist:37i9dQZF1DXcBWIGoYBM5M",
                "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
            ),
            (
                "spotify://album/1DFixLWuPkv3KT3TnV35m3",
                "spotify:album:1DFixLWuPkv3KT3TnV35m3",
            ),
            (
                "spotify://open.spotify.com/artist/4Z8W4fKeB5YxbusRsdQVPb",
                "spotify:artist:4Z8W4fKeB5YxbusRsdQVPb",
            ),
            (
                "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC",
                "spotify:track:4uLU6hMCjMI75M1A2tKUQC",
            ),
            (
                "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC?si=abc123&nd=1",
                "spotify:track:4uLU6hMCjMI75M1A2tKUQC",
            ),
            (
                "https://open.spotify.com/intl-it/album/1DFixLWuPkv3KT3TnV35m3/",
                "spotify:album:1DFixLWuPkv3KT3TnV35m3",
            ),
            (
                "https://open.spotify.com/user/carmine/playlist/37i9dQZF1DXcBWIGoYBM5M",
                "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
            ),
            (
                "http://play.spotify.com/show/4rOoJ6Egrf8K2IrywzwOMk",
                "spotify:show:4rOoJ6Egrf8K2IrywzwOMk",
            ),
            (
                "https://OPEN.SPOTIFY.COM/episode/512ojhOuo1ktJprKbVcKyQ#top",
                "spotify:episode:512ojhOuo1ktJprKbVcKyQ",
            ),
            (
                "  spotify:Artist:4Z8W4fKeB5YxbusRsdQVPb\n",
                "spotify:artist:4Z8W4fKeB5YxbusRsdQVPb",
            ),
        ] {
            assert_eq!(parse(link).as_deref(), Some(uri), "{link}");
        }
    }

    #[test]
    fn profile_links_open_a_persistable_page() {
        use crate::model::Page;
        for (link, id) in [
            ("spotify:user:a.listener", "a.listener"),
            ("https://open.spotify.com/user/a.listener", "a.listener"),
            (
                "https://open.spotify.com/user/a%2Elistener?si=abc#top",
                "a.listener",
            ),
            ("spotify:user:zo%C3%A9", "zo%C3%A9"),
            ("spotify:user:zoé", "zo%C3%A9"),
            ("https://open.spotify.com/intl-de/user/zo%c3%a9", "zo%C3%A9"),
        ] {
            let uri = parse(link).unwrap();
            assert_eq!(Page::from_uri(&uri), Some(Page::User(id.into())), "{link}");
        }
        for page in [
            Page::User("a".into()),
            Page::Followers("a".into()),
            Page::Following("zo%C3%A9".into()),
        ] {
            assert_eq!(Page::decode(&page.encode()), Some(page));
        }
        assert_eq!(
            Page::decode("user:zoé"),
            Some(Page::User("zo%C3%A9".into()))
        );
        for link in [
            "https://open.spotify.com/user/../other",
            "https://open.spotify.com/user/a%2Fb",
            "https://open.spotify.com/user/%2E%2E",
            "spotify:user:a%3Ab",
            "spotify:user:a%2525",
            "spotify:user:%FF",
        ] {
            assert!(parse(link).is_none(), "{link}");
        }
        assert_eq!(Page::decode("user:a%2Fb"), None);
    }

    /// What is not a page here, or not Spotify's at all, is refused rather
    /// than guessed at.
    #[test]
    fn what_is_not_a_page_is_refused() {
        // #given / #when / #then
        for link in [
            "",
            "spotify:",
            "spotify:track",
            "spotify:track:",
            "spotify:search:bad%0Aquery",
            "spotify:station:track:4uLU6hMCjMI75M1A2tKUQC",
            "spotify:local:Artist:Album:Song:180",
            "spotify:track:4uLU6hMCjMI75M1A2tKUQC/../etc",
            "spotify:track:a b",
            "https://example.com/track/4uLU6hMCjMI75M1A2tKUQC",
            "https://open.spotify.com/",
            "https://open.spotify.com/intl-it/",
            "file:///etc/passwd",
            "4uLU6hMCjMI75M1A2tKUQC",
        ] {
            assert_eq!(parse(link), None, "{link:?}");
        }
        let long = format!("spotify:track:{}", "x".repeat(65));
        assert_eq!(parse(&long), None);
    }

    #[test]
    fn search_links_preserve_the_query_across_normalization_and_delivery() {
        for (link, query) in [
            (
                "https://open.spotify.com/search/here%20comes%20the%20sun",
                "here comes the sun",
            ),
            (
                "https://open.spotify.com/intl-de/search/artist%3ABj%C3%B6rk?si=share#top",
                "artist:Björk",
            ),
            (
                "spotify:search:artist:Radiohead year:1997",
                "artist:Radiohead year:1997",
            ),
            ("spotify://search/%E6%9D%B1%E4%BA%AC", "東京"),
            ("spotify://open.spotify.com/search/AC%2FDC", "AC/DC"),
            ("http://play.spotify.com/search/C%2B%2B+100%25", "C+++100%"),
            ("spotify:search:%2520", "%20"),
            ("https://open.spotify.com/search", ""),
            ("https://open.spotify.com/search/", ""),
            ("spotify:search:", ""),
        ] {
            assert_eq!(search_query(link).as_deref(), Some(query), "{link}");
            let canonical = parse(link).unwrap();
            assert_eq!(search_query(&canonical).as_deref(), Some(query));
            assert_eq!(parse(&canonical).as_ref(), Some(&canonical));
            assert!(canonical.is_ascii() && !canonical.contains(['\n', ' ']));
        }
        for invalid in [
            "https://example.com/search/song",
            "https://open.spotify.com.evil/search/song",
            "https://user@open.spotify.com/search/song",
            "file:///search/song",
            "spotify:search:bad%FFutf8",
            "https://open.spotify.com/search/line%0Abreak",
            "spotify:search:zero%00byte",
        ] {
            assert_eq!(parse(invalid), None, "{invalid}");
        }
    }
}
