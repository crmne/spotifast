//! Whether a newer release exists, and what this copy can do about it.
//!
//! Most people never look at a releases page, so a build they downloaded
//! once is the one they keep, bugs included. Asking GitHub once a day is
//! cheap, and the only thing that leaves the machine is the request itself.
//!
//! Everything here is a decision made from text: which version is newer,
//! which file belongs to this copy, what the checksums say. Fetching and
//! replacing files is in [`install`].

pub mod install;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

/// This build's own version.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// How often a running app asks again.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// The largest download that is still plausibly Woofer.
const MAX_PACKAGE: u64 = 200 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// The version number, without a leading `v`. Always plain
    /// `major.minor.patch`, so it is safe in an address or a file name.
    pub version: String,
    /// The release page, with every download.
    pub url: String,
    /// What changed, in the Markdown GitHub keeps.
    pub notes: String,
    /// The file that updates this copy, when there is one.
    pub package: Option<Package>,
}

/// One downloadable file of a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub size: u64,
}

#[derive(Deserialize)]
struct Listing {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    body: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    #[serde(default)]
    state: String,
}

/// The newest release, when it is newer than this build. Blocks on the
/// network.
pub fn newer_release() -> Result<Option<Release>> {
    let listing = install::Server::github()?.latest()?;
    newer(&listing, CURRENT, &Install::detect())
}

/// Reads GitHub's answer. Only the version, the notes and the size of a file
/// this copy already knows the name of are taken from it; every address is
/// built here.
fn newer(listing: &[u8], current: &str, install: &Install) -> Result<Option<Release>> {
    let listing: Listing = serde_json::from_slice(listing).context("unexpected release listing")?;
    let Some(version) = listing.tag_name.strip_prefix('v') else {
        bail!("unexpected release name");
    };
    if listing.draft || listing.prerelease || !is_newer(version, current) {
        return Ok(None);
    }
    // a file without its checksums can't be verified, so it doesn't count.
    let uploaded = |name: &str| {
        listing
            .assets
            .iter()
            .find(|asset| asset.name == name && matches!(asset.state.as_str(), "" | "uploaded"))
    };
    let package = install
        .package_name(version, std::env::consts::ARCH)
        .and_then(|name| uploaded(&name))
        .filter(|asset| (1..=MAX_PACKAGE).contains(&asset.size) && uploaded(CHECKSUMS).is_some())
        .map(|asset| Package {
            name: asset.name.clone(),
            size: asset.size,
        });
    Ok(Some(Release {
        version: version.to_string(),
        url: format!("https://github.com/kreatzzz/woofer/releases/tag/v{version}"),
        notes: listing.body.unwrap_or_default(),
        package,
    }))
}

/// `major.minor.patch`, and whether a `-rc1` or similar suffix marks it
/// as a pre-release of that version; anything else is `None`.
fn parse(version: &str) -> Option<([u64; 3], bool)> {
    let (numbers, pre_release) = match version.split_once('-') {
        Some((numbers, _)) => (numbers, true),
        None => (version, false),
    };
    let mut parts = numbers.split('.').map(|part| {
        // `u64` would also read "+1".
        let digits = part.bytes().all(|byte| byte.is_ascii_digit());
        digits.then(|| part.parse::<u64>().ok()).flatten()
    });
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some((numbers, pre_release))
}

/// Whether `candidate` is a later version than `current`. A release comes
/// after its own release candidates, so a candidate's users hear about
/// the release; a pre-release is never announced, and neither is anything
/// that does not parse.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse(candidate), parse(current)) {
        (Some((candidate, false)), Some((current, current_pre))) => {
            candidate > current || (candidate == current && current_pre)
        }
        _ => false,
    }
}

/// How this copy of Woofer came to be here, which decides who updates it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    /// The Windows installer put it there, and its uninstaller is beside it.
    WindowsInstaller(PathBuf),
    /// An exe someone unpacked or copied to a place of their own.
    WindowsPortable(PathBuf),
    /// The AppImage file itself, not the program mounted from it.
    AppImage(PathBuf),
    /// The Homebrew cask.
    Homebrew,
    /// Files a Linux package manager owns.
    PackageManager,
    /// A tarball, a disk image, or a build from source.
    ByHand,
}

impl Install {
    pub fn detect() -> Self {
        let path = |name| std::env::var_os(name).map(PathBuf::from);
        let Ok(exe) = std::env::current_exe() else {
            return Self::ByHand;
        };
        let mounted = path("APPIMAGE").zip(path("APPDIR"));
        // both are links on some systems, and only real paths compare.
        let mounted = mounted.and_then(|(file, dir)| {
            Some((file.canonicalize().ok()?, dir.canonicalize().unwrap_or(dir)))
        });
        Self::classify(std::env::consts::OS, &exe, mounted, Path::exists)
    }

