---
title: Settings & Files
description: Configuration, credential and cache locations, and what is safe to delete.
nav_order: 0
---

## Where things live

Linux media controls use `playerctl --player=spotifast`.

Spotifast follows each platform's conventions. On Linux:

| What | Where | Safe to delete? |
| --- | --- | --- |
| Settings | `~/.config/spotifast/settings.json` | Yes, you lose preferences |
| Winamp and Windows Media Player skins | `~/.config/spotifast/skins/` | Yes, you add them again |
| MilkDrop presets | `~/.config/spotifast/milkdrop/` | Yes, you fetch them again |
| Spotify grants (available since 0.8.0) | System credential store | Use Sign out in Settings |
| Credential revocation markers (available since 0.8.0) | `~/.local/state/spotifast/credential-storage/` | Keep after a failed sign-out deletion |
| Legacy shared Web API grant | `~/.local/state/spotifast/shared_web_api_token.json` | Removed after migration or sign-out |
| Legacy personal Web API grant | `~/.local/state/spotifast/personal_web_api_token.json` | Removed after migration or sign-out |
| Legacy playback credential | `~/.local/state/spotifast/credentials/` | Removed after migration or sign-out |
| Proxy password | System credential store | Clear the password and apply the manual proxy settings |
| Legacy proxy password | `~/.local/state/spotifast/proxy_password` | Removed after protected migration |
| Last session | `~/.local/state/spotifast/session.json` | Yes |
| Play history | `~/.local/state/spotifast/history.json` | Yes |
| Audio cache | `~/.cache/spotifast/audio/` | Always |
| Artwork cache | `~/.cache/spotifast/art/` | Always |
| Lyrics cache | `~/.cache/spotifast/lyrics/` | Always |
| Skin previews | `~/.cache/spotifast/skin-previews/` | Always, they are drawn again |
| Account-scoped playlist page cache | `~/.cache/spotifast/playlists/<account-id>/` | Always |
| Account-scoped playlist list | `~/.cache/spotifast/library/` | Always |
| Account-scoped Home shelves | `~/.cache/spotifast/home/` | Always |
| Last run's log | `~/.local/state/spotifast/spotifast.log`, at most 10 MiB, with the lines before them in `spotifast.1.log` | Always |
| Crash log | `~/.local/state/spotifast/panic.log` | Always |

Starting with your computer (Settings > Playback on this computer) is kept
where each system keeps it, not in `settings.json`:

| Platform | Where |
| --- | --- |
| Linux | `~/.config/autostart/spotifast.desktop` (`$XDG_CONFIG_HOME/autostart`), which runs `spotifast`, with `--start-hidden` for the tray |
| Flatpak | Registered through the background portal; Spotifast keeps a copy of what it asked for in `~/.var/app/rocks.spotifast.Spotifast/config/autostart/spotifast.desktop` |
| macOS 13 and later | Login Items: Spotifast itself to open with the window, or the `rocks.spotifast.Spotifast.autostart` agent inside the app, which opens it with `--start-hidden` |
| Windows | The `Spotifast` value under `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run` |

Deleting the entry turns it off. Uninstalling Spotifast does not remove the
Linux or Windows entry; choose **Off** first.

Settings > Storage shows the current file sizes of the artwork cache, audio
cache and local play history beside their names, in decimal units (1 MB is
1,000,000 bytes). Sizes are checked in the background while this section is
visible and refreshed about every five seconds, including after clearing.
Missing files show 0 B; metadata or directory-traversal errors show Unavailable.
File contents are not read to measure usage, so a file without read permission
can still have a size when its metadata is accessible. Artwork counts the files
its Clear artwork button removes; audio includes nested cache folders.
Symbolic links are skipped. These are file sizes, so filesystem allocation,
compression and files still open during playback can affect the disk space
actually freed. Clear history saves an empty history file rather than deleting
the file. Sign-in credentials are managed by the system and have no file-size
estimate here.

**Clear audio** removes cached audio in the background, including when signed
out or audio caching is disabled. It keeps the cache folder, sign-in, volume,
history and playback settings. The button shows Clearing while it works and
the size refreshes when it finishes, including after an error. During an engine
reconnection, retry once playback is ready. An active cache removes files
through librespot so its size accounting stays correct; unrecognized files are
left in place, the rest is still cleared, and a message says how many stayed.
Playback keeps responding during a clear, and a connection that starts during
one waits for it to finish. Files still open for playback may keep disk space
until closed, and ongoing playback can populate the cache again.

Clearing caches never signs you out. Sign-out from Settings covers the shared
and personal Web API grants and the independent playback credential. It also
removes the cached library of every account: playlist pages, the playlist
list, Home shelves and Liked Songs metadata. The audio, artwork and lyrics
caches stay, since they belong to no account.

The following credential storage is available since 0.8.0.

Durable grants use **Secret Service on Linux**, **Keychain on macOS**, and
**Credential Manager on Windows**, under the service name
`rocks.spotifast.Spotifast`. Entries are separated by application state
location and grant type; Web grants carry their Client ID and must verify as
the same account. Playback and receiver activation require that account too.
Non-secret settings and session data remain readable JSON. Native credential
protection reduces exposure from copying ordinary application files. It does
not protect a usable session from arbitrary code running as the same user;
Linux protection also depends on the desktop keyring's configuration.

On Linux, enable and unlock a Secret Service provider such as GNOME Keyring or
KWallet to remember a new sign-in. The Flatpak cannot reach that shared
keyring. It asks the Secret portal for a key kept for Spotifast alone, and
seals each grant with it in `credential-storage` in the state folder. That
needs a Secret portal backend for the keyring, such as oo7-portal or the one
GNOME Keyring installs; a running keyring alone is not enough. If the Flatpak forgets every
sign-in on restart, check that `xdg-desktop-portal` has a Secret backend for
your desktop. A Flatpak that remembered a sign-in in the keyring asks for it
once more. An unavailable or locked store
produces an error without blocking the interface. A new sign-in can still be
used for this session, with no new plaintext fallback file. So can a Soloist
key: Spotifast says it could not save it, plays with it until it quits, and
asks for it again after a restart.

