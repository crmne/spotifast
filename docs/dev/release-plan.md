---
title: Release plan
description: The reproducible runbook for publishing Woofer builds and package-manager manifests.
---

# Release and packaging runbook

State: **v0.5.0 is prepared and not yet tagged**. `Cargo.toml` says `0.5.0`
and `CHANGELOG.md` holds its notes.

**v0.4.0 was published with verified assets on Sep 5, 2026**.
The Homebrew cask is live, the winget submission is open as
`microsoft/winget-pkgs#429939`, and AUR is waiting for an authenticated
maintainer SSH key.

## 0. Cut, verify, and publish a release

The release workflow builds and checks the complete matrix before publishing.
It also accepts a manual dispatch: a branch run is an isolated smoke build
named `<version>-dev.<run-number>`, while a dispatch from a release tag can
publish only when the `publish` input is explicitly set to `true`.

For each release, in this order:

1. Set the version in `Cargo.toml` and `Cargo.lock`, and give it a
   `## X.Y.Z` section in `CHANGELOG.md`. That section becomes the GitHub
   release notes, and the app shows it before updating. The workflow stops at
   once if it is missing.
2. Merge to `main` with CI green, then tag that commit `vX.Y.Z` and push the
   tag. This builds and checks everything and publishes nothing.
3. Install the Windows build from that run by hand and go through
   [Trying an update](#trying-an-update).
4. Start the publish pass from the tag:

```bash
gh workflow run Release --repo kreatzzz/woofer --ref vX.Y.Z -f publish=true
```

Publishing is what sends the update out: installed copies ask
`releases/latest` once a day, so everyone hears within a day. Marking the
release as a pre-release, or deleting it, stops that. Never replace a file of
a published release; its checksum is what copies verify. Publish a new patch
version instead, because no copy ever goes back to an older one.

The assemble job validates every name, archive path, and checksum before the
publish job uploads anything. Each successful build contains:

- Linux x86_64 and arm64 portable `.tar.gz` archives plus AppImages, built
  with pinned, SHA-256-verified AppImage tools;
- Windows x86_64 and arm64 portable `.zip` archives plus per-user Inno Setup
  installers;
- one universal macOS DMG; and
- a sorted `checksums.txt` covering every asset.

Windows Authenticode signing is optional, enabled only when both documented
certificate secrets exist. macOS signing and notarization are optional too,
but require the complete six-secret Apple contract; otherwise the DMG is
ad-hoc/unsigned and needs the usual first-open approval. Tag-push smoke runs
never receive signing secrets.

### What the app relies on

`src/updates.rs` builds every address and file name itself, so these can't
change without breaking the copies already installed:

- the repository `kreatzzz/woofer`, tags named `vX.Y.Z`, and `checksums.txt`;
- `woofer-vX.Y.Z-<arch>-pc-windows-msvc-setup.exe` for installed Windows
  copies and `….zip`, with `woofer.exe` in a folder of the same name, for
  portable ones;
- `woofer-vX.Y.Z-<arch>-unknown-linux-gnu.AppImage`;
- the installer's `AppId`, its `unins000.exe`, and `skipifsilent` on its
  launch step; and
- the state file `update.json`, which the new version deletes after drawing
  its first frame. If it ends without doing so, the old version goes back.

### Trying an update

`packaging/release/rehearse.sh` serves a pretend release on loopback, and a
build with the `demo` feature asks it when `WOOFER_UPDATE_PORT` is set.
Release builds have no such switch. Build two versions, the newer one with a
raised version in `Cargo.toml`, package the newer, and:

```bash
bash packaging/release/rehearse.sh 0.5.1 8765 dist/woofer-v0.5.1-*.zip
WOOFER_UPDATE_PORT=8765 ./woofer
```

On Windows run the script from Git Bash with Python installed, and start the
app from PowerShell with `$env:WOOFER_UPDATE_PORT = 8765`. Check each of:

1. **Installed copy.** Install the older version with its setup file, play a
   song, and press **Update and restart**. The music plays until the restart,
   no installer window or administrator prompt appears, the new version opens
   and says so, and Windows' installed apps list shows the new number once.
2. **Portable copy** with no `unins000.exe` beside it, such as one placed by
   hand at `%LOCALAPPDATA%\Programs\Woofer\woofer.exe`. The same, and
   `woofer.exe.before-update` is gone about ten seconds later.
3. **A folder with a space and an accent** in its name, for both kinds.
4. **A version that doesn't start.** Serve a zip whose `woofer.exe` is another
   program that exits at once. The old version comes back and says so.
5. **A folder that can't be written**, such as a portable copy in
   `C:\Program Files`. Nothing changes and the message says why.
6. **Cancel**, and pulling the network cable, halfway through a download.
7. **Quit while it installs.** Woofer ends after the installer does, and the
   next start is the new version.
8. **On ARM64**, that the arm64 build stays arm64.

### Signing updates

`checksums.txt` comes from the same release as the files, so it proves a
download arrived whole, not that Krish made it. Someone who could publish on
the repository could ship an update. A signature closes that gap, and needs a
key that only Krish holds:

1. On his own computer: `minisign -G -p woofer.pub -s woofer.key`.
2. The public key goes into `src/updates.rs`, and the check is Ed25519 through
   `ring`, which is already compiled in for TLS.
3. After each build, he downloads `checksums.txt`, checks it, signs it with
   `minisign -S`, and adds `checksums.txt.minisig` before publishing. Keeping
   the key off GitHub is the point; a key in the repository's secrets protects
   against much less.

Copies released before the check exists accept unsigned updates, so it only
protects people from the version that adds it onwards.

## 1. Homebrew tap (live for v0.4.0)

The cask lives at `kreatzzz/homebrew-tap/Casks/woofer.rb`; users install it
with `brew install --cask kreatzzz/tap/woofer`. The setup steps below are kept
as the template for another tap or maintainer.

```bash
gh repo create kreatzzz/homebrew-tap --public --clone=false
git clone https://github.com/kreatzzz/homebrew-tap /tmp/tap && cd /tmp/tap
mkdir -p Casks
```

`Casks/woofer.rb`:

```ruby
cask "woofer" do
  version "0.4.0"
  sha256 "SHA256_OF_THE_DMG"   # from the release's checksums.txt

  url "https://github.com/kreatzzz/woofer/releases/download/v#{version}/woofer-v#{version}-macos-universal.dmg"
  name "Woofer"
  desc "Fast, lightweight, native Spotify client"
  homepage "https://github.com/kreatzzz/woofer"

  livecheck do
    url :url
    strategy :github_latest
  end

  app "Woofer.app"
end
```

Once the release assets are public, the repository's handoff helper renders
this cask with the real DMG hash (and renders the AUR and winget files at the
same time):

```bash
bash packaging/release/prepare-packages.sh \
  --dist /path/to/woofer-release-assets \
  --version 0.4.0 \
  --output-dir /tmp/woofer-packages
```

It verifies every selected asset against `checksums.txt` before writing any
manifest, so package files are not prepared with placeholder hashes.

Commit, push. Users: `brew install kreatzzz/tap/woofer`. Every future
release: bump `version` + `sha256` in one tap commit. If the first DMG is
unsigned, put the first-open note in the README: right-click → Open, or
`xattr -cr /Applications/Woofer.app`. Add the direct release URL only after
the explicit publish pass has created a public asset.

## 2. AUR (waiting for the maintainer's aur.archlinux.org SSH key)

Two packages, each pushed to `aur@aur.archlinux.org:<pkg>.git`:

**`woofer`** (release tarball, x86_64):

```sh
pkgname=woofer
pkgver=0.4.0
pkgrel=1
pkgdesc="Fast, lightweight, native Spotify client built with Rust and egui"
arch=('x86_64')
url="https://github.com/kreatzzz/woofer"
license=('MIT')
depends=('alsa-lib' 'libpulse' 'wayland' 'libxkbcommon')
conflicts=('woofer-git')
source=("$pkgname-$pkgver.tar.gz::$url/releases/download/v$pkgver/woofer-v$pkgver-x86_64-unknown-linux-gnu.tar.gz")
sha256sums=('FILL_FROM_checksums.txt')
package() {
  cd "$srcdir/$pkgname-v$pkgver-x86_64-unknown-linux-gnu"
  install -Dm755 woofer "$pkgdir/usr/bin/woofer"
  install -Dm644 packaging/applications/woofer.desktop \
    "$pkgdir/usr/share/applications/woofer.desktop"
  install -Dm644 packaging/icons/woofer.svg \
    "$pkgdir/usr/share/icons/hicolor/scalable/apps/woofer.svg"
  install -Dm644 LICENSE "$pkgdir/usr/share/licenses/woofer/LICENSE"
}
```

Validate with `makepkg -f` (or `namcap`), then
`git init && git add . && git commit && git push aur:woofer.git`. Test with
`yay -S woofer` in a clean chroot if possible.

The helper writes the release package to
`/tmp/woofer-packages/aur/woofer/PKGBUILD` and the rolling package to
`/tmp/woofer-packages/aur/woofer-git/PKGBUILD`. The release package receives
the verified x86_64 archive hash; the `-git` package deliberately uses
`sha256sums=('SKIP')` because its source is a moving Git checkout.

**`woofer-git`**: same shape, `makedepends=('cargo' 'git')`,
`source=("$pkgname::git+$url.git")`, `pkgver()` from `git describe`,
build with `cargo build --release --locked`, same `package()` installs.

## 3. winget (v0.4.0 submission open)

The initial submission is
[`microsoft/winget-pkgs#429939`](https://github.com/microsoft/winget-pkgs/pull/429939).
For future releases:

1. Fork `microsoft/winget-pkgs` under `kreatzzz`, shallow-clone it.
2. Add `manifests/k/kreatzzz/Woofer/0.4.0/` with three YAML files:
   - `kreatzzz.Woofer.yaml` — the version manifest with
     `DefaultLocale: en-US`.
   - `kreatzzz.Woofer.installer.yaml` — `InstallerType: inno`, both
     architectures pointing at the GitHub `…-setup.exe` URLs, each with
     its sha256 from `checksums.txt`, and
     `InstallerSwitches: { Silent: /VERYSILENT /SUPPRESSMSGBOXES /NORESTART,
     SilentWithProgress: /SILENT }`, `AppsAndFeaturesEntries` with
     `ProductCode` if the .iss declares one.
   - `kreatzzz.Woofer.locale.en-US.yaml` — the default English locale with
     publisher, description, tags, and homepage.
   The helper writes these three files below
   `/tmp/woofer-packages/winget/manifests/k/kreatzzz/Woofer/0.4.0/` and fills
   both installer hashes from the published `checksums.txt`.
3. Validate locally with `winget validate` (on Windows) or the
   `winget-pkgs` CI, then open the PR with their template. The bot
   verifies the URLs and hashes; a human reviews (1-3 days). First-time
   submitters need a seasoned GitHub account — having the tap and AUR
   package public first helps the review.

Future versions: a new version folder per release.

## After each release

- Bump the tap (version + sha256) — one commit. Do it the same day: the app
  tells people who installed with Homebrew to run
  `brew upgrade --cask woofer`, which finds nothing until the tap moves.
- Keep `docs/_guide/download.md` aligned with the package managers that are
  actually live.
- The update checker (`src/updates.rs`) watches
  `kreatzzz/woofer/releases/latest`.
