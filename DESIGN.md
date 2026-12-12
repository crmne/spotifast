# Design

## Native app theme: Liquid (Nov 16, 2026)

Woofer is not a Spotify look-alike. Its idea is a room the record lights,
with glass floating in it. The page is the room, the controls are panes of
glass held over it, and the playing record is the light.

Three ideas carry the whole app:

1. **The record is the room.** The window's background is the playing
   cover itself, blurred (256 × 128) and laid over a square "wall" that
   overhangs the window, under a veil of the window colour (`veil`). A new
   record crossfades in over 0.9 s. With no artwork, a quiet 3 × 3 glow of
   the accent pools in the top corners instead. There are no flat boxes and
   no full-bleed bars (`src/ui/backdrop.rs`).
2. **Glass floats; the page scrolls beneath it.** The sidebar, the queue
   and lyrics panes, the top navigation, and the player dock are separate
   panes of glass: a soft shadow, a translucent fill (`glass`), and a lit
   one-pixel `rim`. egui cannot blur live content, so legibility comes from
   the room already being a blur and from the page **dissolving** back into
   the room wherever glass floats over it (under the navigation once the
   page scrolls, and always under the dock).
3. **Ink, not colour, for action.** Primary buttons are filled with the
   text colour and carry `on_text` ink, so they sit well on any record. The
   accent is kept for state: on, current, playing, focused.

The playing cover also sets the accent, normalized for contrast. Light
theme (porcelain, milk glass) mirrors every token with equal legibility.
The stage is always dark, whatever the theme.

## Native app color palette

| Token | Dark | Light | Use |
| --- | --- | --- | --- |
| `window` | `#0a0a0d` | `#f2f2f5` | the room's base; the veil's colour |
| `veil` | `window` at 65% | `window` at 69% | over the room's artwork, scaled by how much of it shows |
| `glass` | `rgba(20,20,26,.49)` | white 60% | every floating pane |
| `rim` | white 10% | white 84% | the lit edge of glass, menus, dialogs |
| `panel` | `#18181d` | `#fbfbfd` | opaque fill where glass cannot work |
| `overlay` | `#26262d` | `#ffffff` | menus, dialogs, toasts |
| `hairline` | white 6% | black 6% | between rows; section cards' edge |
| `surface` | white 6% | black 5% | inset fields, chips, tonal buttons |
| `surface_hover` | white 11% | black 8% | hover on rows and controls |
| `surface_active` | white 16% | black 12% | selected rows, pressed, segment thumb |
| `text` | `#f5f5f7` | `#16161d` | primary ink; the fill of primary buttons |
| `on_text` | `#0b0b0f` | white | ink on a `text`-filled control |
| `secondary` | white 67% | black 66% | secondary ink |
| `dim` | white 49% | black 54% | quietest ink, never below 4.5:1 |
| `accent` | `#a9b2ff` periwinkle | `#4b4fd8` | state only; replaced by the artwork accent while playing |

Inks are veils of white (or black) rather than fixed greys, so they take on
the record's colour through the glass. On artwork (spotlight, top result,
artist banner) type is `ON_ART` (`#f7f7f9`) and `ON_ART_QUIET` over a
black veil, whatever the theme.

The artwork accent is the cover's dominant colour, saturated to at least
45%. In dark mode it is lifted toward white until it reaches 0.35 relative
luminance; in light mode it is pressed toward black until it is at most
0.18. Neutrals lean slightly cool. There is no orange and no brand green.

## Native app iconography

- One set: Phosphor, MIT, vendored as SVGs in `assets/icons`. Outlines use
  the **bold** weight; playback controls, hearts, and the active navigation
  item use the **fill** weight (`Icon::filled()`).
- Icons are 16–18 in rows and toolbars, 20 for skip, 28 for play and pause.

## Native app typography

- One family (the embedded Inter). Weights and tracking carry hierarchy.
- Display type is bold and set tight: `theme::tracking(size)` takes letter
  spacing negative as the size grows (`title`, `title_galley`).
- Scale: 84 artist names, 56 collection titles (fitted down to 24), 38 page
  titles, 22 section titles, 20 pane titles, 14 body, 13 secondary, 12
  captions and column labels.
- Durations, counts, and positions use tabular figures.

## Native app components

- **Radii are concentric**: panes 20 (`RADIUS_PANE`), dock 24, spotlight
  28, controls 12 (`RADIUS`), small 8. Section cards in Settings and Plugins
  take the pane radius with a hairline.
- **Buttons**: `icon_pill` (44 tall, primary at least 124 wide) is
  ink-filled for the primary action and tonal otherwise; `round_icon` is a
  44 tonal circle; `glass_button` is a round pane of glass for the
  navigation; `icon_button` grows a hover disc and presses to 90%.
- **Cards**: no tile behind them. The cover rests on a shadow, rises 4
  points on hover, and fades in a white play button. Round cards centre
  their text.
- **Shelves** have no scrollbar. Glass paddles appear under the pointer
  and glide 80% of a view over 340 ms.
- **Rows**: hover fills `surface_hover`. Rows without covers are divided by
  hairlines; numbers are dim medium; covers 40.
- **Sliders** have no knob: the bar swells from 4 to 7 under the pointer
  and warms to the accent.
- **Switches**: 44 × 26 with a shadowed knob, accent when on.
- **Menus**: 30-point rows, `overlay` with a rim and a deep shadow,
  hairline separators.
