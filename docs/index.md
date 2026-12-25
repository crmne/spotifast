---
layout: page
title: Woofer — Spotify on your desktop
description: Play Spotify on Linux, macOS, and Windows with a native music player, synced lyrics, and optional WebAssembly plugins.
---

<script setup>
import { withBase } from 'vitepress'
</script>

<main class="record-store">
  <section class="release">
    <div>
      <h1>Spotify on<br>your desktop.</h1>
      <p>Woofer is a native player for Linux, macOS, and Windows. Browse your library, follow the lyrics, or send the next song to a speaker.</p>
      <div class="release-links">
        <a class="download" :href="withBase('/download')">Get Woofer <span aria-hidden="true">↓</span></a>
        <a href="https://github.com/kreatzzz/woofer">View source ↗</a>
      </div>
      <small>Free and open source. Playback requires Spotify Premium.</small>
    </div>
    <figure>
      <img :src="withBase('/assets/images/home.png')" alt="Recently played tracks, Jump back in and Top songs above the Woofer player." width="1240" height="800" fetchpriority="high">
      <figcaption>Home with a sample library in the development build.</figcaption>
    </figure>
  </section>
  <section class="listening">
    <div>
      <h2>Keep the queue close.</h2>
      <p>Drag tracks into place, save a song with a keystroke, and switch devices without leaving the album.</p>
      <a :href="withBase('/using-woofer')">Explore the player →</a>
    </div>
    <figure>
      <img :src="withBase('/screenshot.png')" width="1240" height="800" alt="Woofer with a playlist and its playback queue side by side.">
      <figcaption>Reorder the queue while you browse a playlist. Sample library, development build.</figcaption>
    </figure>
  </section>
  <section class="listening tools">
    <div>
      <h2>Sing along in another language.</h2>
      <p>Show a translation below each line or read the words in Latin letters. Add a provider when you need another source.</p>
      <a href="https://www.usewoofer.com/catalog">Browse plugins ↗</a>
    </div>
    <figure>
      <img :src="withBase('/assets/images/lyrics.png')" width="1240" height="800" loading="lazy" alt="Synced lyrics following the current song beside the playlist.">
      <figcaption>The highlighted line follows playback. Sample lyrics, development build.</figcaption>
    </figure>
  </section>
  <section class="listening">
    <div>
      <h2>Write a plugin.</h2>
      <p>Build the phrase book example in Rust and drop it into Woofer. You can check its permissions and change its settings before signing in.</p>
      <a :href="withBase('/plugins#build-a-provider')">Try the starter →</a>
    </div>
    <figure>
      <img :src="withBase('/assets/images/plugin-settings.png')" width="1240" height="800" loading="lazy" alt="The Phrase book plugin’s greeting setting and Translate’s allowed network domain.">
      <figcaption>Two installed plugins in the development build. Phrase book runs offline.</figcaption>
    </figure>
  </section>
</main>
