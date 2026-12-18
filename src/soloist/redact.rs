const IDENTIFIER_LENGTH: usize = 32;

pub struct Redaction {
    secrets: Vec<(String, &'static str)>,
}

impl Redaction {
    pub fn new(key: &str, account: &str) -> Self {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .and_then(|home| home.into_string().ok())
            .map(|home| home.trim_end_matches(['/', '\\']).to_owned());
        let mut secrets = vec![(key.to_owned(), "<key>"), (account.to_owned(), "<account>")];
        secrets.extend(home.map(|home| (home, "~")));
        secrets.retain(|(secret, _)| secret.len() > 1);
        Self { secrets }
    }

    pub fn line(&self, line: &str) -> String {
        let mut text = line.to_owned();
        for (secret, label) in &self.secrets {
            if text.contains(secret.as_str()) {
                text = text.replace(secret.as_str(), label);
            }
        }
        identifiers(&queries(&text))
    }
}

fn queries(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(scheme) = rest.find("://") {
        let end = rest[scheme..]
            .find(char::is_whitespace)
            .map_or(rest.len(), |offset| scheme + offset);
        let url = &rest[..end];
        match url[scheme..].find('?') {
            Some(query) => {
                out.push_str(&url[..scheme + query]);
                out.push_str("?<query>");
            }
            None => out.push_str(url),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn identifiers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.len() >= IDENTIFIER_LENGTH {
            out.push_str("<id>");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redaction() -> Redaction {
        Redaction {
            secrets: vec![
                ("secret-key".into(), "<key>"),
                ("31zz3bafwfzcoutttfs7rdg67ca4".into(), "<account>"),
                ("/home/listener".into(), "~"),
            ],
        }
    }

    #[test]
    fn the_account_and_its_session_are_named_by_label() {
        let redaction = redaction();
        assert_eq!(
            redaction.line(
                "Session restored from store, session: [session:31zz3bafwfzcoutttfs7rdg67ca4]"
            ),
            "Session restored from store, session: [session:<account>]"
        );
        assert_eq!(
            redaction.line("started with --api-key secret-key"),
            "started with --api-key <key>"
        );
    }

    #[test]
    fn paths_lose_the_home_folder_and_the_account_hash() {
        assert_eq!(
            redaction().line(
                "cache_path: /home/listener/.local/state/spotifast/soloist/accounts/f7f49c0c05e545f5e3f6df87701985c698004da4a554e79a38a4e0f968460bb1/cache"
            ),
            "cache_path: ~/.local/state/spotifast/soloist/accounts/<id>/cache"
        );
    }

    #[test]
    fn identifiers_and_queries_go_but_tracks_and_numbers_stay() {
        let redaction = redaction();
        assert_eq!(
            redaction.line("ready, device_name=Spotifast Soloist (768242fc) device_id=5bda7d0a-e14f-490f-a362-06502dd229f2"),
            "ready, device_name=Spotifast Soloist (768242fc) device_id=<id>"
        );
        assert_eq!(
            redaction.line(
                "GET https://spclient.wg.spotify.com/metadata?token=abc&market=from_token done"
            ),
            "GET https://spclient.wg.spotify.com/metadata?<query> done"
        );
        let kept = "playing spotify:track:2q0pew6PrdLSZI2TYcJBMd \"Palisades\" [1:00 / 3:09] bitrate: 1400000 bits/s";
        assert_eq!(redaction.line(kept), kept);
    }
}
