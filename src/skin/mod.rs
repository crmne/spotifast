//! Classic Winamp skins.
//!
//! A `.wsz` file contains bitmap sprite sheets and two small text files. This
//! module decodes them to RGBA textures. [`sprites`] defines source coordinates;
//! [`layout`] defines window positions. Missing files fall back to Spotifast's
//! built-in classic skin. Modern `.wal` skins are unsupported. A Windows Media
//! Player skin (`.wmz`) is read by [`wmp`] and carried on the same type.

pub mod config;
pub mod font;
pub mod generic;
pub mod layout;
pub mod preview;
pub mod script;
pub mod sprites;
pub mod wal;
pub mod wmp;
pub mod zip;

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use thiserror::Error;

pub use config::{Mask, PlaylistStyle, Regions, Rgb, VisColors};
pub use sprites::{Sheet, Sprite};

#[derive(Debug, Error)]
pub enum SkinError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("not a zip archive; a classic skin is a .wsz file or a folder of bitmaps")]
    NotAnArchive,
    #[error("{0}")]
    Archive(zip::ZipError),
    #[error("this is a modern Winamp skin, which Spotifast cannot draw; it needs a classic one")]
    ModernSkin,
    #[error("no skin bitmaps were found inside")]
    Empty,
    #[error("this Windows Media Player skin has no view to draw")]
    NoView,
}

/// The longest side a skin picture may have, in pixels: what every graphics
/// card can hold as a texture, so a crafted skin cannot ask for more.
pub const MAX_BITMAP_SIDE: u32 = 8192;

/// A decoded bitmap: RGBA, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Bitmap {
    /// Decodes a BMP, PNG or GIF, whatever the file was called: skins
    /// mislabel them. Anything unreadable, or wider or taller than
    /// [`MAX_BITMAP_SIDE`], is `None`, as Winamp silently skipped it. The
    /// limit is checked before the pixels are allocated.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_BITMAP_SIDE);
        limits.max_image_height = Some(MAX_BITMAP_SIDE);
        reader.limits(limits);
        let image = reader.decode().ok()?.into_rgba8();
        Some(Self {
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
        })
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = 4 * (y * self.width + x) as usize;
        self.rgba[at..at + 4].try_into().ok()
    }

    /// A copy of the part of this bitmap a sprite covers, clipped to it.
    pub fn crop(&self, sprite: Sprite) -> Option<Bitmap> {
        let sprite = sprite.clipped_to(self.width, self.height)?;
        let mut rgba = Vec::with_capacity(4 * (sprite.width * sprite.height) as usize);
        for y in sprite.y..sprite.y + sprite.height {
            let start = 4 * (y * self.width + sprite.x) as usize;
            rgba.extend_from_slice(&self.rgba[start..start + 4 * sprite.width as usize]);
        }
        Some(Bitmap {
            width: sprite.width,
            height: sprite.height,
            rgba,
        })
    }
}

/// The files a skin is read from, keyed by lower-case file name.
type Files = HashMap<String, Vec<u8>>;

pub struct Skin {
    /// The file or folder name, for showing which skin is on.
    pub name: String,
    sheets: HashMap<Sheet, Bitmap>,
    pub playlist: PlaylistStyle,
    pub vis_colors: VisColors,
    /// The windows' shapes, for skins that are not rectangles.
    pub regions: Regions,
    /// Set when this is a Windows Media Player skin: the mini player then
    /// draws it instead of the Winamp windows.
    pub wmp: Option<Arc<wmp::Wmp>>,
    /// Set when this is a Winamp Modern (`.wal` / Wasabi XML) skin.
    pub wal: Option<Arc<wal::Wal>>,
}

impl Skin {
    /// Reads a `.wsz` file or an unpacked skin folder.
    pub fn load(path: &Path) -> Result<Self, SkinError> {
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_dir() {
            Self::from_dir(name, path)
        } else {
            Self::from_archive(name, &std::fs::read(path)?)
        }
    }

