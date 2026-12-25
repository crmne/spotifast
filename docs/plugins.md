---
title: Plugins
description: Add reviewed lyrics, translation, and romanization providers to Woofer without giving them control of the app.
---

# Plugins

Woofer plugins are small WebAssembly modules that extend the app's
lyrics tools. They can provide lyrics, translate a song, or write its words in
the Latin alphabet. Woofer keeps ownership of the interface, network, files,
and playback.

Only catalog entries go through review. For a local file or direct URL,
check the source and the requested domains before installing it.

## Choosing a provider

The [live catalog](https://www.usewoofer.com/catalog) shows which builds
are available. The repository contains four examples.

| Provider | What it does | Network access |
| --- | --- | --- |
| Translate | Adds a translation below each lyric line. | `clients5.google.com` |
| Romanize | Writes non-Latin lyrics in Latin characters. | `clients5.google.com` |
| Offline Romanizer | Transliterates Unicode text on your computer. | None |
| Lyrics.ovh | Looks for plain lyrics after Spotify and LRCLIB. | `api.lyrics.ovh` |

[Browse the plugin catalog](https://www.usewoofer.com/catalog) ·
[Read the complete architecture](/dev/plugin-architecture)

## How installation works

1. Choose a plugin in the catalog and select **Open in Woofer**.
2. Woofer shows the publisher, version, capabilities, and requested domains.
3. Confirm the install. Woofer verifies the downloaded module against the
   catalog's SHA-256 digest before storing it.
4. Reorder providers from Woofer's Plugins page when more than one can answer
   the same request.

You can also install a local `.wasm` file from the Plugins page when developing
or reviewing a provider.

## A deliberately narrow sandbox

A plugin is pure computation. It cannot open a socket, read your files, spawn a
process, inspect Spotify credentials, draw arbitrary interface elements, or
touch the playback engine. When it needs remote data, it describes the request
and Woofer performs it only for domains declared in the manifest.

Every call has fuel, memory, response-size, and time limits. A provider that
misses or fails passes the request to the next provider. After three consecutive
failures, Woofer disables that module for the session and keeps the rest of the
chain running.

## Built to work without plugins

No plugin ships inside the application. Translation, romanization, Spotify
lyrics, and LRCLIB remain built-in fallbacks, so a clean installation is useful
on its own. Removing every plugin returns Woofer to that baseline.

## Build a provider

Run these commands in the Woofer repository with Rust and the
[desktop build dependencies](https://github.com/kreatzzz/woofer/blob/main/CONTRIBUTING.md)
installed. The starter handles one Japanese phrase locally.

```sh
rustup target add wasm32-unknown-unknown
cargo test --locked --manifest-path plugins/starter/Cargo.toml
module=plugins/starter/target/wasm32-unknown-unknown/release/woofer_plugin_starter.wasm
cargo run -- plugin check "$module"
cargo run -- plugin run "$module" --kind translate --target en おはよう
cargo run -- plugin run "$module" --kind romanize おはよう
cargo run -- plugin run "$module" --kind translate --target en --set 'greeting=Morning!' おはよう
```

Expect “Good morning”, “Ohayō”, then “Morning!”. Other phrases return
`{"miss":true}` so another provider can answer. With a custom Cargo target
directory, replace `plugins/starter/target` in the path above.

`plugin check` lists the names and allowed values for the module’s settings.
`plugin run` rejects unknown keys and invalid choices. Use `--set` once per
override. Keep private keys out of shell history.

To try it in the app, open **Plugins** from sign-in or the sidebar, drop
the compiled file onto the window and review its permissions. Open
**Phrase book → Settings** to change the greeting. Each feature has its
own switch and provider order. To start a new provider, copy the starter’s
`Cargo.toml` and `src` to a sibling folder, rename the crate and manifest
ID, and adapt the tests alongside the handlers.

The repository includes a Rust SDK, an offline wasmi test harness, and the
source for the official providers. Start with the
[plugin SDK guide](https://github.com/kreatzzz/woofer/tree/main/plugins) and use
the [full ABI and sandbox specification](/dev/plugin-architecture) when
implementing or reviewing a module.

Catalog submissions are approval-only. Each entry links to its source, declares
its network domains, and is checked before the catalog is regenerated.
