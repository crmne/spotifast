---
title: Plugin architecture
description: The complete Woofer plugin ABI, capability, sandbox, provider-chain, and marketplace design.
---

# Woofer plugin architecture

Status: v1 shipped — the wasmi host, the SDK, Translate, and Romanize are
published in the catalog repository and listed at
[usewoofer.com](https://www.usewoofer.com/catalog). Offline Romanizer and Lyrics.ovh are
implemented and awaiting the next catalog publish. The app bundles nothing:
the built-in engines answer until a plugin is installed. Runtime: wasmi
(wasm32-unknown-unknown), pure compute, no imports.

## 1. Goals and non-goals

**Goals**

- Keep Woofer bloat-free: the binary grows once (the interpreter), then
  shrinks as features move out of core into on-demand plugins.
- A plugin is a sandboxed `.wasm` file. It computes; the host does
  everything else. Downloading a plugin from the catalog must never
  endanger the machine.
- One plugin build runs on Linux, macOS, and Windows.
- Approval-only catalog: nothing reaches the website without a reviewed
  merge.

**Non-goals (v1)**

- Freeform UI from plugins. Plugins contribute data; the host renders.
- Async inside plugins. The host orchestrates; plugins are pure functions.
- Native/dylib plugins, background daemons, audio DSP.

## 2. Architecture

```
┌─────────────────────────── Woofer host (native, egui) ─────────────────────────┐
│  UI · playback (librespot) · Web API · caches                                  │
│  ┌──────────────────────┐   ┌────────────────────────────────────────────────┐ │
│  │ Capability registry  │   │ Plugin host (wasmi)                              │ │
│  │ lyrics / translation │◄──┤ instantiate · call · fuel · memory cap · timeouts│ │
│  │ romanization         │   └───────────────┬────────────────────────────────┘ │
│  └──────────┬───────────┘                   │ two-step request pattern         │
│             │                        ┌──────▼───────┐                          │
│  ┌──────────▼───────────┐            │  plugin.wasm │  pure compute, no I/O    │
│  │ Domain-scoped HTTP   │───────────►│  (sandboxed) │                          │
│  │ executor (native)    │◄───────────┤              │                          │
│  └──────────────────────┘            └──────────────┘                          │
└─────────────────────────────────────────────────────────────────────────────────┘
```

## 3. Plugin format

A plugin is one `.wasm` module (`wasm32-unknown-unknown`, no imports)
plus a manifest:

```json
{
  "id": "romanize",
  "name": "Romanize",
  "publisher": "kreatzzz",
  "version": "1.0.0",
  "api": 1,
  "capabilities": ["provider:romanize"],
  "domains": ["clients5.google.com"],
  "homepage": "https://github.com/kreatzzz/woofer-plugin-romanize"
}
```

- `api` gates loading: the host refuses plugins newer than itself.
- `domains` is enforced by the host's HTTP executor — the plugin can
  *ask*, the host decides.
- The catalog entry pins the downloaded module's `sha256`; new installed
  sidecars retain that digest and the host re-verifies it before execution.
  Catalog-only fields such as the digest and license are not module-manifest
  fields.

## 4. Host API v1

Wire format is JSON over a flat ABI. A v1 module imports nothing: it has no
clock, socket, file, thread, storage, settings, or logging access. The host
performs every HTTP request described by `plan` and passes the responses to
`fulfil`.

| Export (plugin) | Purpose |
| --- | --- |
| `memory` | linear memory used by the packed-string ABI |
| `alloc(size) / dealloc(ptr, size)` | transfer-buffer ownership |
| `abi_version() -> i32` | exact ABI compatibility gate |
| `manifest() -> json` | identity, provider capabilities, domains |
| `plan(input) -> requests` | pure: decide WHAT to fetch |
| `fulfil(input, responses) -> output` | pure: parse the answers |

The following surfaces are roadmap work, not imports available to ABI v1:

| Planned host surface | Purpose |
| --- | --- |
| `storage_get / storage_put` | per-plugin namespaced KV, quota-capped |
| `log(level, message)` | lands in the app log under the plugin's name |
| `settings_get` | the values the user set for this plugin |
| `on_event(event)` | playback state changes |
| `command_run(id, context)` | a registered command fired |

Everything else — HTTP, timing, caching policy, retries — is host work.

### The one input shape

Every provider kind is asked with the same object, `plan` and `fulfil`
alike:

```json
{ "kind": "translate", "target": "en", "lines": ["…", "…"] }
```

- `kind` names the provider kind: `translate`, `romanize`, or `lyrics`.
- `target` is the language to aid into; always `""` for lyrics.
- `lines` carries what the kind needs. For translate and romanize it is
  the lyric lines. For lyrics it is exactly four strings — artist, title,
  album, and the track length in milliseconds — with `""` standing for
  anything the app does not know:

  ```json
  { "kind": "lyrics", "target": "", "lines": ["Artist", "Song", "Album", "201000"] }
  ```

Every call also includes `settings`, an object of string values keyed by
the manifest's setting names. A provider can declare up to 12 settings of
type `text`, `secret`, `choice`, or `toggle`. Toggle values are `"true"`
or `"false"`. The app stores overrides locally under the module digest.
A replacement with different bytes starts with its own defaults. Secret
fields are masked in the UI and stored as plain text in the settings file.
Avoid passing private keys on the command line or including them in results.

`plan` can decline immediately with `{"miss":true}`. Otherwise,
`plan` answers `{"requests":[{"url":…}, …]}`. `fulfil` receives the same
input with the host's answers attached as
`"responses":[{"status":200,"body":"…"}]`, in plan order.

### The answer: data, miss, error

`fulfil` answers one of three ways, and the host treats each differently:

- **Data** — the capability's own output shape (below). The chain stops
  here.
- **Miss** — `{"miss":true}`: *"I have nothing for this input."* A miss is
  not a malfunction; it is an answer, and it moves the chain to the next
  provider exactly as data from a higher link already would.
- **Error** — `{"error":"…"}`, or a trap, an empty fuel tank, or a missed
  deadline: the plugin failed this call. Also moves the chain down, with a
  note in the log.

A handler returning `Err` becomes `{"error":…}` at the ABI, so the host
has one failure shape, not two.

### Output shapes, per kind

**`provider:translate` / `provider:romanize`** — per-line aids, aligned
with the input lines (short answers pad with `null`, long ones are cut):

```json
{ "translated": ["bonjour", null], "romanized": [null, null] }
```

**`provider:lyrics`** — either a miss, or `lyrics` with a `synced` flag
and lines whose `at_ms` is a millisecond stamp (synced) or `null` (plain):

```json
{ "lyrics": { "synced": true,
              "lines": [ { "at_ms": 12345, "text": "…" }, { "at_ms": null, "text": "…" } ] } }
```

A `synced` answer with any line missing its stamp reads as plain. An
answer with no lines reads as a miss. Lyrics hits are cached by the host
(30 days, keyed by plugin and track), misses included.

## 5. Capabilities

Data capabilities are named `provider:` plus the kind, and a plugin
claims one or more of them:

- **`provider:lyrics`** — (artist, title, album, duration) → synced or
  plain lines. Sits **behind** the built-ins: Spotify's own words and
  LRCLIB always answer first, and the lyrics chain only fills the gaps
  they leave.
- **`provider:translate`** — (lines, target) → per-line words.
- **`provider:romanize`** — (lines, target) → per-line Latin spellings.

## 6. Provider chains

Woofer tries enabled providers in the order shown in Plugins. The first
answer with usable data wins. For lyrics, Spotify and LRCLIB run before
any plugins. For translation and romanization, the built-in engine fills
in when the selected providers cannot answer.

A cache entry depends on the provider kind, module, effective settings and
request. Changing the chain or saving settings also invalidates in-flight
answers for the current song.

- **Installing appends.** A new provider takes the back of every chain it
  can answer for. Installing never displaces a provider the user has
  already seated.
- **An empty chain is the built-ins' own.** A kind with no ordered chain
  runs on the built-in engines alone — complete on their own for every
  kind today.
- **Membership replaces enable/disable.** A provider answers only the
  kinds whose chains name it; removing it from a chain is the off switch.
- **Stale ids are skipped.** An id in a chain that no plugin claims — an
  uninstalled provider, a manifest gone bad — costs its slot nothing: the
  walk passes it and moves on.
- **Order is the user's.** Up and down buttons on the Plugins page swap
  adjacent links; the order persists in the settings file.

The chains are one setting, stored readably:

```json
{ "provider_chains": { "lyrics": [], "translate": ["deepl", "translate"], "romanize": ["romanize"] } }
```

### Surfaces and their arities

Conflicts are prevented, not resolved after the fact: every extension
surface declares its **arity** — how many plugins may hold it, and who
breaks a tie — at API-design time.

| Arity | Meaning | Ties are broken by |
| --- | --- | --- |
| **chain** | The kind asks providers in order, with built-ins first for lyrics | The user, via the ordering controls |
| **multi-active** | Many plugins coexist, each in a namespaced slot | The user, for order and visibility only |
| **merged** | Many contribute; the host merges by fixed policy | The host, deterministically (reserved; none in v1) |

### The catalog, by version

**v1 — data providers (shipped)**

| Surface | Arity |
| --- | --- |
| Lyrics providers | chain, behind the built-in lyrics flow |
| Translation providers | chain, before the built-in translator |
| Romanization providers | chain, before the built-in romanizer |

**v1.5 — control, state, UI surfaces, and events (roadmap)**

| Surface | Arity |
| --- | --- |
| Commands (tray, palette, control-CLI verbs) | multi-active |
| Settings entries | additive, namespaced |
| Storage | private |
| Sidebar panels | multi-active, stacked |
| Track context-menu items | multi-active |
| Player-bar extras | multi-active, fixed-size slots |
| `on_event` (now-playing changes) | multi-active |
| Polling scheduler | multi-active, host floor of 1 s |

**v2 — real-time and trust**

| Surface | Arity |
| --- | --- |
| Websocket relay (host-owned sockets) | multi-active |
| Secrets (host-managed tokens) | private |
| Now-playing "featured" widget | single-active |

### The right sidebar, conflict-free

The sidebar is not a slot to grab; it is a **stack of sections**, one per
`panel:sidebar` plugin, in the manner of a code editor's side dock:

- **Order** is the user's: drag to reorder, persisted; install order is
  the default. No plugin can fight for position.
- **Space** is guarded: sections collapse, and a collapsed section does
  not execute its plugin at all. Per-section caps — a widget-count
  budget and a nesting depth — keep five installed panels from making
  the interface sweat.
- **Visibility** is declarative: a plugin may say "only while something
  is playing", and the host evaluates the condition without running it.

### The `panel` widget vocabulary (v1.5, first cut)

Eleven widgets, each a JSON node; the host owns rendering, fonts,
spacing, and the image cache.

`row` · `column` · `list` · `text` (weight, size) · `badge` ·
`avatar` (URL, fetched and cached by the host's art loader) · `button`
(action lands back as a command or an event) · `text-input` ·
`progress` · `divider` · `spacer`

Hard limits: at most 200 widgets per section, nesting at most 5 deep,
strings bounded, images only through the host loader. A friends sidebar
(a list of rows with avatars, badges, and one button each) fits in
roughly 60 widgets for 20 friends — the vocabulary is sized so the
interesting plugins are expressible and the expensive ones are not.

### What gets built (the catalog that seeds the marketplace)

1. **Providers** — lyrics, translation (DeepL with the user's own key,
   LibreTranslate self-hosted), romanization.
2. **Zero-interface utilities** — Last.fm scrobbling, Discord rich
   presence, a sleep timer, lyric export: events, secrets, and HTTP
   with no UI at all.
3. **Enrichment cards** — song meanings, chords for the current track,
   concert alerts by polling.
4. **Panels** — a friends sidebar with status and "Listen along",
   language-learning flashcards over the translation data, listening
   statistics.
5. **Integrations** — commands for launchers and hotkey daemons through
   the control CLI.

One deliberate non-feature: plugins cannot call each other in v1. No
dependency graph, no cross-plugin API; a plugin that wants translated
data makes its own requests. Composition is a later question, refused
until the catalog demands it.

## 7. Clash resolution — when plugins overlap

1. **Data capabilities are chained, user-ordered.** Installing a second
   lyrics provider never displaces the first: it joins the back of the
   chain, and the Plugins page shows the order with controls to change
   it. The first installed keeps its seat until the user moves it.
2. **Uninstall or removal from a chain** falls back to the next link by
   order; with none, to the kind's built-in engine — the feature never
   degrades to an error, at worst to its honest empty state.
3. **Commands (roadmap) are additive** and will be auto-namespaced by plugin
   id, so two plugins registering `play` can coexist (`foo.play`, `bar.play`).
4. **Settings and storage (roadmap) are namespaced** (`plugin.<id>.*`) so
   plugins will not be able to read or write each other's data.
5. **Domains are additive** and per-plugin; overlaps are harmless.
6. Determinism rule: *the user is the only arbiter; the host never
   resolves clashes silently.*

## 8. Degree of change — what a plugin may and may not do

**May (v1)** — contribute data (lyrics, translations, romanization) and ask
the host for domain-scoped HTTP through the pure `plan` / `fulfil` exchange.

**May (roadmap, additive)** — register commands, contribute schema-driven
settings, use namespaced storage and logging; `panel`: schema-driven sidebar
widget trees (text, lists, avatars, buttons) fed by polling and `on_event`;
`websocket relay`: host-owned sockets streaming events into `handle_event`;
`secrets`: host-managed tokens for a plugin's own service.

**May never** — draw UI directly or replace core views; touch the
playback engine or the Spotify session; access the filesystem or the
network directly; spawn processes; read other plugins' storage or
settings; change the theme beyond schema tokens the host exposes; run
in the background or outlive the app; ship native code.

The line to remember: *plugins decorate Woofer; they never become
Woofer.* The host stays fully functional with zero plugins installed.

## 9. Keeping the app unbreakable — failure isolation

Layers, outermost first:

1. **Sandbox**: wasmi isolation — no syscalls, no shared memory. A
   plugin trap is contained by construction.
2. **Resources**: 64 MB linear memory cap, fuel metering per call, a 10 s
   wall-clock deadline per call, at most five host fetches running together,
   and a 5 MB response-size cap. A runaway plugin is slowed, capped, then
   killed — never the app.
3. **Error domains**: every plugin call returns a Result at the ABI.
   Trap, timeout, `Err`, or OOM is the same thing to the host: *this
   plugin failed this call*.
4. **Degradation ladder**: one failed call → quiet fallback to the next
   provider (or the honest empty state). Three consecutive failures disable
   that module for the current session, surface a visible status and toast,
   and leave the rest of the chain running. A successful call resets the
   streak; replacing the module starts it fresh.
5. **Startup**: the plugin list reads cached, integrity-pinned manifest
   metadata without instantiating Wasm on the UI thread. The reusable wasmi
   module is compiled on its first provider call, and install/remove updates
   invalidate the metadata cache.
6. **Updates (roadmap)**: every installed wasm is sha256-verified, but the
   current installer does not retain a previous module for automatic rollback.
   Keeping one prior version is the planned update contract.
7. **Catalog**: approval-only merges, manifest schema CI, a source link
   required, sha256 pinned — by the time a plugin reaches users it has
   been read once by a human.

## 10. Marketplace (website) and in-app management

- **Catalog repo** `woofer-plugins`: `plugins/<slug>/{manifest.json,
  plugin.wasm, icon, README}`. Approval = reviewed PR merge; CI
  validates the schema, the digests, and the api version, and
  regenerates `registry.json`.
- **Website**: the static catalog at
  [usewoofer.com](https://www.usewoofer.com/catalog), generated from the reviewed catalog
  repository. Catalog and per-plugin pages carry description, publisher, version,
  declared domains, install, and source. The current parser accepts only the
  reviewed `woofer://install?plugin=<slug>` shape; version/signature query
  fields are reserved for a future signed-link contract. The scheme is
  registered by each release package (Info.plist, `.desktop`, Inno Setup) and
  lands through the existing single-instance socket into a confirmation
  dialog.
- **In-app** (Plugins page): each kind's chain with up/down ordering
  (instant, persisted), delete (wasm + its seat in every chain), visit
  link, version, publisher, domains; "Install from file…" for
  sideloading.

## 11. The first plugins

- **Romanize** (`provider:romanize`): per-line `dt=rm` requests, ASCII
  lines skipped, identity results discarded.
- **Translate** (`provider:translate`): newline-batched `dt=t`, chunked
  to the URL budget, source==target skip.
- **Offline Romanizer** (`provider:romanize`): AnyAscii transliteration with
  no planned HTTP requests and an empty domain allowlist.
- **Lyrics.ovh** (`provider:lyrics`): a plain-lyrics request by artist and
  title, used only after Spotify and LRCLIB miss.
- Translate and Romanize are **published in the catalog repository** and
  installed separately. Offline Romanizer and Lyrics.ovh are ready for the
  next catalog publish. The built-in engines answer while providers are absent;
  translation providers use the host's digest-aware translation cache and
  lyrics providers use its track cache.
