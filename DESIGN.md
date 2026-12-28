# Monke design

How the Monke app looks, written so another project can copy it. Sizes are in
`dp` for the app; read them as `px` on the web and as offset pixels in Roblox.
Text sizes are `sp`, read the same way.

Source: `android/app/src/main/java/com/monke/tool/Theme.kt` (values),
`Widgets.kt` (parts), `ClientsUi.kt` (cards), `ClientView.kt` (opened client). The web dashboard still has the
colours from before 0.7.3. If this file and the code differ, the code is right.

## 1. The look in short

- Nearly black, with raised parts and light at the edges: a control panel you
  glance at, not a marketing page.
- Depth comes from the surfaces and 1 px lines: cards keep their soft gradient,
  buttons are one flat shade. The only glow is the edge of a card that is in the
  game (green) or has a problem (red).
- One yellow. It means brand, main action and "you are here" (the selected
  tab, the current client's letter). A state wears its own colour: green in the
  game, red for a problem.
- State is an icon and a word in the state's colour. No filled pills.
- The thing itself comes first: a picture of each client, with a few lines about
  below it and its buttons beside it.
- No text is ever cut off: a line that is too long gets smaller (`FitText`).

## 2. Colours

| Name | Hex | Use |
| --- | --- | --- |
| `Ground` | `#08090B` | page background, inside of text fields |
| `Surface1` | `#0E1014` | sidebar, top and bottom bar, labels on a picture |
| `Surface2` | `#14171C` | cards and lists |
| `Surface3` | `#1F232B` | buttons, selected menu item, toast |
| `Surface4` | `#2A2F39` | selected tab or filter, meter and switch track, hover (web) |
| `Line` | `#262A33` | card borders, dividers |
| `LineStrong` | `#3A404C` | text field borders, edge of floating things |
| `Fg` | `#ECEEF2` | main text |
| `Fg2` | `#B4BBC8` | secondary text, unselected menu items |
| `Fg3` | `#8E97A7` | hints, units, captions, unselected icons |
| `Accent` | `#F2C744` | brand, main action, selected icon, switch on, cursor |
| `OnAccent` | `#1D1804` | text and icons on `Accent` |
| `Ok` | `#22D37F` | fine |
| `Info` | `#4DA3FF` | on its way |
| `Warn` | `#FF9430` | needs attention soon |
| `Err` | `#FF5C5C` | problem, and buttons that destroy something |
| `Idle` | `#6D7686` | off on purpose; dots only, too dim for text |

Lowest text contrast in use: `Fg3` on `Surface4` 4.6:1, `Err` on `Surface4`
4.4:1. `Idle` is 3.9:1 on a card, so it stays a dot.

### States

Sort every state of your app into one of four, and colour only by that:

| Tone | Colour | Icon | In Monke |
| --- | --- | --- | --- |
| Ok | `Ok` | gamepad | In game |
| Moving | `Info` | rocket | Launching, Restarting, Starting, Teleporting |
| Bad | `Err` | alert | Disconnected, Locked, Banned; Offline while it should run |
| Idle | `Fg3` | power | Closed or opened by hand; Offline while monitoring is off |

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
- Weights: names 700, buttons and states 600, the rest 400.
- The web dashboard is one step larger (14 px base), as it is read on a monitor.
- Sentence case everywhere. No all-caps labels.

## 4. Shape and spacing

- **Radius:** cards 14, buttons and fields 9, labels on a picture 6, logo tile
  30 % of its size.
- **Lines:** always 1.
- **Card padding:** 14; lists and picture cards 0, their parts have their own.
- **List row:** 16 at the sides, 7 above and below.
- **Setting row:** 14 at the sides, 10 above and below.
- **Gaps:** 4 between small buttons, 8 between large ones, 10–14 between
  blocks, 12 between buttons and the state next to them.
- **Page:** 12 at the sides, at most 1180 wide, centred.

## 5. Parts

**Logo.** `res/drawable/logo.xml`: an M in gold that is a monkey's face, on a dark violet tile, also
the app's icon. 26 in the sidebar with the name "Monke Tool" (18, bold) after a
gap of 10.

**Buttons**

| Kind | Height | Fill | Text | Icon | Use |
| --- | --- | --- | --- | --- | --- |
| Main | 38 | `Accent` flat | `OnAccent`, 13 / 600 | 16 | one per page |
| Main, to stop | 38 | `Err` at 15 % | `Err`, 13 / 600 | 16 | same button while running |
| Normal | 36 | `Surface3` flat | `Fg`, 13 / 600 | 15 | page actions |
| Icon | 32 × 32 | `Surface3` | none, read out | 15 | only X, to go back |

- Buttons are flat: `SolidColor`, no gradient and no white top light, with a
  1 px border — `Accent` on the main button, `Line` on the normal one. The web
  adds a 1 px `LineStrong` border and uses radius 7.
- On Android the fill and hairline are drawn together in one `drawBehind` pass
  (`Modifier.raised(fill, edge)`: `drawRoundRect` fill + `Stroke` 1 px), not
  `clip` + `background` + `border`; the fills are plain `Color`s (`RaisedFill` =
  `Surface3`, `AccentFill` = `Accent`), so a button can never keep an old dark
  fill until it is touched.
- Icon + short verb: Open, Close, Rejoin, Recheck, Log out. Only an icon where
  space is short, with the verb for screen readers and as a label elsewhere.
- Nothing is hidden behind a menu. Every action is a button with its word, always
  in the same place; one that is not possible right now is at 38 %.
- On a card they stand below each other, 98 wide, 24 high, text 11, icons and
  words lined up at the left, gap 3. Under the opened client they are a stack
  on the right (`ActionColumn`): 118 wide, 38 high, gap 3, 26 high and 11 sp in
  the compact width class.
- **Main on a card:** the first action (Rejoin / Join, or Open for a client with
  no account) is yellow, flat `Accent` fill with an `Accent` border and
  `OnAccent` text and icon. When it is armed for the second tap ("Sure?") it goes
  back to the normal flat `Surface3` fill with `Err` text.
- Destructive (Kill, Log out, Delete): same flat `Surface3` fill with the `Line`
  border, text and icon in `Err`. A destructive *main* action (the same button
  while it stops something) wears `Err` at 15 % fill with a 35 % `Err` border.
- Busy: a spinner replaces the icon; the label stays, or says "Starting…".
- Disabled: 38 % opacity.
- **Ask twice:** the first tap turns the label into "Sure?" (large buttons: "Tap
  again") in `Err` for 3 seconds, the second tap does it. No dialog.
- **Show what is possible now:** Open when closed, Close when open, in one place.

**Card.** `#181B21` to `#101216` from corner to corner, 1 px `Line`, radius 14. A list is one card with rows and
1 px dividers, not a card per item.

**Picture card**

```
┌───────────────────────────────┐
│ ┌─────────────────┐ [Rejoin ] │
│ │A               o│ [Close  ] │
│ │  picture 16:9   │ [Kill   ] │
│ │▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓│ [Recheck] │
│ └─────────────────┘ [Log out] │
│ PlayerOne  In game  [Delete ] │
│ 21s  Executor 160s  Astral [A]│
│                     free.nokaA│
└───────────────────────────────┘
```

- As tall as its content, padding 9. Left column: the picture fills the whole
  column (`BoxWithConstraints`, width capped at 240, height = width × 9 / 16),
  clipped to radius 9 and clickable; the countdown bar and the status dot live
  inside that same rounded box, so the bar lines up with the picture and no
  empty strip is left beside the buttons. Under it a row with a person icon, the
  name 13 / 700 and the state (icon + word in the state's colour); then a second
  row with a clock, the time in game and the detail, with an alert icon if it is
  a warning. A countdown takes the second line. Right column: all buttons, 98
  wide, stacked, each 24 high, 11 sp text, gap 3. Under them, gap 4, the app's name
  (`Fg2`, 600) and its package (`Fg3`), both 11 sp on 13 sp lines (`AppName`).
- Edge: the state's own colour for every state (0.8.2): `Look.edge` returns
  `Ok` green for `Tone.Ok`, `Info` blue for `Tone.Move` (launching, teleporting),
  `Err` red for `Tone.Bad` and null for `Tone.Idle` (plain `Line` border). The
  1 px border stays; the glow is four rings around it at the default strength of
  1 (`ClientCard` calls `Modifier.panel(look.edge)`) and no longer fades with the
  countdown. The `StateBar` drain bar still drains as before.
- On the picture: the client's letter top left, a dot in the edge's colour top
  right, and while a countdown runs a 3 high line at the bottom that drains —
  the bar drawn inside the picture box so it matches its width.
- Nothing to show: black with a picture icon, or a spinner while it opens.
  Card picture = running client only (0.8.6): `Picture()` in `ClientsUi.kt` draws
  the client's screen whenever the client is RUNNING (`c.open && !c.outside`);
  the dark placeholder with the spinner is only for a client that is not
  running. The 0.8.2 tone gate and the 0.8.5 in-game gate are gone.
- Live frames are capped in `Screens.view` (`Screens.kt`, 0.8.7): `ImageView` +
  `android.media.ImageReader` (`RGBA_8888`, `maxImages` 2), frames arriving
  sooner than `1000 / live_fps` dropped, the rest converted to an ARGB `Bitmap`
  and posted to the main handler. No `Surface.setFrameRate` hint.
- The picture is refreshed at the rate of `card_refresh_ms` (default 1000, 0
  turns it off) and is a button: a tap opens the client large. The picture and
  the countdown bar can each be turned off in Settings (`show_card_pictures`,
  `show_countdown_bar`).
- A card whose client is not open is drawn at 55 % alpha (`dim_closed_cards`).
- While an action runs, a spinner and its name stand on the picture.

**Opened client.** In the middle of the page, which is darkened with 80 % black. It
does not move. `EDGE` 26 around the panel, `PAD` 10 inside it, `GAP` 10 between
the picture column and the 118 wide button stack (`ActionColumn`, 38 high each,
26 high on compact). The panel is the 16:9 live picture clipped to radius 9 with
the countdown bar overlaid at its bottom, plus the button column on the right.
Header 38, with no side padding of its own: name, state and details from the
left, then the letters of the open clients to switch (`Accent` = this one), a
1 px `LineStrong` divider 18 high with a 6 gap, then X on a `Surface3` tile, so X
cannot read as one more letter. On compact the letters sit under the picture. A
tap on the dark backdrop still goes back.

**List row.** For settings, versions and the log: text left, control right.

**State label.** 8 dot, gap 7, text 12. Extra line under it: 11, indented 15 so
it starts under the text.

**Meters.** Small `Surface2` tiles, 94 wide, radius 9, padding 9 and 6: name 11
in `Fg3` left, value 11 / 600 right, a 4 high bar on `Surface4` under them,
filled in the meter's colour (`Ok`, from 75 % `Warn`, from 90 % `Err`).
On the Clients header (0.8.3, tuned 0.8.4) the meters are flat: 78 dp wide, a
3 dp bar, no chip background.

**Clients header.** One compact row (0.8.3, tuned 0.8.4): the answer 13 sp bold,
a 1 px divider, the since time in MICRO, then the flat RAM/CPU/Disk meters. It
is one row in every width class.

**Switch.** 40 × 22, knob 16. On: `Accent` with an `OnAccent` knob. Off:
`Surface4` with an `Fg2` knob. The whole row can be tapped.

**Choice row.** `ChoiceRow` in `SettingsUi.kt`: a segmented radio row of
`Surface3` segments with the selected one in `Surface4` + `Accent` text; stacks
into rows on the compact width class. Used for short fixed lists such as the
card refresh rate, the launch order and the display orientation.

**Text field.** `Ground` fill, 1 px `LineStrong`, radius 8, 34 high, yellow
cursor, unit at the right in `Fg3`. The hint shows the default value. "Live
update speed" (0.8.3) is entered in SECONDS and stored as `card_refresh_ms =
seconds * 1000`, 0 stops the pictures.

**Banner.** Fill 8 % and border 35 % of `Warn` or `Err`, alert icon 18, coloured
title, `Fg2` text that says what to do, button at the right.

**Toast.** Bottom centre, `Surface3`, border 40 % of `Ok` or `Err`, icon and one
sentence. 3.5 s, errors 6 s, tap to dismiss.

**Dialog (web only).** `Surface2`, `LineStrong` border, radius 14, on 65 % black.

**Icons.** [Lucide](https://lucide.dev), 24 grid, 2 px round strokes, one
colour. No emoji and no filled icons. Start and Stop monitoring use Lucide
circle-play (`Ico.Start`) and circle-stop (`Ico.Stop`), not Play / Square.

## 6. Layout

| Width | Navigation | Cards |
| --- | --- | --- |
| under 600 | top bar + bottom bar (56) | one below the other |
| 600–899 | icon rail (58) | as many as fit, 330 wide or more |
| 900 and up | sidebar (200), can shrink to 58 | two in a row, six on one screen; three when very wide |

The web dashboard changes at 1240 (icon rail) and 720 (bottom bar).

```
┌──────────────┬──────────────────────────────────────────┐
│ [M] Monke Tool│ 5 of 6 in game           [RAM][CPU][Disk]│
│              │ Monitoring for 1h 02m   [====] [==] [==] │
│ Clients      │ [Stop monitoring] [Open all][Close all]  │
│ Activity     │                   [Scan phone][Log out all]│
│ Settings     │ ┌─────────┬────────┐ ┌─────────┬───────┐ │
│              │ │ picture │buttons │ │ picture │buttons│ │
│              │ │ A name  │        │ │ B name  │       │ │
│              │ └─────────┴────────┘ └─────────┴───────┘ │
│ ● Monitoring │                                          │
│ [≡]          │                                          │
└──────────────┴──────────────────────────────────────────┘
```

- The page title is the answer ("5 of 6 in game"), not the page's name.
- The sidebar is the plain one: `Surface1` background, brand at the top, three
  tabs (Clients, Activity, Settings, 38 high, selected = `Surface3` fill and
  `Accent` icon), then the monitoring status line at the bottom, then the
  collapse toggle (34 high, `Surface2`). It holds no overview, main switch,
  meters or buttons for all clients.
- The overview ("N of M in game" + subtitle), the Start/Stop button, the
  RAM/CPU/Disk meters (beside the title) and the buttons for all clients
  (Open all, Close all, Scan phone, Log out all) sit on the Clients page header,
  in every width class, never in the sidebar.
- Selected menu item: `Surface3` fill, `Accent` icon, `Fg` 600 text.
- Settings: groups at one side, one group at a time; label and short
  description left, control right. Saves by itself 0.6 s after the last edit.

## 7. Motion

Only as an answer to something: colour change of a button, switch knob, meter,
sidebar width, banner and toast coming in (fade and slide). The web uses
0.12 s with `cubic-bezier(.2,.7,.3,1)` and turns motion off for
`prefers-reduced-motion`. An opened client fades
in within 0.14 s. Nothing moves by itself except spinners and countdowns.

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
  --ground: #08090b;  --surface1: #0e1014;  --surface2: #14171c;
  --surface3: #1F232B;  --surface4: #2a2f39;
  --line: #262a33;  --line-strong: #3a404c;
  --fg: #eceef2;  --fg2: #b4bbc8;  --fg3: #8e97a7;
  --accent: #f2c744;  --on-accent: #1d1804;
  --ok: #22d37f;  --info: #4da3ff;  --warn: #ff9430;  --err: #ff5c5c;  --idle: #6d7686;
  --radius: 14px;  --radius-sm: 9px;  --radius-pill: 6px;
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
	Ground = Color3.fromHex("#08090B"),
	Surface1 = Color3.fromHex("#0E1014"),
	Surface2 = Color3.fromHex("#14171C"),
	Surface3 = Color3.fromHex("#1F232B"),
	Surface4 = Color3.fromHex("#2A2F39"),
	Line = Color3.fromHex("#262A33"),
	LineStrong = Color3.fromHex("#3A404C"),
	Fg = Color3.fromHex("#ECEEF2"),
	Fg2 = Color3.fromHex("#B4BBC8"),
	Fg3 = Color3.fromHex("#8E97A7"),
	Accent = Color3.fromHex("#F2C744"),
	OnAccent = Color3.fromHex("#1D1804"),
	Ok = Color3.fromHex("#22D37F"),
	Info = Color3.fromHex("#4DA3FF"),
	Warn = Color3.fromHex("#FF9430"),
	Err = Color3.fromHex("#FF5C5C"),
	Idle = Color3.fromHex("#6D7686"),

	Radius = UDim.new(0, 14),
	RadiusSmall = UDim.new(0, 9),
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