    /// Reads a `.wsz` archive. File names are matched without regard to
    /// case or folder, and when a name repeats the last copy wins, which
    /// is what unpacking onto Winamp's file system produced. A `.wmz`
    /// (a zip with a `.wms` definition and not Winamp's sheets) is a Windows
    /// Media Player skin.
    pub fn from_archive(name: impl Into<String>, bytes: &[u8]) -> Result<Self, SkinError> {
        let name = name.into();
        let archive = zip::Archive::parse(bytes).map_err(|error| match error {
            zip::ZipError::NotAnArchive => SkinError::NotAnArchive,
            other => SkinError::Archive(other),
        })?;
        let raw_paths: Vec<&str> = archive
            .entries()
            .iter()
            .filter(|entry| !entry.is_dir())
            .map(|entry| entry.name.as_str())
            .collect();
        if wal::is_modern_skin(raw_paths.iter().copied()) {
            const MAX_WAL_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;
            const MAX_WAL_ARCHIVE_ENTRIES: usize = 512;
            let mut wal_files = Files::new();
            let mut total_bytes: usize = 0;
            for entry in archive.entries() {
                if entry.is_dir() || !wal::wanted(&entry.name) {
                    continue;
                }
                if wal_files.len() >= MAX_WAL_ARCHIVE_ENTRIES {
                    log::warn!("skin {name}: WAL entry limit reached");
                    break;
                }
                match archive.read(entry) {
                    Ok(bytes) => {
                        total_bytes = total_bytes.saturating_add(bytes.len());
                        if total_bytes > MAX_WAL_ARCHIVE_BYTES {
                            log::warn!("skin {name}: WAL decompressed size limit reached");
                            break;
                        }
                        wal_files.insert(wal::normalize_path(&entry.name), bytes);
                    }
                    Err(error) => log::warn!("skin {name}: {error}"),
                }
            }
            return Self::from_modern_winamp(name, wal_files);
        }
        let names: Vec<String> = archive
            .entries()
            .iter()
            .filter(|entry| !entry.is_dir())
            .map(|entry| entry.file_name())
            .collect();
        let media_player = is_media_player_skin(names.iter().map(String::as_str));
        let mut files = Files::new();
        for entry in archive.entries() {
            if entry.is_dir() {
                continue;
            }
            let file_name = entry.file_name();
            if !(if media_player {
                wanted_by_media_player(&file_name)
            } else {
                wanted(&file_name)
            }) {
                continue;
            }
            match archive.read(entry) {
                Ok(bytes) => {
                    files.insert(file_name, bytes);
                }
                Err(error) => log::warn!("skin {name}: {error}"),
            }
        }
        if media_player {
            Self::from_media_player(name, files)
        } else {
            Self::from_files(name, files)
        }
    }

