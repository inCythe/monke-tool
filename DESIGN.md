# Monke design

How the Monke app looks, written so another project can copy it. Sizes are in
`dp` for the app; read them as `px` on the web and as offset pixels in Roblox.
Text sizes are `sp`, read the same way.

Source: `android/app/src/main/java/com/monke/tool/Theme.kt` (values),
`Widgets.kt` (parts), `ClientsUi.kt` (cards), `ClientView.kt` (window). The web dashboard's `style.css`
uses the same colours. If this file and the code differ, the code is right.

## 1. The look in short

- Dark, flat and dense: a control panel you glance at, not a marketing page.
- Depth comes from slightly lighter greys and 1 px lines. No shadows, except
  under the floating window; no gradients, no glass.
- One yellow. It means brand, main action, or "you are here". It never means a
  state.
- State is a coloured line under the picture (a small dot in lists) plus a plain
  word. No filled pills.
- Only problems get coloured text. When all is well, the screen is grey.
- The thing itself comes first: a picture of each client, with a few lines about
  it below.
- No text is ever cut off: a line that is too long gets smaller (`FitText`).

## 2. Colours

| Name | Hex | Use |
| --- | --- | --- |
| `Ground` | `#14161A` | page background, inside of text fields |
| `Surface1` | `#181B20` | sidebar, top and bottom bar, labels on a picture |
| `Surface2` | `#1B1E24` | cards and lists |
| `Surface3` | `#242830` | buttons, selected menu item, toast |
| `Surface4` | `#2C313B` | selected tab or filter, meter and switch track, hover (web) |
| `Line` | `#2B3038` | card borders, dividers |
| `LineStrong` | `#3D4450` | text field borders, edge of floating things |
| `Fg` | `#ECEEF2` | main text |
| `Fg2` | `#B9C0CC` | secondary text, unselected menu items |
| `Fg3` | `#97A0AF` | hints, units, captions, unselected icons |
| `Accent` | `#F2C744` | brand, main action, selected icon, switch on, cursor |
| `OnAccent` | `#1D1804` | text and icons on `Accent` |
| `Ok` | `#35C27E` | fine |
| `Info` | `#5B9DF5` | on its way |
| `Warn` | `#F08C2E` | needs attention soon |
| `Err` | `#FF6B6B` | problem, and buttons that destroy something |
| `Idle` | `#6D7686` | off on purpose; dots only, too dim for text |

Lowest text contrast in use: `Fg3` on `Surface4` 4.9:1, `Err` on `Surface4`
4.7:1. `Idle` is 3.6:1 on a card, so it stays a dot next to `Fg` text.

### States

Sort every state of your app into one of four, and colour only by that:

| Tone | Dot | Text | In Monke |
| --- | --- | --- | --- |
| Ok | `Ok` | `Fg` | In game |
| Moving | `Info` | `Fg` | Launching, Restarting, Starting, Teleporting |
| Bad | `Err` | `Err` | Disconnected, Locked, Banned; Offline while it should run |
| Idle | `Idle` | `Fg` | Closed or opened by hand; Offline while monitoring is off |

An unknown state counts as Bad. `Warn` is for a detail inside a working item,
such as "No executor, 80s". Meters: `Ok`, from 75 % `Warn`, from 90 % `Err`.

## 3. Type

| Name | Size | Use |
| --- | --- | --- |
| `METRIC` | 21 | big number in a tile, web only (display face, bold) |
| `TITLE` | 18 | page title (display face, bold) |
| `SUBTITLE` | 15 | section title, client letter (display face, bold) |
| `BODY` | 13 | names, setting labels, buttons |
| `META` | 12 | state, subtitles, times |
| `MICRO` | 11 | captions, units, small buttons |

- **Display face:** condensed bold. Android `sans-serif-condensed`; web
  `Bahnschrift, "DIN Alternate", …`. Only for titles, numbers and the logo.
- **Text face:** the system font. Android Roboto; web `Segoe UI Variable Text`.
- Weights: names and the main button 600, other buttons 500, the rest 400.
- The web dashboard is one step larger (14 px base), as it is read on a monitor.
- Sentence case everywhere. No all-caps labels.

## 4. Shape and spacing

- **Radius:** cards 10, buttons and fields 8, labels on a picture 6, logo tile
  30 % of its size.
- **Lines:** always 1.
- **Card padding:** 14; lists and picture cards 0, their parts have their own.
- **List row:** 16 at the sides, 7 above and below.
- **Setting row:** 14 at the sides, 10 above and below.
- **Gaps:** 4 between small buttons, 8 between large ones, 10–14 between
  blocks, 12 between buttons and the state next to them.
- **Page:** 18 at the sides (12 on a phone), at most 1180 wide, centred.

## 5. Parts

