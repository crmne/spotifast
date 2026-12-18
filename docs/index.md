---
layout: home
title: Spotifast
markdown_styles: false
description: A lightweight Spotify client for Linux, macOS and Windows, with a ten-band equalizer, Winamp skins and MilkDrop. Free, open source, no browser engine.
seo:
  title: "Spotifast: Lightweight Spotify Client for Linux, Mac, Windows"
  full_title: true
  share_title: "Spotifast: Spotify, native and fast."
  share_description: A lightweight Spotify client for Linux, macOS and Windows, with an equalizer, Winamp skins and MilkDrop.
  image:
    path: /assets/images/social-card.png
    alt: "Spotifast: Spotify, native and fast. A desktop app with an equalizer, Winamp skins and MilkDrop, with the Spotifast window below showing its Home page."
    width: 1200
    height: 630
permalink: /
hero:
  logo: {src: /assets/images/logo.svg, alt: "", width: 72, height: 72, size: 72}
  name: "Spotifast:"
  text: "Spotify, native and fast."
  tagline: Spotify's desktop app runs inside a copy of Chromium. Spotifast is a lightweight Spotify client for Linux, macOS and Windows, written in Rust, with a ten-band equalizer, Winamp skins and MilkDrop built in.
  download:
    macos: https://github.com/crmne/spotifast/releases/download/v0.18.0/spotifast-v0.18.0-macos-universal.dmg
    windows: https://github.com/crmne/spotifast/releases/download/v0.18.0/spotifast-v0.18.0-x86_64-pc-windows-msvc.msi
    windows_arm: https://github.com/crmne/spotifast/releases/download/v0.18.0/spotifast-v0.18.0-aarch64-pc-windows-msvc.msi
    linux_command: curl -fsSL https://spotifast.rocks/install | sh
  actions:
    - star: true
    - sponsor: true
  note: Built with [fastframe](https://fastframe.dev).
---

{::nomarkdown}
{% include spotifast/home.html %}
{:/nomarkdown}

<script type="application/ld+json">
{"@context":"https://schema.org","@type":"SoftwareApplication","name":"Spotifast","url":"https://spotifast.rocks/","downloadUrl":"https://spotifast.rocks/download/","softwareVersion":"{{ site.spotifast_version }}","operatingSystem":"Linux, macOS, Windows","applicationCategory":"MultimediaApplication","softwareRequirements":"Spotify Premium for playback","license":"https://github.com/crmne/spotifast/blob/main/LICENSE","isAccessibleForFree":true,"offers":{"@type":"Offer","price":"0","priceCurrency":"USD"},"image":"https://spotifast.rocks/screenshot.png","screenshot":["https://spotifast.rocks/assets/images/home/home-light.webp","https://spotifast.rocks/assets/images/home/home-dark.webp"],"author":{"@type":"Person","name":"Carmine Paolino","url":"https://paolino.me"}}
</script>
