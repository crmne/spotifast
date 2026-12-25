# Woofer plugins

A plugin is one `wasm32-unknown-unknown` module: it computes and asks; the
host fetches, retries, caches, and decides. Nothing here touches a socket,
a file, or the clock. The product overview lives in `docs/plugins.md`; the
complete ABI and sandbox contract lives in `docs/dev/plugin-architecture.md`.
This is the handbook for writing one.

    plugins/
      starter/     offline example with a configurable greeting
      sdk/         woofer-plugin-sdk — the ABI, once, and the test harness
      translate/   provider:translate
      romanize/    provider:romanize
      romanize-offline/  provider:romanize, no network
      lyrics-ovh/        provider:lyrics

Every crate is standalone (an empty `[workspace]` table of its own), builds
its own module, and tests it on the same interpreter the host runs
(wasmi 0.31).

## Run the starter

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

## The ABI, in one breath

Version 1: no imports, JSON everywhere, strings packed into one `i64` as
`(ptr as u64) << 32 | len as u64`. The module exports `memory`, `alloc`,
`dealloc`, `abi_version`, `manifest`, `plan`, and `fulfil`. `plan` gets
`{"kind":…,"target":…,"lines":[…]}` and answers `{"requests":[{"url":…}]}`.
`fulfil` gets the same input with the host's answers attached —
`"responses":[{"status":200,"body":"…"}]`, in plan order — and answers
`{"error":…}`, `{"miss":true}` ("I have nothing for this input"), or the
capability's own output. A handler's `Err` becomes `{"error":…}` at the
ABI, so the host has one failure shape, not two. Each kind asks its
providers in the user's order, and the first with data wins.

## Writing one

Create `plugins/<id>/` with an empty `[workspace]` table,
`[lib] crate-type = ["cdylib"]`, and:

```toml
[dependencies]
woofer-plugin-sdk = { path = "../sdk" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
```

then declare the manifest and the two handlers, and let the macro wire the
rest:

```rust
const MANIFEST: &str = r#"{
    "id": "my-plugin",
    "name": "My Plugin",
    "publisher": "kreatzzz",
    "version": "1.0.0",
    "api": 1,
    "capabilities": ["provider:translate"],
    "domains": ["example.com"],
    "homepage": "https://github.com/kreatzzz/woofer-plugin-my-plugin"
}"#;

fn plan(input: &str) -> Result<String, String> { … }   // decide what to fetch
fn fulfil(input: &str) -> Result<String, String> { … } // parse what came back

woofer_plugin_sdk::register_plugin! {
    manifest = MANIFEST,
    plan = plan,
    fulfil = fulfil,
}
```

The macro generates every export and hides the packing, the allocator, and
the buffer dance. Memory is the standard allocator under a thin wrapper:
`alloc(len)` yields 16-byte-aligned room (sentinel `16` for empty, `0` for
out of memory); `dealloc` must see the same `len` the room was asked for.
The generated functions are named `woofer_alloc`, `woofer_plan`, … in Rust,
so they cannot collide with the handlers.

## Testing one

Take the SDK with its `harness` feature as a dev-dependency:

```toml
[dev-dependencies]
woofer-plugin-sdk = { path = "../sdk", features = ["harness"] }
```

The harness asks Cargo for the current Wasm release artifact, so editing
a handler and rerunning the test exercises the new code. Set `PLUGIN_WASM`
to test a specific prebuilt module. The harness loads it with wasmi,
checks `abi_version`, and runs offline with canned answers.

```rust
let mut plugin = Plugin::from_local_artifact("woofer-plugin-my-plugin").unwrap();
let planned = plugin.plan(&input.to_string()).unwrap();
let answered = plugin.fulfil(&input.to_string(), &[Response { status: 200, body: … }]).unwrap();
```

## Building and submitting to the catalog

    cd plugins/<id>
    cargo test                                            # the harness suite
    cargo build --release --target wasm32-unknown-unknown

The resulting module stays in the crate's `target/` directory for local
testing. Woofer does not embed plugin modules in `assets/` or in the
application binary. The official provider modules are reviewed and published
separately in the catalog repository, under
`plugins/<id>/plugin.wasm`.

When submitting a catalog entry, keep the module manifest's
`capabilities` in the `provider:<kind>` form, give the catalog a matching
SHA-256 digest, and use absolute HTTPS URLs for the module and its source
link. The catalog CI verifies the manifest and regenerates `registry.json`;
the app then verifies that digest again before installing the module.
