# Monke design: Night leaves

The second look of Monke, with the layout of a game launcher: violet-grey
chrome, large banana leaves at night behind the pages and one violet accent. `DESIGN.md` describes
the first look (black and yellow) and stays for projects that use it.

Sizes are `dp` for the app; read them as `px` on the web. Text sizes are `sp`.
If this file and the code differ, the code is right.

## 1. The look in short

- **Chrome around a scene.** Top bar and rail are one flat violet-grey frame.
  The page lies in it with a rounded top left corner, over dark leaves.
- **The rail holds the clients, the top bar holds the pages.** Any client is one
  tap away from every page.
- **Violet means "press this" or "you are here".** States keep their own
  colours. Yellow is only for the logo.
- **Depth is lightness, not lines.** A part on top is a step lighter. No borders,
  no shadows, no glow, no blur.
- **The scene is the only decoration.** It is a still picture. Everything on it
  is plain and quiet.

## 2. What the person using it needs

Taken from feedback on the app, not from interviews.

| Need | What the design does |
| --- | --- |
| See at a glance which client is in trouble | Dot on the rail tile, state word in its colour |
| Act without looking for the button | Every action is a visible button in a fixed place, no menus |
| Fit six clients on one landscape phone screen | Three columns, meters and Start in the top bar |
| Read every word | Text shrinks before it would be cut off (`FitText`) |
| A phone that is not slowed down by its own tool | Still background, flat fills, short motion, no blur |
| Not lose an account by a wrong tap | Second tap for everything that destroys something |

## 3. Colours

| Name | Hex | Use |
| --- | --- | --- |
| `Night` | `#0D0B22` | page background |
| `Chrome` | `#2B283E` | top bar, rail, panels, cards |
| `Raised` | `#3C394D` | buttons, fields, segmented control, switch off |
| `Tile` | `#363349` | client tile on the rail |
| `Pill` | `#322F44` | status pills in the top bar |
| `Chosen` | `#352E5D` | chosen row in a list |
| `ChosenHigh` | `#51468A` | chosen segment, chosen client tile |
| `Accent` | `#6B4BFF` | main button, switch on, cursor |
| `AccentDeep` | `#4932B3` | right end of the main button's gradient |
| `AccentSoft` | `#A9A9FF` | underline of the page tab, bar of a chosen row, icons on `Chosen` |
| `Fg` | `#FFFFFF` | titles, names, buttons |
| `Fg2` | `#CFCCDD` | tabs and rows not chosen |
| `Fg3` | `#A9A6BA` | descriptions, units, captions |
| `Ok` | `#45D483` | in the game |
| `Info` | `#7CC4FF` | on its way |
| `Warn` | `#FFB35C` | needs attention soon |
| `Err` | `#FF8D95` | problem, and text of buttons that destroy something |
| `ErrBack` | `#4A2B40` | fill of Stop |

Panels are `Chrome` at 95 % so the scene stays a hint behind them. The person can
choose another accent in Settings; `AccentDeep`, `AccentSoft`, `Chosen` and
`ChosenHigh` are computed from it.

States are sorted as in `DESIGN.md`: Ok, Moving, Bad, Idle (`Fg3`). A colour never
stands alone, there is always a word.

## 4. Type

The system font (Roboto) for everything. Hierarchy comes from size and weight.

| Name | Size / weight | Use |
| --- | --- | --- |
| Page title | 23 / 700, spacing -0.3 | "4 of 5 in game" |
| Panel title | 18 / 700 | opened client |
| Tab | 14 / 600 | pages in the top bar |
| Body | 13 / 600–700 | names, setting labels, buttons |
| Small | 12 / 400–600 | states, descriptions |
| Micro | 11 / 400 | times, packages |

Sentence case, no all-caps, no monospace.

## 5. Shape and spacing

- **Radius:** page corner 14, panels and cards 12, buttons, fields and tiles 10–11,
  small buttons and pictures 8.
- **Gaps:** 4 inside a stack of small buttons, 7 between buttons, 9 between cards,
  10 between panels.
- **Heights:** top bar 46, rail tile 40, button 34, button on a card 26, list row
  38 (44 with a second line).

## 6. Layout

```
┌────┬──────────────────────────────────────────────────────────┐
│logo│ Clients  Client Cloner  Activity  Settings   RAM… 1h Stop│ 46
├────┼──────────────────────────────────────────────────────────┤
│ A ●│ 4 of 5 in game      Open all  Close all  Scan  Log out all│
│ B ●│ ┌───────────────┐ ┌───────────────┐ ┌───────────────┐    │
│ C ●│ │picture │ btns │ │               │ │               │    │
│ D ●│ └───────────────┘ └───────────────┘ └───────────────┘    │
│ …  │                 dark banana leaves                        │
└────┴──────────────────────────────────────────────────────────┘
 54
```

