---
title: Boring Notch on macOS
description: Show Woofer playback in Boring Notch through macOS Now Playing.
---

# Boring Notch on macOS

Woofer already publishes its playback to macOS Now Playing. Boring Notch can
read that same system source, so no Woofer plugin or extra background service
is needed.

## Set it up

1. Install and open [Boring Notch](https://github.com/TheBoredTeam/boring.notch).
2. In Boring Notch's settings, choose **Music Source → Now Playing**. Its
   **Spotify** source controls the official Spotify app rather than Woofer.
3. Open Woofer and play a song. Check that macOS Control Center's Now Playing
   panel shows Woofer, then open the notch's music controls.

Woofer supplies the song title, artist, album, cover, duration, playback state,
and position. It handles play, pause, previous, next, and seek commands from
macOS. These are the existing system controls that Boring Notch uses.

## What to expect

Boring Notch follows the current system media session. If another player takes
over, start playback in Woofer again. Artwork can appear shortly after the
track information while Woofer downloads its cached cover.

Use Woofer for shuffle, repeat, liking a song, and its playback volume. These
controls are outside Woofer's current macOS media bridge; Boring Notch's Now
Playing source limits some controls to Apple Music or official Spotify.

If **Now Playing** is unavailable in Boring Notch, check its current release
and macOS compatibility. Its controller depends on Apple's private
MediaRemote framework and a bundled adapter, so compatibility can change with
macOS updates.

This integration has been checked against the source code, but has not been
tested end to end on macOS for this change. First verify Woofer in Control
Center; if that works and the notch stays empty, check Boring Notch's music
source and restart Boring Notch.

## How it connects

Woofer uses `MPNowPlayingInfoCenter` and `MPRemoteCommandCenter` through its
existing native media bridge. Boring Notch's
[Now Playing controller](https://github.com/TheBoredTeam/boring.notch/blob/main/boringNotch/MediaControllers/NowPlayingController.swift)
reads the system session and sends media commands to it. Its
[music settings](https://github.com/TheBoredTeam/boring.notch/blob/main/boringNotch/components/Settings/SettingsView.swift)
provide the source selector.
