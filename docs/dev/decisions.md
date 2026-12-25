---
title: Decisions log
description: The dated decisions behind Woofer's fork, playback, plugin catalog, and release process.
---

# Decisions log

Every decision worth remembering, newest last. Dates are 2026.

## The fork

**Fork from crmne/fastpotify, renamed to Woofer** (Aug 29). The upstream
maintainer closes outside feature PRs and reimplements the ideas in his own
style; the fork carries what he does not want: a plugin marketplace and the
translation feature. MIT license inherited; his name stays in the license
file. The GitHub repo was renamed `kreatzzz/fastpotify` → `kreatzzz/woofer`
(old URLs redirect; the two open upstream PRs remain valid).

**Identity**: bundle id `me.kreatzzz.woofer`, binary `woofer`, settings in
`~/.config/woofer` (macOS: `~/Library/Application Support/me.kreatzzz.woofer`).
`src/paths.rs` migrates the old `fastpotify` directories on first launch —
rename when possible, cross-volume copy as fallback, tested.

**The Web API application is ours.** `DEFAULT_WEB_CLIENT_ID`
(`src/auth.rs`) is `1f3066de96254093865b614999a5847e`, registered at
developer.spotify.com (Web API only; redirect `http://127.0.0.1:8989/login`).
The playback grant still uses Spotify's own desktop identity
(`PLAYBACK_CLIENT_ID`) — that one is not ours to replace. The Settings
override stays.

**macOS defaults to unsigned** until Apple signing and notarization
credentials are configured; the release workflow handles both paths (the
complete secret set enables signing, otherwise the DMG is ad-hoc and users
right-click → Open).