On Windows, grants are saved with Enterprise persistence, which survives a
restart. Since 0.13.2, if Credential Manager refuses that, or keeps the grant
only until you sign out of Windows, Spotifast saves it again with Local
persistence, which also survives a restart. Failures are logged with their
Windows error code, never with the grant.

Since 0.13.4, Spotifast on Windows also keeps a copy of each grant in
`credential-storage\` in the data folder, encrypted with the Windows Data
Protection API so that only your Windows account can read it. Every save
writes both, and sign-out deletes both. The copy is read only when Credential
Manager refuses the grant or no longer has it, as on machines where the
entries disappear during a restart. Grants saved by earlier versions gain
their copy the next time Spotifast starts.

On upgrade, each legacy grant is written to the protected store and read back
before its old file is removed. Valid grants migrate without signing in again.
If Spotify rejects a saved refresh grant, only that grant is forgotten so the
next launch cannot keep restoring it. If migration fails, Spotifast reports it and
keeps the original so migration can be retried. That grant can still serve the
current session. A successfully migrated grant is never replaced by a stale
legacy copy. Librespot's reusable grant stays in memory until Spotifast saves
it through this same store. Volume and disposable audio caches are independent.

Sign-out invalidates pending authorization, refresh, and playback connections,
and cancels pending Spotify requests so their results cannot undo a new sign-in.
It records non-secret revocation markers before deleting the protected entries
and all legacy token files, including temporary copies. A locked store or
filesystem failure is reported. Revocation markers prevent a failed protected
entry deletion from restoring the session on restart; keep these markers when
a deletion failed. Changing the personal Client ID clears that app's old
grant. Signing out keeps the Client ID, so the next sign-in needs no setup.
Since 0.14.2 Settings no longer removes the Client ID: it is what the
session signs in with. A shared grant saved by an earlier version is kept
under its own entry with the Client ID it was issued to.

Version 0.7.1 and earlier use the legacy unencrypted files listed above. Their
Web API writer requests owner-only permissions for newly created Unix files;
Windows uses inherited permissions. Librespot's old writer uses the system's
file defaults. Keep these legacy files, their temporary copies, the
`credentials/` directory, and credential-store exports out of issue attachments
and diagnostic uploads.

Since 0.9.0, proxy passwords use a separate protected entry under the same service name.
They belong to the configured host, port, and username. Editing any of these
fields clears the old password; changing only HTTP/SOCKS5 mode keeps it. Off,
System, and Spotify sign-out retain the saved manual proxy password. Clear the
password and apply the manual settings to forget it. A revocation marker keeps
a failed protected deletion from restoring that password.

Older proxy passwords, whether in `settings.json` or the separate state file,
are migrated and read back before their plaintext copies are removed. If that
fails, the originals remain available for retry. Settings changes stay in
memory until migration succeeds, so a save cannot erase the only password or
associate it with a different proxy address. Spotifast reports this condition.
Newly entered passwords have no plaintext fallback. Settings store the confirmed
proxy mode, host, port, and username, never an unapplied draft or password.

Progress through a playlist is periodically cached as a contiguous prefix.
When the playlist has not changed on Spotify, reopening it resumes from that
prefix instead of requesting the same pages again. Spotifast validates the
cache against Spotify's playlist snapshot and reported song count before
showing it. A cache with a mismatched count is replaced by live rows even if
its snapshot matches, so stale cached songs cannot choose the playback order.
The saved songs show while Spotify's answer is still on its way or
was refused, for instance by a rate limit. You can play them, as a plain list
of the songs shown. They cannot be moved or removed, and are not saved again,
until Spotify confirms them.
Successful playlist edits keep that loaded prefix and save it under Spotify's
new snapshot after all pending writes have succeeded. Pending edits remain
visible immediately, but are not saved as confirmed playlist rows. A failed
write reloads the playlist to reconcile the edit.

In 0.8.0, playlist checkpoints began streaming their JSON to a temporary
file on a background file worker. Saving a large playlist no longer needed a
second complete JSON buffer in memory. That update kept the cache format and
checkpoint order unchanged, and a failed write left the previous cache in place.

Since 0.9.0, reading a playlist cache also uses
a small buffer on a background file worker. The full JSON file no longer
stays in memory alongside the loaded songs. Existing caches remain readable;
missing or invalid caches are ignored and fetched again as before.

Playlist checkpoints now keep new rows in a separate append-only data file.
An atomically replaced manifest records the committed byte length, row count,
snapshot, and next Spotify offset. A failed append leaves the previous
checkpoint readable; a later write discards the unfinished tail. Older JSON
caches remain readable and are retained when a new checkpoint is written.
Reloads, edits, and changes to previously loaded rows write a fresh data file
instead of appending to the old prefix. A small lock file in the account cache
directory coordinates reads and writes; reopening the cache removes row files
left without a manifest reference by an interrupted replacement.

Since 0.10.0, the artwork loader shares downloaded image bytes with
the background cache writer instead of making a separate copy. Visible library
cards and collection covers request 640-pixel artwork for sharper HiDPI output;
compact rows and softened placeholders keep using 64-pixel thumbnails. Up to 64
softened 256-pixel covers may be retained in addition to the existing artwork
budget, and their downloaded image bytes are released after decoding. A failed
cache write does not prevent the downloaded image from being displayed.
Softened previews reuse egui's decoded artwork after its encoded bytes have
been released, without repeatedly reading the disk cache or downloading again.

The following Liked Songs caching behavior is available since 0.9.0.

Liked Songs metadata is stored separately under `liked-songs/` in the cache
directory, one JSON file per account. Only the verified account's rows are
shown. Fresh cached pages are reused for 15 minutes; older pages refresh in
the background. Refreshing keeps the last usable rows until their replacement
is ready, and a failed refresh leaves those rows visible. The refresh control
requests current data immediately. Partial caches resume from their next page.
Like and Unlike change the rows immediately, and confirmed edits survive a
restart even if Spotify's next read still reports the old state. This cache
contains metadata, not offline audio, and can be deleted without signing out.
Signing out deletes it.

Device-picker choices are kept in `session.json` as the last 32 selected
preference keys and their Spotify account ID. Signed-in outputs use device IDs;
waiting Cast receivers use an opaque hash of their transfer ID, address and port
so same-named endpoints do not share preferences. This separate Cast preference
resets when its endpoint changes and is not proof of authenticity.
The keys order available outputs by frequency and recency. This history stores
no raw network address, adds no
background request, and is cleared on sign-out. Older session files without
it remain readable.

The last good playlist folder tree is kept in `session.json`, scoped to the
account that supplied it. This keeps folders visible when local playback is
temporarily unavailable. Live session data is still required for edit grants.

The library's playlist list is stored under `library/` in the cache
directory, one JSON file per account. It is shown as soon as the account is
verified, while the list is read from Spotify again. Spotify gives the
complete list only to the playback session and to a shared grant from before
0.14.2, so on a busy day this keeps the sidebar usable while they wait out
Spotify's limits. The new list
replaces the shown one once all its pages have arrived. A failed read keeps
the shown list; a rate limited, network or server failure is also read again
a minute later, while other refusals wait for the next reload. Offline, the
list is read again as soon as the network is back.
Playlists created or deleted in the meantime stay that way. The list is
saved again only when Spotify has confirmed every change in it. This cache
contains metadata only and can be deleted at any time.

Home's Recently played, Your top artists, Top tracks, Made for you, Your top
mixes, New releases and Your podcasts shelves are stored the same way under `home/`. They are shown when
the account is verified and replaced shelf by shelf as Spotify answers. A
shelf Spotify turns away keeps what it showed, and Home is read again once
the network is back. Each shelf is saved as soon as its new answer arrives;
Made for you once all its searches have answered.

Since 0.8.0, memory caches retain the open page,
the playing context, and a limited set of recently used playlist, album,
artist, and show pages. Older pages reload when revisited, using the saved
playlist prefix when its snapshot still matches. Pending playlist edits and
their rows stay in memory until the write and its snapshot are confirmed,
even if this temporarily exceeds the usual page limit. Track metadata is
limited to 800 cached tracks; navigation and periodic cleanup trim old entries.

The session remembers separate positions for the main window and the Winamp
mini player, and the main window's size and whether it was maximized. Sizes
and positions are in logical pixels, so they do not change with the interface
zoom. Each window is created at its remembered place rather than moved there
afterwards. The shade modes are kept in `settings.json`. Wayland compositors
may ignore saved positions. A window that opens on no connected monitor (a
display unplugged since) moves to the middle of the primary one on Windows
and X11; on macOS, a position whose title bar would be on no screen is not
used.

Since 0.8.0, a main window left maximized or full
screen reopens that way, and comes back that way from the mini player. The
remembered size and position describe an ordinary window and are not applied
to one that already fills the screen, because sizing or moving such a window
restores it down.

Since 0.9.0, a closing main window keeps its own geometry until
the native window closes. An extra closing frame cannot resize it to the
mini player and overwrite its saved size or maximized state.

Since 0.8.0, album and playlist scrollbars reserve the full track count
as soon as Spotify reports it. Dragging to an unloaded section shows placeholders and requests
that section directly. Loaded windows stay in memory while the page is retained;
returning to one does not download it again. Unavailable entries keep their row
positions. Playlist edits and refreshes invalidate other cached windows because
their server positions may have changed. Only contiguous playlist prefixes are
saved on disk. Liked Songs works the same way: songs read further
down stay in memory, and the saved file holds the songs from the top.

Since 0.10.0, large playlist pages no longer show a **Go to song**
control; drag the scrollbar to reach a distant song instead. Filtering or
sorting returns to the beginning and loads remaining pages as needed, since
local search and ordering require the track metadata. A failed window stops
automatic requests and shows a Retry button in the reserved row space.

Since 0.8.0, Flatpak also preserves the fallback
state directory used when `XDG_STATE_HOME` is unset. Session state, history,
logs, and credential revocation markers survive a full quit and relaunch under
`~/.var/app/rocks.spotifast.Spotifast/.local/state/spotifast/`. Configuration
and caches remain under the app's `config/` and `cache/` directories. State
already lost on quitting an older release cannot be recovered.

On macOS, settings, state, and the logs are in
`~/Library/Application Support/me.paolino.spotifast` and the caches in
`~/Library/Caches/me.paolino.spotifast`. On Windows, settings are in
`%APPDATA%\paolino\spotifast\config`, state and the logs in
`%LOCALAPPDATA%\paolino\spotifast\data`, and the caches in
`%LOCALAPPDATA%\paolino\spotifast\cache`. The main window's size and
interface memory are in `app.ron`, in `%APPDATA%\spotifast\data` on Windows.

### Portable copies

Since 0.13.4, Spotifast started from the Windows ZIP keeps its files in a
`spotifast-data` folder next to `spotifast.exe`, instead of the folders
above. It knows it is the ZIP copy by the `spotifast-portable.txt` file beside
it.

| What | Where |
| --- | --- |
| Settings, skins, MilkDrop presets, themes | `spotifast-data\config\` |
| State, history, logs, `app.ron`, credential markers and the encrypted grant copies | `spotifast-data\state\` |
| Caches | `spotifast-data\cache\` |

The first time it starts without that folder, it copies (never moves) your
settings and state from the folders above, so a ZIP copy you ran before keeps
your preferences and sign-in. Caches are not copied; Spotifast fills them
again. The installed Spotifast keeps its own files, and from then on the two
never share settings, history or caches. The copy is made in
`spotifast-data.partial` and renamed when complete, so a copy interrupted by
a crash or power cut is made again at the next start.

`app.ron` is in that folder too. A portable copy that has none
yet starts from a copy of `%APPDATA%\spotifast\data\app.ron`, so the window
opens as you left it. That file stays where it is, because the installed
Spotifast uses it; without an installed copy you can delete it.

If Spotifast cannot write next to its executable, for example in
`Program Files` or on read-only media, it uses the folders above and says why
in the log. Updates replace only `spotifast.exe`, so `spotifast-data` stays as
it is through updates and their rollback. To start a portable copy afresh,
quit it and delete `spotifast-data`; the next start copies from the folders
above again.

Spotify sign-ins themselves are saved in Windows Credential Manager, which
belongs to your Windows account, not to a folder, with an encrypted copy in
`state\credential-storage\` that only your Windows account can read. A
portable folder made from your installed copy's state starts signed in: at
its first start it saves the installed copy's sign-ins again under entries of
its own, and from then on the two are separate, so signing out of one leaves
the other signed in. The folder records which entries are its own in
`state\credential-profile`, so it keeps its sign-in when you move it to
another folder or drive. On another computer or another Windows account,
neither Credential Manager nor the encrypted copy can give the sign-in back,
so sign in again there.

The Linux `.tar.gz` also carries a `spotifast-portable.txt`, but only so the
updater may replace the executable. Spotifast from it keeps the folders above:
set `XDG_CONFIG_HOME`, `XDG_STATE_HOME` and `XDG_CACHE_HOME` to move them.

The running copy keeps its single-instance files in a private directory:
`$XDG_RUNTIME_DIR/spotifast` on Linux (inside Flatpak, the app's own runtime
directory), a `spotifast` folder in your private temporary directory
(`$TMPDIR`) on macOS, and an `instance` folder in the state directory on
Windows. A portable copy has its own, `instance\scope-portable-<id>` in the
installed state directory, with one `<id>` per portable folder, so it runs
beside the installed copy and other portable copies instead of handing your
launches to them. This is the one thing a portable copy keeps outside its
folder, because the folder may sit on a drive other users can read. It holds
nothing of yours. `instance.lock` marks the running copy; the system releases it when
Spotifast quits or crashes. `instance.sock` (Linux and macOS) is the socket
a second launch and the `spotifast` command reach it through, which only your
user can open. On Windows, `instance.key` holds the loopback port and a
random token that every request must carry. Spotifast writes them on each
start; nothing in them needs keeping.

## settings.json

Settings are stored in one readable JSON file and written atomically. Its
main fields are:

| Field | Default | Meaning |
| --- | --- | --- |
| `device_name` | `Spotifast` | Name on Spotify Connect |
| `bitrate` | `320` | 96, 160, or 320 kbps |
| `normalisation` | `false` | Volume normalisation |
| `autoplay` | `true` | Keep playing similar music at the end |
| `gapless` | `true` | Gapless playback |
| `audio_device` | `null` | The output local playback uses, by the id of a device **Audio output** in the device picker lists: PipeWire's or PulseAudio's node name or an ALSA PCM on Linux, the WASAPI endpoint id on Windows, the CoreAudio UID on macOS. `null` is the system default. A device that is not there plays through the default. A name saved by 0.13.3 or earlier opens the output that still has it and is replaced by its id once music plays there; any other name plays through the default and is kept until another choice. The `audio_backend` older versions saved is ignored and no longer written |
| `audio_cache_mb` | `1024` | On-disk audio cache budget |
| `local_files_folder` | `null` | Folder, with its subfolders, that a playlist's local files play from |
| `theme` | `system` | Follow the system appearance by default; explicit `dark` and `light` choices remain available |
| `language` | `system` | Since 0.10.0: the interface language. `system` follows the operating system's preferred languages and falls back to English; a tag such as `es`, `de-DE`, `pt-BR` or `zh-Hant` selects that language. An unknown tag follows the system |
| `custom_theme` | `null` | Selected JSON filename from the `themes` folder |
| `custom_theme_cache` | absent | Last accepted custom palette; preserves appearance if its file is missing or invalid |
| `system_theme_cache` | absent | Last accepted Omarchy palette for Follow system; retained across restarts |
| `theme_pair` | absent | The themes Follow system uses in light and dark mode: `{"light": {"filename": "Catppuccin Latte.json", "palette": {...}}, "dark": {...}}`. Each `palette` is the last accepted copy of that file's colours. A missing side, or the whole field, is Spotifast's own Light or Dark; it is written only once you choose one |
| `accent_from_art` | `true` | Tint pages with album art, and colour the player bar visualizer with the cover's colours |
| `player_bar_vis` | `off` | Since 0.11.0: what moves behind the player bar while a song plays on this computer: `off`, `spectrum` or `waveform` |
| `player_bar_vis_click` | `true` | Allow clicks on empty player bar space to cycle visualizer modes |
| `visualizer_fps` | `60` | Frame rate of the player bar and mini player visualizers; `0` is uncapped. Half that out of focus, at most 30 while the system saves energy, none while the window is hidden. MilkDrop uses `milkdrop_fps` |
| `library_sort` | `{}` | Per-section Library order overrides, since 0.8.0: `library`, `recently_played`, `name`, `recently_added`, `local`, or `spotify`, where supported |
| `library_by_you` | `false` | Show only playlists owned by the signed-in account, alongside Liked Songs; applies only to the Playlists shelf |
| `sidebar_order` | `[]` | Saved local playlist arrangement, including an unpinned Liked Songs, retained when another sort is selected |
| `pinned_contexts` | `[]` | Local Library pin order; Liked Songs uses `spotifast:liked-songs`, a local key never sent to Spotify |
| `liked_songs_pinned` | `true` | Keep Liked Songs in the pin block; older settings place it first until moved |
| `sidebar_compact` | `false` | Names only in the library sidebar, no covers |
| `sidebar_grid` | `false` | Library entries as responsive cover cards instead of rows |
| `tracklist_compact` | `false` | One-line track rows without covers |
| `middle_click_autoscroll` | `false` | Linux only: middle-click a list to autoscroll it. Windows always autoscrolls and macOS never does |
| `winamp_window` | `false` | The window is the Winamp mini player |
| `winamp_show_taskbar` | `true` | Windows since 0.8.0, and Linux X11 sessions: show the Winamp window's taskbar button; the main window always keeps its button. Wayland and macOS ignore it |
| `custom_titlebar` | `false` | Windows and Linux: draw Spotifast's own title bar and window buttons instead of the desktop's |
| `skin` | `Spotifast Wide` | File or folder name in the skins folder, or `Spotifast Tall` or `Spotifast Wide`; blank uses the built-in Winamp skin |
| `random_skin` | `false` | Since 0.11.0: pick a different skin (built-in or installed) each time the mini player opens; `skin` holds the one picked |
| `skin_scale` | by display | Screen pixels per skin pixel, 1 to 4 |
| `winamp_on_top` | `false` | Keep the mini player above other windows |
| `vis` | `bars` | The mini player's visualiser: `bars`, `scope`, or `off` |
| `playlist_open` | `false` | The playlist window is open under the mini player |
| `playlist_height` | `174` | The playlist window's height in skin pixels |
| `eq_open` | `false` | The equalizer window is open under the mini player |
| `eq_on` | `false` | The equalizer shapes local playback |
| `eq_preamp_db` | `0` | The preamp, in decibels, -12 to 12 |
| `eq_bands_db` | ten zeros | The bands from 60 Hz to 16 kHz, in decibels, -12 to 12 |
| `eq_user_presets` | `[]` | Equalizer presets you saved, each with a `name`, its `preamp_db` and its ten `bands_db`, listed after the built-in presets |
| `balance` | `0` | Left to right, -1 to 1, for local playback |
| `mono` | `false` | Play both channels the same |
| `playlist_shaded` | `false` | The playlist window is rolled up to its title bar |
| `winamp_shaded` | `false` | The main window is rolled up to its title bar |
| `milkdrop_open` | `false` | The MilkDrop window is open |
| `milkdrop_seconds` | `10` | How long each MilkDrop preset plays, never less than its 2.7-second fade. A new value applies to the preset playing |
| `milkdrop_fps` | `60` | MilkDrop frame rate; `0` is uncapped. At most 30 while the system saves energy |
| `milkdrop_screen_hz` | `0` | Last refresh rate reported by MilkDrop's window |
| `milkdrop_fullscreen` | `false` | The MilkDrop window fills the screen |
| `milkdrop_panel_height` | `232` | The MilkDrop panel's height in the mini player, in skin pixels |
| `lyrics_milkdrop` | `false` | MilkDrop rather than the cover's art behind full screen lyrics |
| `milkdrop_size` | `640, 480` | The MilkDrop window's size in points |
| `keep_playing_in_background` | `true` | Close to tray |
| `tray_icon` | `colour` | Linux and Windows: the tray icon in `colour`, or in `white` or `black` to match the panel or taskbar. macOS ignores it: the menu bar draws its icon black or white to match itself |
| `mac_notch_widget` | `false` | Show interactive Now Playing widget when hovering over the MacBook notch (macOS only) |
| `mac_show_in_dock` | `true` | macOS only: show Spotifast in the Dock and Cmd+Tab. `false` keeps it in the menu bar only; the menu-bar icon always stays |
| `check_for_updates` | `true` | Ask GitHub once a day for a newer release |
| `update_automatically` | `true` | Download a newer release on the same major version in the background and install it at the next start. Replaces `download_updates_automatically` (off by default, downloads only), which is no longer read |
| `newest_run` | none | The newest version that ran on this computer, so a person who went back to an older one is not updated past it on its own. Kept by the app, not a preference |
| `web_client_id` | none | The Client ID you got by registering Spotifast, which it signs in with |
| `personal_app_nudge_at` | none | Legacy daily-reminder timestamp, retained for older releases |
| `personal_app_intro_seen` | `false` | Whether the Premium personal-app introduction was dismissed or followed (available since 0.8.0) |
| `slow_app_banner` | none | When the "Spotify is being slow" banner last appeared (`shown_at`) and how many times it was closed (`dismissals`; at 3 it stops). Kept by the app, not a preference |
| `proxy_mode` | `system` | `off`, `system`, `http`, or `socks`. Older files without this field stay on `system` |
| `proxy_host` | none | Host of a manual HTTP or SOCKS5 proxy. Ignored when the mode is `off` or `system` |
| `proxy_port` | none | Port of a manual HTTP or SOCKS5 proxy |
| `proxy_username` | none | Optional proxy login for Web requests; authenticated local playback proxying is not supported |

## Command line

```
spotifast [OPTIONS] [LINK]

  LINK                  A Spotify link to open: spotify:track:…, or an
                        open.spotify.com address
  --device-name <NAME>  Spotify Connect name for this session
  --start-hidden        Start in the tray, without a window
  -v, --verbose         More logs from librespot and the API client
