# Changelog

What changed for people who use Woofer. The release workflow publishes a version's section as its GitHub release notes, and the app shows the same text before it updates. Keep every item on one line, because GitHub shows a line break where the file has one.

## 0.5.0

A new interface, songs that play on this computer without being asked twice, and updates that install themselves.

### New

- Woofer updates itself on Windows and as a Linux AppImage. When a version is out, a dot appears on your account button; open the menu to read what changed and update. Homebrew and other copies get the right instructions instead.
- A redesigned interface. Every page takes its colour from the artwork on it, the player floats at the foot of the window, and the library is a page of its own that also opens beside the others with Ctrl+B or Cmd+B.
- A full-window player. Press F or click the cover for large artwork, lyrics, and a meter that moves with the music and sets the volume.
- Press play and the music plays on this computer. A new Premium sign-in also sets up playback, and a song you pick waits for it instead of asking for a device. A speaker or phone that is already playing still comes first.
- Artist pages show the artist's banner, popular songs, monthly listeners and related artists again once playback on this computer is on.
- Plugins can have settings, and you can see what a plugin may reach before you install it. The plugin page also opens before you sign in.
- Search opens on your artists, and your top songs have a page.
- New shortcuts: B likes the playing song, and Ctrl+W or Cmd+W closes the window. The shortcut list on a Mac now names Mac keys.
- Compact rows for the library and song lists, in Settings.
- Right-click a cover, tile or top song for the same menu its "…" opens. The full player has that menu too, with the devices and the queue.
- Undo, for eight seconds, after you unlike a song, unfollow a playlist or remove a song from one.
- Filter and sort the library, clear recent searches, and pause from the cover that is playing.

### Better sound

- A short loss of connection no longer stops the song. It plays on from what is loaded while Woofer reconnects.
- What you do on your phone or another device shows up here right away.
- If the device you picked has left Spotify, the song plays on this computer.
- Less work for the processor: the audio device rests while paused, and Woofer sleeps while it is only in the tray.
- The music follows you when you plug in headphones or change the default output on Windows and macOS.
- Equalizer boosts no longer distort loud songs.
- Smoother playback on outputs that don't run at 44.1 kHz, which includes most Windows computers. Windows also gains a setting for the size of the audio buffer.
- A missing or stuck audio output pauses the song and says so.

### Fixed

- A window closed while maximised opens maximised again, with an ordinary size to go back to.
- A volume chosen while nothing plays is used when playback starts.
- Covers no longer blink and reload after a few minutes.
- Shuffle works for songs started on another device, and Previous on the first song starts it again instead of stopping.
- Woofer says so when Spotify keeps a playlist public that you asked to be private.
- Sign-in works again after Spotify rejected the address it returns to.
- Lyrics are found for more songs and survive a moment without a connection.
- Repeat and volume are kept when playback restarts or moves between devices.
- A page that failed to load waits for you to retry instead of asking Spotify over and over.
- Signing out while Woofer was still connecting no longer leaves music playing.
- Ctrl+Shift+Q no longer quits the app, and a damaged Winamp skin no longer crashes it.

### Good to know

- The library starts closed after this update, and colour from artwork starts on. Both are one click or one setting away.
- Version 0.4.0 can't update itself, so install this one by hand. The next will come through the app.
- The downloads aren't signed yet. Windows may show "Windows protected your PC" when you run one you downloaded in a browser (More info, then Run anyway), and macOS asks you to allow Woofer once in Privacy & Security.
