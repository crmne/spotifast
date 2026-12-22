---
title: Spotify Soloist
description: Set up Spotify's player, with managed downloads and renewal.
nav_order: 5
permalink: /soloist/
---

Available since Spotifast 0.15.

![Soloist setup, asking you to choose Soloist in the Spotify desktop app](/assets/images/soloist-setup.png)

Spotifast can run [Spotify Soloist](https://developer.spotify.com/documentation/soloist)
as its first setup choice. New listeners and people updating see **Set up
Soloist** after sign-in on supported platforms with a Premium account.
Setup shows the key, download and pairing steps; this guide holds the details
about privacy, updates and playback limitations.
**Use the built-in player** skips Soloist and keeps librespot. The choice is
remembered across launches and updates; existing Soloist listeners continue
straight into the app. An interrupted setup resumes on the next launch.
Soloist is Spotify's separate software, downloaded from Spotify when you
choose to enable it. It supports lossless playback. Its API does not report
the audio format actually delivered, but its log does: while it plays here, the
player bar shows what Soloist reports under the playing song's artist.

## Setup

1. Sign in to Spotify in Spotifast. Spotify Premium is required.
2. Choose **Set up Soloist**, and follow the three steps. You can also start
   from **Settings → Spotify Soloist** later.
3. Copy your personal key from
   [Spotify's Soloist page](https://developer.spotify.com/dashboard/soloist).
   It is separate from the Client ID of your Web API app. Paste it and choose
   **Download Soloist**. Spotifast saves the key in the system credential store
   and downloads Spotify's build for this computer, showing its progress. No
   administrator account is needed.
4. Open the Spotify desktop app on the same network, signed into the same
   account, and play a song. Choose the exact **Spotifast Soloist (…)** name
   shown in setup from Spotify's list of devices. Spotifast checks that this
   player appears in your signed-in account's device list before controlling
   it. Choose **Start listening** once setup confirms the account.

If the device does not appear, **Soloist isn't in the list** in setup opens the
same advice as this section, and it opens by itself after a while. Try the
Spotify desktop app first, with a song playing: the device often appears only
then, and some people find that the phone and web apps do not list it until it
has been chosen once. A firewall, VPN or guest Wi-Fi can also hide it, because
Spotify's apps find Soloist over the local network. On Linux with UFW, which
Omarchy turns on, your phone can see Soloist but not reach it until it is
paired: pair from the Spotify desktop app on this computer, which the firewall
does not stop. Or allow, from your local network, the port listed for
`0.0.0.0` by `ss -tlnp | grep soloist` (Soloist's other port does not matter);
it changes each time Soloist starts. Once paired, every device lists Soloist
through your account. On a network that keeps devices apart, join this computer to your
phone's hotspot and pair once there: only the first pairing needs local
discovery. Restarting the computer has also helped some people.

You can choose **Use the built-in player** at any setup step, including after
a failed download or while waiting for pairing. This stops Soloist if setup
started it. The built-in player's separate browser approval is requested only
if it is not already connected. Setup does not stop existing playback merely
because its screen is shown. It does not download Soloist until you supply a key.
The remembered setup step lives in `session.json`, separately from playback
preferences. The headphones badge is Spotifast's playback icon, not a Soloist
brand mark.

Pairing is normally needed only once. Soloist restores its own saved session
when Spotifast starts. You can still choose another Spotify Connect device.
Spotifast shows its managed player as **This computer**, with a small Soloist
label in the device picker. It does not show a remote-playback badge for it.
Once Soloist is ready, the inactive built-in player's duplicate entry is hidden.
Choose **Turn off Soloist** in Settings to stop it and restore the built-in
player's entry and settings. Saved built-in preferences are kept.
While Soloist is enabled, built-in playback preferences are hidden. On Linux
with PipeWire, EQ and visualization settings appear once the private Soloist
audio route is established, even while paused. This is automatic and separate
from account verification. Shared controls for the tray, startup and Spotifast updates remain
under **Application**. **Settings → Spotify Soloist** holds its rows: status,
with the one action that helps when it needs you, version and expiry, audio
quality, **Normalize volume**, **Spotify access** and **Turn off Soloist**, with
a link to this guide.
Setup itself stays in setup: with Soloist off, **Set up Soloist** there tries
your saved key first and asks for one only if it has none.
At launch, starting and account verification use the same loading screen as
Spotify sign-in, with **Starting Soloist…** or **Verifying Soloist…** as its
status, for a few seconds at most. If it takes longer, the app opens and a
banner carries on. Playback commands, including shortcuts, are unavailable
until the device is verified; they never start the built-in player as a
fallback.

The built-in player's session connects first, and Spotify may hand it the last
song by itself. Once Soloist is verified, Spotifast moves that song to Soloist.
Playback that Spotify reports on another device stays where it is.

Setup is for setting up. Once you have finished it, nothing Soloist does takes
the app away, and it is never reopened except by your own choice. If Soloist
stops while you listen, your library stays open and a banner says so.
Spotifast starts it again by itself, up to three times, after 2, 10 and 30
seconds, and picks up what was playing unless something else is playing by
then. A song you choose meanwhile waits and starts when Soloist is back. After
that, or for a problem restarting cannot fix, such as a locked credential
store, the banner says what happened and offers **Try again** and **Use the
built-in player**. If Spotify signs Soloist out or stops listing it for longer
than about 20 seconds, **Connect in Spotify** opens the pairing step. During
setup a failure is shown straight away with **Try again**, except that a
sign-in Spotify has not finished verifying is retried by itself.
One short device list from Spotify does not unbind a running, signed-in Soloist.

**Use the built-in player** stays available as a small link below each setup card.
The saved key and pairing are retained for next time; signing out of Spotifast
removes them. Closing Spotifast completely stops the child player. Closing to
the tray leaves both running. A polite request to end Spotifast (SIGTERM from
`kill`, a logout or systemd, Ctrl+C in a terminal, or the terminal closing)
quits it the same way, saving its state; a second request ends it at once.
The player also ends with Spotifast when Spotifast is killed outright or
crashes: on Linux the kernel stops it when its parent dies, on Windows it runs
in a job object that closes with Spotifast, and on macOS a small watcher
process stops it once Spotifast is gone. If an earlier Spotifast still left
its player running, the next start stops that player first, so it cannot
block the new one.

Spotify publishes Linux x86_64, ARM64 and ARM32 builds, Apple Silicon builds
for macOS 13 or newer, and Windows x86_64 builds. Intel Macs and native
Windows ARM builds are not currently available. Flatpak sandbox restrictions
may prevent the downloaded program from running or reaching the audio service.

## Updates

Soloist builds expire **90 days after their build date**, rather than after
installation. Spotifast reads the build date from the executable. While
running, it checks weekly for a fresh download, and daily during the build's
last 30 days. It stages
the replacement without interrupting music, then applies it when the player
is inactive or Spotifast restarts. A paused active session also waits, to
preserve its queue. If Spotify has not published a usable replacement, the
error is shown in the banner and in Settings; the built-in player remains
available.

A build Spotifast has not run here before is on trial until it plays or keeps
running for five minutes. If it crashes twice in a row before then, after it
has started, Spotifast stops using it on this computer and goes back to the
build it replaced, which stays installed. A build that has worked here gets
one more chance: if it later crashes soon after starting three times in a row,
before it plays, without a good run between, it is treated the same way. A
clean exit, an expired build or a stop Spotifast asked for never counts. When
there is no earlier build to go back to, as on a new installation, Spotifast
first checks Spotify's server for a different build and tries it; if there is
none, Soloist's status asks you to use the built-in player until Spotify
publishes a new build. Spotifast never starts the crashing build again: while
it runs an earlier build it checks daily for a newer one, and each time
Soloist starts without a working build it checks Spotify's server, then tries
any build other than the one that crashed. Besides an update waiting to be
applied, Spotifast keeps two builds installed: the one it runs and the one
before it.

Downloads come directly from `soloist-builds.spotifycdn.com` over HTTPS.
Spotifast does not bundle or mirror Spotify's executable. Archive extraction
is bounded and rejects links and unsafe paths. A local SHA-256 digest detects
changes to an installed build; it is not a Spotify signature. Spotify does
not currently publish a checksum manifest for independent verification.

## Playback and current limits

Volume, shuffle and repeat use the normal player controls. Soloist's
[public API](https://developer.spotify.com/documentation/soloist/reference/websocket-api)
does not expose playback preferences, but at startup Soloist reads the Spotify
client's preference keys from its data folder. Before each start Spotifast writes
`audio.play_bitrate_enumeration` and
`audio.play_bitrate_non_metered_enumeration` for **Audio quality** (Normal,
High, Very high or Lossless; **Spotify's default** writes neither), and
`audio.normalize_v2` for **Normalize volume**, into `settings/prefs` and every
`settings/Users/*/prefs`, keeping their other lines. A change in Settings
restarts Soloist about half a second after the last one, and the song it was
playing carries on. If Spotify cannot hand that song back, as when it came
from a plain list of songs, Spotifast starts it again from where it had got
to.

Spotify is moving these choices from Soloist's data folder to its own
servers, where the device menu in Spotify's apps sets them, and Soloist then
ignores the keys. So Spotifast also stores a change of **Audio quality** or
**Normalize volume** there, for its own Soloist device only, once Soloist and
the playback session are both connected (**Spotify access** in Settings
authorizes that session). It stores each choice once, so a later one made in a
Spotify app stays until you change Spotifast's again. A song Soloist has in its
cache can keep the quality it was saved in.

Lossless needs an
account that includes it. Soloist logs a normalization mode and gain for every
song even with normalization off; its output is then unscaled. Autoplay,
gapless playback and crossfade are not exposed.

The line under the artist in the player bar shows the codec Soloist reports for
the playing song with its bit depth and sample rate, such as `FLAC 24/44.1`, or the
bitrate for a lossy stream, such as `Vorbis 160`. Lossless shows in the accent
colour. The bit depth follows from Spotify's quality tier and the file's
bitrate. Hovering it lists the bitrate, the quality tier, the decoded
and output formats and whether normalization is on. It appears only while
Soloist on this computer plays.

Its
[startup options](https://developer.spotify.com/documentation/soloist/reference/command-line)
include a cache-size limit and a PipeWire output on Linux; Spotifast does not
yet expose those as Soloist preferences.

Library browsing, search and playlist management keep using Spotifast's
existing Spotify connections. Soloist's loopback API handles basic playback
controls, state and queue reads. If its event connection drops while Soloist
is still available, Spotifast reconnects it. A second drop within 30 seconds
restarts the player, as described under Setup.
Starting a collection at a chosen row goes
through the existing Spotify playback request, retaining its context and
position; it does not skip through earlier songs or shorten the playlist.
Liked Songs is the exception: Soloist cannot load it as a context, so
Spotifast hands it a list of the Liked Songs loaded so far, starting on the
chosen song even with shuffle on. It starts at once instead of waiting for a
large library to load, and loads more pages behind the song for the next play.
The list holds up to 1,500 songs: the ones from the chosen song on, or with
shuffle on, songs drawn from all the loaded ones. With shuffle on, Spotifast
sends the start request first and enables shuffle afterwards, so starting the
list does not reset shuffle to off; the chosen song remains the starting song.
Spotify then reports no context for that play, and the list stops at its end.
Liked Songs started before any song has loaded, such as from the sidebar right
after launch, starts once the first ones arrive, unless you pause, skip or
choose a device first. If more cannot be loaded, such as offline, Spotifast
plays the songs it has and says why the rest are missing. Sorted or filtered
Liked Songs views still play their shown rows as a plain list, capped at 500
songs from the chosen row.
When none can be loaded, Spotifast says why instead of playing.
A song played on its own, such as one from a search or the `play-uri` and
`play-search` commands, goes to Soloist's
documented `play` command with that song's URI while **Autoplay** is on, so
Spotify loads it as a context of its own and continues with similar songs
when it ends, as local playback does. With Shuffle Play, Spotifast turns
shuffle on first. With Autoplay off, or a song resumed partway through, the
play keeps the Spotify playback request, and the song stops at its end.

Lyrics also keep their existing sources. Spotify's own lyrics are tried when
the separate librespot session is signed in, even while Soloist plays. Soloist
does not supply lyrics through its API or replace that session's login. Without
it, cached Spotify lyrics remain usable and LRCLIB provides the fallback.
If these features are missing, choose **Settings → Spotify Soloist → Spotify
access → Authorize**. This separate browser approval enables Made for you, listening
activity and Spotify lyrics while keeping Soloist selected. The listening
activity panel also offers this approval when its connection is missing.
Temporary LRCLIB overloads are retried, then search is tried if the exact lookup
is still unavailable. Previously cached lyrics remain available during an
outage; a failed request is never saved as "no lyrics".

Soloist names only the first songs of its queue and sends the rest as bare
song links. While the separate librespot session is signed in to the same
account, Spotifast looks those songs up there in one batched read and keeps
them for later reads, so every queued song shows its title, artist and
length. Without that session, the unnamed songs show as they arrive.

Soloist exposes queue additions and reads, but no public command to remove,
reorder, clear or insert at the front of its queue. Those editing controls
remain available with the built-in player. Spotifast does not pretend to
edit a Soloist queue by replacing the playing playlist. Spotify's Connect
queue-write mechanisms may offer a future route, but have not been verified
for Soloist's queue identities and concurrent updates.

On Linux with PipeWire, Spotifast routes its own Soloist process through a
private audio input, using Soloist's documented `--pipewire-device` option.
The existing equalizer, spectrum, oscilloscope and MilkDrop work on this route.
The equalizer runs at the output's negotiated sample rate; the visualization
copy is converted to 44.1 kHz. Visualizers receive audio after EQ and before
volume, so zero volume still animates. Spotify's reported volume controls the
final output gain, including changes made from another Spotify client. A slider
moved in Spotifast or a skin is heard at once, and Soloist is told behind it.
Soloist takes the volume of each audio stream it opens as its own, usually
full, so a level it reports in the first two seconds of a song is answered
with the level you left it at rather than kept. So is a full level in the two
seconds after a pause, when PipeWire may first tell it the stream's volume.

The system mixer shows the processed output as **Spotifast** (**Spotify
playback**) while music plays; pausing takes it away, so an app that captures
audio never waits for a silent stream. Choose that stream if your
screen-sharing app lets you select an app's audio. PipeWire's PulseAudio
compatibility layer lists only the processed stream for app capture. A tool
that explicitly targets the private processing sink can still hear audio before
EQ and volume. The desktop's output volume can also apply after a capture, so
use Spotifast's volume to set the level you share.

The route holds about 60 ms of audio, or two graph cycles if those are longer,
so a late wake-up in Soloist doesn't become a dropout. When that margin runs
low it is rebuilt by playing up to 0.5% slow, too little to hear, and repeated
dropouts raise it to at most 250 ms until things stay clean again. The clock
and lyrics follow the delay as it changes.

While Soloist plays, Spotifast asks rtkit to run its three audio threads
realtime, at SCHED_RR priority 15. That puts them above the realtime threads
browsers and other audio libraries ask rtkit for, at priority 10, and below
PipeWire's own data loops, which rtkit runs at its maximum of 20. Spotifast
starts Soloist with a 200 ms realtime CPU limit (`RLIMIT_RTTIME`), which rtkit
requires: an audio thread that ran that long without sleeping would be stopped
by the kernel, and Spotifast would start Soloist again, rather than let it hold
a CPU. `spotifast.log` says when that happens. A computer that already allows
realtime threads less than that keeps its own limit, because only an
administrator could raise it. Where it allows none at all, Soloist still
starts, its audio threads stay out of realtime, and playback carries on.

Spotifast checks what each thread really runs at rather than trusting rtkit's
answer. rtkit allows only so many requests in a burst, and a browser starting
up can use them all, so a thread that is refused is asked again, every 2
seconds at first and then less often, up to every 30 seconds, until it runs
realtime. A thread that rtkit demotes later is asked again at once. Until then
it gets nice -11 where that is allowed. The log says once why a thread was
refused, and again when all of them are raised.

Anything that goes wrong on the route is counted and goes to
`spotifast.log` at most every 10 seconds.

The route uses native PipeWire streams and the system's default output. Both
of its nodes suggest 44.1 kHz as the rate of the graphs they join. PipeWire
follows a suggestion only when the requested rate is among the ones its
settings allow and switching rates would not interrupt a device, so a graph
that is already running at 48 kHz may stay at 48 kHz. It needs no extra
command-line tools, virtual audio driver, or persistent audio configuration.
The private input is not a default device or a system-wide filter. No
microphone or system mix is captured, and samples are never saved to disk.
Pausing clears buffered samples; closing Soloist removes the route.
If PipeWire is unavailable at startup, or runs without any sound card or
output of its own (beside PulseAudio, for screen sharing and cameras), Soloist
uses its ordinary output and EQ and visualizer controls stay hidden. In the
second case Spotifast keeps Soloist off PipeWire, which would otherwise take
its audio where nothing plays it. A route that fails during playback
does not stop the player: Spotifast rebuilds the route up to three times while
Soloist keeps running, and restarts the player as described under Setup only
if that does not work. Only Soloist's own audio reaches the EQ, the visualizers
and the output: if PipeWire links anything else into the private input
and the link is still there a second later, Spotifast removes it, and the
input is silent until it has gone. The second lets programs that try every
output at startup, as Wine and Proton games do, finish their test.

Linux without PipeWire keeps Soloist's direct output, without EQ or visualizers.
The Mac and Windows routes are described below. Local files and full queue
editing still require the built-in player on every platform.
The Soloist API itself provides no PCM stream. OS audio processing does not
establish which Spotify format was delivered, and is not advertised as
bit-perfect or as a DRM workaround.

<span id="native-audio-preview"></span>

### Native audio {#native-audio}

Regular builds include native process capture on macOS 14.2 or newer and
Windows build 20348 or newer (including Windows 11). On Mac, allow **System Audio
Recording** for Spotifast, then play a song: a private Core Audio tap passes
only Spotifast's Soloist child through its EQ, limiter and visualizers,
including MilkDrop. The tap reads Soloist on the default output's stream that
holds the pair of channels the device plays stereo on, and keeps that pair. A
stereo mixdown would fold every channel of a multichannel interface into two at
a fraction of their level, about 22 dB down on a 24-output interface. A mono
output, or a stereo pair split across two streams, still uses the mixdown.
Until capture receives audio, Soloist's ordinary output continues. Denying
permission leaves ordinary playback available. Once routed, a change of the
default output (plugging in headphones, for example), its sample rate or its
speaker configuration opens a new route while Soloist keeps running. A second
tap keeps Soloist's own full-volume sound off every output meanwhile. Only a
route that fails ten times in a row stops the player, and Spotifast restarts it.

**Audio output** in the device picker chooses where the Mac route plays. The
tap stays on the default output, where Soloist believes it plays; only
Spotifast's own queue moves. While the chosen output is missing or refuses to play, Soloist is
paused and a banner offers the system default. The choice needs the same
permission as the equalizer: without it, and for the moment before the first
sound is captured, Soloist is heard on the system default output.

Two outputs never keep exactly the same time, so the route holds about 80 ms of
sound and plays up to 0.1% slow or fast, too little to hear, when that margin
drifts. While it doesn't, the samples pass through unchanged.

On Windows, WASAPI captures only the owned Soloist process and its children
for the spectrum, oscilloscope and MilkDrop. It does not change the audio
output, so Soloist EQ remains unavailable. Capture failure leaves playback
running. No virtual driver is installed on either platform and no captured
audio is saved. The Mac playback path keeps the tap's sample rate; only the
visualization copy is resampled.

On Mac, once capture is ready and Soloist's direct output is muted, Spotifast
sets Soloist's source volume to 100%. Spotifast's slider controls the redirected
output after EQ and the visualizers. **Zero in Spotifast keeps the visualizers
moving.** Its output level is remembered in the session file and defaults to
100%, so a low source level no longer limits the slider's maximum.

A volume-change event from Spotify or your phone updates Spotifast's output
level, then Spotifast restores Soloist to 100%. Spotify's volume indicator
therefore returns to 100%; it does not show the listening level. Moving a
control already at 100% may produce no change event, so use Spotifast's slider
for predictable control, including restoring full volume. A phone change can
briefly affect capture before Soloist accepts the reset. Confirmations and
repeated events from that reset never turn the output up or unmute it.

Before capture is ready, including briefly after reconnecting, Soloist keeps
its ordinary output and source volume. Spotifast raises the source only after
its private Mac route has taken over the audible output. If Soloist does not
confirm the full source level within five seconds, the player stops, and
Spotifast restarts it.

Spotify's player starts at a level of its own every launch, so Spotifast keeps
the level you left it at and gives it back once the player is signed in. This
is saved in the session file. On Mac, Spotifast's slider keeps that level and
the output level together, so the handover to capture plays what the slider
shows whichever side of it the slider moved.

Windows capture comes after Soloist's volume, so Spotifast undoes Soloist's
volume curve for the visualizers: they keep their level as the volume falls.
A muted source sends no signal, so **zero still stops the visualizers**.
Lowering Soloist in the Windows volume mixer also shrinks them, because
Soloist does not report that level. The tested WASAPI session and stream
controls affect capture too, so they cannot supply a separate output fader. Windows 11's
[pre-volume loopback option](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/ksproperty-audioloopback)
refers to endpoint volume, which affects other apps as well. Spotifast leaves
that system control alone.

Spotify lists capabilities such as Smart Shuffle, Jam and crossfade for its
player. Spotifast only offers controls exposed by the documented Soloist API;
those names alone do not establish an integration.

## Credentials, privacy and terms

Soloist runs with `--verbose`, which names each file it opens. What it prints
goes to `soloist-output.log` in its private folder for your account, with your
key, your account name, your home folder, long identifiers and URL queries
replaced. Each start replaces the file and keeps the one before it as
`soloist-output.previous.log`. On Linux Spotifast reads it through
a terminal, which makes Soloist write each line as it happens. It is not
part of `spotifast.log`. Read it before sharing it: it comes from Spotify's
program, and Spotifast cannot say what else it contains.

The key belongs to your Spotify account and is stored with Spotifast's other
protected credentials. Soloist currently accepts it only as a command-line
argument, so software permitted to inspect your processes can read it while
Soloist runs. Spotifast never logs the key, command line or child output.
Soloist's pairing state and cache live under the private `soloist/accounts/`
folder in Spotifast's state directory. Its binaries and notices live under
`soloist/builds/`; the `soloist_enabled` setting contains no key.

The local control socket binds only to `127.0.0.1`, on an operating-system
assigned port. Spotify's socket has no client authentication or browser
origin protection. Do not forward its port or expose it to a network.

Soloist makes its own Spotify connections and follows Spotify's privacy
policy. Spotifast's proxy setting applies to the download and Spotifast's
requests, but does not configure Soloist's streaming connections. Spotify's
binary can have different diagnostics and reporting behaviour from librespot.
Spotifast adds no telemetry of its own.

Soloist remains subject to [Spotify's terms](https://developer.spotify.com/terms)
and [Developer Policy](https://developer.spotify.com/policy). Availability of
this optional integration is not a claim of Spotify endorsement or permission
to redistribute its binaries. Spotifast downloads them for the listener from
Spotify's server instead of redistributing them. This integration does not
bypass Spotify's authentication, subscription checks, expiry or DRM.