**Upstream policy**: weekly fetch, cherry-pick fixes, keep sending small
fixes upstream. Never merge wholesale: upstream `main` does not compile
off Linux (missing tokio `fs` feature — our one-line PR #60 fixes it), and
a wholesale merge would drag in their naming.

## The lyrics features

**Translation + romanization in the lyrics panel** (before plugins existed;
now the plugins' job, with the built-in as fallback): keyless Google
endpoint `clients5.google.com/translate_a/single` (`client=dict-chrome-ex`,
`dt=t&dt=rm`) — no account, no key. Verified facts that shaped the code:
translation preserves newlines across response segments (batchable);
romanization merges lines (per-line requests only, ≤5 in flight);
`response[2]` is the detected source language; source==target skips
everything. Disk cache, 30 days, keyed by target+lines; retries with
backoff, `Retry-After` honored, jitter. Lingva is the last-resort
translation fallback (unverified live — both mirrors 500ed during the
build).

**Romanize replaces the main line; translation echoes under it.** Toggles
live in the panel header and in Settings → Lyrics; the language picker
defaults to English.

## The plugin system (v1 shipped)

**wasmi, not wasmtime**: an interpreter (~2-5 MB) over a JIT (20-40 MB);
the workloads are I/O-bound text, so JIT speed is wasted. Plugin modules
are `wasm32-unknown-unknown` with **no imports** — pure compute; the host
does every fetch itself and enforces each manifest's `domains`.

**The two-step request pattern**: `plan(input) -> {"requests":[{url}]}`
then the host fetches, then `fulfil(input, responses) -> output`. Plugins
are two pure functions; nothing async crosses the sandbox.

**ABI v1** (pinned; additive-only changes): exports `memory`, `alloc`,
`dealloc`, `abi_version`, `manifest`, `plan`, `fulfil`; `fulfil` takes
four arguments (input + responses buffers); strings packed as
`(ptr << 32) | len`; JSON payloads. Host limits: fuel 200M per run, 64 MB
memory, 5 MB per response, wall-clock backstop.

**Catalog plugins**: Translate and Romanize are published in the Woofer
catalog and installed separately (`woofer://install?plugin=translate` and
`…plugin=romanize`). Offline Romanizer and Lyrics.ovh are the next reviewed
provider crates. The app ships no plugin modules: a fresh install is still
fully useful because the built-in engines answer when a provider is absent.
The plugin crates' own manifests are validated by their harnesses, and the
host re-verifies each installed module against its catalog digest.

**Arities over conflict resolution**: data capabilities are single-active
and user-arbitrated (never a silent swap); commands and panels are
multi-active and namespaced; the host merges nothing silently. Plugins
never draw UI — they contribute data and schema-driven settings; the
v1.5 `panel` vocabulary is drafted in the
[plugin architecture](/dev/plugin-architecture#the-panel-widget-vocabulary-v1-5-first-cut).
Plugins
cannot call each other in v1.

**The catalog is approval-only and is a website, not an app surface**:
`kreatzzz/woofer-plugins` (git) → the static catalog at
[**usewoofer.com**](https://usewoofer.com). A PR merge is the review;
`registry.json` carries
sha256-pinned wasm. In-app: the Plugins page (top-bar puzzle icon) installs
from URL or drag-and-drop, enables/disables, deletes, visits source — no
in-app browsing.

**Fallbacks**: plugin fails or is disabled → the built-in translator
(keyless Google) → Lingva (translation only). The app is fully functional
with zero plugins.

## Packaging

**Homebrew tap → AUR → winget, in that order**, after a tagged release.
The release workflow builds Linux x64+arm64 tarballs, Windows x64+arm64
(zip + Inno Setup installer), a macOS universal DMG, and checksums, on a
`v*` tag. See the [release runbook](/dev/release-plan) for the complete
process. **v0.4.0 was published on Sep 5. The Homebrew cask is live, the
winget submission is open, and AUR is waiting for maintainer authentication.**

## Minimal UI and selective upstream refresh (Oct 5)

The working branch is `feat/plugin-catalog-polish`, current with origin at
`83540af`. Upstream `main` was fetched at `7048219` (now named Spotifast).
Its framework migration, branding, Winamp/MilkDrop additions, theme packs,
and desktop customization are outside Woofer's music-and-plugins scope.
Keep reviewing upstream fixes individually; do not merge the whole branch.

Adapted fixes: `e468399` reads settings with a UTF-8 byte-order mark;
`7d07fe9` sends lone tracks and episodes to remote devices as URI lists;
`df9c1e4` carries the last heard volume when replacing the playback engine;
`e88571d` retains repeat mode across local loads and remote-to-local transfer;
`99ce5b4` reports an absent audio output on the first packet instead of
failing librespot's start loop; `a2be13d` handles a closed CLI output pipe;
`fb53570` isolates demo profiles and window persistence from real user data.
The separate upstream librespot patch for volume on inactive Connect
devices is not included; our dependency pins remain unchanged.

The UI direction is quiet monochrome with a small green accent: fewer Home
shortcuts, more space between shelves, labeled Plugins navigation, one
library selector, and account-menu secondary actions. New installs default
to no artwork tint; saved choices remain respected. Legacy Winamp code is
still present, but its header shortcut is removed and its settings collapse
under Legacy mini player. Removing that engine is a separate cleanup.

Boring Notch integration uses the existing macOS Now Playing bridge, with
setup documented at `/boring-notch`. Do not add a second notch overlay or
another runtime dependency. End-to-end macOS verification remains needed.

The public catalog deployment and its Vercel custom-domain routes are
healthy. On Oct 5, Namecheap's WHOIS contact-verification suspension replaced
the domain's nameservers with its verification service. The owner must
complete registrant contact verification to restore the original DNS;
redeploying the site does not resolve that suspension.

## Spotify login repair (Oct 5)

The owner's developer-dashboard configuration registers the built-in Web
API app at `http://127.0.0.1:3001/callback`. The client previously requested
`http://127.0.0.1:8989/login`, so Spotify rejected it before sign-in. The
shared grant now uses its registered port and path in both authorization
and token exchange; the listener accepts that same path. Personal apps
retain `http://127.0.0.1:8989/login`, and playback retains port 8898.

Also adapt upstream `d8e91ea`'s streaming authorization fixes: request only
the `streaming` scope, explicitly show playback consent, and give librespot
the account name verified by the Web API. A streaming browser result after
sign-out cannot start an engine without a verified account. Spotify
password entry and consent remain in the user's browser.

## Artist cards and capybara colors (Oct 6)

Only Search's top artist result gets a blurred backdrop; the ordinary
artist cards on Home, Search shelves, the library, and related artists keep
their compact round-portrait layout. This corrects the initial scope of
the Oct 6 change. Background blur runs off the frame loop and uses the
existing artwork cache; open and play have separate hit areas.

Spotify's Web API and librespot 0.8 expose artist portraits, not the separate
artist header. Public artist HTML also provides no dependable header source.
The top result therefore uses a blurred portrait fallback for now, with
separate portrait and banner inputs. A real-header provider is still needed;
avoid adding private Pathfinder authentication and persisted query hashes
just for this visual treatment. Verify the UI in the signed-in real app.

C2 is the selected mascot pose. Forest/cream, warm-peach, and charcoal/lilac
color experiments are saved separately under
`assets/branding/ip-as-logo/color-experiments/`; selecting a pose does not
choose a final palette or replace the app's existing mark.

## 2026-11-14 — Ambient replaces the listening room

The islands-and-apricot pass still read as Spotify, so the app moved to the
Ambient direction: the playing cover washes the window, the sidebar and side
panels are frosted veils, surfaces are translucent, and the player is a
capsule in a bottom bar (briefly a top toolbar; moved back on request). Lucide gave way to Phosphor (bold, fill when
active), and the signature accent is periwinkle. See DESIGN.md.

On the same day: artwork-card headers with pill actions, a Search start page
of artist tiles, the full-screen stage (F), page-arrival and card-hover
motion. Home top songs became a grid.

## 2026-11-14 — Solid colour replaces frost; artist overview

- Frost and blur are gone outside the stage. In egui they read as smeared
  grey rather than Apple's glass. Panes are opaque (`frost` is now a solid
  step off the canvas). Artwork cards (`art_backdrop`) are a flat mix of the
  canvas and the cover's colour. Collection headers drop their card entirely.
- Uppercase accent eyebrows ("NOW PLAYING", "ALBUM", the date) become
  sentence case, medium 14, secondary ink.
- Spotify now refuses artist top tracks and related artists to this app,
  and caps artist albums at ten a page. The shared gateway's album limit is
  10. Artist pages read Spotify's own Pathfinder `queryArtistOverview` over
  the playback session (login5 token plus client token), which also brings
  the header banner and monthly listeners. Pathfinder answers third-party
  Web API tokens with 403 "Client/request not allowed", so this needs local
  playback signed in.
- Without the session, `artist_top_tracks` falls back to a Web API search
  (`artist:"Name"`, two pages, the artist's own credits, version notes
  folded together). Related artists hide quietly instead of showing the
  error.

## 2026-11-16 — Liquid replaces Ambient

- Ambient still read as a grid of boxes. The whole UI is reimagined as
  glass floating in a room the record lights: the window's background is the
  playing cover, blurred and veiled (`src/ui/backdrop.rs`), crossfading
  between records; with no art, a glow of the accent stands in.
- The sidebar, queue and lyrics panes, top navigation, and player are
  separate panes of glass (shadow, translucent fill, lit rim). The player
  is a floating dock at the foot of the page, and the page scrolls the
  window's full height beneath the glass.
- egui cannot blur live content, so glass stays legible because the room is
  already a blur, and because the page dissolves back into the room (the
  room's meshes repainted over it) wherever glass floats over it.
- Primary buttons are ink-filled (`text` with `on_text`); the accent is kept
  for state. Display type is bold with negative tracking.
- Pages: a Home spotlight, shortcut tiles, and a top-songs chart; collection
  heads washed with their art's blur; full-bleed artist banners that dissolve
  into the room; a Search poster grid; a stage that stays dark in either
  theme; lyrics all bold, receding by distance from the line in hand.
- Cards drop their tiles, shelves drop their scrollbars for glass paddles,
  and sliders drop their knobs. See DESIGN.md.

## 2026-12-12 · Plugin authoring and installation

Keep the plugin manager usable before sign-in. Authors can inspect a local
build, check permissions, install it and test settings without a Spotify
account. The starter exercises two capabilities in one module. Separate
their caches and bind configuration to the module digest so a replacement
cannot silently receive a previous module’s keys.

Build the domain from the documentation and a validated sibling catalog.
Keep the repository-prefixed Pages build independent of the catalog.

## 2026-12-12 · Restore the fixed player and library

Return to the earlier Spotify-style desktop layout. Keep navigation and
playback stationary while scrolling, with a green accent and a neutral
background. Artwork colour is opt-in. Remove the full-window artwork
transition and the duplicate work to fetch colours for inactive pages.

Keep the current track in the player. Open Home with recently played
covers above Quick access and Top songs. Move shelf controls into the
heading so paging never obscures a play button. Use the sign-in print’s
repeated lines on Liked Songs and mark the seek scale in ticks.

Place playlist actions beside the cover when the controls and filter fit
on one line. Keep the full-screen player available with a side panel open.
Group Settings into six tabs and keep the personal Spotify app setup
collapsed until requested or configured.

## 2026-12-13 · Light the rooms, float the player

Take the interface toward HearHere. One centred pill holds navigation and
search. The player floats as a capsule and does not move when side panels
open. Playlists, albums, Liked Songs, artists and podcasts each become a
room in their cover's colour. Wide windows split the room into a field and
its list.

Light replaces flat fills. The playing artwork glows softly across the
window and under the player. A room glows from behind its cover. Fetch a
collection's colour as its page opens. Offline, fall back to a colour
chosen by name. This deliberately reverses the opt-in artwork colour of
2026-12-12, because the colour is now the page's identity rather than a
global accent.

Primary actions use the room's ink, while green marks state. Display type
is semibold and set tight. Kinds and counts are sentence case, with no
tracked capitals. The sign-in screen stays exactly as approved.

## 2026-12-25 · Start the interface over as sleeves and prints

Drop the ambient-light interface: the glows, the permanent library column,
the capsule navigation and the pill shortcuts. Every surface now takes one
colour from its artwork through `Palette::toned`, and the artwork melts into
it. Whatever has no artwork gets a wave print drawn from its name.

- The library becomes a page, plus a sheet that is closed by default.
  Carrying a song to the left edge opens it. The setting is stored under a
  new key, `library_open`, so existing installs start closed.
- Page colour is on by default and stored as `colour_from_art`. It now only
  tints the pages that have no colour of their own.
- A cover's colour is chosen by hue rather than by the most common shade,
  which gave most photographs grey or brown pages.
- Column headings give way to one sort menu with the same three states.
- Figtree replaces Inter in the interface, including the sign-in screen,
  whose poster and layout are otherwise unchanged. Inter stays for Greek,
  Cyrillic and the Winamp skins.
- `--demo-size 760x520` opens the demo at a given size for screenshots, and
  `--demo-show library` opens the library sheet.
- The library sheet's kinds are a row of icons whose chosen one opens to its
  name, instead of a dropdown. The queue sheet opens with the playing song's
  artwork, and all three sheets share one head.

## 2026-12-25 · One repository per website

usewoofer.com is now served from `woofer-plugins` alone, so publishing the
catalog can never replace the home page with an older one. The docs live on
GitHub Pages, and the domain redirects their old addresses there. The legacy
Jekyll files are gone. Registry module addresses use the `www` host, because
v0.4.0 refuses the redirect from the bare domain.

A list whose page failed to load now waits for Retry instead of asking again
on every frame, and signing out drops an engine that is still connecting.

## 2026-12-25 · Play here unless told otherwise

A song with no device playing elsewhere belongs to this computer. Woofer used
to open the device picker instead, because signing in never set up playback:
the Web API sign-in and Spotify's streaming approval are separate grants, and
the second one waited for a button in Settings.

- A new Premium sign-in goes straight on to the playback approval in the same
  browser. Spotify issues the two grants to different client identities, so
  they stay two approvals.
- Without that approval, pressing play holds the song, starts the player from
  the saved credential or opens the approval, and plays once it is ready.
  Pressing play again reopens a closed approval page.
- A device already playing elsewhere, or picked by hand, still wins. Picking
  one while a song waits sends the song there.
- When this computer can't play, the message says why.

The full player gains an audio meter that is also its volume control. It reads
the same tap as the Winamp visualiser, before the volume, so it only measures
music played on this computer.

The sample library holds real records and podcasts, with titles, lengths and
artwork from Apple's public catalogue. The song playing in it is "Scarborough
Fair", whose words are traditional, so pictures with lyrics can be published.

## 2026-12-25 · Take upstream's engine work, not its features

Upstream moved 1,314 commits past our merge base (cb95384). We ported only what
makes playback steadier or the app lighter, by hand and in small commits that
name the upstream hash. New pages, settings, sources, themes and packaging stay
theirs.

- **librespot comes from upstream's fork**, pinned by revision through
  `[patch.crates-io]`, together with their `hyper-proxy2`. It carries session,
  audio key and Connect fixes that crates.io does not have, and drops the old
  rustls line with its advisories. Move the seven crates together, never one.
- **The player outlives its session.** When the connection drops, the song plays
  on from what is buffered while a new session forms, and that session takes the
  same player over.
- **Connect pushes drive remote state.** While our own session is up, the Web
  API poll is only a safety net once a minute, which saves shared quota.
- **Hidden means asleep.** With the window closed to the tray, the loop waits
  for a wake-up instead of ticking.
- **Covers are held by size**, not by age, so a visible one never blinks.
- egui stays at its current version. Upstream's newer one needs forks of winit
  and cpal and touches every page.
- Left for later, each for its size: reading and resuming very large playlists,
  removing a single copy of a repeated song, bounding the page caches, and
  holding a remote volume through a slow device.

## 2026-12-25 · Woofer updates itself from GitHub Releases

Installed copies find, download and install new versions. The release page was
only linked before, and few people follow a link to replace a working app.

- One press downloads, installs and restarts; the music plays until the
  restart. Nothing downloads before the press.
- Windows runs our own installer silently for installed copies, so its
  uninstall entry stays right, and swaps the exe from the zip for portable
  ones. Both first rename the running exe aside. An AppImage is replaced in
  one step. Homebrew, Linux packages, tarballs and the unsigned macOS app are
  told what to do instead.
- The old process starts the new one and waits for its first frame. If it ends
  without one, the old file goes back and says so.
- Every address and file name is built in the app. GitHub's answer supplies
  only the version, the notes and the size. Downloads are HTTPS to GitHub
  alone and are checked against `checksums.txt`.
- No signature yet. It is worth having, but only with a key Krish keeps off
  GitHub. The release plan has the steps.
- Release notes live in `CHANGELOG.md`, for GitHub and the app alike.

## 2026-12-25 · Make what is there easier to reach

A pass over the signed-in app on Windows, adding no new surfaces.

- The menu behind "…" also opens with a right click on sleeves, tiles and top
  songs, and stands in the full player beside the heart. The full player also
  reaches the devices and the queue.
- Unliking, unfollowing and removing from a playlist can be undone for eight
  seconds. A song goes back to every place it was taken from.
- The library page has a filter and a sort, recent searches can be cleared,
  and a failed search can be tried again.
- A sleeve pauses what it is playing instead of starting it over.
- The queue can't be reordered or thinned out: neither Spotify's Web API nor
  librespot offers it.
- A volume set while nothing plays here is applied when playback starts.
  The patched librespot keeps it; the one on crates.io ignored it.
- The size of a maximised window is no longer saved as its ordinary size, so
  it reopens maximised and has a smaller size to go back to.
- A second launch reaches the running instance before it opens the log, which
  it used to wipe.
- `--demo-input` plays clicks and keys before a `--demo-shot`.
- Spotify can accept a private playlist and keep it public, both when it is
  made and when it is edited. Woofer says so when the playlist comes back.