```

`--start-hidden` is what **Start with your computer > In the tray** runs at
login. Without the tray, or with **Keep music playing when the window closes**
off, the window opens anyway. A link, or a restart after an update, opens the
window too. When Spotifast is already running, it stays as it is.

A link goes to the running Spotifast when there is one, which then opens
the page and brings its window forward; otherwise the app starts on it. The
desktop's handler for `spotify:` links runs exactly this.

Attach `spotifast.log` from the state directory to bug reports. It contains
the last run's output, including extra lines from `spotifast -v`. It is kept
under 10 MiB: past that, it becomes `spotifast.1.log` and a new one starts,
so attach `spotifast.1.log` too when there is one from the same run. A log
over 100 MiB that an older version left is deleted when Spotifast starts.
After a crash, attach `panic.log` too.

## Demo mode

Builds made with `cargo build --features demo` accept `--demo`, which loads
sample data for screenshots and interface work. Demo mode never writes
settings.

`--demo-page` opens a page, such as `home`, `playlist:pl1`, or `artist:art0`,
and `--demo-show` adds surfaces on top of it: a comma separated list of
`queue`, `playing-next`, `devices`, `home-loading`, `audio-outputs`, `shortcuts`, `premium`, `create`, `duplicate`, `light`, `system-light`, `system-dark`,
`focus`, `winamp`, `playlist`, `eq`, `eq-shade`, `compact`, `update`, `personal-app`, `slow-banner`, `audio-key-banner`,
`collection-loading`, `album-discs`, `shuffle-selected`, `shuffle-started`, `library-list`,
`library-list-narrow`, `library-list-wide`, `library-grid`, `library-grid-narrow`,
`library-grid-wide`, `eq-user-presets`, `start-in-tray`, `rtl`, `player-bar-spectrum`, `player-bar-waveform`,
`player-bar-playing-pending`,
`lyrics-fullscreen-view`, `lyrics-fullscreen-instrumental`, `signed-out`, `connecting`,
`waiting-for-browser`, `sign-in-returning`, `sign-in-malformed`, `sign-in-shared-retired`,
`sign-in-unknown-client`, `sign-in-not-allowed`, `shared-grant`, `own-app`,
`sample-rockafeller`, `sample-tomatoes`, `sample-loading`, `sample-crediting`, `sample-uncredited`, `sample-empty`,
`sample-incomplete`, `sample-partial`, and `sample-error`. The Library variants show the list or cover grid with
a normal, narrow, or wide sidebar and collapsed artwork for matching captures.
`shuffle-selected` and `shuffle-started` capture the selected-mode and
playback-started outcomes of a collection Shuffle click. `update` shows a sample
update badge for checking its layout. `update-aur`, `update-homebrew`,
`update-apt`, `update-copr`, `update-nixos`, `update-deb`, `update-flatpak` and
`update-appimage` open the update window of a copy that can't update itself,
installed that way. `update-ready` opens it with a download ready to install,
`settings-updates` filters Settings down to **Update automatically**, and
`settings-equalizer` to the equalizer, with a preset applied. `personal-app` shows the introduction to
registering Spotifast for a listener on a shared grant, and `slow-banner` the
banner suggesting it when Spotify slows the shared sign-in down. `audio-key-banner` shows the banner for a song
whose audio key Spotify refused. `audio-outputs` opens the device picker with sample audio
outputs to choose from, as Spotifast's own output lists them.
`signed-out` and `connecting` show the sign-in card, with the steps for
registering Spotifast, before and while the session connects;
`waiting-for-browser` shows it while the browser is open.
`sign-in-returning` shows it for a listener with a Client ID saved,
`sign-in-malformed` with one that cannot be a Client ID, and
`sign-in-shared-retired`, `sign-in-unknown-client` and `sign-in-not-allowed`
after each way Spotify can turn a sign-in down. `shared-grant` shows
Settings for a listener still on a shared grant from before 0.14.2, and
`own-app` for one using their own Client ID.
The `sample-` surfaces play a song and open its **Sample connections** view,
with example links and contributors from bundled MusicBrainz data: complete
(`sample-rockafeller`, `sample-tomatoes`), while loading (`sample-loading`),
while the contributors are still looked up (`sample-crediting`) or after that
failed (`sample-uncredited`), with nothing listed (`sample-empty`), with a list
unread and the others empty (`sample-incomplete`) or not (`sample-partial`),
or after the lookup failed (`sample-error`).
`system-light` and `system-dark` choose Follow system on a desktop that is
light or dark (on Linux), to show the light and dark mode themes; with an
explicit `--demo-data` directory, its `config/settings.json` and
`config/themes` supply them.
`player-bar-spectrum` and `player-bar-waveform` play a fixed, music-like
sound on this computer with that player bar visualizer on.
`player-bar-playing-pending` plays a song on this computer while another play
waits for the engine, as at launch while a restored song resumes.
`lyrics-fullscreen-view` and `lyrics-fullscreen-instrumental` draw full-screen
lyrics, with words or without, at the window's own size.
`eq-user-presets` saves a sample equalizer preset and puts it in use.
`start-in-tray` shows **Start with your computer** set to **In the tray**;
demo mode never reads or changes the real login entry.
`rtl` gives the first songs of `playlist:pl1` invented Hebrew and Arabic
titles, some mixed with English, numbers, and brackets.
`album-discs` puts the songs of `album:alb0` on two discs, to show the disc
headings.
`collection-loading` keeps known collection metadata and placeholder artwork
visible while replacing the page content, with unfinished controls disabled.
`home-loading` shows Home while its shelves are still loading.
`--demo-language <TAG>` shows the interface in one of the bundled languages,
such as `es` or `ja`, in place of the saved setting and the system's language.

`--demo-shot <PATH>` writes the window to a PNG and exits, which is useful for
making deterministic screenshots for these pages:

```
cargo run --release --features demo -- \
  --demo-shot docs/screenshot.png --demo-page playlist:pl1 --demo-show queue
