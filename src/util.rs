//! Small helpers shared across the application.

use std::borrow::Cow;

use crate::i18n::{Locale, gettext, ngettext, pgettext};

/// `3:45` for track lengths, `1:02:03` past an hour.
pub fn format_duration_ms(ms: u32) -> String {
    let total = ms / 1000;
    let hours = total / 3600;
    let minutes = (total / 60) % 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// `2 hr 13 min` for playlist totals, `45 min 12 sec` under an hour.
pub fn format_total_ms(locale: Locale, ms: u64) -> String {
    let total = ms / 1000;
    let hours = total / 3600;
    let minutes = (total / 60) % 60;
    let seconds = total % 60;
    if hours > 0 {
        // Translators: A length of time, abbreviated. Keep {hours} and {minutes}.
        gettext(locale, "{hours} hr {minutes} min")
            .replace("{hours}", &hours.to_string())
            .replace("{minutes}", &minutes.to_string())
    } else if minutes > 0 {
        // Translators: A length of time, abbreviated. Keep {minutes} and {seconds}.
        gettext(locale, "{minutes} min {seconds} sec")
            .replace("{minutes}", &minutes.to_string())
            .replace("{seconds}", &seconds.to_string())
    } else {
        // Translators: A length of time, abbreviated. Keep {seconds}.
        gettext(locale, "{seconds} sec").replace("{seconds}", &seconds.to_string())
    }
}

/// Episode lengths read as `1 hr 12 min` or `38 min`.
pub fn format_episode_ms(locale: Locale, ms: u32) -> String {
    let minutes = ms / 60_000;
    let hours = minutes / 60;
    if hours > 0 {
        gettext(locale, "{hours} hr {minutes} min")
            .replace("{hours}", &hours.to_string())
            .replace("{minutes}", &(minutes % 60).to_string())
    } else {
        // Translators: A length of time, abbreviated. Keep {minutes}.
        gettext(locale, "{minutes} min").replace("{minutes}", &minutes.max(1).to_string())
    }
}

/// Text as the filters compare it: lowercase, and without the accents on its
/// letters, so "istanbul" finds "İstanbul" and "beyonce" finds "Beyoncé". Both
/// the typed text and the text it is looked for in go through this. It is only
/// for comparing: never show the result.
pub fn search_key(text: &str) -> String {
    use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};

    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let lower = text.to_lowercase();
    // Decomposed, an accented letter is its plain letter and a combining mark.
    let plain = DecomposingNormalizerBorrowed::new_nfd()
        .normalize_iter(lower.chars())
        .filter(|c| !matches!(c, '\u{300}'..='\u{36f}'))
        .flat_map(|c| {
            // Letters of their own to Unicode, with nothing to take off.
            let (first, second) = match c {
                'ı' => ('i', None),
                'ø' => ('o', None),
                'ł' => ('l', None),
                'đ' => ('d', None),
                'ß' => ('s', Some('s')),
                'æ' => ('a', Some('e')),
                'œ' => ('o', Some('e')),
                _ => (c, None),
            };
            std::iter::once(first).chain(second)
        });
    // Composed again, so Korean syllables and Japanese voiced kana, which
    // decompose too, still only match themselves.
    ComposingNormalizerBorrowed::new_nfc()
        .normalize_iter(plain)
        .collect()
}

pub fn format_count(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(character);
    }
    out
}

/// `Jan 5, 2024` from an ISO-8601 timestamp or a bare date.
pub fn format_date(locale: Locale, iso: &str) -> String {
    let date = iso.get(..10).unwrap_or(iso);
    let mut parts = date.split('-');
    let (Some(year), Some(month)) = (parts.next(), parts.next()) else {
        return iso.to_string();
    };
    let day = parts.next();
    let month_name = match month {
        "01" => pgettext(locale, "month", "Jan"),
        "02" => pgettext(locale, "month", "Feb"),
        "03" => pgettext(locale, "month", "Mar"),
        "04" => pgettext(locale, "month", "Apr"),
        "05" => pgettext(locale, "month", "May"),
        "06" => pgettext(locale, "month", "Jun"),
        "07" => pgettext(locale, "month", "Jul"),
        "08" => pgettext(locale, "month", "Aug"),
        "09" => pgettext(locale, "month", "Sep"),
        "10" => pgettext(locale, "month", "Oct"),
        "11" => pgettext(locale, "month", "Nov"),
        "12" => pgettext(locale, "month", "Dec"),
        _ => return iso.to_string(),
    };
    let dated = match day.and_then(|day| day.trim_start_matches('0').parse::<u8>().ok()) {
        Some(day) => {
            // Translators: A date. {month} is an abbreviated month name; reorder as your language writes dates.
            gettext(locale, "{month} {day}, {year}").replace("{day}", &day.to_string())
        }
        // Translators: A month and year. {month} is an abbreviated month name.
        None => gettext(locale, "{month} {year}").into_owned(),
    };
    dated
        .replace("{month}", &month_name)
        .replace("{year}", year)
}

