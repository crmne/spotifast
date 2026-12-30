---
redirect_from: /using-fastpotify/
title: Everyday Use
description: Play music, arrange playlists, find lyrics, and make Spotifast your own.
nav_order: 3
---

## Sleep timer

Right-click the song that is playing, in the player bar or in any list, and
choose **Sleep timer** to pause playback after 5, 10, 15, 30, 45 or 60 minutes,
or at the end of that track. The menu of whatever is playing then shows the
time left, and changes or cancels the timer. A playing podcast episode offers
it in the episode's own menu. The
countdown keeps running while playback is paused; the track-end timer follows
playback and seeking instead. Choosing another track in Spotifast cancels the
track-end timer. A track change from another Spotify client near the predicted
end can be mistaken for a natural transition and paused. Timers are kept only
while Spotifast is running. On a remote device, network and playback reporting
delays can make the pause arrive after
the next track starts. If playback is unavailable when a timed countdown ends,
the timer expires without resuming anything.

## Middle-click autoscroll

On Windows, since 0.8.0, and on Linux once turned on, middle-click anywhere
in a scrolling list, then move the pointer away from the starting point. That
list follows the pointer, faster as the distance grows, and the pointer shows
the direction it is scrolling. Speed and dead zone match Chromium's
autoscroll. Moving across another pane keeps the original list in control.
A small dead zone prevents an ordinary middle-click from moving the view.
You can also hold the middle button while moving and release it to stop.
Otherwise click again, press Esc, turn the wheel, or switch to another window
to stop.
Text fields keep middle-click paste, and sliders and scroll bars keep their
own dragging.

This works automatically on Windows, with no setting to enable. On Linux, turn
on **Middle-click autoscroll** under **Settings > Appearance**. It is off by
default, because Linux desktops usually paste the primary selection on middle
click. macOS retains its existing middle-click behavior.

## Scrolling shelves

The tiles at the top of Home show what you played most recently, as
Spotify's Home does: the playlists, albums, artists and podcasts you played
from, Liked Songs, and songs you played on their own, newest first. A tile
opens its page, and its play button starts it again; a song's tile plays the
song and opens its album. Until Spotify's play history arrives, or when it
holds fewer than eight, Liked Songs and the first playlists in your Library
fill the rest.

**Made for you** shows the personalized playlist cards Spotify returns for
your account, in Spotify's order, when local playback and a current Web API
Home grant for that playback account are available. If local playback is
unavailable, the session read fails, or the grant check fails, the same shelf
shows approximate matches found through a Web API playlist search, which can
be rate-limited. If a refresh fails, cards already on screen remain available;
**Retry** is shown when the first load fails. Spotify DJ is left out because
Spotifast cannot play its special context.

**Your top mixes** follows Made for you with the artist, genre and decade
mixes Spotify builds from your listening, in Spotify's order. It comes from
the same personalized read and has no fallback: the shelf appears once
local playback has read it, and stays hidden for accounts Spotify gives no
top mixes. If a refresh fails, the mixes already on screen remain.

**New releases** shows the latest albums, EPs and singles from the artists
you follow, newest first. A card opens its release. The shelf's title opens
the **New releases** page, which lists every song of those releases, newest
release first, with Play and Shuffle as on a playlist. The releases come
from the feed behind the bell in Spotify's own apps when local playback is
set up; reading it there does not mark anything as seen in Spotify. Without
local playback, or when that feed cannot be read, the shelf asks the Web API
for the newest albums and singles of up to 50 of the artists you follow
instead. The shelf stays hidden when there are no releases.

In Discover Weekly and Spotify's other playlists, a song's menu offers
**Hide in this playlist**, as Spotify's apps do. A hidden song stays in the
list, greyed out, and is skipped when the playlist plays; **Show in this
playlist** brings it back. Spotify keeps the choice, so it carries over to
its other apps. This needs local playback.

On Home, in Search and on artist pages, point at a row of cards, or move into
it with `Tab`, to see a round arrow at each edge with more cards beyond it.
Click an arrow to move one page. You can also drag the cards sideways, swipe
on a trackpad, or hold `Shift` while turning the mouse wheel. Release `Shift`
to scroll the page normally.

## Podcasts on Home

Since 0.10.0, Home has a **Your podcasts** shelf below Recently
played. It lists episodes you have started and not finished, with the time
left, followed by each podcast's newest episode if it came out in the last 30
days and you have not started it, marked **New**. It covers the eight podcasts
you saved most recently and the five newest episodes of each. Audiobooks are
left out. The shelf is hidden when there is nothing to show. Click a card to
open the podcast, or use its play button to play the episode. An episode you
have started continues from where you left it. The same is true of Play on a
podcast page, a saved episode, or a search result.

## Dragging beyond the visible list

Since 0.8.0, hold a dragged song near the top or
bottom of an editable playlist's visible area to scroll. Scrolling gets faster
closer to the edge and stops when you move away or release the mouse. This
lets you move a song from the end to the beginning without dropping it along
the way. Clear filters and sorting before reordering playlist songs.

Since 0.8.0, drag a song from the player bar, the queue, or another
list into an open editable playlist. The line between rows marks its insertion
position. Dropping below the last row appends; the blank area of an empty
playlist accepts its first song. The source song stays in its list or queue,
and playback continues unchanged. Dragging a row within the same playlist
still moves that row.

Since 0.8.0, select several songs with `Ctrl`-click (`Cmd`-click
on macOS) or `Shift`-click, then drag any selected row. The whole selection
travels together in its displayed order, even if you selected the rows in
a different order. The preview names the first song and counts the rest.
Drop it on a sidebar playlist to append, between rows of another editable
playlist to insert, or on Liked Songs to save every selected song.
Selected rows have a translucent neutral highlight. Keyboard focus uses
the row highlight without an extra outline.