- **Focus**: 2px accent outline on every interactive element.

## Native app layout

- The room → the page, scrolling the full height of the window → floating
  glass: the sidebar (left), the navigation (top: back and forward glass
  buttons, a centred glass search field, the avatar), the queue and lyrics
  panes (right), and the dock (bottom). Panes stand 8 points apart
  (`PANE_GAP`).
- **The dock** floats 12 points off the foot of the page, 72 tall, at most
  1040 wide and centred. It holds the cover (which opens the stage), title,
  artist, and heart; the transport at its centre with the times either
  side; then the stage, lyrics, queue, devices, and volume. Progress runs
  along its floor. Narrow windows drop the extras in tiers.
- Page content has 36-point side margins (16 when narrow), starts below the
  navigation, and ends clear of the dock.
- **Home**: the date and a 38 greeting; a spotlight card (the playing or
  last played record on a blur of its own art, a live equaliser eyebrow, a
  large white title, ink pills); shortcut tiles (Liked Songs and five recent
  playlists); a chart of top songs with large numerals; then the shelves.
- **Collections** (album, playlist, Liked Songs, show): a blur of the art
  washes the head of the page, the cover stands at 232 on a deep shadow,
  and the kind, fitted title, description, and byline rise from its foot.
  Liked Songs, having no cover, washes with `#5038c8`.
- **Artists** with a banner get it full-bleed from the top of the window,
  320–480 tall, under the navigation; the name stands up to 84 on a shade,
  and the banner's foot dissolves into the room under the actions.
- **Search** before typing: a 38 title, recent searches as chips, and a
  poster grid of your artists that rise on hover. The top result is a card
  on a blur of its art with a white play button.

### The stage (full-screen player)

- Opens from the dock's cover, the expand button, or F; Esc, F, or the
  chevron put it away. It rises into place over 340 ms.
- The lights go down whatever the theme: the cover's blur fills the room
  under a dark veil. The cover stands large (radius 20) with the controls
  beneath it, and swells while the song plays and settles back on pause.
  The words follow the song beside it (up to 760 wide); with no lyrics the
  words column glides away and the cover takes the centre.

### Lyrics

- Every line is bold, so nothing reflows as the song moves on. The line in
  hand is full ink; the others recede by distance from it (46%, 36%, 28%),
  the same before and after they are sung. Unsynced lyrics read evenly.
- Lines are 21 in the side pane with tracking; translations echo beneath
  in medium 13.5. A line lights up over 280 ms.

### Motion

- Pages fade up and rise 16 points over 260 ms when they change.
- Glass buttons and icon buttons press to 90%; hover discs fade in.
- Cards lift 4 points on hover; shelves glide over 340 ms.
- The room crossfades records over 0.9 s; the stage rises over 340 ms.

### Superseded: Ambient (Nov 14, 2026)

The record's colour washed the top of a flat canvas; the sidebar, side
panels, and a bottom capsule bar were opaque panes; artwork cards were a
flat mix of the cover's colour. Replaced two days later: it still read as a
grid of boxes, with no depth and nothing that felt made rather than laid
out.

### Superseded: the listening room (Nov 14, 2026)

Islands on a warm canvas with an apricot signature and a floating bottom
player. Rejected the same day: it still read as Spotify, and the orange and
thin outline icons looked cheap.

### Superseded: minimal listening layout (Oct 5, 2026)

Kept for history; the listening room above replaces its palette and green accent.


- Near-neutral monochrome surfaces. Green marks playing, selected, focused,
  and primary actions; artwork supplies the remaining colour.
- Sidebar: Woofer wordmark, Home, Search, Plugins, then the library. One
  library selector replaces the wrapped row of category chips.
- Header: history, a search field, and an account menu. Settings, shortcuts,
  and updates share that menu. Search contracts when side panels open.
- Home: at most four shortcuts with inset covers and no resting tile fill,
  then Recently played before discovery. Hover controls reserve their space.
- Content has 32-point horizontal margins. Shelves keep visible scrollbars
  when needed; covers carry a fine outline instead of a large shadow.
- Album-art tint is optional and subdued to 18% in page headers. Turning it
  off removes all page tint, including Liked Songs.
- No new Winamp skin or MilkDrop surfaces. BoringNotch uses macOS Now Playing
  rather than another overlay inside Woofer.

### Search top artist result (Oct 6, 2026)

- Only the top artist result in Search's All view has a blurred background.
  It fills its column at 232 points high; regular artist shelves and grids
  retain their round portraits and compact cover-and-title layout.
- A sharp 96-point round portrait sits above the name. The background uses
  the artist header when available, falling back to the portrait because
  Spotify's Web API and current librespot models expose no separate header.
  Theme-aware overlays keep the name and Artist caption legible.
- Play appears on hover or keyboard focus, with a separate hit area from
  opening the artist page. Focus uses the app's green outline.
- Blurred images are prepared off the frame loop, share cached source
  downloads, and follow the artwork cache's eviction rules.

## Native app motion

- Energy: quiet but alive. 140–280 ms ease-out for hover, press, and state
  fills; the room's crossfade and the stage's rise are the showpieces.
- No entrance staggering, no parallax, no bounce.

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
Guide prose remains at 65–75ch with `text-wrap: pretty`. The hero is a
deliberately tilted screenshot and the content rhythm alternates between
full-width image bands and simple signal rows rather than nested cards.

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