```

The image uses the current window size. `--demo-size WIDTHxHEIGHT` sets that
size in logical pixels for a shot (for example `760x800` or `1240x800`).
`--demo-shot-delay <MS>` sets how long to wait for cover art before taking it.
`--demo-click X,Y` clicks there before the shot, to show an open menu.
`--demo-drag X,Y:X,Y` shows a drag in progress: the pointer presses at the
first point, in logical pixels, and is still held down at the second when the
shot is taken.
Since 0.8.0, demo windows ignore saved window geometry and do not
read or save the normal window's framework state. Existing built-in appearance
settings still apply. `--demo-data <DIRECTORY>` keeps demo caches and logs under
that directory's `cache` and `state` folders, with settings read from `config`.
Custom palettes and their cache are used only with an explicit `--demo-data`
directory; the ordinary demo does not scan your real themes folder.

## Home shelves

Since 0.8.0, you can hide **Made for you** and **Recommended for you**
from Home independently. Quit Spotifast before editing `settings.json`, then
restart it. Add this field to hide both:

```json
"home": {
  "made_for_you": { "visible": false },
  "recommendations": { "visible": false }
}
```

Set either `visible` value to `true` to show that shelf again. Omitted
preferences keep both shelves visible. **Your top mixes** comes from the same
personalized read as Made for you, so `made_for_you` hides it too. Other Home
sections keep their normal order and contents. This changes what is displayed; hidden shelves still
refresh in the background.

**Recommended for you** is seeded with your top songs. Until Spotify has top
songs for your account, which takes some listening, Home leaves the shelf out.

## Custom themes

Since 0.11.0, Spotifast puts eight palettes in the `themes` folder beside
`settings.json` the first time it starts: Catppuccin, Catppuccin Latte,
Nord, Ristretto, Rose Pine, Rose Pine Dawn, Rose Pine Moon and Tokyo
Night. They are ordinary palette files: read them to see how a theme is
written, change them, or delete the ones you do not want. Spotifast never
rewrites them, and a deleted one stays deleted; `.installed-palettes` in
the folder records which it has already put there.

To make your own, add JSON files to the `themes` folder.
Run `spotifast reload-themes` if the app is already open, then select it
under **Settings → Appearance → Theme**, where it is listed by its filename
without `.json`.
The default is **Follow system**. It uses your desktop’s light/dark appearance,
or the current Omarchy palette on an Omarchy desktop. On Linux,
the light/dark appearance comes from the desktop portal's `color-scheme`
setting (GNOME, KDE and Flatpak), and since 0.10.0, the app follows
it when it changes. Saved Dark,
Light and custom choices are preserved when updating. The picker starts with
**Follow system**, **Light**, and **Dark**, then a separator. **Omarchy** comes
next when the integration is available, followed by the other local palettes.
Themes change colors and keep the app's existing fonts.

While **Follow system** is selected, two more pickers appear below the Theme
row: **Light mode theme** and **Dark mode theme**. Each starts with
Spotifast's own **Light** or **Dark**, then lists the palettes whose `base`
matches: only light palettes for light mode and only dark ones for dark
mode, because the base also decides whether the standard controls are drawn
light or dark, and they follow the system. Spotifast then shows one or the
other as your system switches between light and dark, while it stays open
and without interrupting playback. Your choices are kept when you pick a
single theme and come back when you choose Follow system again. On an
Omarchy desktop, Follow system uses the Omarchy palette instead, which
already follows your desktop theme, so the two pickers are not shown.
**How to make a theme**, beside the picker, opens this section. The
**Open themes folder** icon button beside the picker creates the folder if
needed and opens it in your file
manager, using the same button style as the Winamp skins folder.
After adding or editing a JSON file on macOS or Windows, run
`spotifast reload-themes` to refresh the list and the selected palette without
restarting playback. Since 0.10.2, Spotifast on Linux notices changes to the
themes folder by itself.
Choosing a built-in theme clears the custom selection.
Since 0.11.0, whenever the colours change (a theme picked here, Omarchy
switching themes, or the system going light or dark), the new colours open
from the middle of the window outwards, as Omarchy's own theme change does.

For example, `themes/gruvbox.json`:

```json
{
  "base": "dark",
  "colors": {
    "window": "#282828",
    "panel": "#1d2021",
    "surface": "#32302f",
    "text": "#ebdbb2",
    "accent": "#b8bb26"
  }
}
```

`base` is `dark` (the default) or `light`. Omitted colors inherit that palette.
Supported colors are `window`, `panel`, `surface`, `surface_hover`,
`surface_active`, `outline`, `text`, `secondary`, `dim`, `accent`,
`accent_hover`, `on_accent`, `danger`, `warning`, `overlay`, `shadow`, and
`tint`. Values must be `#RRGGBB` or `#RRGGBBAA`.