Dragging an unselected row copies just that song. Several selected songs
dropped between the rows of their own open playlist move there together, in
the playlist's order, and the selection clears. Dropped on that playlist in
the sidebar, they ask before being added again.

Drag an album cover from Home, Search, an artist's discography or upcoming
release card, or Your Library. On an album page, drag its cover or title. Drag
an album name from a song row to do the same. Drop it on a sidebar playlist to
append, or on Liked Songs to save every song. Songs are added in album order,
so in Liked Songs the album's last song ends up on top, as when you save several
selected songs. Unavailable tracks are included.

## Copying and pasting songs

Since 0.10.0, press `Ctrl+A` (`Cmd+A` on macOS) in a playlist,
album or Liked Songs to select every song the list shows. A
filter narrows the selection to the matching songs. In a long playlist that
is still loading, it selects the songs loaded so far.

`Ctrl+C` (`Cmd+C`) copies the selected songs' `open.spotify.com` links, one
per line, ready to paste into another playlist, a message, or Spotify's own
apps. `Ctrl+V` (`Cmd+V`) in a playlist you can edit adds every song link on
the clipboard to its end. Links copied from Spotifast add their rows at
once; links from elsewhere appear as soon as Spotify names the songs. Songs
already in the playlist ask before being added twice, and links that are
not songs, such as albums, are skipped.

`Ctrl+X` (`Cmd+X`) in a playlist you can edit copies the selected songs'
links the same way and removes the songs from the playlist, so `Ctrl+V` in
another playlist moves them there.

These keys edit the text instead while a search, filter or other text field
has focus.

To copy a song's title or artists instead of its link, right-click it and open
**Copy details**. It offers the song title, the artists, or both as
"Artist - Title".

Clear any playlist filter or sort before placing songs between rows, so the
visible positions match Spotify's order. A duplicate confirmation keeps the
chosen position when you select **Add anyway**. Dragging near the top or bottom
of the playlist scrolls to positions beyond the visible rows.

The Library sidebar also scrolls near its edges when you drag a song toward a
playlist or reorder its entries. Only the list under the pointer scrolls.

## Starting a playlist and resuming

Since 0.8.0, with Shuffle off and the playlist in its original
order, its **Play** button explicitly starts at the first available song.
The selected song appears in the player immediately, including while local
playback reconnects. The full playlist remains the playback source, even
when only its first page is loaded.

Click a column heading to sort by it, again to reverse it, and once more to
return to the list's own order. **Title** goes on to sort by artist (the
heading reads **Artist**) before returning: artist A–Z, then Z–A, with each
artist's songs grouped by album and then title.

Double-click a song to start at that row. Sorting the table plays its chosen
order when Shuffle is off. Shuffle chooses a random starting song unless you
choose a specific row. To resume the current song at its paused position,
use **Play** in the bottom player bar or press `Space`.

