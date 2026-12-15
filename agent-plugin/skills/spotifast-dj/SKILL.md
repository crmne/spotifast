---
name: spotifast-dj
description: Play or queue music in Spotifast. Use when the user asks to play a song, artist, album or playlist, add songs to the queue, or wants music "like X".
---

Spotifast must be running; the tools fail with "Connection refused" otherwise.

Tools: `play`, `queue`, `play_uri`, `now_playing`, `devices`.

- `play(query, kind?)` waits until the music starts and returns what plays, or
  an error. It fails when the match is what already plays.
- `queue(query)` adds one song and prints nothing when it works. Give artist
  and title.
- For "like X" or "in the style of X", never use X itself. Pick about five songs
  by different artists from your own knowledge: `play` the first, `queue` the rest.
- Prefer `queue` over `play` unless the user wants to hear it now: `play`
  interrupts what is playing.
- A tool error is the answer: report it, do not retry blindly.