/// The window within which timestamps are rendered as relative dates (30 days).
pub const RELATIVE_DATE_LIMIT_SECONDS: i64 = 30 * 24 * 60 * 60;

/// Returns true when `iso` is an ISO timestamp within the relative date window
/// (the past 30 days up to `now`).
pub fn is_relative_date(iso: &str, now: jiff::Timestamp) -> bool {
    let Ok(added) = iso.parse::<jiff::Timestamp>() else {
        return false;
    };
    let seconds = added.duration_until(now).as_secs_f64().floor() as i64;
    (0..RELATIVE_DATE_LIMIT_SECONDS).contains(&seconds)
}

/// How long until [`format_relative_date`] will produce a different label for
/// `iso`, or `None` when the date is outside the relative window.
///
/// Using the next bucket boundary avoids repainting every second for labels
/// like "5 minutes ago" or "3 days ago" when the window is otherwise idle.
pub fn relative_date_refresh_after(iso: &str, now: jiff::Timestamp) -> Option<std::time::Duration> {
    let added = iso.parse::<jiff::Timestamp>().ok()?;
    let elapsed = added.duration_until(now);
    let seconds = elapsed.as_secs_f64().floor() as i64;
    if !(0..RELATIVE_DATE_LIMIT_SECONDS).contains(&seconds) {
        return None;
    }
    let next_secs = if seconds < 60 {
        seconds + 1
    } else if seconds < 60 * 60 {
        (seconds / 60 + 1) * 60
    } else if seconds < 24 * 60 * 60 {
        (seconds / (60 * 60) + 1) * (60 * 60)
    } else if seconds < 7 * 24 * 60 * 60 {
        (seconds / (24 * 60 * 60) + 1) * (24 * 60 * 60)
    } else {
        ((seconds / (7 * 24 * 60 * 60) + 1) * (7 * 24 * 60 * 60)).min(RELATIVE_DATE_LIMIT_SECONDS)
    };
    let remaining = jiff::SignedDuration::from_secs(next_secs) - elapsed;
    let wait = std::time::Duration::try_from(remaining).unwrap_or(std::time::Duration::ZERO);
    Some(wait.max(std::time::Duration::from_millis(100)))
}

/// `5 minutes ago` for recent ISO-8601 timestamps, otherwise the usual date.
///
/// Dates are shown relatively for their first 30 days, matching the playlist
/// table's compact, time-aware presentation. `now` is an argument so callers
/// can render against one instant and the boundary behaviour stays testable.
pub fn format_relative_date(locale: Locale, iso: &str, now: jiff::Timestamp) -> String {
    let Ok(added) = iso.parse::<jiff::Timestamp>() else {
        return format_date(locale, iso);
    };
    let seconds = added.duration_until(now).as_secs_f64().floor() as i64;
    if !(0..RELATIVE_DATE_LIMIT_SECONDS).contains(&seconds) {
        return format_date(locale, iso);
    }

    let (count, text) = if seconds < 60 {
        let count = seconds;
        let text = ngettext(
            locale,
            // Translators: How long ago a song was added. Keep {count}.
            "{count} second ago",
            "{count} seconds ago",
            count as u32,
        );
        (count, text)
    } else if seconds < 60 * 60 {
        let count = seconds / 60;
        let text = ngettext(
            locale,
            // Translators: How long ago a song was added. Keep {count}.
            "{count} minute ago",
            "{count} minutes ago",
            count as u32,
        );
        (count, text)
    } else if seconds < 24 * 60 * 60 {
        let count = seconds / (60 * 60);
        let text = ngettext(
            locale,
            // Translators: How long ago a song was added. Keep {count}.
            "{count} hour ago",
            "{count} hours ago",
            count as u32,
        );
        (count, text)
    } else if seconds < 7 * 24 * 60 * 60 {
        let count = seconds / (24 * 60 * 60);
        // Translators: How long ago a song was added. Keep {count}.
        let text = ngettext(locale, "{count} day ago", "{count} days ago", count as u32);
        (count, text)
    } else {
        let count = seconds / (7 * 24 * 60 * 60);
        let text = ngettext(
            locale,
            // Translators: How long ago a song was added. Keep {count}.
            "{count} week ago",
            "{count} weeks ago",
            count as u32,
        );
        (count, text)
    };
    text.replace("{count}", &count.to_string())
}

