# Spotifast for Android TV and Fire TV

The Spotifast core with an interface made for a television and its remote.
Needs Spotify Premium, Android 7.1 or newer (Fire OS 6 or newer). Fire TV
models that run Vega OS instead of Fire OS cannot run Android apps.

## Install

Build the APK (below), turn on **Developer options → ADB debugging** on the TV,
then:

```sh
adb connect <address of the TV>
adb -s <address of the TV>:5555 install -r app/build/outputs/apk/release/app-release.apk
```

## Sign in

1. **Spotify.** Scan the QR code on the first screen with your phone and
   approve the TV. Or, in Spotify on a phone on the same network, play
   something, tap the devices icon and choose the name the screen shows.
   Playback, playlists, Liked Songs, saved albums, followed artists, radio and
   lyrics work from here on.
2. **Client ID, optional.** Search, Made for you, top mixes, listening history
   and podcasts pages come from Spotify's Web API, which needs
   [your own Client ID](../docs/_guide/getting-started.md). In **Settings →
   Account → Client ID**, scan the code and follow the page on your phone.
   Spotify returns the sign-in to `127.0.0.1`, which a phone cannot open, so
   the page asks you to paste that address. From a computer with adb,
   `adb forward tcp:8989 tcp:8989` and opening the page on `127.0.0.1:8989`
   makes that step unnecessary.

## The remote

| Key | Does |
|---|---|
| Arrows, OK | Move and choose |
| Hold OK, or Menu | Everything else for a song, album, artist or playlist |
| Back | One step back, to the same card |
| Play/Pause | Anywhere in the app |
| Rewind, Fast-forward | 10 seconds back or on, or the previous and next song (Settings → Playback) |
| Left, Right on the progress bar | Seek; hold to go faster |

## Customization

All of it is in Settings, and looks show while you move through the list.
Several are native takes on what popular Spicetify themes and extensions do;
none of their code is used.

- **Look:** twelve colour schemes, accent from the theme, the playing cover or
  a fixed colour, cover art, blur, colour or plain backgrounds, bar along the
  top or down the side, cover shape and size, text size, screen margin, clock.
- **Home:** the large title, shortcuts and every row can be hidden.
- **Now playing:** classic, big cover, turning record or clock layout, its own
  background, three visualizers, lyrics size and timing, a resting screen that
  dims and drifts against burn-in.
- **Playback:** quality, loudness, gapless, autoplay, true shuffle, sleep timer
  with a fade, a looped section.
- **Sound:** ten-band equalizer with presets, mono.
- **Skip rules:** explicit songs, songs you keep skipping, and a trash bin for
  songs and artists.

## Build

Needs JDK 17 or newer, the Android SDK (platform 36, build-tools 36.0.0, NDK
28.2.13676358) in `ANDROID_HOME`, and the Rust targets
`armv7-linux-androideabi`, `aarch64-linux-android` and `x86_64-linux-android`.

```sh
./gradlew assembleRelease              # every CPU type
./gradlew assembleDebug -Pabis=x86_64  # one, while developing
./gradlew testDebugUnitTest && (cd core && ./prepare-librespot.sh && cargo test)
```

Without a key of your own (`spotifastStore` and the other properties read in
`app/build.gradle.kts`), the release build is signed with the debug key. That
is fine for your own TV, and updates only install over a build with the same key.

To look at the interface without an account, start a debug build with made-up
music, and with any settings:

```sh
adb shell am start -n rocks.spotifast.tv.debug/rocks.spotifast.tv.MainActivity \
    --ez demo true --es look "theme=nord,layout=vinyl,visualizer=bars"
```

## How it is put together

- `core/` is a Rust crate that compiles the desktop app's own Web API client,
  session reads, lyrics, equalizer, analyser and playback engine from `../src`
  by path. Beside them are the Android ends: an audio sink, sealed storage,
  pairing, the Client ID page and a JSON bridge over JNI.
- `core/librespot-android.patch` is one change to librespot, applied to the
  revision the desktop app pins: on Android it presents itself as on Linux.
  Otherwise it mixes the phone app's identity with a desktop sign-in, and
  Spotify refuses that.
- `core/librespot-audio-keys.patch` makes changing songs quicker. Spotify limits
  how fast an account may ask for the keys that unlock songs; this keeps the
  next song's request from using up the one for the song just chosen.
- `app/` is the interface in Kotlin and Jetpack Compose, with no other
  libraries.

## Network and storage

Besides what [How It Connects](../docs/_reference/how-it-connects.md) lists:

- While the sign-in screen is open, the TV asks `accounts.spotify.com` every few
  seconds whether its code was approved, announces itself over mDNS, and
  accepts a sign-in from Spotify apps on the local network.
- While the Client ID screen is open, port 8989 serves the setup page on the
  local network. It answers only to the code on the screen and closes after
  twenty wrong ones. The Client ID and Spotify's one-time code cross the local
  network unencrypted; neither is usable without the secret kept on the TV.
- Sign-ins are encrypted with a key in the Android Keystore and left out of
  backups. Settings, the trash bin and skip counts stay on the TV.
