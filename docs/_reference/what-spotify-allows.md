---
title: What Spotify Lets a Client Do
description: What Spotify's APIs, librespot and Soloist provide, and where support ends.
nav_order: 3
---

Spotifast uses Spotify's
[Web API](https://developer.spotify.com/documentation/web-api) for account and
catalogue data. It uses [librespot](https://github.com/librespot-org/librespot)
for a few extra details and for built-in audio playback. The optional
[Soloist player](/soloist/) adds Spotify's own playback implementation.

Features need support in the connection that serves them. A name in a
protocol or an internal capability is not enough to expose a working control.

## Web API

Spotifast uses the Web API for:

- **Account:** profile details, followed artists, top artists and tracks, and
  the last fifty plays. Spotifast keeps a longer local
  [history](/using-spotifast/#recent).
- **Library:** playlists, saved tracks, albums, shows, and episodes. It can
  also save and remove items.
- **Playlists:** reading, creating, renaming, changing the description and
  visibility, adding and removing songs, reordering songs, and following and
  unfollowing. The playlist view reports how many people saved a playlist.
  Custom playlist cover uploads are available since 0.9.0.
- **Catalogue:** albums, artists, tracks, shows, episodes, search, and
  recommendations. Artist pages include top tracks, releases, and related
  artists.
- **Playback control:** listing devices, transferring playback, play, pause,
  next, previous, seek, shuffle, repeat, volume, and reading or adding to the
  queue.

Since 0.14.2, Web API requests go through the listener's own Spotify app,
registered in Spotify's developer dashboard
([Getting Started](/getting-started/#make-a-spotify-app)). Spotify grants no
app the quota to serve everyone: an app in Development Mode lets in at most
five accounts, and an extension needs a registered business with hundreds of
thousands of monthly listeners. Spotify's desktop client identity, the one
librespot streams with, signs in to the Web API, but every request it makes
there is answered with "too many requests" from the first one (tried
2026-10-25). Spotifast limits heavy requests and pauses a session when
Spotify sends a `Retry-After` response.
[Spotify is being slow](/troubleshooting/#rate-limits) explains it for
listeners.

Spotify also limits apps created since November 2024. These apps cannot access
Spotify-owned playlists, related artists, recommendations, or audio features.
This is why the personal app cannot handle every request. Complete playlist
library views come from the librespot session's rootlist while local playback
is signed in, and from a shared grant made before 0.14.2 while one is still
signed in. Playlists other people own, and every playlist when there is no
personal app, are read over the librespot session while local playback is
signed in. See [How It Connects](/how-it-connects/).

## librespot session

librespot signs in to Spotify and uses the same protocol as Spotify's own
clients. Spotifast uses its session for:

- **Playlist folders and order.** Spotifast can read them from Spotify's
  rootlist. librespot cannot create, rename, or move folders.
- **Playlist permissions.** The rootlist shows when a playlist shared by
  invitation can be edited. The Web API's `collaborative` flag does not cover
  these playlists. Spotifast cannot manage collaborators.
- **Playlists a personal app cannot read.** Title, cover, and songs of
  other people's playlists, Spotify's own among them, and of the account's
  own when there is no personal app, so they open without a Web API quota. Whether a
  playlist is public, the owner's name when the session gives none, and the
  mosaic of a playlist without a cover of its own, come from the Web API's
  library list. Once songs have been added to an owned playlist with no
  cover, Spotifast asks for the cover even while the header is catching
  up. It checks the playlist, the first page of the library, then the
  playlist again if needed. Once Spotify has named the account's country, these rows say
  whether the account may play each song, judged from the song's release date
  and its country restrictions on the account's catalogue, as librespot's
  player judges a track before playing it. A song withheld here that Spotify
  links to another release of the same recording stays unknown: librespot
  refuses it, while Spotify's own players may play the other release. Rows
  also carry the recording's ISRC, so a song liked on another release shows
  as liked. A song the Web API had already greyed out, on
  an earlier page or in the cache of an earlier visit, stays greyed out when
  the session reads the rows. This knowledge belongs to the signed-in
  account, and a newer Web API answer takes precedence over an older disk
  cache. A song read before the session knows the country has unknown
  availability; if it cannot play, it is skipped when reached, as it would be
  anywhere else.
- **Sorted and filtered playlists.** While a sort or a filter waits on a
  playlist's remaining rows, the account's own playlists included, they are
  read over the session 500 at a time instead of 50, with the Web API as
  fallback.
- **Library playlists the Web API lists blank.** The library list gives
  some of Spotify's own playlists, "This Is" ones among them, no name,
  cover, description, or songs. Spotifast reads each one's header over the
  session once per sign-in to fill its row. Without local playback those
  rows stay blank.
- **Removing repeated songs and local files.** The Web API removes a song from
  a playlist by URI, every copy at once, ignores positions, and rejects
  `spotify:local:` URIs. When a list holds a song more than once and one copy
  is removed, or when a removal includes a local file, Spotifast reads the
  list over the session and removes those rows by index through the playlist
  service Spotify's own clients edit, so other copies keep their place and
  dates and local files can be removed. Without local playback it refuses the
  removal instead of failing or taking every copy.
- **Lyrics** when Spotify has them.
- **Artist popular tracks.** The account's market-specific ranking and batched
  track details, with the Web API as fallback when the session cannot
  supply them. This uses librespot's existing metadata support.
- **Related artists** through the private `queryArtistRelated` request used by
  Spotify's own clients, with the session's Login5 bearer and client token.
  It uses the configured HTTP transport and falls back to the Web API, which
  answers only a shared grant from before 0.14.2, if that read is unavailable. A different account's session is never used.
- **Upcoming album pages.** Artist overviews supply countdown cards without a
  prior pre-save. Prerelease metadata supplies the real album mapping,
  cover and release time. Pathfinder supplies ordered preview rows and explicit
  playability; unpublished rows stay visible without entering playback. The
  session collection service reads pre-save state and writes it only after the
  user presses the button. No Web API grant implements this operation.
- **Display names and avatars** for the user IDs attached to songs in a
  playlist and for a playlist's owner, from the profile view Spotify's own
  clients read. A Blend's header already carries its members' names and
  avatars, so those are taken from the playlist without a lookup. A lookup
  Spotify does not answer, such as one it rate limits, is asked again after
  one minute, then two, four and eight, five asks in all; the ID shows until
  a name arrives.
- **Precise EP types** for releases that the Web API groups with singles.
- **Made for you** through Spotify's personalized Home section. This private
  request uses the playback session and an already verified Web API grant;
  when it succeeds, it does not spend the Web API's playlist-search quota.
  If it fails, a Web API playlist-name search can supply approximate
  results in the same **Made for you** shelf. Spotify may change the private Home
  response without a Web API version change.
- **Your top mixes** through the same personalized Home read, from Spotify's
  top mixes section. Search cannot find these personal mixes, so there is no
  fallback: without local playback the shelf stays hidden.
- **New releases** from Spotify's own new-releases feed, the private
  Pathfinder query (`queryWhatsNewFeed`) behind the bell in Spotify's apps.
  It is only read; the request that marks its items as seen is never sent.
  When it fails, the Web API's followed artists and their latest albums and
  singles stand in, for up to 50 artists. The songs on the New releases page
  come from two batched metadata reads over the session.
- **Hide in this playlist** for songs in Spotify's own playlists, such as
  Discover Weekly and the other mixes made for you, through the session's
  collection service: the account's `playcontextbans` set, one item per
  hidden song and playlist, as Spotify's apps keep it. It is read once per
  playback session and written only when you hide or show a song. Hidden
  songs are greyed out and left out of what plays from that playlist.
- **Radio and autoplay** through Spotify's context resolver: stations seeded
  by a song, playlist, album, or artist. Each resolution is a fresh mix of 50
  songs, so a radio page plays the songs it shows rather than asking again.
- **Audiobook detection** for saved shows, which the Web API lists as podcasts.
- **Subscriber-only episodes**, which only a podcast's paying subscribers can
  play, from the session's `EPISODE_ACCESS` metadata, one batched read per
  page of episodes and at most one per episode while signed in. Spotify
  refuses librespot their audio key, so for an account that does not
  subscribe they show a lock and do not start. Until the read answers, or
  when it fails, they look and play like any other episode.
- **Play counts** on album pages and an artist's popular songs, from the
  Pathfinder queries Spotify's own pages make. The Web API has none. When
  the read fails, the lists leave the counts out.
- **Unavailable songs on album pages**, from the same album query: a song
  this account cannot play is greyed out. The Web API says so only for a
  request tied to one market, which replaces a relinked song's ID. The
  `linked_from` field that names the album's own song is deprecated, and
  Spotify's February 2026 changes removed it for apps in Development Mode.
- **Monthly listeners** on an artist page, from the same artist query. The
  Web API has no such number.
- **Listening activity**: what the people the account follows are playing,
  from the private feed behind Spotify's own panel. The Web API has no such
  request. Spotify may change this response without notice; when the feed
  does not answer, the older buddy list stands in, which reports a song only
  after it ends.
- **Google Cast speakers and groups.** librespot has no Cast sender, so
  Spotifast starts Spotify's receiver on the device itself. The session then
  obtains a token for that receiver, as Spotify's own apps do. See
  [how it connects](/how-it-connects/#google-cast-devices).

### Private requests

Where no public API covers a feature, Spotifast may read the private
endpoints Spotify's own apps use, through the librespot session. These
requests only read; the one exception is pre-save on upcoming album pages,
which writes only when the user presses the button. Requests to Spotify's
client API go into librespot first: a pull request upstream, carried in
Spotifast's librespot fork until a librespot release includes it. Pathfinder
queries, which librespot does not make, stay in Spotifast. Spotify can change
any of these without notice, so a feature that uses one falls back to the Web
API where it has an answer, and otherwise leaves out what it could not read.

## Optional Soloist playback

[Spotify Soloist](/soloist/) can be downloaded and managed from Settings.
It supplies Spotify's own playback implementation on Linux, Apple Silicon
macOS and x86_64 Windows. Each listener supplies a personal Soloist key and
pairs once in the official Spotify app. Spotifast renews expiring builds
from Spotify's download server and retains its existing library connections.
Basic controls and state use Soloist's loopback API; collection offsets use
the existing Spotify playback requests. Full queue editing and audio access
remain unavailable through Soloist's documented API. On Linux with PipeWire,
Spotifast processes its owned Soloist output through the operating system for
EQ and visualizers; it does not capture the system mix.
[Native audio support](/soloist/#native-audio) adds process-only Mac
EQ and visualizers, and Windows visualizers. The Mac route applies Spotifast’s
output volume after the visualizers and hold Soloist's source at 100% once
redirected. Spotify/phone volume events change that output level before the
source is reset, so Spotify's indicator returns to 100%. Windows capture
comes after source volume, which the visualizers undo, and cannot provide an
audible EQ route.

## librespot playback

librespot provides:

- Spotify catalogue playback at up to 320 kbps.
- Gapless playback, normalisation, and a local audio cache. Spotifast's fork
  also prepares the start of the next two songs, so a skip plays at once.
- Spotify Connect, so another Spotify client can transfer playback to this
  computer.
- Shuffle, repeat, seek, and volume.
- Control of restricted Connect devices, including Sonos, through the signed-in
  playback session. Sonos receivers are discovered on the local network;
  the Web API alone cannot start or control them.
- Songs and podcast episodes.
- Local files that a playlist lists, played from the local files folder chosen
  in Settings and its subfolders. Spotify keeps only a local file's artist,
  album, title and length, so the player matches each `spotify:local:` entry
  to the MP3, MP4, M4P or FLAC file whose tags and length give the same.
  Without an exact match it takes the one file that differs only in blanks
  around a name or by a second of length, and never picks between several.
  A file without a title goes by its file name. When nothing matches, the log
  says how the closest file differs.
  Files at any sample rate from 8 to 384 kHz play, mono and surround
  included: librespot resamples them to 44.1 kHz stereo
  ([librespot#1840](https://github.com/librespot-org/librespot/pull/1840)).
  The player reads the folder when local playback starts, so songs added
  later play after the next restart. See
  [issue #3](https://github.com/crmne/spotifast/issues/3). Spotify's queue
  refuses a `spotify:local:` entry, so such a song is queued on this
  computer's own player, and only while it plays
  ([issue #1002](https://github.com/crmne/spotifast/issues/1002)). Spotify
  has no cover or lyrics for a local file either, so Spotifast reads them
  from the file: the picture in its tags (an MP3's ID3 `APIC` frame or a
  FLAC `PICTURE` block), and the words in a `.lrc` file of the same name
  beside it or in its tags (ID3 `USLT` or a `LYRICS` comment), before
  asking LRCLIB
  ([issue #1001](https://github.com/crmne/spotifast/issues/1001)).

Spotify Premium is required. librespot cannot play audio with a free account.

Spotifast uses a small librespot fork: librespot's development branch with a
few patches that are also proposed upstream, such as normalisation data for the
visualisers and an event for rejected audio keys. When Spotify refuses an
audio key, nothing in Spotifast can fix it; see
[Spotify refused the audio key](/troubleshooting/#audio-key). The patches are listed in
`Cargo.toml` and dropped as librespot merges them.

## External recording metadata

**Sample connections and contributors** come from the public
[MusicBrainz API](https://musicbrainz.org/doc/MusicBrainz_API), not Spotify's
SongDNA service. Years, covers and Spotify links for the related recordings
come from the same data through
[ListenBrainz](https://listenbrainz.readthedocs.io), which answers for many
recordings at once. Coverage depends on the recording. Playback remains on
librespot: a related recording plays when MusicBrainz links it to a Spotify
track, and otherwise opens an ordinary Spotify search. Portraits come from an
exact-name Web API artist search, Spotify's public link previews, or Wikimedia
Commons. The lookup supplies no sample timestamps, Spotify play counts, or
Spotify collaborator counts. Interpolations are not inferred from sample or
work relationships.

## Not available

The Web API and librespot do not provide these features:

- **One Web API app for every listener.** Spotify no longer extends an app
  beyond Development Mode's five accounts for a project like this one, and
  its desktop client identity is turned away from the Web API with "too many
  requests". Each listener registers Spotifast themselves instead, which
  needs Premium on the account that registers.
- **Pins shared with the Spotify app.** Spotify stores pins in its private
  `your-library` service. There is no Web API for it, and librespot does not
  support its protocol. Spotifast's pins are local and are stored in
  `settings.json`. See [issue #31](https://github.com/crmne/spotifast/issues/31).
- **Editing playlist folders.** librespot can only read them.
- **Smart Shuffle, Jam, Blend, and similar Spotify features.** Spotify
  generates these for its own clients. Spotifast only has plain shuffle.
  A Blend that a Spotify app already made opens like any playlist, with
  who added each song, but Spotifast cannot start or manage one.
- **Spotify DJ.** Its special playlist context does not expose playable tracks
  to librespot, so Spotifast leaves its card out of Made for you. See
  [librespot issue #1604](https://github.com/librespot-org/librespot/issues/1604).
- **Lossless through librespot.** librespot does not receive lossless streams.
  The optional [Soloist player](/soloist/) uses Spotify's own implementation.
  Its API does not report the delivered format or expose raw audio for
  Spotifast's equalizer and visualisers. The Linux integration uses a private
  PipeWire audio route instead. Spotifast does not bypass DRM.
- **Local files from Spotify's Local Files playlist.** librespot cannot play
  that playlist; add the songs to another playlist first. Local files on other
  computers or phones are not shared either: Spotify keeps only their names.
- **Audiobooks.** librespot does not play them. Spotify lists some
  audiobooks among saved shows; since 0.10.0, Spotifast asks the
  librespot session which ones and leaves them out of the Podcasts shelf.
- **Offline listening and downloads.** Spotify's DRM and the project's scope
  rule these out.
- **Playback speed and crossfade.** librespot supports neither. Spotifast
  would have to add them to its own audio path.
- **Free-account playback.** Replacing Spotify audio with another source is
  also out of scope. See the
  [contribution guide](https://github.com/crmne/spotifast/blob/main/CONTRIBUTING.md).
- **Private-session status and similar social features.** Spotify has no
  public API for them.
- **Canvas videos and video podcasts.** librespot does not provide them.