    fn classify(
        os: &str,
        exe: &Path,
        mounted: Option<(PathBuf, PathBuf)>,
        exists: impl Fn(&Path) -> bool,
    ) -> Self {
        let beside = |name: &str| exists(&exe.with_file_name(name));
        match os {
            // cargo's own output folder: replacing it would only confuse.
            "windows" if beside(".cargo-lock") || beside("deps") => Self::ByHand,
            // the installer writes woofer.exe, so a renamed copy is not its.
            "windows"
                if beside("unins000.exe")
                    && beside("unins000.dat")
                    && exe
                        .file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case("woofer.exe")) =>
            {
                Self::WindowsInstaller(exe.to_path_buf())
            }
            "windows" => Self::WindowsPortable(exe.to_path_buf()),
            "macos" => {
                let cask = ["/opt/homebrew", "/usr/local"]
                    .iter()
                    .any(|prefix| exists(&Path::new(prefix).join("Caskroom/woofer")));
                if cask { Self::Homebrew } else { Self::ByHand }
            }
            // a terminal that is an AppImage hands its own variables to
            // everything it starts, so the program has to be inside.
            "linux" => match mounted {
                Some((file, dir)) if exe.starts_with(&dir) => Self::AppImage(file),
                _ if (exe.starts_with("/usr") && !exe.starts_with("/usr/local"))
                    || exe.starts_with("/nix/store") =>
                {
                    Self::PackageManager
                }
                _ => Self::ByHand,
            },
            _ => Self::ByHand,
        }
    }

    /// The release file that updates this copy, named exactly as the release
    /// workflow names it. The processor stays the one this build is for.
    fn package_name(&self, version: &str, arch: &str) -> Option<String> {
        if !matches!(arch, "x86_64" | "aarch64") {
            return None;
        }
        let ending = match self {
            Self::WindowsInstaller(_) => "pc-windows-msvc-setup.exe",
            Self::WindowsPortable(_) => "pc-windows-msvc.zip",
            Self::AppImage(_) => "unknown-linux-gnu.AppImage",
            Self::Homebrew | Self::PackageManager | Self::ByHand => return None,
        };
        Some(format!("woofer-v{version}-{arch}-{ending}"))
    }

    /// The file an update replaces.
    fn target(&self) -> Option<&Path> {
        match self {
            Self::WindowsInstaller(path) | Self::WindowsPortable(path) | Self::AppImage(path) => {
                Some(path)
            }
            Self::Homebrew | Self::PackageManager | Self::ByHand => None,
        }
    }
}

/// The checksum list every release carries.
const CHECKSUMS: &str = "checksums.txt";

/// The SHA-256 the list gives for `name`. A list that names the file twice
/// is as useless as one that leaves it out.
fn checksum_for(list: &str, name: &str) -> Result<String> {
    let mut found = list.lines().filter_map(|line| {
        let (digest, file) = line.split_once(' ')?;
        // two spaces for text mode, a space and a star for binary.
        let file = file.strip_prefix([' ', '*']).unwrap_or(file);
        (file.trim_end() == name).then_some(digest)
    });
    let digest = found.next();
    ensure!(found.next().is_none(), "The release lists {name} twice.");
    let digest = digest.with_context(|| format!("The release has no checksum for {name}."))?;
    ensure!(
        digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "The release's checksum for {name} is not one."
    );
    Ok(digest.to_ascii_lowercase())
}

/// One line of the release notes, with the Markdown taken off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    Heading(String),
    Bullet(String),
    Text(String),
}

/// The notes as plain lines: enough for the lists and headings a changelog
/// is made of, and never a link the page chose.
pub fn notes(markdown: &str) -> Vec<Note> {
    let mut lines: Vec<Note> = Vec::new();
    let mut joins = false;
    for line in markdown.lines().take(400) {
        let text = line.trim();
        if text.is_empty() || text.starts_with("<!--") || text.contains("**Full Changelog**") {
            joins = false;
            continue;
        }
        if text.starts_with('#') {
            lines.push(Note::Heading(plain(text.trim_start_matches('#'))));
            joins = false;
        } else if let Some(item) = text.strip_prefix("- ").or_else(|| text.strip_prefix("* ")) {
            lines.push(Note::Bullet(plain(item)));
            joins = true;
        } else if let (true, Some(Note::Bullet(last) | Note::Text(last))) =
            (joins, lines.last_mut())
        {
            // a wrapped paragraph is still one paragraph.
            last.push(' ');
            last.push_str(&plain(text));
        } else {
            lines.push(Note::Text(plain(text)));
            joins = true;
        }
    }
    lines
}

