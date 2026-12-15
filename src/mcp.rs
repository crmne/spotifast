//! `spotifast mcp`: the remote-control verbs as an MCP server on stdio, so an
//! AI agent gets typed tools instead of a shell. Each tool runs the same
//! `spotifast` verb a person would, so validation and waiting stay in one
//! place. Only the tools below exist: there is no way to run anything else.

use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// The MCP revision answered when the client names none.
const DEFAULT_VERSION: &str = "2025-06-18";

fn tools() -> Value {
    let text = |what: &str| json!({"type": "string", "description": what});
    json!([
        {
            "name": "play",
            "description": "Search Spotify and play the best match. Waits until it plays, then returns what plays, or an error.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": text("Words to search for"),
                    "kind": {"type": "string", "enum": ["track", "album", "artist", "playlist"], "description": "What to play; default track"}
                },
                "required": ["query"]
            }
        },
        {
            "name": "queue",
            "description": "Search Spotify for a song and add the best match to the queue.",
            "inputSchema": {
                "type": "object",
                "properties": {"query": text("Artist and title words")},
                "required": ["query"]
            }
        },
        {
            "name": "play_uri",
            "description": "Play a spotify: URI.",
            "inputSchema": {
                "type": "object",
                "properties": {"uri": text("A spotify: URI")},
                "required": ["uri"]
            }
        },
        {
            "name": "now_playing",
            "description": "What plays now.",
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "devices",
            "description": "The Spotify Connect devices.",
            "inputSchema": {"type": "object", "properties": {}}
        }
    ])
}

/// The `spotifast` arguments for a tool call, or `None` for a call that
/// names no tool or lacks what the tool needs.
fn verb(name: &str, arguments: &Value) -> Option<Vec<String>> {
    let text = |key: &str| arguments.get(key)?.as_str().map(str::to_owned);
    // `--` keeps a query that starts with a dash from being taken for a flag.
    Some(match name {
        "play" => {
            let kind = text("kind").unwrap_or_else(|| "track".to_owned());
            vec![
                "play-search".into(),
                "--kind".into(),
                kind,
                "--".into(),
                text("query")?,
            ]
        }
        "queue" => vec!["queue-search".into(), "--".into(), text("query")?],
        "play_uri" => vec!["play-uri".into(), "--".into(), text("uri")?],
        "now_playing" => vec!["now-playing".into()],
        "devices" => vec!["devices".into()],
        _ => return None,
    })
}

/// Answers one JSON-RPC message. `run` executes a verb and returns whether
/// it succeeded with what it printed. `None` for a notification.
fn handle(message: &Value, run: impl Fn(&[String]) -> (bool, String)) -> Option<Value> {
    let id = message.get("id")?.clone();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match message.get("method").and_then(Value::as_str) {
        Some("initialize") => json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or(DEFAULT_VERSION),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "spotifast", "version": env!("CARGO_PKG_VERSION")},
        }),
        Some("ping") => json!({}),
        Some("tools/list") => json!({"tools": tools()}),
        Some("tools/call") => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
            let (ok, text) = match verb(name, &arguments) {
                Some(args) => run(&args),
                None => (false, format!("unknown tool or missing argument: {name}")),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": !ok})
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": "method not found"}
            }));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// Runs this program with `args`: success, and what it printed.
fn run_verb(args: &[String]) -> (bool, String) {
    let output =
        std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(args).output());
    match output {
        Ok(output) => {
            let printed = if output.status.success() {
                output.stdout
            } else {
                output.stderr
            };
            let text = String::from_utf8_lossy(&printed).trim().to_owned();
            let text = if text.is_empty() {
                "ok".to_owned()
            } else {
                text
            };
            (output.status.success(), text)
        }
        Err(error) => (false, format!("cannot run spotifast: {error}")),
    }
}

/// Serves MCP on stdin and stdout until the client closes the pipe.
pub fn serve() -> i32 {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { return 1 };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(reply) = handle(&message, run_verb)
            && writeln!(out, "{reply}").and_then(|()| out.flush()).is_err()
        {
            return 0;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(message: Value) -> Option<Value> {
        handle(&message, |args| (args[0] != "devices", args.join(" ")))
    }

    #[test]
    fn it_answers_the_handshake_and_lists_its_tools() {
        let init = call(
            json!({"id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}}),
        )
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
        let list = call(json!({"id": 2, "method": "tools/list"})).unwrap();
        let names: Vec<_> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            ["play", "queue", "play_uri", "now_playing", "devices"]
        );
        assert!(call(json!({"method": "notifications/initialized"})).is_none());
        assert_eq!(
            call(json!({"id": 3, "method": "nope"})).unwrap()["error"]["code"],
            -32601
        );
    }

    #[test]
    fn a_call_runs_one_verb_and_a_dash_query_stays_a_query() {
        let play = call(json!({"id": 1, "method": "tools/call", "params": {"name": "play", "arguments": {"query": "--rm x"}}})).unwrap();
        assert_eq!(
            play["result"]["content"][0]["text"],
            "play-search --kind track -- --rm x"
        );
        assert_eq!(play["result"]["isError"], false);
        let failed =
            call(json!({"id": 2, "method": "tools/call", "params": {"name": "devices"}})).unwrap();
        assert_eq!(failed["result"]["isError"], true);
        let unknown =
            call(json!({"id": 3, "method": "tools/call", "params": {"name": "rm"}})).unwrap();
        assert_eq!(unknown["result"]["isError"], true);
        let missing = call(
            json!({"id": 4, "method": "tools/call", "params": {"name": "queue", "arguments": {}}}),
        )
        .unwrap();
        assert_eq!(missing["result"]["isError"], true);
    }
}