    /// Reads an unpacked skin: a folder with the bitmaps in it.
    /// Nested folders are searched breadth first, without following links.
    /// The nearest copy wins; equal-depth paths are read in name order.
    pub fn from_dir(name: impl Into<String>, dir: &Path) -> Result<Self, SkinError> {
        let mut found: HashMap<String, std::path::PathBuf> = HashMap::new();
        let mut folders = VecDeque::from([(dir.to_path_buf(), 0)]);
        while let Some((folder, depth)) = folders.pop_front() {
            let mut entries = std::fs::read_dir(folder)?.collect::<Result<Vec<_>, _>>()?;
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let kind = entry.file_type()?;
                if kind.is_dir() && depth < MAX_SKIN_DEPTH {
                    folders.push_back((entry.path(), depth + 1));
                } else if kind.is_file() {
                    let file_name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if (wanted(&file_name) || wanted_by_media_player(&file_name))
                        && !found.contains_key(&file_name)
                    {
                        found.insert(file_name, entry.path());
                    }
                }
            }
        }
        let media_player = is_media_player_skin(found.keys().map(String::as_str));
        let mut files = Files::new();
        for (file_name, path) in found {
            let wanted = if media_player {
                wanted_by_media_player(&file_name)
            } else {
                wanted(&file_name)
            };
            if wanted {
                files.insert(file_name, std::fs::read(path)?);
            }
        }
        if media_player {
            Self::from_media_player(name.into(), files)
        } else {
            Self::from_files(name.into(), files)
        }
    }

    /// A Windows Media Player skin: the built-in Winamp sheets stand behind
    /// it, unused, so that every `Skin` can answer for every sheet.
    fn from_media_player(name: String, files: Files) -> Result<Self, SkinError> {
        let files = Arc::new(files);
        let mut definitions: Vec<&String> =
            files.keys().filter(|file| file.ends_with(".wms")).collect();
        definitions.sort();
        let wmp = definitions
            .into_iter()
            .find_map(|file| {
                let text = decode_definition(&files[file]);
                let stem = file.strip_suffix(".wms").unwrap_or(file);
                wmp::Wmp::parse(&text, stem, files.clone())
            })
            .ok_or(SkinError::NoView)?;
        // The bars a pane falls back to can wear the skin's colours.
        let vis_colors = files
            .get("viscolor.txt")
            .map_or(config::DEFAULT_VIS_COLORS, |bytes| {
                config::parse_vis_colors(&String::from_utf8_lossy(bytes))
            });
        Ok(Self {
            name,
            sheets: HashMap::new(),
            playlist: PlaylistStyle::default(),
            vis_colors,
            regions: Regions::default(),
            wmp: Some(Arc::new(wmp)),
            wal: None,
        })
    }

    /// A Winamp Modern (`.wal` / Wasabi XML) skin.
    fn from_modern_winamp(name: String, files: Files) -> Result<Self, SkinError> {
        let wal = wal::Wal::parse(&files).ok_or(SkinError::NoView)?;
        Ok(Self {
            name,
            sheets: HashMap::new(),
            playlist: PlaylistStyle::default(),
            vis_colors: config::DEFAULT_VIS_COLORS,
            regions: Regions::default(),
            wmp: None,
            wal: Some(Arc::new(wal)),
        })
    }

    fn from_files(name: String, files: Files) -> Result<Self, SkinError> {
        let mut sheets = HashMap::new();
        for sheet in Sheet::ALL {
            let stem = sheet.file_stem();
            let bytes = files
                .get(&format!("{stem}.bmp"))
                .or_else(|| files.get(&format!("{stem}.png")));
            let Some(bytes) = bytes else {
                continue;
            };
            match Bitmap::decode(bytes) {
                Some(bitmap) => {
                    sheets.insert(sheet, bitmap);
                }
                None => log::warn!("skin {name}: {stem} could not be decoded and is skipped"),
            }
        }
        if sheets.is_empty() {
            return Err(if files.contains_key("skin.xml") {
                SkinError::ModernSkin
            } else {
                SkinError::Empty
            });
        }
        let text = |file: &str| {
            files.get(file).map(|bytes| {
                // A skin edited on Windows carries a byte order mark, and U+FEFF is not
                // whitespace, so `trim` leaves it on the first line: `[Text]` stops being a
                // section header and the first `r,g,b` stops being a colour.
                let text = String::from_utf8_lossy(bytes);
                text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()
            })
        };
        let playlist = text("pledit.txt")
            .map(|text| PlaylistStyle::parse(&text))
            .unwrap_or_default();
        let vis_colors = text("viscolor.txt")
            .map(|text| config::parse_vis_colors(&text))
            .unwrap_or(config::DEFAULT_VIS_COLORS);
        let regions = text("region.txt")
            .map(|text| config::parse_regions(&text))
            .unwrap_or_default();
        Ok(Self {
            name,
            sheets,
            playlist,
            vis_colors,
            regions,
            wmp: None,
            wal: None,
        })
    }

    /// The skin Spotifast ships, drawn for it and packed as a `.wsz` like
    /// any other, so it goes through the same reader. It has every sheet,
    /// so any other skin's gaps can be filled from it.
    pub fn builtin() -> Arc<Skin> {
        BUILTIN.clone()
    }

    /// The Windows Media Player skin Spotifast ships, read as any other is.
    pub fn ribbon() -> Result<Skin, SkinError> {
        Skin::from_archive(RIBBON, RIBBON_ARCHIVE)
    }

    /// The wide sibling of [`Skin::ribbon`].
    pub fn wide() -> Result<Skin, SkinError> {
        Skin::from_archive(WIDE, WIDE_ARCHIVE)
    }

    /// A Windows Media Player skin the app ships, by its name.
    pub fn shipped(name: &str) -> Option<Result<Skin, SkinError>> {
        match name {
            RIBBON => Some(Skin::ribbon()),
            WIDE => Some(Skin::wide()),
            _ => None,
        }
    }

    /// Whether the skin brought this sheet itself.
    pub fn has(&self, sheet: Sheet) -> bool {
        self.sheets.contains_key(&sheet)
    }

    /// Whether the time display can take its blank cell and minus sign
    /// from the skin's own digits, rather than borrowing a bar of the 2.
    pub fn has_extended_digits(&self) -> bool {
        self.has(Sheet::NumsEx)
    }

    /// The bitmap for a sheet: the skin's own, or what stands in for a
    /// missing one. Balance borrows the volume sheet, whose middle the
    /// balance frames are cut from, as Winamp did; digits come from
    /// whichever digit sheet the skin has; anything else comes from the
    /// built-in skin.
    pub fn sheet(&self, sheet: Sheet) -> &Bitmap {
        if let Some(bitmap) = self.sheets.get(&sheet) {
            return bitmap;
        }
        let substitute = match sheet {
            Sheet::Balance => Sheet::Volume,
            Sheet::Numbers => Sheet::NumsEx,
            Sheet::NumsEx => Sheet::Numbers,
            other => other,
        };
        self.sheets
            .get(&substitute)
            .or_else(|| BUILTIN.sheets.get(&sheet))
            .expect("the built-in skin has every sheet")
    }

    /// The bitmap holding a sprite and the part of it the bitmap covers,
    /// or `None` when the sheet is too small to hold any of it. Winamp drew
    /// whatever was there and nothing where nothing was.
    pub fn sprite(&self, sprite: Sprite) -> Option<(&Bitmap, Sprite)> {
        let bitmap = self.sheet(sprite.sheet);
        let clipped = sprite.clipped_to(bitmap.width, bitmap.height)?;
        Some((bitmap, clipped))
    }
}