To hear a song immediately after the current one, right-click it and choose
**Play next**. A selection of songs is inserted in displayed order, ahead of
the songs already queued. This works while playing or paused on this computer;
the option is disabled when controlling another device. **Add to queue** puts
songs after those already queued. See [The Queue's Rules](/queue/).

The **Shuffle** button beside **Play** selects the playback order without
starting the playlist. Select Shuffle first, then press **Play**.

When you start a song from a sorted playlist or Liked Songs, it appears in
the player bar straight away while playback connects. Sorting changes the
order you hear without rearranging the playlist saved on Spotify.

Local songs show readable titles, artists, and albums, including spaces and
accented characters. Names saved in older playlist caches are corrected
automatically when the cache is read.

A song that is no longer available, or not available in your country, stays
in its playlist with its whole row greyed out and does not play. A removed
song often keeps only its cover and album, without a title or length. On an
album page such a song is greyed out the same way, from the answer that brings
the [play counts](#play-counts), so it needs playback on this computer.
When Spotify leaves playability unknown, a song in an owned or followed
playlist is also dimmed if its title, artist credit or positive duration is
missing. You can still try to play it.

Sorted and filtered views omit unavailable songs and local files from playback.
The rows stay visible, and selecting a repeated song starts that occurrence. Filtering a playlist or Liked Songs plays only the matching songs,
including repeated entries. Play is disabled when the view has no playable
songs; it never falls back to the unfiltered playlist in that case. Clearing
the filter restores the original view. Existing Shuffle behavior is unchanged.

Right-clicking a song in an editable playlist offers **Remove from this
playlist** even when the list is sorted or filtered, since removal does not
depend on position. **Move up**, **Move down**, and drag-reorder stay on the
default order, where the rows on screen match the order saved on Spotify.
Right-clicking the playing song in the player bar offers the same removal
while it plays from a playlist you can edit.

## Viewing cover artwork

Click the cover at the top of a playlist, album, artist, or podcast page to
see it enlarged, at the largest size Spotify has. Click anywhere or press
`Esc` to return to the page.

## Links in playlist descriptions

Links in a playlist's description stand out from the rest of it and can be
clicked: a link to a Spotify playlist, artist or other page opens it here, and
a web link opens in your browser.

## Release dates

Hover over the year at the top of an album, single or EP page to see its full release
date, like "Oct 5, 2026". Spotify knows some releases only to the year, for 
those, hovering will just show the year.

## Refreshing a playlist

Since 0.8.0, choose **Refresh** in a playlist's **…** menu to reload
its details and songs, including changes made in another Spotify client. The
menu item reads **Refreshing…** and is disabled while loading. Current songs,
filtering and sorting stay visible. Spotifast finishes saving your edits before
loading changes from Spotify. If loading fails, your songs stay visible and
you can choose **Retry**.

An open playlist also picks up changes by itself after a few
minutes, such as Release Radar's new songs.

A podcast's **…** menu has the same **Refresh**. It asks Spotify for the
podcast again instead of reusing the episodes loaded earlier, so new
episodes appear without restarting Spotifast. The episodes already shown
stay until the new list arrives.

## Playing from the sidebar

Double-click a playlist, Liked Songs, album, artist, or podcast row in the
Library sidebar to start playing it. A single click still opens the row's page.
Pointing at a row's cover art also shows a play button, but only when the
sidebar is not in compact mode.

## Playing a song from search

A song picked from the search results plays on its own, and, with Autoplay on,
Spotify continues with songs it suggests after it, as in the Spotify apps. The other results are
not queued after it.

## Opening a Spotify link

Paste a link to a song, album, artist, playlist or podcast into the search box
and press `Enter` to open it. A link to a song opens its album with the song
selected and in view. Spotifast does not start playing it.

## Search from a launcher

**In development, not included in 0.8.0:** a Spotify search link opens Search
and fills the box without starting playback. To try it in a development build,
set a launcher or keyboard shortcut to run:

```sh
spotifast 'https://open.spotify.com/search/here%20comes%20the%20sun'
```

This starts the app if needed or opens its existing window. When signed out,
the latest search link waits for sign-in. Use `https://open.spotify.com/search`
without a query to open an empty, focused search box.

On Linux, `playerctl --player=spotifast open` accepts the same search link
when the app is running. Links to songs, albums, and playlists still start
playback as before.

## Finding a setting

The Settings page has its own search field under the title. Type to narrow
the page to matching rows; sections without matches disappear. Clear the
field to see everything again.

## Keyboard and screen readers

Right-click a search, filter, settings or playlist-editing text field for
**Cut**, **Copy**, **Paste** and **Select all**. Cut and Copy require a text
selection. The usual keyboard shortcuts, including Undo, still work.
Since 0.8.0, Ctrl, Cmd and Alt arrow keys move the caret while
a text field has focus. Playback and navigation shortcuts on those keys
remain available from song rows and other controls.

The main window provides screen-reader names for playback controls, library
and song rows, menus, sliders, and settings switches. `Tab` and `Shift+Tab`
move keyboard focus, shown by an outline. `Enter` activates the
focused control; on a song row, it plays that song. The row's **More** button
opens its menu from the keyboard too.

In a playlist, album or Liked Songs, focus a song row and use the up and down
arrows to move between whole rows in the displayed order. Rows scroll into
view as you move; Enter plays the focused song. Tab still reaches artist
links and each row's Like and More controls.
Arrow navigation selects only the destination song. Hold `Shift` with up or
down to extend or shrink the selection from its anchor. Press `Delete` to
remove selected songs from a playlist you can edit, just like **Remove from
this playlist**. On macOS, both `Delete` and `Fn+Delete` work. Text fields,
dialogs and open menus keep Delete from acting on the list.

Press and hold the player bar's volume slider to update local volume without
moving the pointer. Spotifast's own Soloist and a Sonos follow a drag as you
go. A long drag on a Sonos pauses live updates to stay within Spotify's
limits. Releasing the slider sends the final level. Other remote devices
receive the volume on release. Spotifast keeps your chosen
level while Spotify updates, including during rate limits. Fresh updates
can confirm the level or show a change made on another device. Some speakers,
Sonos among them, report the old level for a few seconds after a change, so
for six seconds the slider keeps your level over such a report. If the volume
request fails, an error appears and the slider returns to the reported level.
The seek slider previews on press and seeks on release.

The default local output smooths volume and mute changes over 30 ms. Explicit
track changes and play/pause/stop use nominal 50 ms fades. Stopping can shorten
the fade to the queued audio. Natural track transitions remain gapless.

Left and right arrows adjust a focused volume slider by five percentage
points, or the seek slider by one percent of the song. Screen readers can
also read and set these sliders' values. `Ctrl+F` (`Cmd+F` on macOS) focuses
search and selects the current query, so typing replaces it. Since 0.9.0,
`Space` plays or pauses the current song even when a song row or control has
focus. Text fields keep Space for typing. Unmodified letter shortcuts still
yield to the focused control.

This is the first part of screen-reader support. Windows testing with NVDA
remains tracked in [#262](https://github.com/crmne/spotifast/issues/262).
Winamp skins do not yet have equivalent accessibility coverage.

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
| `Q` | Queue panel, or the queue column in full screen |
| `F` | Enter or leave full screen lyrics |
| `V` | Full screen lyrics: MilkDrop or the cover's art behind the words |
| `N` / `P` | Full screen lyrics: next or previous MilkDrop preset |
| `Ctrl+F` or `/` | Search |
| `Ctrl+B` | Show or hide the sidebar |
| `Ctrl+K` | Go to a page, one of your playlists, or a recent search |
| `Alt+←` / `Alt+→` | Back or forward |
| `Page Up` / `Page Down` | Scroll the main page one page |
| `Home` / `End` | Top or bottom of the main page |
| `Ctrl+H` / `Ctrl+L` | Home / Liked Songs |
| `Ctrl+Shift+A` / `Ctrl+Shift+B` | Playing artist / album |
| `Ctrl+A` | Select every song in a playlist, album or Liked Songs |
| `Ctrl+C` / `Ctrl+V` | Copy the selected songs' links / add copied song links to your playlist |
| `Ctrl+X` | Copy the selected songs' links and remove the songs from your playlist |
| `Shift+Q` | Add the selected songs to the queue, or show the queue if none are selected |
| `Shift+N` | Play the selected songs next, on this computer |
| `Ctrl+M` | Mini player |
| `Ctrl+Shift+K` | MilkDrop |
| `Ctrl+,` | Settings |
| `Ctrl+/` or `?` | All shortcuts |
| `Ctrl+Q` | Quit |

On macOS, `Cmd` replaces `Ctrl`. A focused text field keeps its usual keys
for its own text.

In the built-in player, **Previous** restarts the current song when there
is no earlier song in the play order. This works with Shuffle on too. On
a restored, paused playlist, **Previous** at the first song returns it to
0:00 and leaves it paused.

Repeat cycles through off, the whole list, and one song. As in Spotify's own
apps, choosing another song while one song repeats (Next, Previous, or playing
a song) turns Repeat One back into repeating the whole list. Previous that
restarts the song keeps it repeating.

## Controlling it from the command line

The `spotifast` command controls the copy already running, on every
platform. Each verb prints nothing on success:

```
spotifast play-pause          spotifast volume 40
spotifast play                spotifast volume-up [percent]
spotifast pause               spotifast volume-down [percent]
spotifast next                spotifast mute
spotifast previous            spotifast shuffle [on|off]
spotifast seek 15             spotifast repeat [off|context|track]
spotifast seek -- -15         spotifast like
spotifast seek-to 90          spotifast play-uri spotify:playlist:37i9…
spotifast show                spotifast transfer <device-id>
spotifast now-playing [--raw] spotifast devices [--raw]
spotifast play-search <words> spotifast play-search --kind artist <name>
```

`shuffle` and `repeat` toggle when used without an argument. Pass a state to
set it directly. `like` adds or removes the playing track from your library.

`play-search` searches Spotify and plays the best match: a song, or with
`--kind album`, `artist`, or `playlist`, one of those from the start. It shows
a message instead when nothing matches.

`now-playing` prints one readable line. `--raw` prints tab-separated fields:
state, title, artists, album, position_ms, duration_ms, volume, shuffle,
repeat, art_url, saved, and device. `saved` is `yes`, `no`, or `unknown` while
loading. New fields are appended to keep older scripts working.

`devices` lists Spotify Connect devices with the ID first and the active one
marked with `*`. `--raw` prints JSON. The command refreshes the device list,
so the first call after startup may be empty. Run it again if needed.

A verb exits non-zero when Spotifast is not running.

`spotifast <link>` opens a Spotify link, a `spotify:` URI or an
`open.spotify.com` address, in the running app, or starts the app on it.
This is what the desktop runs when a link is clicked. On Linux, Spotifast is
also an MPRIS player, so `playerctl --player=spotifast play-pause` and media
keys work too.

Launchers such as Raycast or Alfred, and the Stream Deck plugin, can use
these commands. They reach Spotifast through a private channel only your user
can open (on Windows, a loopback port that answers only requests carrying a
random token). Use the command rather than the channel itself.

## Updates

The Windows installer, Mac app, AppImage, and portable Windows and Linux
downloads update themselves. When Spotifast finds a new release, it
downloads it in the background (not on a metered connection or without
internet) and the green button at the top reads **Update ready**. Click it
and choose **Restart to update** to install it now; otherwise it installs
the next time Spotifast starts, before its window opens, and the new
version opens in its place. Nothing restarts while you listen.

Turn **Update automatically** off under **Settings > Updates** to decide each time: the green
update button then downloads a release when you click it. A new major
version always asks first. So does going back: if you install an older
version than one you ran before, Spotifast still shows the newer releases
but installs none of them on its own until one newer than the version you
left comes out. Closing the update window keeps a download running. You can
also check for a new release from Settings, or on macOS from the
application menu.
**Release notes** in **Settings > About** opens the GitHub release page of
the version you are running, to read what changed.

Spotifast checks each download before installing it. An interrupted or damaged
download leaves the running app alone, and a failed startup restores the
previous installation. Updates keep your settings and sign-ins. On macOS,
move Spotifast to Applications before updating it.

Package-managed installations update through their package manager,
including Homebrew, Flatpak, apt, dnf, zypper, pacman, Nix, and Cargo. They still
show the green update button when a new release is out, once Spotifast has
checked the release's signature. Its window says how this copy was
installed and shows the command that updates it, with a **Copy** button;
Spotifast never runs it for you:

| Installed from | Command shown |
| --- | --- |
| AUR | `yay -Syu` (or `paru -Syu`) with the package you installed, such as `spotifast-bin` |
| Homebrew | `brew upgrade --cask spotifast` |
| Spotifast's package repository | `sudo apt update && sudo apt install --only-upgrade spotifast`, `sudo dnf upgrade --refresh spotifast` or `sudo zypper refresh && sudo zypper update spotifast` |
| A downloaded DEB or RPM package, or the retired Fedora COPR | `curl -fsSL https://spotifast.rocks/install \| sh`, which adds the package repository and updates Spotifast from it |
| The release's Flatpak | `flatpak install --user` with the new bundle, after **Download from GitHub** |
| Nix profile | `nix profile upgrade` with its element |
| Cargo | `cargo install` with the crate, or with its repository address |

On NixOS or with Home Manager, update it the way you installed it. Other
installations use the [Download page](/download/). Portable archives
identify themselves with `spotifast-portable.txt`. On Windows, a portable
copy keeps its settings, state and caches in the `spotifast-data` folder
next to it, which updates leave as it is (see
[portable copies](/settings-and-files/#portable-copies)). The AppImage
updates itself when you own it and can write to its folder, such as
`~/Applications`; one in a system folder or someone else's says so and
links to the release instead. AppImage updaters such as AppImageUpdate and
Gear Lever work as well, from the update information inside it.

## Library order

Select **By You** under Playlists to show only playlists owned by your signed-in
account, alongside Liked Songs. Followed playlists and collaborative playlists
owned by someone else are hidden, including pinned ones. The selected sort still
applies. In text search and sorts that do not support folders, the playlists are shown 
in a flat list. In sorts that do support folders, folders stay in place with only your
playlists inside: folders left empty are hidden, counts show your playlists,
and collapsed folders stay collapsed. Turn By You off to restore the full list.
The choice is remembered on this computer and only affects the Playlists shelf.
It uses the ownership information already loaded with your library and makes no
additional Spotify requests.

Since 0.8.0, the menu below the Library filters selects an order
for each section. **Name** and **Recently played** are available throughout.
Albums and podcasts also offer **Recently added**, using their actual save
dates. Spotify does not supply equivalent dates for followed playlists or
artists, so those sections do not offer that choice. Entries with missing save
dates come last.

**Name** keeps your Spotify playlist folders, as Spotify does: playlists sort
by name inside each folder, and folders sort by name among the playlists
beside them. A search still lists matching playlists flat.

**Spotify custom order** follows your playlist order and folders from Spotify.
Set up playback on this computer to load that order. Your playlists stay
visible while it loads, and Spotifast remembers the last order for your account.
When you rearrange your library in another Spotify app, Spotifast picks up the
new order when you switch back to it.
Items you pin in Spotifast remain at the top, including items from a closed
folder. Sorting or dragging Library items changes their order only in
Spotifast; it does not rearrange your Spotify library.

Drag playlists to choose **Local custom order**. New playlists appear below the
pinned group. Selecting **Name**, **Recently played** or **Spotify custom order**
keeps the saved arrangement, so selecting **Local custom order** restores it.
The playlist context menu's **Sort by recently played** also preserves it.

Upgrading keeps the previous default: a saved local playlist arrangement wins;
otherwise available Spotify folders keep their order, and a flat playlist list
uses recent plays. Other sections keep their supplied Library order until you
select a sort. Choosing a sort loads the rest of that Library section in the
background. If loading fails, choose the order again to retry.

Liked Songs starts pinned at the top. Drag it between pins to choose its
position, or below the pin block to unpin it and put it in **Local custom
order**. Other pins can sit above it. Its right-click menu also offers **Unpin**
and **Pin to top**; pinning adds it after your existing pins. The arrangement
survives restarting Spotifast and switching sort choices.

When unpinned, Liked Songs follows **Name** or **Recently played** like the other
rows. In **Spotify custom order**, it appears after the playlists because it
has no place in Spotify's playlist tree. Returning to **Local custom order**
restores its saved position. Dragging a song onto Liked Songs still saves that
song, wherever the row sits.

**Player bar visualizer** in **Settings > Appearance** shows the song moving
behind the player bar's controls: **Spectrum** draws glowing bars from bass
to treble with peaks that hang and fall, and **Waveform** draws the sound's
wave as a glowing line. With **Colour from album art** on, both sweep from
bass to treble across up to four colours read from the cover, its hues first
and its greys after, so a black and white cover moves in grey; with it off,
they take the accent colour. It follows the equalizer, not the volume, and moves only while the
song plays on this computer. It is off by default. Clicking the player
bar's empty space switches it, as Winamp's visualizer did: off, then
Spectrum, then Waveform, then off again. **Frame rate** in **Settings >
Appearance** sets how often it and the mini player's analyser draw: 30, 60
(the default), the rate of the screen showing the window, or Uncapped,
which follows the display. They draw at half that rate while Spotifast's
window is out of focus, at most 30 frames a second while the system saves
energy, and not at all while nobody can see the window: minimised, in the
tray, with the display off or the screen locked. Toasts fade at the same
rate, and ask for no frames between their fades. MilkDrop has its own frame
rate. Disable **Click player bar to change
visualizer** in **Settings > Appearance** to prevent accidental changes.

Spotifast follows the system when it asks for less motion: **Animation
effects** turned off in Windows, **Reduce motion** on macOS, or GNOME's
**Animations** turned off. Its animations then show where they end at once:
the player bar's colour changes without fading, lyrics jump to the sung line,
and a new theme replaces the old one without the reveal. Spinners still turn.

In **Settings > Appearance**, **Compact track list** puts each song on one
line. In narrow lists, the added date follows the artist credits with a spaced
bullet; each artist name remains a separate link.

## Starting with your computer

**Settings > Playback on this computer > Start with your computer** opens
Spotifast when you log in. **With the window** opens it as you would;
**In the tray** starts it without a window, ready for media keys and the tray
icon; on macOS it reads **In the menu bar**. **Off** leaves your login alone.

The setting is your system's own list of what starts at login, read back each
time Settings opens, so turning Spotifast off there (System Settings on macOS,
Task Manager's Startup apps on Windows, your desktop's autostart settings on
Linux) shows here too.

- **In the tray** needs **Keep music playing when the window closes**: without
  it nothing could bring a hidden window back, so the window opens instead and
  the row says so. The window also opens when no panel shows the tray icon
  within 30 seconds of logging in.
- **macOS** asks you to allow it in **System Settings > General > Login
  Items** when it holds the item for approval; the row says so until then.
  It needs macOS 13 or later and the app from the disk image or Homebrew.
- **Flatpak** asks the desktop's background portal, which may ask you first.
  A change made later in the desktop's own settings is not seen by Spotifast.
- If Spotifast is already running when the login entry runs, nothing happens:
  it stays where it is.

## Windows taskbar controls

Since 0.8.0, hovering Spotifast's taskbar button offers **Previous**,
**Play/Pause**, and **Next** beneath its window preview. They control the same
playing device as the player bar, update immediately, and are disabled when
there is no song or the device refuses controls. The icons follow the system
appearance and display scaling.

Since 0.8.0, clicking or double-clicking the Windows tray icon shows
and raises Spotifast. Use **Show or hide Spotifast** in the tray menu to hide
it again.

Closing to the tray removes the window and its preview. Reopening the main
window or switching to the Winamp window creates its controls again. Media
keys and the system's now-playing controls continue working while the window
is closed.

For the Winamp mini player, turn off **Show in taskbar** under
**Settings > Mini player**, or **Show in taskbar** in its options menu.
The choice survives restarts. The mini player stays visible; the tray icon,
**Ctrl+M**, the skin logo, and launching Spotifast again remain ways to reach
the app. Returning to the main window always restores its taskbar button.
Changing the option while the mini player is open replaces that window while
playback continues. This setting is available on Windows and in Linux X11
sessions, where it hides the mini player from panels and task switchers that
follow the window manager's skip-taskbar state. Wayland has no standard way
for an app to leave the taskbar, so the option is not offered there; use your
desktop's window rules instead. It does not change the macOS Dock.

A window saved on a display that is no longer connected opens on the
primary display instead: on Windows and X11 it moves to the middle of the
primary monitor as it opens, and on macOS a position whose title bar would be
on no screen is not used. Positions on connected secondary displays still
restore. Reinstalling preserves settings; it is not needed to recover a
position left on an unplugged display.

## macOS menu bar and Dock menu

Click Spotifast's menu-bar icon to open its menu. From there you can show or
hide the window, control playback, or quit Spotifast. The menu opens from
either a primary or secondary click, as other macOS menu-bar items do.
It stays available with the main window open, with the Winamp mini player,
and after closing the window to the menu bar.

Spotifast also shows its Dock icon when run directly through Cargo, without
an installed app bundle.

Right-click or Control-click Spotifast's Dock icon for **Play** (or **Pause**
while music plays), **Next**, and **Previous**, above the standard Dock items.
They control the same playing device as the player bar and keep working while
the window is closed to the menu bar.

### Menu bar only

Turn off **Show in Dock** under **Settings > Playback on this computer** to
run Spotifast from the menu bar alone. The Dock icon goes at once, without a
restart, and the window stays open in front. Spotifast then also leaves the
Cmd+Tab switcher and shows no menu bar of its own while you use it, as other
menu-bar apps do. Its keyboard shortcuts, including Cmd+Q, Cmd+comma and
copy and paste, keep working in the window.

The menu-bar icon stays: it is how you show the window again after closing
it, and how you quit while the window is closed. Opening Spotifast again from
Finder or Launchpad also brings the window back. Turn the setting on to put
Spotifast back in the Dock. The choice survives restarts, and Spotifast
starts without the Dock icon; the Dock may show it for a moment as the app
launches. This option is only on macOS.

## Keeping the mini player above other windows

**Always on top** works on Windows, macOS and X11. On Wayland the app's
controls are unavailable, because your desktop manages which windows stay above
others.
Use your desktop's window rule or shortcut instead. In KDE Plasma, configure
**Keep Window Above Others** under **Settings > Keyboard > Shortcuts >
Window Management**. Your saved preference remains available when you use
Spotifast on Windows, macOS, or X11 again.

Since 0.8.0, the top bar reserves room for the device and update
badges beside Search. In narrow windows those badges show only their icons.
The bar stays above the page. Library, Queue and Lyrics keep their full height.
When the window narrows, Library, Queue and Lyrics give up width before the
top bar runs out of room, and return to the widths you chose once it widens.
With Queue or Lyrics open, the window reserves room for them beside the page,
but limits that minimum width to fit the current monitor. When a narrow display
leaves too little room, the top bar leaves out what does not fit, starting with
Settings, MilkDrop and Listening activity. Settings stays in the account menu,
MilkDrop keeps its shortcut, and closing a panel brings the buttons back.
Moving between displays also updates the minimum for that display's scaling.
On Windows, reopening the window uses the destination display's scaling
so a higher scale on the primary display does not enlarge the saved size.
Hover to read the device name or available version; click to open the device
picker or update window.

## MacBook notch widget

On macOS machines equipped with a display notch, Spotifast displays an
interactive Now Playing floating island under the notch when the main
window is minimized, in the background, or closed to the tray.

Hovering over the notch expands the widget with album artwork, title,
artist, elapsed and remaining time, a seek bar matching the player bar,
and playback controls (shuffle, previous, play/pause disc, next, repeat,
save to library, and Spotify Connect device). Scrubbing the seek bar seeks
within the playing track.

When music is paused, hovering still reveals the controls so you can
resume playback directly from the notch.

To turn on the notch overlay, check **MacBook notch widget** in
Settings under **Playback on this computer**.

## Where the music is playing from

Above the current song, the queue panel says what it is playing from: the
playlist, album, artist or other page. Click the name to open that page. A
radio has no page, so its name is plain text.

## Recent

The queue panel's second tab combines Spotify's history with tracks played
through Spotifast, which Spotify does not record.

Since 0.8.0, choosing any Recent row starts that song on its own,
and the player bar shows the selection immediately while playback starts.

A song is added after about 30 seconds, or halfway through a shorter song.
Paused time and seeking do not count.

Since 0.8.0, each repeat remains a separate play, including songs
shorter than a minute. A newly loaded local repeat earns its own listening
time; pausing or seeking the current play does not create another entry.
The same play reported both locally and by Spotify appears once.

The local list is stored in `history.json` and is never uploaded. Settings →
Storage shows its location and has a **Clear history** button.

On Windows, the main window's minimize, maximize, and close buttons share the
top bar with Spotifast's controls. Drag an empty part of that bar to move or
snap the window, and drag a window edge or corner to resize it.

## When Spotify won't play a song here {#audio-key}

If a song shows up as playing but nothing plays, and a banner says Spotify
won't let this computer play this song right now, see
[Spotify refused the audio key](/troubleshooting/#audio-key).

## Choosing the audio output

**Audio output**, at the bottom of the device picker, chooses where music
played on this computer goes: the system's default output, or a sound card,
headset, HDMI output, or virtual device such as VoiceMeeter. Click it to list
this computer's outputs, then pick one; local playback restarts on it at the
same place in the song. **System default** follows the system again, and moves
with it when the default output changes. The choice is saved as `audio_device`
in `settings.json`, by the device's own id, so it survives renames and
reordering. While a saved output is unplugged, music plays through the system
default, and the output stays listed so you can see and change the choice.

On Linux, Spotifast plays through PipeWire when it is running, otherwise
through a PulseAudio server, and otherwise straight to ALSA. The picker lists
that sound system's outputs. Spotifast 0.13.3 and earlier saved an output by
its name: a name an output still has is kept, and saved by its id the next
time music plays there. One that no output has any more, such as ALSA's
**PipeWire Sound Server**, plays through the system default until you choose
again.

Volume mixers show the stream as **Spotifast**, with its icon, playing
**Spotify playback**, on PipeWire and PulseAudio. The mixer remembers its
volume for Spotifast alone.

## Listening activity

The people button in the top bar opens what the people you follow on Spotify
are listening to. It takes the place of the Queue or Lyrics panel on the
right, and they take its place in turn. While it is open it refreshes every
15 seconds.

A blue dot on the avatar and bars in place of the time mean the person is
listening right now. Pointing at an avatar shows a play button: click it to
play their song, or to pause it when that song is already playing here. The song's title opens its
album, the artist opens their page, and the line below opens the playlist,
album or artist it plays from.

The panel needs playback on this computer, since only that session can read
it. In a very narrow window the people button gives way so the playback
controls keep their room; widen the window to bring it back.

## Sleep while playing

While music plays on this computer, Spotifast keeps it from going to sleep
on its own, so a long playlist is not cut off by the idle timer. The display
still turns off and the screen still locks as usual, and you can still put
the computer to sleep yourself or close the lid. Pausing or stopping, or
playing on another device, lets the computer sleep again. On Linux this asks
the desktop (through the desktop portal, or else systemd-logind), so it
depends on the desktop honouring the request; GNOME and KDE do.

## Google Cast playback

Google Cast speakers and speaker groups appear in the device picker. Enable
local playback first, then select the speaker. Since 0.13.1, Spotifast first
checks that the speaker is a genuine Google Cast device, as Chrome does (0.13.0
did not), then starts Spotify on
it, and the speaker plays like any other Spotify Connect device. A device that
fails the check gets nothing, and Spotifast says it could not prove it is
genuine.

## Radio

Since 0.10.0, **Go to song radio** in a song's menu opens a page
of songs Spotify picks to go with it, without starting playback. Playlist,
album, and artist menus have **Go to playlist radio**, **Go to album radio**,
and **Go to artist radio**.

A song radio puts the song you chose first, then keeps Spotify's order.
For example, a 50-song mix includes that song in its 50. If Spotify
cannot play it, the full mix remains. A mix with just one other song
keeps both songs. Shuffle still decides what plays first.

Spotify mixes a radio afresh each time it is asked, so the page keeps the
songs it shows: **Play**, **Shuffle**, and a double-clicked row play those
songs, and the queue names the radio. Choose **Refresh** in the page's **…**
menu for a new mix. **Save as playlist** creates a private playlist named
after the radio with the songs on the page.

Radio comes from Spotify's playback service, so it needs playback on this
computer to be set up; the page can then play on any device.

## Play counts

Album pages have a **Plays** column, and an artist's popular songs show
how often each was played, as Spotify counts them. The counts come from
Spotify's playback service, so they need playback on this computer to be
set up. Without it, or when Spotify does not answer, the lists leave the
counts out. The column needs a window wide enough for it. Click the
**Plays** heading to sort the album's songs from most to least played, again
for least to most, and a third time to return to album order. Songs without a
count sort last.

The same answer gives an artist's monthly listeners, which the top of the
artist page then shows first.

When your Liked Songs include at least one song crediting an artist (as
primary or featured artist), their artist page shows a **Liked Songs** row
above Popular. Select it to open **Liked songs by {artist}**, a playable,
shuffleable, filterable list of those songs in liked order.

Opening an artist page never loads your whole Liked Songs. The row goes by the
liked songs Spotifast already has and gives a count only once all of them are
loaded. The list loads the rest as you scroll, sort or filter it, and Play and
Shuffle use the songs it shows so far.

## Albums on several discs

An album released on more than one disc, such as a double album or a deluxe
edition with bonus discs, shows a **Disc 1**, **Disc 2** heading above each
disc's songs, and numbers the songs within their own disc, as Spotify's
track numbers do. On a long album, a disc's heading appears once the songs
around it have loaded, without moving the songs on screen. Sorting the album
by a column hides the headings and numbers the songs in the sorted order.

## Discography

An artist's discography can be narrowed to Albums, Singles & EPs, Compilations
or Appears On.

## Upcoming albums

Artist pages show a **Release countdown** section between Popular and Discography
when Spotify supplies a countdown page. Select its album row to open the artwork,
countdown, track preview and Pre-save button. The preview shows play counts when
Spotify supplies them and the window has room for the extra column.
Discovery needs both a ready same-account Spotify access (local playback)
connection and a verified Web API sign-in, including when Soloist handles
playback. Until both are ready, a fresh artist visit may show no countdown card.
Visiting the artist never pre-saves an album. Refresh the artist
page to check for a newly announced release; cards disappear after release time.

Open a `spotify:prerelease:` URI or an `open.spotify.com/prerelease/` link
with Spotifast to see the artwork, release countdown and track-list preview.
This requires local playback authorization. Pre-save adds the resolved album
to your Spotify library and confirms its saved state. Unavailable preview
tracks cannot start playback.

The browser's **Open in app** action uses the registered `spotify:` handler.
Pasting an HTTPS address into the browser opens Spotify's website; Spotifast
does not take over HTTP or HTTPS associations.

## Playlist contributors

On a playlist made together, the **Added by** column names the person who put
each song there. Their Spotify picture sits beside the name, or the round user
placeholder when there is none, so you can scan who added what without reading
every name.

## An artist's discography

**Show all**, beside the filters under an artist's **Discography**, opens a
page with every release of that kind, each with its songs. It opens on the
filter the artist page showed; the menu at the top switches between
**All**, **Albums**, **Singles & EPs**, **Compilations**, and **Appears On**.
Releases are listed newest first, and the clock button turns the order round
to oldest first.
Every version of a release is listed, including clean and explicit editions
of the same album.

Double-click a song, or click its number, to play the page from that song to
the last song of the last release shown. **Next up** follows the page: the
rest of that release, then each release below it, songs in album order. A
release's play button does the same from its first song; while one of its
songs is the current song, playing or paused, the button pauses or resumes it
instead. Unavailable songs and local files are left out, and one play holds
at most 500 songs. If the songs
below the one you chose are still loading, the song shows as starting and
the play waits for them; **Pause** cancels it. Until a release's own songs
arrive there is no song to show yet, so the player bar keeps the song from
before, and **Play** or **Pause** there cancels the release and acts on that
song. **Play** in a release's **…** menu plays only that release.

Songs on this page have their usual menu, liked hearts, and drag and drop.
Tab moves between songs; the arrow-key and selection shortcuts of playlist
tables are not offered here. The page has no **Plays** column: a release's
play counts show on its own album page (see [Play counts](#play-counts)).
Spotify gives other apps no downloads, so the page has none (see
[What Spotify allows](/what-spotify-allows/)).

## Playlist covers

**In development, not included in 0.8.0:** open a playlist you own and choose
**Edit details → Change cover**. Select a
JPEG or PNG, check the preview, then choose **Upload cover**. Cancelling the
picker leaves your previous selection intact. An upload error keeps the
preview so you can try again. Uploading the cover is separate from **Save**,
which saves the playlist name, description, and visibility. Spotify doesn't
let apps remove a description, so clearing the field keeps the current one.
You can replace it with other text instead.

If Spotify refuses permission, sign in again and approve image uploads. If you
use your own Client ID, authorize it again in Settings as well.

## Lyrics

Choose the microphone button in the player bar, or press **L**, to open lyrics.
A local file from a playlist shows the words in a `.lrc` file of the same name
beside it, or in its own tags, and the cover in its tags; otherwise lyrics come
from LRCLIB by its artist, title, album and length.
A synced entry that times each word, as enhanced LRC files and many LRCLIB
transcriptions do, fills the line as it is sung: the words already sung take
the accent colour, the rest wait in the quiet one.
When the system asks for less motion, each word lights up whole instead.
Synced lyrics follow the playing line automatically. Scroll to pause following,
choose **Follow** to resume it, or choose a line to jump to that part of the song.
Scrolling to the end of synced lyrics removes the empty room once the lines
below the sung line fill the view. Near the end, just enough room remains for
the sung line to reach its follow position about a fifth of the way down.
Untimed lyrics stop with only a small margin below the last line.

The expand button in the lyrics panel or at the right of the player bar, or
**F** when no text field has focus, opens lyrics in full screen. A narrow
window has no room for the player bar's button. Press **F** or **Esc**, or
choose the shrink button, to return to your previous window size. Full-screen lyrics
scroll smoothly and highlight the playing line automatically. Scrolling by
hand pauses following; choose **Follow** to resume. Since 0.11.0, a wide
window shows the song's cover beside the lyrics, the two centred together,
and a song without words, such as an instrumental, shows just its cover in
the middle of the screen. The song's title under the cover opens its album,
and an artist's name opens that artist's page, the same as on the player bar;
the full screen gives way to the page you chose.

Press **V** in full screen lyrics, or click anywhere that isn't a line of
lyrics or a control, to put MilkDrop behind the words instead of the cover's
art, and do the same again to bring the art back; Spotifast remembers which you
chose. **N** and **P** change the preset there. The picture is dimmed as far as
it takes to keep the words clear, and holds still while the music is paused.
It uses the presets you have: with none, the art stays. It follows the sound
after the equalizer and before the volume, like every visualizer.

Click the album art in full screen lyrics to leave MilkDrop alone on the
screen, edge to edge and at full brightness, even if it was off. Move the mouse
to see the player's controls for a few seconds; the cursor hides with them.
Any other click brings everything back as it was, and **Esc** leaves full
screen. **V**, **N** and **P** still work. A song with no art, or a computer
with no MilkDrop to show, stays as it is.

Since 0.10.0, quitting while lyrics are full screen no longer leaves
the next launch stuck in full screen: the window returns to its previous size.

| Dark theme | Light theme |
| --- | --- |
| ![Full-screen lyrics with the dark player bar](/assets/images/lyrics-fullscreen-dark.png) | ![Full-screen lyrics with the light player bar](/assets/images/lyrics-fullscreen-light.png) |
