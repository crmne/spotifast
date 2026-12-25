//! an offline provider for one Japanese phrase. everything else falls through.

use serde_json::{Value, json};

const MANIFEST: &str = r#"{
    "id":"starter", "name":"Phrase book", "publisher":"Local example",
    "version":"0.1.0", "api":1,
    "capabilities":["provider:translate","provider:romanize"],
    "domains":[],
    "settings":[{"key":"greeting","type":"choice","label":"English greeting",
                 "options":["Good morning","Morning!"],"default":"Good morning"}]
}"#;

fn plan(_: &str) -> Result<String, String> {
    Ok(json!({"requests":[]}).to_string())
}

fn fulfil(input: &str) -> Result<String, String> {
    let call: Value = serde_json::from_str(input).map_err(|error| error.to_string())?;
    let lines = call["lines"].as_array().ok_or("expected lyric lines")?;
    let (key, phrase) = match call["kind"].as_str() {
        Some("translate") if call["target"] == "en" => (
            "translated",
            call["settings"]["greeting"]
                .as_str()
                .unwrap_or("Good morning"),
        ),
        Some("romanize") => ("romanized", "Ohayō"),
        _ => return Ok(json!({"miss":true}).to_string()),
    };
    // a hit owns the whole song, so leave partial matches to another provider.
    if lines.is_empty() || !lines.iter().all(|line| line == "おはよう") {
        return Ok(json!({"miss":true}).to_string());
    }
    Ok(json!({(key): vec![phrase; lines.len()]}).to_string())
}

woofer_plugin_sdk::register_plugin! { manifest = MANIFEST, plan = plan, fulfil = fulfil }

#[cfg(test)]
mod tests {
    use super::*;
    use woofer_plugin_sdk::harness::Plugin;

    #[test]
    fn the_built_module_answers_both_kinds_and_passes_other_songs_on() {
        let mut plugin = Plugin::from_local_artifact(env!("CARGO_PKG_NAME")).unwrap();
        for (kind, line, expected) in [
            (
                "translate",
                "おはよう",
                json!({"translated":["Good morning"]}),
            ),
            ("romanize", "おはよう", json!({"romanized":["Ohayō"]})),
            ("translate", "another lyric", json!({"miss":true})),
        ] {
            let input = json!({"kind":kind,"lines":[line],"target":"en"}).to_string();
            let plan: Value = serde_json::from_str(&plugin.plan(&input).unwrap()).unwrap();
            assert_eq!(plan, json!({"requests":[]}));
            let answer = plugin.fulfil(&input, &[]).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&answer).unwrap(), expected);
        }
    }
}