/// Tears the id out of `spotify:track:abc` and friends.
pub fn uri_id(uri: &str) -> Option<&str> {
    uri.rsplit(':').next().filter(|id| !id.is_empty())
}

pub fn uri_kind(uri: &str) -> Option<&str> {
    let mut parts = uri.split(':');
    parts.next()?;
    parts.next()
}

/// Spotify's radio station seeded by a song, playlist, album, or artist.
pub fn station_uri(seed: &str) -> Option<String> {
    let kind = uri_kind(seed)?;
    let id = uri_id(seed)?;
    (seed == format!("spotify:{kind}:{id}")
        && matches!(kind, "track" | "playlist" | "album" | "artist"))
    .then(|| format!("spotify:station:{kind}:{id}"))
}

/// The song, playlist, album, or artist a radio station is seeded by.
pub fn station_seed(station: &str) -> Option<String> {
    let seed = format!("spotify:{}", station.strip_prefix("spotify:station:")?);
    station_uri(&seed).is_some().then_some(seed)
}

pub fn open_spotify_url(uri: &str) -> Option<String> {
    let kind = uri_kind(uri)?;
    let id = uri_id(uri)?;
    Some(format!("https://open.spotify.com/{kind}/{id}"))
}

/// The menu-bar shape for macOS: the circle with the play triangle punched
/// out. macOS template images use only the alpha channel and paint the
/// shape themselves, black in a light menu bar and white in a dark one.
pub fn tray_template_rgba(size: usize) -> Vec<u8> {
    let mut rgba = mark_rgba(size, false);
    for pixel in rgba.as_chunks_mut::<4>().0 {
        // The triangle is the dark colour; make it a hole instead.
        if pixel[1] < 128 {
            pixel[3] = 0;
        }
        pixel[0] = 0;
        pixel[1] = 0;
        pixel[2] = 0;
    }
    rgba
}

/// The mark rasterised to pixels: the window icon, the trays and the logo
/// drawn in the app (`theme::logo`) all use this one picture.
///
/// It is the polished disc of `packaging/icons` at every size: a darker rim
/// around a lit face.
pub fn app_icon_rgba(size: usize) -> Vec<u8> {
    mark_rgba(size, true)
}

