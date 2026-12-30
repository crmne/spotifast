//! Diagnostic, read only: what Spotify lists for a song's samples and its
//! contributors, as it answers and as Sample connections reads it, run with the
//! stored playback credential.
//!
//!   cargo run --example samples_probe -- spotify:track:3n3Ppam7vgaVa1iaRUc9Lp

use std::time::Instant;

use librespot_core::{Session, SessionConfig, cache::Cache};
use librespot_protocol::extended_metadata::{BatchedEntityRequest, EntityRequest, ExtensionQuery};
use librespot_protocol::extension_kind::ExtensionKind;
use librespot_protocol::playlist4_external::SelectedListContent;
use protobuf::{EnumOrUnknown, Message as _};

/// How many rows of each list are printed.
const ROWS: usize = 5;

fn main() -> anyhow::Result<()> {
    fastframe_log::Logging::new("spotifast", env!("CARGO_PKG_VERSION"))
        .filter("warn,spotifast::sample_connections=debug")
        .init()?;
    let tracks: Vec<String> = std::env::args().skip(1).collect();
    anyhow::ensure!(!tracks.is_empty(), "usage: samples_probe <track URI>...");
    let dirs = spotifast::paths::AppDirs::discover().dirs;
    let cache = Cache::new::<&std::path::Path>(None, None, None, None)?.with_memory_credentials();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let store = spotifast::credentials::Store::new(dirs);
        let loaded = store
            .lease(spotifast::credentials::Slot::Playback)
            .load()
            .await?;
        let Some(spotifast::credentials::Grant::Playback(credentials)) = loaded.grant else {
            anyhow::bail!("Enable playback in Spotifast first");
        };
        let session = Session::new(SessionConfig::default(), Some(cache));
        session.connect(credentials, false).await?;
        for uri in tracks {
            println!("\n==== {uri}");
            let id = uri.rsplit(':').next().unwrap_or_default();
            for list in ["track-samples", "track-sampled-in", "track-covers"] {
                if let Err(error) = raw(&session, list, id).await {
                    println!("{list}: {error:#}");
                }
            }
            let own = [
                ExtensionKind::CREDITS_V2_TRAIT,
                ExtensionKind::ON_PLATFORM_REPUTATION_TRAIT,
            ];
            if let Err(error) = traits(&session, &uri, &own).await {
                println!("traits: {error:#}");
            }
            let start = Instant::now();
            match spotifast::sample_connections::credits::credits(&session, &uri).await {
                Err(error) => println!("credits as read: {error:#}"),
                Ok(people) => {
                    println!(
                        "credits as read, in {} ms: {} people",
                        start.elapsed().as_millis(),
                        people.len()
                    );
                    for person in &people {
                        println!("  {person:?}");
                    }
                    // Which of the two has an artist's photo.
                    if let Some(artist) = people.iter().find_map(|person| person.uri.as_ref()) {
                        let kinds = [ExtensionKind::VISUAL_IDENTITY_TRAIT];
                        if let Err(error) = traits(&session, artist, &kinds).await {
                            println!("{artist}: {error:#}");
                        }
                    }
                }
            }
            let start = Instant::now();
            match spotifast::sample_connections::spotify::links(&session, &uri).await {
                Err(error) => println!("as read: {error:#}"),
                Ok(links) => {
                    println!(
                        "as read, in {} ms: {} samples, sampled by {}, {} covers{}",
                        start.elapsed().as_millis(),
                        links.samples.total,
                        links.sampled_by.total,
                        links.covers.total,
                        if links.incomplete() {
                            ", incomplete"
                        } else {
                            ""
                        }
                    );
                    for related in links.samples.rows.iter().take(ROWS) {
                        println!("  {related:?}");
                    }
                }
            }
        }
        anyhow::Ok(())
    })
}

/// Prints a list's rows with their attributes, and the traits of its samples,
/// whose layout librespot does not define.
async fn raw(session: &Session, list: &str, id: &str) -> anyhow::Result<()> {
    let endpoint = format!("/playlist/v2/list/{list}/{id}");
    let client = session.spclient();
    let bytes = client
        .request(&reqwest::Method::GET, &endpoint, None, None)
        .await?;
    let answer = SelectedListContent::parse_from_bytes(&bytes)?;
    println!(
        "{list}: {} rows of {}, truncated: {}",
        answer.contents.items.len(),
        answer.length(),
        answer.contents.truncated()
    );
    for item in answer.contents.items.iter().take(ROWS) {
        let attributes: Vec<_> = item
            .attributes
            .format_attributes
            .iter()
            .map(|attribute| format!("{}={}", attribute.key(), attribute.value()))
            .collect();
        println!("  {} {}", item.uri(), attributes.join("; "));
        if !item.uri().starts_with("spotify:sample:") {
            continue;
        }
        let kinds = [
            ExtensionKind::IDENTITY_TRAIT,
            ExtensionKind::VISUAL_IDENTITY_TRAIT,
        ];
        traits(session, item.uri(), &kinds).await?;
    }
    Ok(())
}

/// Prints what Spotify answers for `kinds` of details of `uri`.
async fn traits(session: &Session, uri: &str, kinds: &[ExtensionKind]) -> anyhow::Result<()> {
    let mut request = BatchedEntityRequest::new();
    request.entity_request.push(EntityRequest {
        entity_uri: uri.into(),
        query: kinds
            .iter()
            .map(|kind| ExtensionQuery {
                extension_kind: EnumOrUnknown::new(*kind),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    });
    for array in &session
        .spclient()
        .get_extended_metadata(request)
        .await?
        .extended_metadata
    {
        for data in &array.extension_data {
            println!(
                "    {:?} {}: {}",
                array.extension_kind,
                data.header.status_code,
                data.extension_data.value.escape_ascii()
            );
        }
    }
    Ok(())
}
