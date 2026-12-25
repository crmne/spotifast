# Design

## Desktop player, December 2026

Woofer is a shelf of record sleeves. Every surface takes one real colour
from the artwork it belongs to, the artwork melts into that colour, and the
type is set straight on it. HearHere and Apple Music are the references; the
sign-in poster's sine-wave print is the part that is ours, and it returns
wherever there is no artwork.

### Colour

- `Palette::toned(hue, depth)` is the only source of coloured surfaces. The
  hue comes from artwork; lightness comes from the depth, through OKLCH, so
  ink reads the same on every record. A test holds every hue to 4.5:1.
- `Depth::Quiet` is for pages without a colour of their own (Home, Library,
  Search, Settings, Plugins): nearly neutral, with a trace of what is
  playing. `Depth::Room` is for playlists, albums, artists, podcasts, Top
  songs, the queue page, the side sheets and the full player.
  `Depth::Raised` is for what floats: the player and the sleeves.
- **The player always wears the playing record's colour. The page wears
  what you are looking at.**
- Dark yellows lean to amber, because deep yellow reads as olive.
- Colour is voted for by hue, so a little sky outweighs a lot of fog. A
  cover with no colour gives a grey page.
- Green is for Liked Songs, the sign-in poster, and nothing playing.
- Colours that arrive late ease in over 400 ms.

### Artwork

- Artwork melts (`widgets::paint_melt`); it is not boxed. Sleeves melt
  downward, features and tiles to the right, rooms both ways.
- Whatever has no artwork gets a print (`theme::paint_print`): fine sine
  lines whose frequencies come from its name, so no two match.
- Small covers in rows are square with soft corners. People are round.

### Layout

- There is no permanent sidebar. The library is a page, and also a sheet
  that opens beside the page (Ctrl+B). Carrying a song to the window's left
  edge brings the sheet out to take it.
- Navigation is three floating pills, 46 tall: history on the left; Home,
  Library and search in the centre; the account on the right. Content runs
  beneath and dissolves under them. A narrow window drops Library, then
  Home, from the centre pill; the account menu always holds both.
- The player is one pill, 68 tall, up to 860 wide, 14 above the foot of the
  window. It reads as a sentence: what you can do, what is on, what goes
  with it. Side sheets never move it. Lists dissolve beneath it and keep
  108 points clear.
- A room of 860 × 560 or more splits. The artwork bleeds off the window's
  corner and the title stands at its foot, while the list scrolls beside
  it. Smaller rooms stack the two and scroll them together.
- Page margins are 40, or 20 below 560 points. Settings and Plugins keep to
  a 760-point column.

### Type

- Figtree everywhere, with Inter behind it for Greek and Cyrillic. Display
  type is set 2.2% tight from 18 points up.
- Room titles are bold, up to 60, in the page's own tint, on at most two
  lines. A title steps down before it breaks inside a word.
- Page titles are 40, sections 22, rows 14 to 15, metadata 13 to 14.
- Sentence case throughout. Never small, widely tracked capitals.

### Components

- **Seek line.** A sine wave as far as the song has played, a flat rail
  after it. It lies flat when the song pauses. The player and the full
  player share it.
- **Play pill.** Wide rather than round, in the page's lightest ink: 68 × 44
  on sleeves and in the player, 116 × 72 in the full player. It is the one
  filled control on a surface.
- **Sleeve** (`widgets::card`). Artwork over its own colour, name inside.
  The play pill fades in on hover without moving its neighbours, and
  pauses when the sleeve is what is playing.
- **Feature** (`widgets::feature`). A sleeve on its side and two places
  wide: the last thing played, and the top search result.
- **Track row.** Cover first, and a click on it plays. Numbers show only
  where covers do not. Sorting is one menu over the list, not a header row.
- **Menus.** Anything that stands for a song, playlist, album, artist or
  podcast answers a right click with the same menu its "…" opens. A menu and
  its submenus take the colour of the surface they open over.
- **Toasts.** What removes something from the library offers Undo, and stays
  for eight seconds.
- **Tooltips** name the control and, in brackets, its shortcut.
- **Chips** (`theme::chip`). One treatment for the navigation, tabs and
  history: a tonal ground fades in, and the chosen one keeps it.
- Corners are concentric: 26 on sheets, 22 on sleeves and tiles, 14 on
  rows and fields, and full rounds on pills.

### Side sheets