`tint` is the colour the top of a page fades from when album art does not
colour it: with **Colour from album art** off, or on a page without a cover.
Its alpha is the strength, so `#00000018` is a faint dark wash and `#ffffff20`
a faint light one. Leave it out for a plain page.

Files are read in the background at launch and when `spotifast reload-themes`
is called. The command updates the selected palette without interrupting
playback, changing your selection or showing the window. It does not start a
stopped app. Repeated requests are combined while a scan is running. On Linux,
filesystem notifications for the themes folder and Omarchy's current theme
start the same reload, with no polling timer. Use regular UTF-8 `.json` files, not symbolic links or
subdirectories. Each file is limited to 64 KiB. Keep at most 128 JSON files and
512 total entries in the themes folder; the saved selection is still checked
when a folder exceeds these limits.

Invalid files are skipped with a warning in the log. Spotifast remembers the
last accepted custom palette in `settings.json`. If the selected file is
removed or becomes invalid, that appearance stays in place, including after
a restart, and the Theme row explains the problem. The same holds for the
light and dark mode themes: a file that disappears, or whose `base` changes
to the other one, keeps its last accepted colours, and its row explains. Other preferences are
preserved. A custom selection without any usable cached colors uses the
built-in choice. Choosing Dark, Light or Follow system clears the custom
selection and its cache, but keeps the light and dark mode themes. Editing or deleting the optional cache does not
reset unrelated settings.

