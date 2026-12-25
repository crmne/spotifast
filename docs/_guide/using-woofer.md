---
title: Everyday Use
description: Playing music, managing your library and playlists, devices, the queue, the tray, and every keyboard shortcut.
---

# Everyday use

## Playing music

Playlist, album, artist, and podcast pages have play buttons. Cards show one
when you hover, and each row has its own. Double-click a row to start playback
from that song within its playlist or album. The shuffle button next to a
page's play button starts the page in shuffled order.

In a playlist or Liked Songs, use **Filter** to match titles, artists, or
albums. Starting playback from those results queues the matching songs.
Clear the filter to browse the full collection again.

The player bar shows what is playing locally or on another device. Click the
title to open its album, the artist name to open the artist, or the heart to
save the track.

Music played on this computer follows the system's default output: plug in
headphones, connect a Bluetooth speaker, or pick another device in the sound
settings, and playback moves there within a couple of seconds.

## Home

Use the arrows beside **Recently played** to page through tracks. Select
a cover to open the album or its play button to hear the track.
**Jump back in** opens Liked Songs, playlists, a top artist or a recent
album. Select **See all** beside **Top songs** for the full chart.

Select the cover in the bottom bar to expand the player.
Select the track title to open its album or the artist name to visit their page.

When a side panel needs room, Woofer temporarily folds the library. Close
the panel to restore it. The player stays where it is.

The menu above a track list sorts it: choose **Title**, **Album**, **Date
added** or **Length**, choose it again to reverse, and a third time to return
to the list's own order.

## Your Library

**Library** in the navigation shows everything you have saved, as covers.
`Ctrl+B`, or the button at the far left, opens the same library as a sidebar
beside the page. Drag a song to the left edge of the window and the sidebar
opens to take it. The rest of this section is about the sidebar.

Pinned entries sit in a block right under Liked Songs: pin one from its
context menu, drag a row into the block to pin it where you drop it,
drag within the block to reorder it, and drag a pinned row below the
block to unpin it.

Below the pins, the sidebar starts out sorting playlists by when you
last played them. Drag one to a new place and the rest of the shelf
switches to your own order instead: rows stay exactly where you drop
them, and new playlists wait just under the pins until you place them.
Choose **Sort by recently played** from any playlist's context menu to
go back; dragging a row switches to your own order again.

The Albums, Artists, and Podcasts shelves pin the same way: drag into
the block, within it, or below it.

Select the category name above Liked Songs to switch between **Playlists**,
**Albums**, **Artists** and **Podcasts**. Use the magnifier to search the
current category. The sidebar highlights the open page and shows a small
equalizer beside the playing playlist.

**Playlists you own** are fully editable: create one with the **+** button,
add songs from any row's menu or by dragging them onto a playlist in the
sidebar, remove and reorder from the playlist page, and rename or delete
from its context menu. Reordering works by dragging a row to its new
place, or from its menu; while the table is sorted or filtered, rows
keep their place. Dropping a song on Liked Songs saves it. Playlists
you follow can be followed and unfollowed.

## Search

Ctrl+F (or `/`) focuses search from anywhere. Results are grouped into top
result, songs, artists, albums, playlists, podcasts, and episodes. Use the
tabs to show one type. The empty search page lists recent searches.

## Devices and the queue

The speaker icon in the player bar lists every Spotify Connect device on
your account. Click one and the music moves there mid-song; the same
controls keep working. The icon lights up while
sound is coming out of something else, and its tooltip names the device.

The queue lives behind the list icon, as a side panel or a full page. Add
anything to it from a row's context menu.

### Receivers on the local network

A receiver running librespot or spotifyd, and some hardware speakers, appears
in Spotify's device list only after it has received an account credential.
Before then, the Web API cannot see it.

Woofer searches the local network when you open the device picker. It
lists discovered receivers as *on your network*. Choose one to send it the
stored playback credential, encrypted so that only that receiver can read it.
Once connected, it appears as an ordinary Spotify Connect device and playback
moves to it.

This uses the credential stored for playing on this computer, so enable
playback here first (see [Getting Started](/getting-started)). Receivers
that ask for a different kind of login are not connected this way yet.

## Lyrics