- The library, the queue and the lyrics share one head: the name at 22, then
  its controls from the right. Lists dissolve under the head as they scroll,
  and the scroll bar has a 9-point lane so it never crosses a row.
- **Library.** Four kinds sit side by side; the chosen one opens to show its
  name and the rest are icons. Rows are 58 tall with a 44 cover and two
  lines. Liked Songs wears its own green print.
- **Queue.** The playing song crowns the sheet: its artwork runs to the
  edges and melts into the list's ground. Clicking it opens the full player.

### The full player

- Opens from the player's cover or F; Esc, F or the chevron put it away. It
  rises into place over 340 ms and is dark in either theme.
- The artwork bleeds off the top left corner into one deep field. The song
  and its controls stand at the foot of it and the words run beside them.
  Without words, the song glides to the middle.
- Under the transport, 48 bars are both the audio meter and the volume. They
  rise with the sound, low notes first, and the volume lights that share of
  them. They rest as dots, and stay there while another device plays. The
  devices and the queue stand at the end of that row, and the song's menu
  beside its heart.
- Once it covers the window, nothing underneath is drawn.

### Lyrics

- Every line is bold, so nothing reflows as the song moves on. The line in
  hand is full ink; the others recede by distance (46%, 36%, 28%).
- Lines are 24 in the side sheet, and 28 to 46 in the full player.
- Scrolling by hand pauses tracking. Follow recentres the current line.

### Artwork

- Artwork that runs to an edge is drawn 5% larger than its frame, so a border
  printed on the sleeve never shows as a line. Small covers in rows stay whole.

### Motion

- Presses give at once, hovers fade over 120 ms, sleeves swell over 240 ms.
- A new page fades in over 240 ms and is legible from its first frame.

## Marketing-site direction

The docs and landing site translate Woofer's speed and trust into a more
playful, music-led register. The physical scene is a listener at a desk with
headphones on, a low lamp, and one song moving between the laptop and a
speaker. The site should feel like a hand-made record sleeve pinned beside
that desk: confident type, real product screenshots, a few bright notes, and
room to breathe.

### Site palette

The site keeps a dark-first canvas but carries more colour than the app. Use
OKLCH tokens so the light theme can mirror the same relationships without
losing contrast.

| Token | Dark | Light | Use |
| --- | --- | --- | --- |
| `--site-bg` | `oklch(0.14 0.018 150)` | `oklch(0.97 0 0)` | page canvas |
| `--site-panel` | `oklch(0.20 0.022 150)` | `oklch(0.93 0.018 150)` | section bands |
| `--site-ink` | `oklch(0.97 0 0)` | `oklch(0.20 0.025 150)` | body and headings |
| `--site-muted` | `oklch(0.78 0.02 145)` | `oklch(0.36 0.025 150)` | supporting copy |
| `--site-lime` | `oklch(0.86 0.20 134)` | `oklch(0.48 0.16 145)` | primary action, active notes |
| `--site-coral` | `oklch(0.73 0.17 35)` | `oklch(0.56 0.16 35)` | lyric-led accent |
| `--site-lilac` | `oklch(0.78 0.12 288)` | `oklch(0.55 0.11 288)` | secondary accent |

Lime remains the action colour. Coral and lilac are small, semantic notes for
the music-led story; they should not become a rainbow UI or compete with
download and navigation. Never use gradient text, decorative grid overlays,
or a repeated card matrix.

### Site type and layout

The landing page uses a rounded display face for short, memorable phrases and
an accessible humanist sans for prose. Headings use `clamp()` with a 6rem
ceiling, `text-wrap: balance`, and letter-spacing no tighter than `-0.04em`.
Guide prose remains at 65–75ch with `text-wrap: pretty`. The hero shows the current Home screen at desktop size. Alternate the placement of screenshots and copy in the sections
below it. Label sample content and development builds in the captions.

The docs keep the familiar VitePress navigation pattern: local search, a
collapsible sidebar, breadcrumbs on mobile, and a dark/light appearance
toggle. The established public page URLs are preserved while source files
stay grouped in `_guide/` and `_reference/` until the docs workflow migrates.

### Site motion and inclusion

Motion is limited to a small hero reveal, image tilt, and button lift. Every
transition has a `prefers-reduced-motion: reduce` path that removes movement.
Focus rings use the lime token with a visible offset, links keep underlines,
and muted copy stays above 4.5:1 contrast in both themes. All screenshot
captions describe what a listener can learn from the image; they do not claim
an account state that a visitor cannot verify.