| Width | Frame | Cards |
| --- | --- | --- |
| 900 and up | top bar with words, rail | three columns from five clients on, else two |
| 600–899 | the meters move from the top bar into the page | two |
| under 600 | top: logo, time, Start or Stop; clients as a row of tiles; pages in a bottom bar | one |

- The title of a page is its answer. Page actions stand at the right of it.
- **Two-pane pages** (Settings, Client Cloner): a list of 200–236 left, its content
  right. On a narrow screen the list becomes a wrapping row above the content.

## 7. Parts

| Part | Normal | Pressed | Disabled | Busy |
| --- | --- | --- | --- | --- |
| Main button | gradient `Accent` to `AccentDeep`, white | 97 % size, lighter | 38 % | spinner for the icon, "Starting…" |
| Button | `Raised` | 97 % size, one step lighter | 38 % | spinner for the icon |
| Destroying button | `Raised`, text `Err` | same | 38 % | spinner for the icon |
| Quiet button | no fill, `Fg2` | `Raised` | 38 % | spinner for the icon |
| Page tab | `Fg2` | `Fg` | | |
| Chosen page tab | `Fg`, 2 high line under it | | | |
| Client tile | `Tile`, letter, dot | `Raised` | closed: letter `Fg3` | |
| Segment | `Fg2` on `Raised` | `Fg` | 38 % | |
| Chosen segment | `Fg` on `ChosenHigh` | | | |

- One main button per page, and one on each card.
- **Ask twice:** the first tap changes the label to "Sure?" (or what will happen:
  "Uninstall?") for 3 seconds, the second does it.
- **Card:** picture, name, state, time, app and package at the left; all buttons at
  the right. A countdown drains along the lower edge of the picture.
- **Opened client:** a fixed panel over the page. The rail stays usable and
  switches between clients, X returns to the cards.
- **Setting row:** bold label with one line under it, control at the right.
- **Banner:** a `Chrome` panel with an icon in its colour, what happened, what to
  do, and the button that does it.
- **Empty page:** what belongs here and the button that starts it.
- Everything that can be tapped is at least 34 high, on cards 26 with a gap of 4.
  Icons without a word have a name for screen readers.

## 8. The scene

Eight large banana leaves reach in from the corners over a soft violet light
(`#2C1F66` in the upper middle to `#0D0A22`). Leaves `#150F33` to `#1F1748`, ribs
and veins `#231B4D` to `#30256A`, a few slits along the edge. The middle stays
empty, because that is where the content is.

Drawn once by code into a bitmap of half the page's size and scaled up: no image
file and no work per frame. It does not move, and Settings can replace it with
plain `Night`.

## 9. Motion and speed

- A press answers in the same frame (size and shade); it never waits for the phone.
- Colour and underline 120 ms, opened client fades in 140 ms, nothing longer.
- Motion only answers a tap. Only spinners, countdowns and live pictures move alone.
- No blur and no shadow. State that changes each second (time, countdown) is read
  as late as possible, so a tick redraws one line and not the page.
- Follows Android's "remove animations".

## 10. Words

| Instead of | Write |
| --- | --- |
| Submit, OK | the action: "Build and install 3" |
| Are you sure? | "Uninstall?" |
| Error, failed | what happened and what to do: "Not enough space. Free 400 MB and try again." |
| No data | the next step: "Sign in to Roblox in a client and Monke adds it here." |

The same word for the same thing in the button, its spinner and its message. No
technical names where a plain one exists.

## 11. Tokens to paste

```css
:root {
  --night: #0d0b22;  --chrome: #2b283e;  --raised: #3c394d;  --tile: #363349;  --pill: #322f44;
  --chosen: #352e5d;  --chosen-high: #51468a;
  --accent: #6b4bff;  --accent-deep: #4932b3;  --accent-soft: #a9a9ff;
  --fg: #fff;  --fg2: #cfccdd;  --fg3: #a9a6ba;
  --ok: #45d483;  --info: #7cc4ff;  --warn: #ffb35c;  --err: #ff8d95;  --err-back: #4a2b40;
  --r-page: 14px;  --r-panel: 12px;  --r-button: 10px;  --r-small: 8px;
  color-scheme: dark;
}
```