/// Mixes two colours, `t` of the way from `a` to `b`.
fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// How far `p` is from the triangle `a`, `b`, `c`: zero inside it.
fn triangle_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    let edge = |a: (f32, f32), b: (f32, f32)| {
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        let (px, py) = (p.0 - a.0, p.1 - a.1);
        let along = ((px * ex + py * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
        let (dx, dy) = (px - ex * along, py - ey * along);
        ((dx * dx + dy * dy).sqrt(), ex * py - ey * px)
    };
    let (d1, s1) = edge(a, b);
    let (d2, s2) = edge(b, c);
    let (d3, s3) = edge(c, a);
    let inside = (s1 >= 0.0 && s2 >= 0.0 && s3 >= 0.0) || (s1 <= 0.0 && s2 <= 0.0 && s3 <= 0.0);
    if inside { 0.0 } else { d1.min(d2).min(d3) }
}

/// The mark on a 128-unit square, as `packaging/icons/spotifast.svg` draws
/// it: a disc of radius 62 and a play triangle with corners rounded by 5,
/// set a little left of its box so it looks centred. `polished` adds the
/// darker rim, the lit face and the bright edge between them.
fn mark_rgba(size: usize, polished: bool) -> Vec<u8> {
    const GREEN: [f32; 3] = [30.0, 215.0, 96.0];
    const INK: [f32; 3] = [11.0, 14.0, 12.0];
    let mut rgba = vec![0u8; size * size * 4];
    // The disc keeps two pixels of margin, so its edge is never clipped.
    let unit = (size as f32 / 2.0 - 2.0) / 62.0;
    let origin = size as f32 / 2.0 - 64.0 * unit;
    for y in 0..size {
        for x in 0..size {
            // The pixel's centre in the mark's own units.
            let u = (x as f32 + 0.5 - origin) / unit;
            let v = (y as f32 + 0.5 - origin) / unit;
            let distance = ((u - 64.0).powi(2) + (v - 64.0).powi(2)).sqrt();
            let coverage = ((62.0 - distance) * unit + 0.5).clamp(0.0, 1.0);
            if coverage <= 0.0 {
                continue;
            }
            let mut colour = if polished {
                let rim = mix([24.0, 192.0, 85.0], [12.0, 138.0, 58.0], (v - 2.0) / 124.0);
                let lit = (v - 8.0) / 112.0;
                let face = if lit < 0.55 {
                    mix([92.0, 240.0, 149.0], GREEN, lit / 0.55)
                } else {
                    mix(GREEN, [21.0, 182.0, 80.0], (lit - 0.55) / 0.45)
                };
                let on_face = ((54.4 - distance) * unit + 0.5).clamp(0.0, 1.0);
                let mut colour = mix(rim, face, on_face);
                // The bright edge where the face meets the rim: light at
                // the top, shaded at the bottom.
                let edge = (1.0 - (distance - 55.0).abs() / 0.9).clamp(0.0, 1.0);
                let (tone, strength) = if lit < 0.5 {
                    ([217.0, 255.0, 232.0], 1.0 - 1.3 * lit)
                } else {
                    ([10.0, 110.0, 46.0], 0.35 + 1.1 * (lit - 0.5))
                };
                colour = mix(colour, tone, edge * strength.clamp(0.0, 1.0));
                colour
            } else {
                GREEN
            };
            let triangle = triangle_distance((u, v), (49.2, 43.5), (49.2, 84.5), (86.1, 64.0));
            let glyph = ((5.0 - triangle) * unit + 0.5).clamp(0.0, 1.0);
            colour = mix(colour, INK, glyph);
            let index = (y * size + x) * 4;
            rgba[index] = colour[0].round() as u8;
            rgba[index + 1] = colour[1].round() as u8;
            rgba[index + 2] = colour[2].round() as u8;
            rgba[index + 3] = (coverage * 255.0) as u8;
        }
    }
    rgba
}

pub fn greeting(locale: Locale) -> Cow<'static, str> {
    match local_hour() {
        5..=11 => gettext(locale, "Good morning"),
        12..=17 => gettext(locale, "Good afternoon"),
        _ => gettext(locale, "Good evening"),
    }
}

fn local_hour() -> u8 {
    jiff::ZonedDateTime::now().hour() as u8
}

/// Strips the HTML Spotify embeds in playlist descriptions.
pub fn strip_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for character in text.chars() {
        match character {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(character),
            _ => {}
        }
    }
    decode_entities(&out)
}

/// The text [`strip_html`] gives, with the byte range of each `<a>` link in
/// it and where the link points.
pub fn html_links(text: &str) -> (String, Vec<(std::ops::Range<usize>, String)>) {
    let mut out = String::with_capacity(text.len());
    let mut links = Vec::new();
    let mut open: Option<(usize, String)> = None;
    let mut run = String::new();
    let mut tag: Option<String> = None;
    for character in text.chars() {
        match character {
            '<' => {
                out.push_str(&decode_entities(&std::mem::take(&mut run)));
                tag = Some(String::new());
            }
            '>' => {
                let Some(tag) = tag.take() else { continue };
                if let Some(href) = link_target(&tag) {
                    open = Some((out.len(), href));
                } else if tag.trim().eq_ignore_ascii_case("/a")
                    && let Some((start, href)) = open.take()
                    && start < out.len()
                {
                    links.push((start..out.len(), href));
                }
            }
            _ => match &mut tag {
                Some(tag) => tag.push(character),
                None => run.push(character),
            },
        }
    }
    out.push_str(&decode_entities(&run));
    (out, links)
}