**Logo.** Yellow tile with a bold dark letter: radius 0.3 × size, letter 0.58 ×
size. 26 in the sidebar with the name (18, bold) after a gap of 10. Another
project keeps the tile and changes the letter.

**Buttons**

| Kind | Height | Fill | Text | Icon | Use |
| --- | --- | --- | --- | --- | --- |
| Main | 40 | `Accent` | `OnAccent`, 13 / 600 | 16 | one per page |
| Main, to stop | 40 | `Surface3` | `Err`, 13 / 600 | 16 | same button while running |
| Normal | 36 | `Surface3` | `Fg`, 13 / 500 | 15 | page actions |
| Icon | 32 × 32 | none; on a picture `Ground` at 90 % | none, read out | 15 | actions on a card or window |

- No border in the app. The web adds a 1 px `LineStrong` border and uses radius 7.
- Icon + short verb: Open, Close, Rejoin, Recheck, Log out. Only an icon where
  space is short, with the verb for screen readers and as a label elsewhere.
- At most two actions on a card. The rest is behind three dots: `Surface3`, 1 px
  `LineStrong`, radius 10, lines 38 high.
- Destructive: same fill, text and icon in `Err`.
- Busy: a spinner replaces the icon; the label stays, or says "Starting…".
- Disabled: 40–45 % opacity.
- **Ask twice:** the first tap turns the label into "Sure?" (large buttons: "Tap
  again") in `Err` for 3 seconds, the second tap does it. No dialog.
- **Show what is possible now:** Open when closed, Close when open; never both.

**Card.** `Surface2`, 1 px `Line`, radius 10. A list is one card with rows and
1 px dividers, not a card per item.

**Picture card**

```
┌──────────────────────────┐
│                          │
│       picture 16:9       │
│                  [r] [o] │
│██████████████────────────│
│ A  PlayerOne          ...│
│ Teleporting, 164s left 2h│
│ Executor loaded          │
└──────────────────────────┘
```

- No border. The picture fills the top, its two actions sit in its corner.
- The 3 high line under it has the state's colour; while a countdown runs it
  drains to the left over 27 % of the same colour. `Warn` when the executor is
  missing.
- Letter 15 in `Fg3`, name 13 / 600; state 12 with the time in game at the right
  in `Fg2`; one 11 line for the rest. Every line has the card's full width.
- A problem tints the card 10 % `Err` and colours its words.
- Nothing to show: `Ground` with one word in the middle.
- The picture is refreshed about once a second and is a button: a tap opens the
  client in the window.
- While an action runs, a spinner and its name stand on the picture.

**Floating window.** The opened client, live, over any page; the page stays
usable around it and is not dimmed. `Surface3`, 1 px `LineStrong`, radius 10,
shadow 18. Title bar 38: letter, name, state, then the client's actions, a line,
smaller / larger, X. X closes the window, the power icon the client. Large is
82 % of the page's width as far as the height allows, small 55 % of that. Drag
it by the title bar; it stays 8 inside the page and where it was left.

**List row.** For settings, versions and the log: text left, control right.

**State label.** 8 dot, gap 7, text 12. Extra line under it: 11, indented 15 so
it starts under the text.

**Meters.** One line for all: name 12 in `Fg3`, number 12 / 600, bar 4 high on
`Surface4`.

**Switch.** 40 × 22, knob 16. On: `Accent` with an `OnAccent` knob. Off:
`Surface4` with an `Fg2` knob. The whole row can be tapped.

**Text field.** `Ground` fill, 1 px `LineStrong`, radius 8, 34 high, yellow
cursor, unit at the right in `Fg3`. The hint shows the default value.

**Banner.** Fill 8 % and border 35 % of `Warn` or `Err`, alert icon 18, coloured
title, `Fg2` text that says what to do, button at the right.

**Toast.** Bottom centre, `Surface3`, border 40 % of `Ok` or `Err`, icon and one
sentence. 3.5 s, errors 6 s, tap to dismiss.

**Dialog (web only).** `Surface2`, `LineStrong` border, radius 14, on 65 % black.

**Icons.** [Lucide](https://lucide.dev), 24 grid, 2 px round strokes, one
colour. No emoji and no filled icons.

## 6. Layout

| Width | Navigation | Cards |
| --- | --- | --- |
| under 600 | top bar + bottom bar (56) | as many as fit, 200 wide or more |
| 600–899 | icon rail (64) | up to three in a row |
| 900 and up | sidebar (200), can shrink to 64 | three in a row, six on one screen |

The web dashboard changes at 1240 (icon rail) and 720 (bottom bar).

```
┌──────────────┬──────────────────────────────────────────────────────┐
│ [M] Monke    │ 5 of 6 in game      [Stop monitoring] [Open all] ... │
│              │ Monitoring for 1h 1m                                 │
│ Clients      │ RAM 62% -------   CPU 48% -------   Disk 41% ------- │
│ Activity     │ ┌──────────────┐ ┌──────────────┐ ┌──────────────┐   │
│ Settings     │ │   picture    │ │   picture    │ │   picture    │   │
│              │ │ A PlayerOne  │ │ B PlayerTwo  │ │ C PlayerThree│   │
│              │ └──────────────┘ └──────────────┘ └──────────────┘   │
│ (o) On 1h 1m │ ┌──────────────┐ ┌──────────────┐ ┌──────────────┐   │
└──────────────┴──────────────────────────────────────────────────────┘
```

- The page title is the answer ("5 of 6 in game"), not the page's name.
- Order: answer, warnings, meters, cards.
- An opened client floats over the page; tapping another card switches to it.
- Selected menu item: `Surface3` fill, `Accent` icon, `Fg` 600 text.
- Settings: groups at one side, one group at a time; label and short
  description left, control right. Saves by itself 0.6 s after the last edit.

## 7. Motion

Only as an answer to something: colour change of a button, switch knob, meter,
sidebar width, banner and toast coming in (fade and slide). The web uses
0.12 s with `cubic-bezier(.2,.7,.3,1)` and turns motion off for
`prefers-reduced-motion`. The window comes in with
a 0.16 s fade and grow. Nothing moves by itself except spinners and countdowns.

## 8. Words

- Plain verbs, and the same word everywhere: a button "Close" gives "Close"
  in its error message too.
- Say what happened and what to do: "Android did not let Monke start
  monitoring. Open Monke and try again."
- Empty lists tell the next step: "Sign in to Roblox in each client, then scan
  this phone to add them."
- Times: `12m 33s`, countdowns `45s`, and hours without seconds (`1h 01m`).

## 9. Tokens to paste

### CSS

```css
:root {
  --ground: #14161a;  --surface1: #181b20;  --surface2: #1b1e24;
  --surface3: #242830;  --surface4: #2c313b;
  --line: #2b3038;  --line-strong: #3d4450;
  --fg: #eceef2;  --fg2: #b9c0cc;  --fg3: #97a0af;
  --accent: #f2c744;  --on-accent: #1d1804;
  --ok: #35c27e;  --info: #5b9df5;  --warn: #f08c2e;  --err: #ff6b6b;  --idle: #6d7686;
  --radius: 10px;  --radius-sm: 8px;  --radius-pill: 6px;
  --micro: 11px;  --meta: 12px;  --body: 13px;  --subtitle: 15px;  --title: 18px;  --metric: 21px;
  --sans: "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
  --display: Bahnschrift, "DIN Alternate", "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif;
  color-scheme: dark;
}
```

The dashboard's own names differ: `--bg` = ground, `--panel` = surface2,
`--raised` = surface3, `--hover` = surface4, `--move` = info, `--bad` = err.

### Luau (Roblox)

```lua
local Theme = {
	Ground = Color3.fromHex("#14161A"),
	Surface1 = Color3.fromHex("#181B20"),
	Surface2 = Color3.fromHex("#1B1E24"),
	Surface3 = Color3.fromHex("#242830"),
	Surface4 = Color3.fromHex("#2C313B"),
	Line = Color3.fromHex("#2B3038"),
	LineStrong = Color3.fromHex("#3D4450"),
	Fg = Color3.fromHex("#ECEEF2"),
	Fg2 = Color3.fromHex("#B9C0CC"),
	Fg3 = Color3.fromHex("#97A0AF"),
	Accent = Color3.fromHex("#F2C744"),
	OnAccent = Color3.fromHex("#1D1804"),
	Ok = Color3.fromHex("#35C27E"),
	Info = Color3.fromHex("#5B9DF5"),
	Warn = Color3.fromHex("#F08C2E"),
	Err = Color3.fromHex("#FF6B6B"),
	Idle = Color3.fromHex("#6D7686"),

	Radius = UDim.new(0, 10),
	RadiusSmall = UDim.new(0, 8),
	RadiusPill = UDim.new(0, 6),

	Micro = 11, Meta = 12, Body = 13, Subtitle = 15, Title = 18, Metric = 21,
}
```

Use `UICorner` for the radius and a 1 px `UIStroke` for lines. Roblox has no
system font, so pick a plain sans for text and a condensed bold one for titles.

### Compose

Copy `Theme.kt`, `Widgets.kt` and `Icons.kt`. In `Theme.kt`, `toneOf` holds
Monke's state names. Change those.

## 10. Porting checklist

1. Paste the tokens; use no other colours or text sizes.
2. Sort your states into Ok, Moving, Bad and Idle.
3. Pick the one main action per page. Only that button is yellow.
4. Turn the page title into the answer people open the page for.
5. Things with a picture get a card each; plain lists share one card.
6. Show only the buttons that work right now.
7. Give destructive buttons `Err` text and a second tap.
8. Look at it at 360, 720 and 1280 wide, and with the longest name:
   nothing may be cut off.