A custom palette's `base` controls both its inherited colors and the light or
dark styling of standard controls. Album-art tinting remains an independent
setting; turn it off for fixed colors throughout. Palettes apply to the main
window; Winamp skins remain separate. This first format controls colors only.

### Follow an Omarchy theme

Since 0.8.0, native Linux packages include the Omarchy integration.
The first normal launch on an Omarchy desktop installs its template and
theme-change hook in your user configuration, in the background. No copy
commands or desktop restart are needed. A palette for the current theme is
prepared without reapplying your desktop theme. New installations use
**Follow system**, so Omarchy colours apply automatically on the first launch
and track later theme changes. An existing explicit Dark, Light or custom
choice stays selected. Choose **Follow system** or **Omarchy** under
**Settings → Appearance → Theme** to follow Omarchy instead.

Since 0.10.2, portable archives and Cargo builds follow Omarchy too: Spotifast
reads the palette Omarchy rendered for it, or renders the template itself from
the current theme's colours, and picks up theme changes without the hook.

The template takes the shades each Omarchy theme defines for itself rather
than blending them all from its background and foreground: the sidebar and
player bar take the theme's `dark_background`, selected rows its `selection`,
dividers sit halfway between its `background` and `muted`, menus and dialogs
take its `lighter_background`, and shadows its `darker_background`. Pages
without album art fade in a faint wash of the theme's `accent` at the top.
Hovers and secondary text keep their blends. When a native package installed
the template and it was never edited, the first launch after updating the
package replaces it with this one; an edited template is left alone. Portable
archives and Cargo builds do not install or upgrade the template: one copied
in by hand keeps its shades until it is copied again.