/// Where an opening `<a>` tag points: its `href`, quoted or not. The
/// attributes are read one by one, so a `data-href`, or an `href` inside
/// another attribute's value, is not taken for it.
fn link_target(tag: &str) -> Option<String> {
    let mut rest = tag.strip_prefix(['a', 'A'])?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    loop {
        rest = rest.trim_start();
        let end = rest
            .find(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        let (name, after) = rest.split_at(end);
        let Some(after) = after.trim_start().strip_prefix('=') else {
            rest = after;
            continue;
        };
        let after = after.trim_start();
        let (value, next) = match after.chars().next() {
            Some(quote @ ('"' | '\'')) => after[1..].split_once(quote)?,
            _ => after.split_once(char::is_whitespace).unwrap_or((after, "")),
        };
        if name.eq_ignore_ascii_case("href") {
            return Some(decode_entities(value)).filter(|href| !href.is_empty());
        }
        rest = next;
    }
}

fn decode_entities(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&#x2F;", "/")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// The temporary files a replacement (fastframe-file) left in `dir`, which
/// a finished or failed one never does.
#[cfg(test)]
pub(crate) fn temporary_files(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".tmp"))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_find_letters_typed_without_their_accents() {
        for (name, typed) in [
            ("İstanbul", "istanbul"),
            ("İstanbul", "İSTANBUL"),
            ("Işıklar", "ışık"),
            ("IŞIK", "ışık"),
            ("Şarkı", "sarki"),
            ("Gözleri Aşka Gülen", "gozleri aska"),
            ("Beyoncé", "beyonce"),
            // The same name with its accent as a character of its own.
            ("Beyonce\u{301}", "beyoncé"),
            ("Sigur Rós", "ros"),
            ("Mø", "mo"),
            ("Łódź", "lodz"),
            ("Đen Vâu", "den vau"),
            ("Straße", "strasse"),
            ("Cœur de pirate", "coeur"),
            ("Ænima", "aenima"),
            ("Звёзды", "звезды"),
            ("Ξύλινα Σπαθιά", "ξυλινα σπαθια"),
            // Someone who types the accent finds a name written without it.
            ("Beyonce", "beyoncé"),
        ] {
            assert!(
                search_key(name).contains(&search_key(typed)),
                "{typed} should find {name}"
            );
        }
    }

    #[test]
    fn filters_keep_letters_that_are_not_accented_apart() {
        for (name, typed) in [
            ("İstanbul", "ankara"),
            // A voiced kana and a whole Korean syllable are other letters,
            // though Unicode decomposes them too.
            ("がく", "かく"),
            ("한국", "하"),
        ] {
            assert!(
                !search_key(name).contains(&search_key(typed)),
                "{typed} should not find {name}"
            );
        }
        assert_eq!(search_key("夜明けの街角"), "夜明けの街角");
        assert_eq!(search_key(""), "");
    }

    #[test]
    fn a_search_key_is_its_own_search_key() {
        for text in ["İstanbul", "Işıklar", "Beyonce\u{301}", "한국", "がく"] {
            let key = search_key(text);
            assert_eq!(search_key(&key), key);
        }
    }

    fn pixel(rgba: &[u8], size: usize, x: usize, y: usize) -> [u8; 4] {
        let index = (y * size + x) * 4;
        [
            rgba[index],
            rgba[index + 1],
            rgba[index + 2],
            rgba[index + 3],
        ]
    }

    /// The icon wears the polished disc at every size, and the tray
    /// template keeps its punched-out triangle.
    #[test]
    fn the_icon_is_polished_at_every_size() {
        // #given the icon at a dock size and at a tray size
        let (large, small) = (app_icon_rgba(128), app_icon_rgba(32));

        // #then both have a darker rim around a lighter face
        let rim = pixel(&large, 128, 64, 6);
        let face = pixel(&large, 128, 64, 20);
        assert!(
            face[1] > rim[1],
            "face {face:?} should be lighter than rim {rim:?}"
        );
        assert!(pixel(&small, 32, 16, 6)[1] > pixel(&small, 32, 16, 2)[1]);
        // #and a lit top fading to a deeper bottom
        let low = pixel(&large, 128, 64, 108);
        assert!(face[1] > low[1]);

        // #and both carry the dark triangle, a little right of centre
        for (icon, size) in [(&large, 128), (&small, 32)] {
            let centre = pixel(icon, size, size / 2 + size / 16, size / 2);
            assert!(centre[1] < 40, "triangle missing at {size}: {centre:?}");
        }

        // #and the corners stay clear
        assert_eq!(pixel(&large, 128, 1, 1)[3], 0);

        // #and the menu-bar template is the disc with the triangle cut out
        let template = tray_template_rgba(44);
        assert_eq!(pixel(&template, 44, 24, 22)[3], 0);
        assert_eq!(pixel(&template, 44, 8, 22), [0, 0, 0, 255]);
    }

    #[test]
    fn radio_stations_map_to_their_seeds_and_back() {
        for kind in ["track", "playlist", "album", "artist"] {
            let seed = format!("spotify:{kind}:4uLU6hMCjMI75M1A2tKUQC");
            let station = station_uri(&seed).expect("a station");
            assert_eq!(
                station,
                format!("spotify:station:{kind}:4uLU6hMCjMI75M1A2tKUQC")
            );
            assert_eq!(station_seed(&station).as_deref(), Some(seed.as_str()));
        }
        for seed in [
            "spotify:show:abc",
            "spotify:episode:abc",
            "spotify:user:me:collection",
            "spotify:track:",
            "track:abc",
        ] {
            assert_eq!(station_uri(seed), None, "{seed}");
        }
        assert_eq!(station_seed("spotify:playlist:abc"), None);
    }

    #[test]
    fn durations() {
        assert_eq!(format_duration_ms(225_000), "3:45");
        assert_eq!(format_duration_ms(3_723_000), "1:02:03");
        assert_eq!(format_total_ms(Locale::English, 7_980_000), "2 hr 13 min");
        assert_eq!(format_total_ms(Locale::English, 2_712_000), "45 min 12 sec");
        assert_eq!(format_episode_ms(Locale::English, 4_320_000), "1 hr 12 min");
    }

    #[test]
    fn counts_and_dates() {
        assert_eq!(format_count(1_234_567), "1,234,567");
        assert_eq!(format_count(12), "12");
        assert_eq!(
            format_date(Locale::English, "2024-01-05T10:00:00Z"),
            "Jan 5, 2024"
        );
        assert_eq!(format_date(Locale::English, "2024-03"), "Mar 2024");
        assert_eq!(format_date(Locale::English, "2024"), "2024");
    }

    #[test]
    fn recent_dates_are_relative_for_the_first_month() {
        let now: jiff::Timestamp = "2026-08-31T12:00:00Z".parse().unwrap();
        assert_eq!(
            format_relative_date(Locale::English, "2026-08-31T11:59:30Z", now),
            "30 seconds ago"
        );
        assert_eq!(
            format_relative_date(Locale::English, "2026-08-31T11:59:00Z", now),
            "1 minute ago"
        );
        assert_eq!(
            format_relative_date(Locale::English, "2026-08-31T11:00:00Z", now),
            "1 hour ago"
        );
        assert_eq!(
            format_relative_date(Locale::English, "2026-08-30T12:00:00Z", now),
            "1 day ago"
        );
        assert_eq!(
            format_relative_date(Locale::English, "2026-08-17T12:00:00Z", now),
            "2 weeks ago"
        );
        assert_eq!(
            format_relative_date(Locale::English, "2026-08-01T12:00:00Z", now),
            "Aug 1, 2026"
        );
        assert!(is_relative_date("2026-08-31T11:59:30Z", now));
        assert!(is_relative_date("2026-08-31T11:00:00Z", now));
        assert!(is_relative_date("2026-08-30T12:00:00Z", now));
        assert!(is_relative_date("2026-08-17T12:00:00Z", now));
        assert!(!is_relative_date("2026-08-01T12:00:00Z", now));
        assert!(!is_relative_date("2026-09-01T12:00:00Z", now));
        assert!(!is_relative_date("not-a-date", now));

        // Relative date detection is independent of locale wording.
        let pt = format_relative_date(Locale::PortugueseBrazil, "2026-08-31T11:59:30Z", now);
        assert!(!pt.ends_with(" ago"));
        assert!(is_relative_date("2026-08-31T11:59:30Z", now));
    }

    #[test]
    fn relative_date_refresh_waits_for_the_next_label_change() {
        use std::time::Duration;
        let now: jiff::Timestamp = "2026-08-31T12:00:00Z".parse().unwrap();

        let cases = [
            // 30 seconds ago -> next second in 1s.
            ("2026-08-31T11:59:30Z", Duration::from_secs(1)),
            // 9 minutes 45 seconds ago -> "10 minutes ago" in 15s.
            ("2026-08-31T11:50:15Z", Duration::from_secs(15)),
            // 2 hours ago -> "3 hours ago" in 1h.
            ("2026-08-31T10:00:00Z", Duration::from_secs(60 * 60)),
            // 2 days ago -> "3 days ago" in 24h.
            ("2026-08-29T12:00:00Z", Duration::from_secs(24 * 60 * 60)),
            // 14 days ago -> "3 weeks ago" in 7d.
            (
                "2026-08-17T12:00:00Z",
                Duration::from_secs(7 * 24 * 60 * 60),
            ),
            // 28 days ago -> calendar date at 30d boundary in 2d.
            (
                "2026-08-03T12:00:00Z",
                Duration::from_secs(2 * 24 * 60 * 60),
            ),
        ];
        for (iso, expected) in cases {
            let wait = relative_date_refresh_after(iso, now).expect("within relative window");
            assert_eq!(wait, expected, "for {iso}");
            let before = format_relative_date(Locale::English, iso, now);
            let after_time = now + jiff::SignedDuration::try_from(wait).unwrap();
            let after = format_relative_date(Locale::English, iso, after_time);
            assert_ne!(before, after, "label must change after {wait:?} for {iso}");
        }

        assert_eq!(
            relative_date_refresh_after("2026-08-01T12:00:00Z", now),
            None
        );
        assert_eq!(
            relative_date_refresh_after("2026-09-01T12:00:00Z", now),
            None
        );
        assert_eq!(relative_date_refresh_after("not-a-date", now), None);
    }

    #[test]
    fn dates_and_lengths_follow_the_interface_language() {
        let now: jiff::Timestamp = "2026-08-31T12:00:00Z".parse().unwrap();
        assert_eq!(format_date(Locale::Spanish, "2024-01-05"), "5 ene 2024");
        assert_eq!(format_date(Locale::Spanish, "2024-09"), "sept 2024");
        assert_eq!(format_total_ms(Locale::Spanish, 7_980_000), "2 h 13 min");
        assert_eq!(format_episode_ms(Locale::Spanish, 2_280_000), "38 min");
        for (added, expected) in [
            ("2026-08-31T11:59:59Z", "hace 1 segundo"),
            ("2026-08-31T11:58:00Z", "hace 2 minutos"),
            ("2026-08-30T12:00:00Z", "hace 1 día"),
            ("2026-08-17T12:00:00Z", "hace 2 semanas"),
        ] {
            assert_eq!(format_relative_date(Locale::Spanish, added, now), expected);
        }
        // Each language orders the date its own way.
        assert_eq!(format_date(Locale::Swedish, "2024-01-05"), "5 jan. 2024");
        assert_eq!(format_date(Locale::English, "2024-01-05"), "Jan 5, 2024");
        assert_eq!(
            format_relative_date(Locale::Swedish, "2026-08-30T12:00:00Z", now),
            "för 1 dag sedan"
        );
        assert_eq!(format_date(Locale::Turkish, "2024-01-05"), "5 Oca 2024");
        assert_eq!(format_date(Locale::Turkish, "2024-09"), "Eyl 2024");
        assert_eq!(format_total_ms(Locale::Turkish, 7_980_000), "2 sa 13 dk");
        assert_eq!(format_episode_ms(Locale::Turkish, 2_280_000), "38 dk");
        for (added, expected) in [
            ("2026-08-31T11:59:59Z", "1 saniye önce"),
            ("2026-08-31T11:58:00Z", "2 dakika önce"),
            ("2026-08-30T12:00:00Z", "1 gün önce"),
            ("2026-08-17T12:00:00Z", "2 hafta önce"),
        ] {
            assert_eq!(format_relative_date(Locale::Turkish, added, now), expected);
        }
        assert_eq!(
            format_date(Locale::Ukrainian, "2024-01-05"),
            "5 січ. 2024 р."
        );
        assert_eq!(format_date(Locale::Ukrainian, "2024-09"), "вер. 2024 р.");
        assert_eq!(format_total_ms(Locale::Ukrainian, 7_980_000), "2 год 13 хв");
        assert_eq!(format_episode_ms(Locale::Ukrainian, 2_280_000), "38 хв");
        for (added, expected) in [
            ("2026-08-31T11:59:59Z", "1 секунду тому"),
            ("2026-08-31T11:58:00Z", "2 хвилини тому"),
            ("2026-08-31T07:00:00Z", "5 годин тому"),
            ("2026-08-30T12:00:00Z", "1 день тому"),
            ("2026-08-17T12:00:00Z", "2 тижні тому"),
        ] {
            assert_eq!(
                format_relative_date(Locale::Ukrainian, added, now),
                expected
            );
        }
        assert_eq!(format_date(Locale::Korean, "2024-01-05"), "2024년 1월 5일");
        assert_eq!(format_date(Locale::Korean, "2024-09"), "2024년 9월");
        assert_eq!(format_total_ms(Locale::Korean, 7_980_000), "2시간 13분");
        assert_eq!(format_episode_ms(Locale::Korean, 2_280_000), "38분");
        for (added, expected) in [
            ("2026-08-31T11:59:59Z", "1초 전"),
            ("2026-08-31T11:58:00Z", "2분 전"),
            ("2026-08-31T07:00:00Z", "5시간 전"),
            ("2026-08-30T12:00:00Z", "1일 전"),
            ("2026-08-17T12:00:00Z", "2주 전"),
        ] {
            assert_eq!(format_relative_date(Locale::Korean, added, now), expected);
        }
        assert_eq!(format_date(Locale::Indonesian, "2024-01-05"), "5 Jan 2024");
        assert_eq!(format_date(Locale::Indonesian, "2024-09"), "Sep 2024");
        assert_eq!(
            format_total_ms(Locale::Indonesian, 7_980_000),
            "2 jam 13 mnt"
        );
        assert_eq!(format_episode_ms(Locale::Indonesian, 2_280_000), "38 mnt");
        for (added, expected) in [
            ("2026-08-31T11:59:59Z", "1 detik lalu"),
            ("2026-08-31T11:58:00Z", "2 menit lalu"),
            ("2026-08-31T11:00:00Z", "1 jam lalu"),
            ("2026-08-30T12:00:00Z", "1 hari lalu"),
            ("2026-08-17T12:00:00Z", "2 minggu lalu"),
        ] {
            assert_eq!(
                format_relative_date(Locale::Indonesian, added, now),
                expected
            );
        }
        assert_eq!(
            format_date(Locale::Vietnamese, "2024-01-05"),
            "5 Thg 1 2024"
        );
        assert_eq!(format_date(Locale::Vietnamese, "2024-09"), "Thg 9 2024");
        assert_eq!(
            format_total_ms(Locale::Vietnamese, 7_980_000),
            "2 giờ 13 phút"
        );
        assert_eq!(format_episode_ms(Locale::Vietnamese, 2_280_000), "38 phút");
        for (added, expected) in [
            ("2026-08-31T11:59:59Z", "1 giây trước"),
            ("2026-08-31T11:58:00Z", "2 phút trước"),
            ("2026-08-31T07:00:00Z", "5 giờ trước"),
            ("2026-08-30T12:00:00Z", "1 ngày trước"),
            ("2026-08-17T12:00:00Z", "2 tuần trước"),
        ] {
            assert_eq!(
                format_relative_date(Locale::Vietnamese, added, now),
                expected
            );
        }
    }

    #[test]
    fn relative_dates_fall_back_for_future_and_invalid_timestamps() {
        let now: jiff::Timestamp = "2026-08-31T12:00:00Z".parse().unwrap();
        assert_eq!(
            format_relative_date(Locale::English, "2026-09-01T12:00:00Z", now),
            "Sep 1, 2026"
        );
        assert_eq!(
            format_relative_date(Locale::English, "not-a-date", now),
            "not-a-date"
        );
    }

    #[test]
    fn uris() {
        assert_eq!(uri_id("spotify:track:abc"), Some("abc"));
        assert_eq!(uri_kind("spotify:playlist:x"), Some("playlist"));
        assert_eq!(
            open_spotify_url("spotify:album:z").as_deref(),
            Some("https://open.spotify.com/album/z")
        );
    }

    #[test]
    fn html_is_stripped() {
        assert_eq!(
            strip_html("Hi <a href=\"x\">there</a> &amp; you"),
            "Hi there & you"
        );
        assert_eq!(strip_html("ONE&#x2F;TWO&#x2F;THREE"), "ONE/TWO/THREE");
    }

    #[test]
    fn html_links_keep_where_each_link_points() {
        let html = "Mood: <a href=spotify:playlist:pl1>Chill &amp; Co</a>, more at \
                    <a href=\"https://example.com/?a=1&amp;b=2\">example</a>. <b>Enjoy</b>";
        let (text, links) = html_links(html);
        assert_eq!(text, strip_html(html));
        assert_eq!(text, "Mood: Chill & Co, more at example. Enjoy");
        let found: Vec<_> = links
            .iter()
            .map(|(range, href)| (&text[range.clone()], href.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("Chill & Co", "spotify:playlist:pl1"),
                ("example", "https://example.com/?a=1&b=2"),
            ]
        );
        // An anchor without a target, or never closed, is plain text.
        assert!(html_links("<a name=x>x</a> <a href='y'>y").1.is_empty());
        // Only the attribute named href counts, spaced or not.
        let spoofed = "<a data-href=\"https://spoof.example\" title='href=x' \
                       HREF = \"spotify:playlist:pl1\">x</a>";
        assert_eq!(
            html_links(spoofed).1,
            [(0..1, "spotify:playlist:pl1".to_string())]
        );
    }
}