/// Text without emphasis, code marks, or link addresses.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.trim();
    while let Some(open) = rest.find('[') {
        let link = rest[open..].find("](").and_then(|middle| {
            let after = open + middle + 2;
            Some((open + middle, after + rest[after..].find(')')?))
        });
        let Some((middle, close)) = link else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..middle]);
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("0.1.4", "0.1.3"));
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(!is_newer("0.1.3", "0.1.3"));
        assert!(!is_newer("0.1.2", "0.1.3"));
        assert!(
            !is_newer("0.2.0-rc1", "0.1.3"),
            "pre-releases are not announced"
        );
        assert!(!is_newer("nightly", "0.1.3"));
        // A release candidate hears about its release, and nothing older.
        assert!(is_newer("0.4.0", "0.4.0-rc1"));
        assert!(is_newer("0.4.1", "0.4.0-rc1"));
        assert!(!is_newer("0.4.0-rc1", "0.4.0"));
        assert!(!is_newer("0.4.0-rc2", "0.4.0-rc1"));
        assert!(!is_newer("0.3.0", "0.4.0-rc1"));
    }

    #[test]
    fn a_version_is_three_numbers_and_nothing_a_path_could_use() {
        for odd in [
            "9.9",
            "9.9.9.9",
            "9.9.9/../../evil",
            "9.9.+9",
            "9.9. 9",
            " 9.9.9",
            "9..9",
            "",
        ] {
            assert!(!is_newer(odd, "0.1.0"), "{odd:?}");
        }
    }

    fn listing(tag: &str, extra: &str) -> Vec<u8> {
        format!(
            r##"{{"tag_name":"{tag}","html_url":"https://evil.example","body":"# New",
                "assets":[{{"name":"checksums.txt","size":900,"state":"uploaded"}},
                {{"name":"woofer-v0.5.0-{}-unknown-linux-gnu.AppImage","size":14391816,
                "state":"uploaded","browser_download_url":"https://evil.example/x"}}]{extra}}}"##,
            std::env::consts::ARCH
        )
        .into_bytes()
    }

    #[test]
    fn a_release_offers_only_the_file_this_copy_expects() {
        let appimage = Install::AppImage("/home/me/Woofer.AppImage".into());
        let release = newer(&listing("v0.5.0", ""), "0.4.0", &appimage)
            .unwrap()
            .unwrap();
        assert_eq!(release.version, "0.5.0");
        assert_eq!(release.notes, "# New");
        assert_eq!(release.package.unwrap().size, 14_391_816);
        assert_eq!(
            release.url,
            "https://github.com/kreatzzz/woofer/releases/tag/v0.5.0"
        );

        let portable = Install::WindowsPortable("C:/woofer.exe".into());
        for other in [portable, Install::Homebrew, Install::ByHand] {
            let release = newer(&listing("v0.5.0", ""), "0.4.0", &other).unwrap();
            assert_eq!(release.unwrap().package, None, "{other:?}");
        }
    }

    #[test]
    fn a_draft_an_old_release_or_nonsense_is_not_offered() {
        let install = Install::ByHand;
        assert_eq!(
            newer(&listing("v0.5.0", ""), "0.5.0", &install).unwrap(),
            None
        );
        assert_eq!(
            newer(&listing("v0.3.0", ""), "0.5.0", &install).unwrap(),
            None
        );
        for flag in [r#","draft":true"#, r#","prerelease":true"#] {
            assert_eq!(
                newer(&listing("v0.5.0", flag), "0.4.0", &install).unwrap(),
                None
            );
        }
        assert!(newer(&listing("0.5.0", ""), "0.4.0", &install).is_err());
        assert!(newer(b"<html>", "0.4.0", &install).is_err());
    }

    #[test]
    fn a_file_without_checksums_or_of_an_absurd_size_is_not_offered() {
        let install = Install::AppImage("/x".into());
        let text = String::from_utf8(listing("v0.5.0", "")).unwrap();
        for broken in [
            text.replace("checksums.txt", "notes.txt"),
            text.replace("14391816", "0"),
            text.replace("14391816", "99999999999"),
            text.replacen("uploaded", "starter", 1),
        ] {
            let release = newer(broken.as_bytes(), "0.4.0", &install).unwrap();
            assert_eq!(release.unwrap().package, None);
        }
    }

    #[test]
    fn package_names_match_the_release_workflow() {
        let name = |install: Install, arch| install.package_name("0.5.0", arch);
        assert_eq!(
            name(Install::WindowsInstaller("a".into()), "x86_64").unwrap(),
            "woofer-v0.5.0-x86_64-pc-windows-msvc-setup.exe"
        );
        assert_eq!(
            name(Install::WindowsPortable("a".into()), "aarch64").unwrap(),
            "woofer-v0.5.0-aarch64-pc-windows-msvc.zip"
        );
        assert_eq!(
            name(Install::AppImage("a".into()), "aarch64").unwrap(),
            "woofer-v0.5.0-aarch64-unknown-linux-gnu.AppImage"
        );
        assert_eq!(name(Install::AppImage("a".into()), "riscv64"), None);
        assert_eq!(name(Install::Homebrew, "x86_64"), None);
    }

    #[test]
    fn windows_copies_are_told_apart_by_their_uninstaller() {
        let exe = Path::new("Programs/Woofer/woofer.exe");
        let classify = |exe: &Path, there: &'static [&'static str]| {
            Install::classify("windows", exe, None, |path| {
                there.iter().any(|name| path.ends_with(name))
            })
        };
        assert_eq!(
            classify(exe, &["unins000.exe", "unins000.dat"]),
            Install::WindowsInstaller(exe.into())
        );
        assert_eq!(classify(exe, &[]), Install::WindowsPortable(exe.into()));
        assert_eq!(classify(exe, &["deps"]), Install::ByHand);
        let renamed = Path::new("Programs/Woofer/woofer-old.exe");
        assert_eq!(
            classify(renamed, &["unins000.exe", "unins000.dat"]),
            Install::WindowsPortable(renamed.into())
        );
    }

    #[test]
    fn an_appimage_is_only_ours_when_we_run_from_inside_it() {
        let mounted = || {
            Some((
                PathBuf::from("/home/me/Some.AppImage"),
                PathBuf::from("/tmp/.mount_x"),
            ))
        };
        let classify = |exe: &str| Install::classify("linux", Path::new(exe), mounted(), |_| false);
        assert_eq!(
            classify("/tmp/.mount_x/usr/bin/woofer"),
            Install::AppImage("/home/me/Some.AppImage".into())
        );
        // started from a terminal that is itself an AppImage.
        assert_eq!(classify("/usr/bin/woofer"), Install::PackageManager);
        assert_eq!(classify("/home/me/woofer/woofer"), Install::ByHand);
        assert_eq!(classify("/usr/local/bin/woofer"), Install::ByHand);
    }

    #[test]
    fn a_cask_is_left_to_homebrew() {
        let exe = Path::new("/Applications/Woofer.app/Contents/MacOS/woofer");
        let brewed = Install::classify("macos", exe, None, |path| {
            path == Path::new("/opt/homebrew/Caskroom/woofer")
        });
        assert_eq!(brewed, Install::Homebrew);
        assert_eq!(
            Install::classify("macos", exe, None, |_| false),
            Install::ByHand
        );
    }

    #[test]
    fn a_checksum_is_taken_only_from_an_exact_single_entry() {
        let digest = "AB".repeat(32);
        let list = format!(
            "{}  woofer.zip.asc\n{digest}  woofer.zip\n{digest} *setup.exe\r\n",
            "0".repeat(64)
        );
        assert_eq!(checksum_for(&list, "woofer.zip").unwrap(), "ab".repeat(32));
        assert_eq!(checksum_for(&list, "setup.exe").unwrap(), "ab".repeat(32));
        assert!(checksum_for(&list, "woofer").is_err());
        let twice = format!("{list}{}  woofer.zip\n", "1".repeat(64));
        assert!(checksum_for(&twice, "woofer.zip").is_err());
        assert!(checksum_for("abc  woofer.zip\n", "woofer.zip").is_err());
    }

    #[test]
    fn notes_lose_their_markdown() {
        let lines = notes(
            "## New\n\nA **bold** start\nthat wraps.\n\n- See [the guide](https://x.y/z) and `F`\n  on two lines\n* last [odd\n\n**Full Changelog**: https://x",
        );
        assert_eq!(
            lines,
            [
                Note::Heading("New".into()),
                Note::Text("A bold start that wraps.".into()),
                Note::Bullet("See the guide and F on two lines".into()),
                Note::Bullet("last [odd".into()),
            ]
        );
    }
}