/// Whether the files make a Windows Media Player skin: a `.wms` definition
/// and no Winamp main window.
pub(crate) fn is_media_player_skin<'a>(mut names: impl Iterator<Item = &'a str> + Clone) -> bool {
    names.clone().any(|name| name.ends_with(".wms"))
        && !(names
            .clone()
            .any(|name| matches!(name, "main.bmp" | "main.png"))
            && names.any(|name| {
                matches!(
                    name,
                    "cbuttons.bmp" | "cbuttons.png" | "titlebar.bmp" | "titlebar.png"
                )
            }))
}

/// Whether a file inside a Windows Media Player skin is read: the
/// definition and the pictures it can name.
fn wanted_by_media_player(file_name: &str) -> bool {
    file_name.rsplit_once('.').is_some_and(|(_, extension)| {
        matches!(
            extension,
            "wms" | "js" | "bmp" | "png" | "gif" | "jpg" | "jpeg"
        )
    }) || file_name == "viscolor.txt"
}

/// A definition as text: UTF-8, or UTF-16 with a byte order mark, which
/// Windows editors write.
fn decode_definition(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], big: bool| {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                if big {
                    u16::from_be_bytes([pair[0], pair[1]])
                } else {
                    u16::from_le_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, false),
        [0xfe, 0xff, rest @ ..] => utf16(rest, true),
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => text.strip_prefix('\u{feff}').unwrap_or(text).to_owned(),
            // Older skins are Windows-1252; the symbols they use are the
            // same as Latin-1 where it matters (copyright lines).
            Err(_) => bytes.iter().map(|&byte| char::from(byte)).collect(),
        },
    }
}

/// Bound traversal of a selected unpacked skin folder.
pub(crate) const MAX_SKIN_DEPTH: usize = 8;

/// Whether a file inside a skin is one this reader looks at, so cursors,
/// readmes, and the equalizer's bitmaps are never inflated.
fn wanted(file_name: &str) -> bool {
    if matches!(
        file_name,
        "pledit.txt" | "viscolor.txt" | "region.txt" | "skin.xml"
    ) {
        return true;
    }
    let Some((stem, extension)) = file_name.rsplit_once('.') else {
        return false;
    };
    matches!(extension, "bmp" | "png") && Sheet::ALL.iter().any(|sheet| sheet.file_stem() == stem)
}

/// The built-in skin, drawn by `examples/default_skin.rs`.
/// The name the settings hold for [`Skin::ribbon`], which is no file in the
/// skins folder.
pub const RIBBON: &str = "Spotifast Tall";
/// The same, for [`Skin::wide`].
pub const WIDE: &str = "Spotifast Wide";
/// The skins the app ships, in the order they are listed.
pub const SHIPPED: [&str; 2] = [RIBBON, WIDE];

const BUILTIN_ARCHIVE: &[u8] = include_bytes!("../../assets/skins/spotifast.wsz");
/// Cut and packed by `examples/ribbon_skin.rs`.
const RIBBON_ARCHIVE: &[u8] = include_bytes!("../../assets/skins/spotifast-ribbon.wmz");
const WIDE_ARCHIVE: &[u8] = include_bytes!("../../assets/skins/spotifast-wide.wmz");