The microphone button in the player bar (or `L`) opens lyrics for the playing
track beside the page. For timed lyrics, the current line is
highlighted and the panel scrolls automatically; click a line to seek to it.
Manual scrolling pauses automatic following, and **Follow** resumes it.
Woofer requests lyrics from Spotify when local playback is authorized.
Otherwise, or when Spotify has no lyrics for a track, it uses
[LRCLIB](https://lrclib.net), an open database that needs no account.
Enabled lyrics providers can fill remaining gaps.

Select **Translate** to read a translation under each line or **Romanize**
to read the original in Latin letters. Open [Plugins](/plugins) to choose a
provider for either feature.

![The lyrics panel beside a playlist, following the song](/assets/images/lyrics.png)

## The Winamp mini player

Ctrl+M (Cmd+Shift+M on macOS), the shrink button beside the settings gear,
or **Switch to it** under **Settings → Appearance → Legacy mini player** turns Woofer into a small player that
wears classic Winamp skins: the `.wsz` files of the Winamp 2 era, of which
the [Winamp Skin Museum](https://skins.webamp.org) keeps tens of thousands.
There is one window at a time; the logo in the skin's corner, Eject, or
Ctrl+M again brings the big window back where it was.

![The mini player wearing the built-in skin](/assets/images/winamp.png)

Drop a `.wsz` on either window and Woofer copies it into its skins
folder and puts it on. Settings lists every skin in that folder, with the
built-in one first, and has a button to open the folder.

The window is drawn at a whole number of screen pixels per skin pixel, so
the pixels stay crisp at any size. Pick 1x to 4x from the menu behind a
right-click on the title bar (or the **O** at the display's edge), where
always-on-top lives too; **D** toggles double size and **A** always on top,
as they did. Drag the title bar to move it; it reopens where you left it,
and the keyboard shortcuts work there too.

The buttons do what they say, with a few translations. **Stop** pauses and
rewinds, **I** opens the playing album in the big window, and repeat is on
or off. **PL** opens the playlist window under the player, in the skin's
own frame and colours and the small unsmoothed lettering of the time: what
is playing, then the queue; double-click a
song to play from there, Ctrl-click to select several, drag the corner to
make it taller, and its X or PL again closes it. Its buttons do what
Spotify allows of what Winamp's did: ADD finds music, SEL picks rows,
MISC opens the song's pages, LIST OPTS plays one of your playlists or
saves the queue as a new one, and REM only explains that no app can take
from Spotify's queue. Notices that the big window shows as toasts scroll
through the marquee here. **EQ** opens the equalizer between the player and the playlist: Winamp's
ten bands and its presets, shaping the music played on this computer (a
speaker across the room plays what Spotify sends it). The preamp can turn
down or boost, and AUTO, which loaded a preset per song, stays off. The same
equalizer is in Settings with its curve drawn out. The X and both logos
of the main window bring back the big window; its shade button, or a
double-click on the title bar, rolls it up to a bar with the time, a small
transport, and a seek bar, as Winamp's shade mode did. Skins that are not
rectangles keep their shape: whatever their `region.txt` leaves out is
see-through. Quitting is in the right-click menu and Ctrl+Q. Woofer has no balance
control, so that slider is drawn but does nothing.
Click the time to count down instead of up. The balance slider moves the
sound between the speakers and the MONO and STEREO lamps are a switch,
both for music played on this computer. The playlist's own shade button
rolls it up to a title bar and down again, and the equalizer's rolls it up
to a bar that keeps the volume and balance on it as tiny sliders, as Winamp
2.9 drew it; skins from before then wear the built-in bar for that. The display's left box is the
spectrum analyser, peaks and all, in the skin's own colours; click it, or
**V**, for the oscilloscope, and again for nothing. It shows the sound
leaving this computer, so a device across the room leaves it flat. Modern
(Winamp 3 and 5) skins are a different format and are not supported.

## The tray

Closing the window keeps the music playing: Woofer stays in the system
tray with play, pause, skip, and quit in its menu, and clicking the icon
brings the window back. On Linux it is a standard status-notifier item, so
it works in any bar that shows tray icons, and MPRIS keeps `playerctl`,
media keys, and your desktop's players widget working the whole time.

## One window, one instance

Starting Woofer while it is already running brings the existing window
forward instead of opening a second instance. This avoids duplicate Spotify
Connect devices and conflicting media-key handlers.

## Keyboard shortcuts

| Shortcut | What it does |
| --- | --- |
| `Space` | Play or pause |
| `Ctrl+←` / `Ctrl+→` | Previous or next |
| `Shift+←` / `Shift+→` | Seek 10 seconds |
| `Ctrl+↑` / `Ctrl+↓` | Volume |
| `M` | Mute |
| `B` | Like or unlike the playing song |
| `S` / `R` | Shuffle / cycle repeat |
| `Q` | Queue panel |
| `Ctrl+F` or `/` | Search |
| `Ctrl+B` | Show or hide the sidebar |
| `Alt+←` / `Alt+→` | Back or forward |
| `Ctrl+H` / `Ctrl+L` | Home / Liked Songs |
| `Ctrl+Shift+A` / `Ctrl+Shift+B` | Playing artist / album |
| `Ctrl+M` | Winamp mini player |
| `Ctrl+,` | Settings |
| `Ctrl+W` | Close the window |
| `Ctrl+/` or `?` | All shortcuts |
| `Ctrl+Q` | Quit |

On macOS, `Cmd` replaces `Ctrl`.

## Settings

Open Settings with `Ctrl+,`. Choose **General** for your account,
background playback and update notifications. **Playback** controls the
Connect device name, quality, volume normalisation, autoplay, gapless
playback, audio cache and Linux audio backend. Applying playback changes
restarts the local player.

**Appearance** controls themes, artwork colours, layout and mini player
skins. **Equalizer** and **Lyrics** have their own tabs. Choose **System**
for updates, keyboard shortcuts, storage locations and artwork cache cleanup.
