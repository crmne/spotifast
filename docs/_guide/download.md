---
title: Download
description: Download the app for macOS, Windows, or Linux, with install instructions for each.
nav_order: 1
seo:
  title: Download for Linux, macOS, and Windows
---

{% assign v = site.spotifast_version %}
{% assign base = "https://github.com/crmne/spotifast/releases/download/v" | append: v %}

The current version is **v{{ v }}**.

## Linux

Run this in a terminal:

```sh
curl -fsSL https://spotifast.rocks/install | sh
```

It adds Plenty's signed package repository to apt, dnf, zypper or pacman and
installs Spotifast, so it updates with the rest of your system. It works on
Debian, Ubuntu, Fedora, openSUSE, Arch and the distributions built on them,
and prints each command as it runs it. To see the commands without running
them, add `-s -- --dry-run` after `sh`.

Spotifast needs glibc 2.39 or newer: Ubuntu 24.04, Debian 13, Fedora 40 or a
newer release of each.

## macOS

Run the same command in Terminal:

```sh
curl -fsSL https://spotifast.rocks/install | sh
```

With [Homebrew](https://brew.sh) it installs Spotifast through Homebrew.
Without it, use the [Mac disk image](#mac-disk-image). One app runs on both
Apple Silicon and Intel.

## Windows

Download and run the installer. It needs no administrator password and adds
Spotifast to the Start menu. Most PCs want the first one; the second is for
PCs with an ARM processor, such as Snapdragon laptops:

- [Windows installer (most PCs)]({{ base }}/spotifast-v{{ v }}-x86_64-pc-windows-msvc.msi)
- [Windows installer (ARM PCs)]({{ base }}/spotifast-v{{ v }}-aarch64-pc-windows-msvc.msi)

It is signed as **PlentyLabs UG (haftungsbeschränkt) & Co. KG**. SmartScreen
may still warn while the publisher builds reputation.

## If the installer doesn't work

These install one release by hand. Most don't update with your system:
Spotifast's update button shows the command when a new version is out. Every
file is listed with its SHA-256 in the [download checksums]({{ base }}/checksums.txt),
and the DEB and RPM packages in the [package checksums]({{ base }}/packaging-checksums.txt).
Older versions are on the [releases page](https://github.com/crmne/spotifast/releases).

### Mac disk image

[Download for Mac]({{ base }}/spotifast-v{{ v }}-macos-universal.dmg), open
it and drag **Spotifast** to **Applications**. It is notarized by Apple, so
it opens without changing any security setting. Homebrew users can run
`brew install --cask crmne/tap/spotifast` themselves.

### Windows ZIP

To run Spotifast without installing it, extract a ZIP and open
`spotifast.exe`. It keeps its settings and caches in a `spotifast-data`
folder next to it (see [portable copies](/settings-and-files/#portable-copies)).

- [Windows ZIP (most PCs)]({{ base }}/spotifast-v{{ v }}-x86_64-pc-windows-msvc.zip)
- [Windows ZIP (ARM PCs)]({{ base }}/spotifast-v{{ v }}-aarch64-pc-windows-msvc.zip)

Spotifast needs OpenGL 2.0 or newer, which every current Windows graphics
driver provides. In a virtual machine or remote session with only the
Microsoft Basic Display Adapter it can't open its window and says so with a
link to this page: install the graphics driver, or turn on GPU acceleration
for the virtual machine.

If Windows Security flags a download, note the threat name under **Windows
Security → Virus & threat protection → Protection history** and the file's
hash (`Get-FileHash` in PowerShell), and
[report the problem](https://github.com/crmne/spotifast/issues/new?template=bug.yml).

### Debian and Ubuntu

- [DEB package (Intel and AMD, 64-bit)]({{ base }}/spotifast_{{ v }}_amd64.deb)
- [DEB package (ARM, 64-bit)]({{ base }}/spotifast_{{ v }}_arm64.deb)

```sh
sudo apt install ~/Downloads/spotifast_{{ v }}_amd64.deb   # or _arm64.deb
```

### Fedora

- [RPM package (Intel and AMD, 64-bit)]({{ base }}/spotifast-{{ v }}-1.x86_64.rpm)
- [RPM package (ARM, 64-bit)]({{ base }}/spotifast-{{ v }}-1.aarch64.rpm)

```sh
sudo dnf install ~/Downloads/spotifast-{{ v }}-1.x86_64.rpm   # or .aarch64.rpm
```

### Arch Linux

Spotifast is also in the AUR:

```sh
yay -S spotifast-bin      # the released build, ready made
yay -S spotifast          # the release, built from source
yay -S spotifast-git      # built from the latest commit
```

### Flatpak

Download the Spotifast Flatpak for
[x64]({{ base }}/spotifast-v{{ v }}-x86_64.flatpak?flatpak-id=rocks.spotifast.Spotifast)
or [ARM64]({{ base }}/spotifast-v{{ v }}-aarch64.flatpak?flatpak-id=rocks.spotifast.Spotifast),
which needs the Freedesktop 26.08 runtime, and install it:

```sh
flatpak install --user ~/Downloads/spotifast-v{{ v }}-x86_64.flatpak   # or -aarch64.flatpak
```

### AppImage

- [AppImage (Intel and AMD, 64-bit)]({{ base }}/spotifast-{{ v }}-x86_64.AppImage)
- [AppImage (ARM, 64-bit)]({{ base }}/spotifast-{{ v }}-aarch64.AppImage)

Make it executable and run it. It uses your desktop's own libraries and
needs FUSE; without FUSE, start it with `--appimage-extract-and-run`. Kept in
a folder of your own, such as `~/Applications`, it updates itself.

### Other distributions

- [Linux archive (Intel and AMD, 64-bit)]({{ base }}/spotifast-v{{ v }}-x86_64-unknown-linux-gnu.tar.gz)
- [Linux archive (ARM, 64-bit)]({{ base }}/spotifast-v{{ v }}-aarch64-unknown-linux-gnu.tar.gz)

Unpack it and put `spotifast` on your PATH; the bundled `packaging/`
directory has the desktop entry and icon. It needs the ALSA and PipeWire
libraries, and Wayland or X11.

### Build from source

Download the [source archive]({{ base }}/spotifast-v{{ v }}-source.tar.gz)
and follow the [build instructions](/getting-started/#build-from-source).

### Nix

Add the repository [flake](https://github.com/crmne/spotifast) to your
inputs:

```nix
inputs.spotifast.url = "github:crmne/spotifast";
inputs.spotifast.inputs.nixpkgs.follows = "nixpkgs";
```

The second line builds Spotifast with your system's nixpkgs. On Linux the
window draws through your system's graphics driver, which only loads into a
program built with the same or a newer C library; built with the flake's own
nixpkgs, an older one than your system's stops Spotifast with "Found no
glutin configs matching the template".

On NixOS, install the default package:

```nix
environment.systemPackages = [
  inputs.spotifast.packages."${pkgs.stdenv.hostPlatform.system}".default
];
```

#### nix-darwin

On macOS, use the same `spotifast` package to install Spotifast as a Mac app:

```nix
environment.systemPackages = [
  inputs.spotifast.packages."${pkgs.stdenv.hostPlatform.system}".spotifast
];
environment.pathsToLink = [ "/Applications" ];
```

The bundle appears in `/Applications/Nix Apps`. With Home Manager,
`home.packages` is enough; its darwin support links app bundles into
`~/Applications`:

```nix
home.packages = [
  inputs.spotifast.packages."${pkgs.stdenv.hostPlatform.system}".spotifast
];
```