static BUILTIN: LazyLock<Arc<Skin>> = LazyLock::new(|| {
    Arc::new(Skin::from_archive("Spotifast", BUILTIN_ARCHIVE).expect("the built-in skin reads"))
});

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-colour PNG of the given size.
    fn png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb(color));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    fn bmp(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb(color));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Bmp).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn the_built_in_skin_holds_every_sprite_whole() {
        let skin = Skin::builtin();
        for sheet in Sheet::ALL {
            assert!(skin.has(sheet), "{} is missing", sheet.file_stem());
        }
        for (name, sprite) in sprites::ALL {
            let (_, clipped) = skin
                .sprite(*sprite)
                .unwrap_or_else(|| panic!("{name} is off the sheet"));
            assert_eq!(clipped, *sprite, "{name} is cut off");
        }
        for sprite in [
            sprites::volume_frame(27),
            sprites::balance_frame(27),
            sprites::digit(9),
            sprites::digit_ex(9),
            sprites::glyph(2, 30),
        ] {
            assert_eq!(
                skin.sprite(sprite).map(|(_, clipped)| clipped),
                Some(sprite)
            );
        }
        assert!(skin.has_extended_digits());
        assert_eq!(skin.name, "Spotifast");
    }

    #[test]
    fn the_built_in_skin_is_not_blank() {
        let skin = Skin::builtin();
        let (bitmap, sprite) = skin.sprite(sprites::PLAY).unwrap();
        let glyph = bitmap.crop(sprite).unwrap();
        let distinct: std::collections::HashSet<[u8; 4]> = (0..glyph.height)
            .flat_map(|y| (0..glyph.width).map(move |x| (x, y)))
            .filter_map(|(x, y)| glyph.pixel(x, y))
            .collect();
        assert!(distinct.len() >= 3, "the play button is a flat colour");
        let text = skin.sheet(Sheet::Text);
        let a = text.crop(font::glyph('A')).unwrap();
        let blank = text.crop(font::glyph(' ')).unwrap();
        assert_ne!(a, blank);
    }

    #[test]
    fn files_are_found_regardless_of_case_or_folder() {
        let archive = zip::write(&[
            ("Some Skin/", b"", false),
            ("Some Skin/MAIN.BMP", &png(275, 116, [1, 2, 3]), true),
            ("Some Skin/PlEdit.TXT", b"[Text]\nNormal=#123456\n", false),
            ("Some Skin/VISCOLOR.txt", b"9,8,7\n", true),
            ("Some Skin/readme.txt", b"thanks for downloading", false),
        ]);
        let skin = Skin::from_archive("Some Skin", &archive).unwrap();
        assert!(skin.has(Sheet::Main));
        assert_eq!(skin.sheet(Sheet::Main).pixel(0, 0), Some([1, 2, 3, 255]));
        assert_eq!(skin.playlist.normal, [0x12, 0x34, 0x56]);
        assert_eq!(skin.vis_colors[0], [9, 8, 7]);
        assert_eq!(skin.vis_colors[1], config::DEFAULT_VIS_COLORS[1]);
    }

    #[test]
    fn a_skin_saved_with_a_byte_order_mark_is_still_read() {
        const BOM: &[u8] = b"\xef\xbb\xbf";
        let mut pledit = BOM.to_vec();
        pledit.extend_from_slice(b"[Text]\r\nNormal=#123456\r\n");
        let mut viscolor = BOM.to_vec();
        viscolor.extend_from_slice(b"9,8,7\n1,2,3\n");

        let archive = zip::write(&[
            ("main.bmp", &png(275, 116, [1, 2, 3]), true),
            ("pledit.txt", &pledit, false),
            ("viscolor.txt", &viscolor, false),
        ]);
        let skin = Skin::from_archive("bom", &archive).unwrap();

        assert_eq!(skin.playlist.normal, [0x12, 0x34, 0x56]);
        assert_eq!(skin.vis_colors[0], [9, 8, 7]);
        assert_eq!(skin.vis_colors[1], [1, 2, 3]);
    }

    #[test]
    fn the_last_copy_of_a_repeated_file_wins() {
        let archive = zip::write(&[
            ("main.bmp", &png(275, 116, [10, 0, 0]), false),
            ("nested/Main.bmp", &png(275, 116, [0, 20, 0]), false),
        ]);
        let skin = Skin::from_archive("twice", &archive).unwrap();
        assert_eq!(skin.sheet(Sheet::Main).pixel(5, 5), Some([0, 20, 0, 255]));
    }

    #[test]
    fn a_real_bmp_decodes_whatever_it_is_called() {
        let archive = zip::write(&[("cbuttons.png", &bmp(136, 36, [4, 5, 6]), true)]);
        let skin = Skin::from_archive("bmp", &archive).unwrap();
        let sheet = skin.sheet(Sheet::CButtons);
        assert_eq!((sheet.width, sheet.height), (136, 36));
        assert_eq!(sheet.pixel(135, 35), Some([4, 5, 6, 255]));
    }

    /// Winamp's generic frame comes with the built-in skin, whole, so a
    /// skin without a `gen.bmp` still frames MilkDrop.
    #[test]
    fn a_media_player_skin_can_bring_its_own_bar_colours() {
        let definition = b"<THEME><VIEW id=\"main\" width=\"9\" height=\"9\"/></THEME>";
        let colours = "1,2,3\n".repeat(24);
        let archive = zip::write(&[
            ("a.wms", definition.as_slice(), true),
            ("viscolor.txt", colours.as_bytes(), true),
        ]);
        let skin = Skin::from_archive("a", &archive).unwrap();
        assert_eq!(skin.vis_colors[5], [1, 2, 3]);
        let archive = zip::write(&[("a.wms", definition.as_slice(), true)]);
        let skin = Skin::from_archive("a", &archive).unwrap();
        assert_eq!(skin.vis_colors, config::DEFAULT_VIS_COLORS);
    }

    #[test]
    fn the_built_in_skin_has_the_generic_frame() {
        let skin = Skin::builtin();
        let bitmap = skin.sheet(Sheet::Gen);
        assert!(bitmap.width >= 178 && bitmap.height >= 103);
        for focused in [true, false] {
            let letters = generic::letters(bitmap, focused);
            assert!(letters.iter().all(|letter| letter.width > 0));
        }
        assert!(generic::window_background(skin.sheet(Sheet::GenEx)).is_some());
    }

    #[test]
    fn missing_sheets_come_from_the_built_in_skin_or_a_stand_in() {
        let archive = zip::write(&[
            ("main.bmp", &png(275, 116, [1, 1, 1]), false),
            ("volume.bmp", &png(68, 433, [2, 2, 2]), false),
            ("numbers.bmp", &png(99, 13, [3, 3, 3]), false),
        ]);
        let skin = Skin::from_archive("sparse", &archive).unwrap();
        assert!(!skin.has(Sheet::Balance));
        assert_eq!(skin.sheet(Sheet::Balance).pixel(0, 0), Some([2, 2, 2, 255]));
        assert!(!skin.has_extended_digits());
        assert_eq!(skin.sheet(Sheet::NumsEx).pixel(0, 0), Some([3, 3, 3, 255]));
        assert_eq!(
            skin.sheet(Sheet::CButtons),
            Skin::builtin().sheet(Sheet::CButtons)
        );
        assert_eq!(skin.playlist, PlaylistStyle::default());
    }

    #[test]
    fn a_sheet_too_small_for_a_sprite_gives_what_it_has() {
        let archive = zip::write(&[
            ("posbar.bmp", &png(307, 4, [1, 1, 1]), false),
            ("volume.bmp", &png(68, 419, [2, 2, 2]), false),
        ]);
        let skin = Skin::from_archive("short", &archive).unwrap();
        let (_, track) = skin.sprite(sprites::POSITION_TRACK).unwrap();
        assert_eq!((track.width, track.height), (248, 4));
        assert!(skin.sprite(sprites::VOLUME_THUMB).is_none());
        assert!(skin.sprite(sprites::volume_frame(27)).is_some());
    }

    #[test]
    fn an_unreadable_bitmap_is_skipped_not_fatal() {
        let archive = zip::write(&[
            ("main.bmp", &png(275, 116, [1, 1, 1]), false),
            ("cbuttons.bmp", b"this is not an image", false),
        ]);
        let skin = Skin::from_archive("broken", &archive).unwrap();
        assert!(!skin.has(Sheet::CButtons));
    }

    #[test]
    fn what_is_not_a_classic_skin_is_named_as_such() {
        assert!(matches!(
            Skin::from_archive("text", b"just some text"),
            Err(SkinError::NotAnArchive)
        ));
        let modern = zip::write(&[("skin.xml", b"<WinampAbstractionLayer/>", false)]);
        assert!(matches!(
            Skin::from_archive("modern", &modern),
            Err(SkinError::ModernSkin)
        ));
        let empty = zip::write(&[("readme.txt", b"nothing here", false)]);
        assert!(matches!(
            Skin::from_archive("empty", &empty),
            Err(SkinError::Empty)
        ));
    }

    #[test]
    fn a_folder_of_bitmaps_is_a_skin_too() {
        let dir = std::env::temp_dir().join(format!("spotifast-skin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("MAIN.BMP"), png(275, 116, [7, 7, 7])).unwrap();
        std::fs::write(dir.join("readme.txt"), b"a folder skin").unwrap();
        let skin = Skin::load(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(skin.name, dir.file_name().unwrap().to_string_lossy());
        assert_eq!(skin.sheet(Sheet::Main).pixel(1, 1), Some([7, 7, 7, 255]));
    }

    #[test]
    fn a_folder_skin_is_read_from_the_folder_it_was_unpacked_into() {
        let dir = std::env::temp_dir().join(format!("spotifast-nested-{}", std::process::id()));
        let inner = dir.join("Some Skin");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("MAIN.BMP"), png(275, 116, [9, 9, 9])).unwrap();
        std::fs::write(inner.join("pledit.txt"), b"[Text]\nNormal=#010203\n").unwrap();
        let skin = Skin::load(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(skin.sheet(Sheet::Main).pixel(1, 1), Some([9, 9, 9, 255]));
        assert_eq!(skin.playlist.normal, [1, 2, 3]);
    }

    #[test]
    fn shallower_skin_files_win_across_sibling_subtrees() {
        let dir = std::env::temp_dir().join(format!("spotifast-skin-depth-{}", std::process::id()));
        for folder in ["a/nested", "b", "c"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        std::fs::write(dir.join("a/nested/main.bmp"), png(275, 116, [1, 0, 0])).unwrap();
        std::fs::write(dir.join("b/MAIN.BMP"), png(275, 116, [0, 2, 0])).unwrap();
        std::fs::write(dir.join("c/main.bmp"), png(275, 116, [0, 0, 3])).unwrap();
        let skin = Skin::load(&dir).unwrap();
        assert_eq!(skin.sheet(Sheet::Main).pixel(1, 1), Some([0, 2, 0, 255]));
        std::fs::write(dir.join("main.bmp"), png(275, 116, [4, 4, 4])).unwrap();
        let skin = Skin::load(&dir).unwrap();
        assert_eq!(skin.sheet(Sheet::Main).pixel(1, 1), Some([4, 4, 4, 255]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unpacked_skin_search_stops_at_its_depth_limit() {
        let dir = std::env::temp_dir().join(format!("spotifast-skin-limit-{}", std::process::id()));
        let mut inner = dir.clone();
        for _ in 0..=MAX_SKIN_DEPTH {
            inner = inner.join("nested");
        }
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("main.bmp"), png(275, 116, [1, 2, 3])).unwrap();
        assert!(matches!(Skin::load(&dir), Err(SkinError::Empty)));
        std::fs::write(
            inner.parent().unwrap().join("main.bmp"),
            png(275, 116, [4, 5, 6]),
        )
        .unwrap();
        let skin = Skin::load(&dir).unwrap();
        assert_eq!(skin.sheet(Sheet::Main).pixel(1, 1), Some([4, 5, 6, 255]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn unpacked_skin_search_does_not_follow_file_or_directory_links() {
        let dir = std::env::temp_dir().join(format!("spotifast-skin-links-{}", std::process::id()));
        let chosen = dir.join("chosen");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&chosen).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("main.bmp"), png(275, 116, [1, 2, 3])).unwrap();
        std::os::unix::fs::symlink(&outside, chosen.join("linked-folder")).unwrap();
        std::os::unix::fs::symlink(outside.join("main.bmp"), chosen.join("main.bmp")).unwrap();
        assert!(matches!(Skin::load(&chosen), Err(SkinError::Empty)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_is_not_there_is_an_io_error() {
        let missing = Path::new("/nonexistent/skin.wsz");
        assert!(matches!(Skin::load(missing), Err(SkinError::Io(_))));
    }

    #[test]
    fn a_windows_media_player_skin_is_told_from_a_winamp_one() {
        let definition = br##"<THEME title="Chrome"><VIEW backgroundImage="Back.BMP" transparencyColor="#FF00FF">
            <BUTTON id="play" left="2" top="3" image="play.png"/></VIEW></THEME>"##;
        let archive = zip::write(&[
            ("Chrome/chrome.wms", definition, true),
            ("Chrome/back.bmp", &bmp(120, 60, [9, 9, 9]), false),
            ("Chrome/play.png", &png(10, 10, [1, 2, 3]), false),
            ("Chrome/readme.txt", b"enjoy", false),
        ]);
        let skin = Skin::from_archive("Chrome", &archive).unwrap();
        let wmp = skin.wmp.as_ref().expect("a Windows Media Player skin");
        assert_eq!((wmp.width, wmp.height), (120, 60));
        assert_eq!(wmp.views.len(), 1);
        // The Winamp sheets still answer, from the built-in skin.
        assert_eq!(skin.sheet(Sheet::Main), Skin::builtin().sheet(Sheet::Main));
        assert!(Skin::builtin().wmp.is_none());

        // A definition with a view, but nothing Winamp-like, in UTF-16.
        let mut utf16 = vec![0xff, 0xfe];
        for unit in "<VIEW width=\"30\" height=\"20\"/>".encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        let archive = zip::write(&[("skin.wms", &utf16, false)]);
        let skin = Skin::from_archive("utf16", &archive).unwrap();
        assert_eq!(skin.wmp.as_ref().map(|wmp| wmp.width), Some(30));

        let none = zip::write(&[("skin.wms", b"no view here", false)]);
        assert!(matches!(
            Skin::from_archive("none", &none),
            Err(SkinError::NoView)
        ));
        // A Winamp main window wins over a stray definition.
        let both = zip::write(&[
            ("main.bmp", &png(275, 116, [1, 1, 1]), false),
            ("titlebar.bmp", &png(344, 87, [1, 1, 1]), false),
            ("old.wms", definition, false),
        ]);
        assert!(Skin::from_archive("both", &both).unwrap().wmp.is_none());
        // A player skin may well have a picture called main.bmp.
        let named = zip::write(&[
            ("main.bmp", &png(120, 60, [1, 1, 1]), false),
            ("skin.wms", definition, false),
        ]);
        assert!(Skin::from_archive("named", &named).unwrap().wmp.is_some());
        let both = zip::write(&[
            ("main.bmp", &png(275, 116, [1, 1, 1]), false),
            ("cbuttons.bmp", &png(136, 36, [1, 1, 1]), false),
            ("old.wms", definition, false),
        ]);
        assert!(Skin::from_archive("both", &both).unwrap().wmp.is_none());
    }

    #[test]
    fn a_zip_is_listed_as_the_kind_of_skin_it_holds() {
        let root = std::env::temp_dir().join(format!("spotifast-kinds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let player = zip::write(&[
            (
                "Chrome/chrome.wms",
                br#"<VIEW width="30" height="20"/>"#.as_slice(),
                true,
            ),
            ("Chrome/back.png", &png(30, 20, [9, 9, 9]), false),
        ]);
        let winamp = zip::write(&[("main.bmp", &bmp(275, 116, [1, 1, 1]), false)]);
        std::fs::write(root.join("chrome.zip"), player).unwrap();
        std::fs::write(root.join("classic.zip"), winamp).unwrap();
        std::fs::write(root.join("broken.zip"), b"not an archive").unwrap();
        let listed = crate::winamp::list_skins(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let kind = |name: &str| {
            listed
                .iter()
                .find(|choice| choice.name == name)
                .map(|c| c.kind)
        };
        assert_eq!(
            kind("chrome.zip"),
            Some(crate::winamp::SkinKind::WindowsMediaPlayer)
        );
        assert_eq!(kind("classic.zip"), Some(crate::winamp::SkinKind::Winamp));
        assert_eq!(kind("broken.zip"), Some(crate::winamp::SkinKind::Winamp));
    }

    #[test]
    fn a_picture_too_big_for_a_texture_is_not_decoded() {
        assert!(Bitmap::decode(&png(MAX_BITMAP_SIDE, 1, [1, 2, 3])).is_some());
        assert!(Bitmap::decode(&png(MAX_BITMAP_SIDE + 1, 1, [1, 2, 3])).is_none());
        assert!(Bitmap::decode(&png(1, MAX_BITMAP_SIDE + 1, [1, 2, 3])).is_none());
    }

    #[test]
    fn an_unpacked_windows_media_player_skin_is_listed_and_read() {
        // A folder of its own to list, not the whole temporary directory.
        let root = std::env::temp_dir().join(format!("spotifast-wmp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("player");
        std::fs::create_dir_all(dir.join("art")).unwrap();
        std::fs::write(
            dir.join("a.wms"),
            br#"<VIEW backgroundImage="art\bg.png"/>"#,
        )
        .unwrap();
        std::fs::write(dir.join("art/bg.png"), png(40, 30, [3, 3, 3])).unwrap();
        let listed = crate::winamp::list_skins(&root);
        let skin = Skin::load(&dir).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path, dir);
        assert_eq!(listed[0].kind, crate::winamp::SkinKind::WindowsMediaPlayer);
        assert_eq!(skin.wmp.as_ref().map(|wmp| wmp.height), Some(30));
    }

    /// Loads every skin in `$SPOTIFAST_SKIN_SAMPLES`, when set, to check
    /// the reader against real files without shipping any.
    #[test]
    fn sample_skins_load() {
        let Ok(dir) = std::env::var("SPOTIFAST_SKIN_SAMPLES") else {
            return;
        };
        let mut seen = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "wsz") {
                continue;
            }
            let skin =
                Skin::load(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            assert!(
                skin.has(Sheet::Main),
                "{} has no main window",
                path.display()
            );
            for (_, sprite) in sprites::ALL {
                let _ = skin.sprite(*sprite);
            }
            seen += 1;
        }
        assert!(seen > 0, "no .wsz files in the samples folder");
    }
}