Apart from that upgrade, setup never replaces an existing template, hook or
palette, and it never changes your selected theme. Other users are set up independently when they launch the
app. Demo mode, portable archives and Cargo builds do not install the template
or hook. A package uninstall removes the shared integration assets; your user
configuration remains, like the rest of your preferences.

For a manual installation, the repository includes an
[Omarchy template](https://github.com/crmne/spotifast/blob/main/contrib/omarchy/spotifast.json.tpl)
and a [theme-change hook](https://github.com/crmne/spotifast/blob/main/contrib/omarchy/spotifast-theme).
Omarchy resolves its light/dark mode and colors through its
[template system](https://omarchy.org/manual/making-your-own-theme/).
The hook copies the result atomically into `themes/omarchy.json`, then asks a
running Spotifast to reload it. It does not change your desktop theme or your
Spotifast selection itself.

For portable or Cargo installations, install the two files from a checkout:

```sh
mkdir -p ~/.config/omarchy/themed
install -m 644 contrib/omarchy/spotifast.json.tpl ~/.config/omarchy/themed/
omarchy hook install theme-set contrib/omarchy/spotifast-theme
```

Apply a theme through Omarchy's theme picker, then select **Omarchy** in
Spotifast's **Settings → Appearance → Theme** once. Later Omarchy changes update
that palette while music keeps playing. Turn off album-art tinting if every
page should keep the theme's fixed colors.

The hook uses Omarchy's current theme at
`~/.local/state/omarchy/current/theme` and Spotifast's existing
`${XDG_CONFIG_HOME:-~/.config}/spotifast/themes` directory. The shipped hook
is updated automatically if its contents have not been customized. A custom profile can set
`SPOTIFAST_THEMES_DIR` in the installed hook; this example uses the native
`spotifast` command, not a Flatpak launcher. Themes without `colors.toml` need
their own `spotifast.json` file. Missing or invalid palettes leave the last
accepted appearance in place.

To stop following Omarchy, choose Dark, Light or another custom theme in Spotifast.
For a manual installation, remove only
`~/.config/omarchy/hooks/theme-set.d/spotifast-theme` and
`~/.config/omarchy/themed/spotifast.json.tpl`. Other hooks remain in place.
Packaged launches recreate missing integration files. To disable the hook
while keeping the package installed, leave that hook file empty instead;
existing user files are preserved. Selecting Dark or Light is sufficient to stop following Omarchy's colors.

## Spotify Soloist

**Settings → Spotify Soloist** offers the optional Spotify player. The
`soloist_enabled` preference defaults to false. `soloist_quality` is `null` for
Spotify's default, or 2, 3, 4 or 5 for Normal, High, Very high or Lossless;
`soloist_normalize` defaults to true. Both reach Soloist through its own
preference files before each start. Its personal key lives in the
system credential store, never in settings. Under the state directory,
`soloist/builds/` holds downloaded executables, license notices and build
records; `soloist/accounts/` holds private, account-scoped pairing state and a
bounded audio cache. `soloist/instance-id` holds a random installation identity
so computers with the same account and directory layout get distinct player
names. Turning Soloist off keeps these for next time. Sign-out
deletes its key and pairing state. See [Soloist setup](/soloist/) for platform
support, expiry renewal, networking and audio limitations.
