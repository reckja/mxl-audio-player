# Design guideline

aPlay follows the **Modern** direction of [audio/ui](https://github.com/ouestlabs/audio-ui) (MIT, Ouest Labs; site https://www.audio-ui.dev): a flat instrument UI, Zinc neutrals, **one accent**, hairline borders, dense like a DAW. The token values and the rules below are taken from its design skill (`skills/design`: `design.md`, `styles/modern.css`, the rules). The UI stays one file without dependencies, CDN or build step. Only values and principles are used, no source code (see `THIRD_PARTY_NOTICES.md`).

## Rules for every UI change

1. **One accent.** One accent (`--edit`, a calm blue) for focus, selection, the active switch and the fader fill; it never takes the colour of a state. A second hue only for danger (clipping, delete). The mode colour of Show mode (amber) and the running state (green) stay as status colours.
2. **Type is a tool.** Labels small, uppercase, tracked; values in tabular numbers (`.mono`, `font-variant-numeric: tabular-nums`), so they do not jitter while dragging.
3. **State is drawn.** `:hover`, `:active`, `[aria-pressed]`, `:disabled`, `:focus-visible` always visible; a dragged fader cap takes the accent.
4. **Hit areas.** A drawn cap of 14 px is still grabbed at 24 px or more; touch targets are at least 40 px.
5. **Contrast.** Value text and focus rings at 4.5:1 and 3:1 against their background; the dim ink is for secondary labels only. Depth never carries meaning alone.
6. **Motion.** 60 to 120 ms on the properties that change, no bounce; `prefers-reduced-motion` switches it off.
7. **Meter zones on the channel**, not as a gradient on the moving bar. We keep green, amber and red zones (a broadcast meter needs the headroom zones), a flat direction would use one colour and red on clipping only.
8. Dangerous actions (delete) need a second press, as on a mixing desk. Errors get their own row. Fold arrows are large and on the right.
9. Light and dark are equal: check both, and English and German.
10. **Times** are written as audio/ui's `formatTime`: `m:ss.mmm` for a precise time (In, Out, length, cursor, markers), hours only past an hour (`h:mm:ss.mmm`); a clock without decimals or with tenths for running times (`0:08.0`); a ruler label `m:ss` with only the decimals its step needs. Never `00:00:00.000`. SMPTE timecode (`hh:mm:ss:ff`) is a different thing and stays.
11. **Number fields are parameter fields** (`.pf`, see Components). **Faders** reset on double-click, Alt + click and Delete.
12. **No colour that is not a token.** No hex value in a rule or in the script outside the token blocks (user pad colours aside); canvas colours are the `--cv-*` tokens.

## Decisions for aPlay

- **Meter zones** stay green, amber and red on the channel (not a gradient on the moving bar): a broadcast meter needs the headroom zones. This deviates from the flat rule of audio/ui («one colour, red on clipping»), on purpose.
- **One accent for players.** Cards and meter frames have no colour per player; the key bar is neutral and shows green while the player runs. Pad colours are content (the user chooses them) and stay.
- **Time as LCD.** The big clock and the timecode sit in a groove box with tabular digits; the digits are green while a cue runs, amber and red in the last seconds.
- **Transport** is one segmented row (shared borders), after the transport bar of the DAW app.

## Tokens (Modern, Zinc scale)

The neutrals are the Tailwind **Zinc** scale, as in the shadcn theme that audio/ui uses by default: very restrained, and light and dark have the same structure (only the zinc steps swap).

| Token | Use | Dark | Light |
|---|---|---|---|
| `--bg` | page | zinc-950 `#09090b` | white `#ffffff` |
| `--panel` | cards, bars | zinc-900 `#18181b` | zinc-50 `#fafafa` |
| `--raised`, `--raised2` | raised controls | zinc-800 `#27272a` | zinc-100 `#f4f4f5`, zinc-200 `#e4e4e7` |
| `--line` | hairlines | zinc-800 `#27272a` | zinc-200 `#e4e4e7` |
| `--line2` | borders of controls | zinc-600 `#52525b` | zinc-400 `#a1a1aa` |
| `--text` | ink | zinc-50 `#fafafa` | zinc-950 `#09090b` |
| `--dim` | secondary ink | zinc-400 `#a1a1aa` | zinc-600 `#52525b` (zinc-500 is 4.4:1 on zinc-100, too low) |
| `--faint` | idle text | `#93939b` | `#62626a` (both 4.5:1 or more on every surface; zinc-500 is 3.8:1 on zinc-200) |
| `--pri`, `--pri-fg` | main button, monochrome as in shadcn Zinc | `#fafafa` on `#18181b` | `#18181b` on `#fafafa` |
| **`--edit`** | **the accent**: focus, selection, active switch, fader fill (change it here to change the accent everywhere) | `#6aa5ff` | `#1f5fd0` |
| `--run`, `--standby`, `--danger` | states: running green, standby amber, error / clip / delete red | `#3fbf8a`, `#e9a63a`, `#ff4a3d` | `#0b7d52`, `#9c5c00`, `#c4281f` |
| `--audio-socket` | bed or ring of a control | `--raised` | `--raised` |
| `--audio-cap` | fader cap, knob body | `--raised2` | `--raised2` |
| `--audio-groove` | fader track, meter channel, input fields | `#09090b` | `#f4f4f5` |
| `--audio-accent` | fader fill, active mark | `--edit` | `--edit` |
| `--audio-print` | ticks, scale labels | `--faint` | `--faint` |
| `--audio-readout` | value chips, meter peak | `#fafafa` | `#09090b` |
| `--audio-level`, `--audio-warn`, `--audio-clip` | meter zones | `#2fae6e`, `#e3c23a`, `#ff4a3d` | `#25a266`, `#d9b21c`, `#d0372f` |
| `--audio-depth` | 1 = shadows and highlights, 0 = flat (Modern: 0) | 0 | 0 |
| `--audio-roundness` | scales `--radius` (6 px) and the card radius (8 px) | 1 | 1 |

The accent never takes the colour of a state: it is blue, the states are green, amber and red. Switching light to dark fades background and colour in 120 ms (off with `prefers-reduced-motion`).

Semantic aliases: `--destructive` = `--danger`, `--info` = `--edit`, `--success` = `--run`, `--warning` = `--warn`, `--invert` = `--text`. Older names map onto the audio tokens: `--mt-mask` = groove, `--mt-pk` = readout, `--mt-green`, `--mt-yellow`, `--mt-red` = level, warn, clip.

## Components

- **Button.** Flat raised cap, hairline border; pressed = inset; the primary button is monochrome (zinc). A toggle button that is on (`aria-pressed`, e.g. Level curve, Pin) and a switch that is on take the accent, as the Modern toggle of audio/ui. A segmented choice of one (Edit/Show, theme, language, banks) shows the chosen part monochrome like a tab; Edit/Show keeps its mode colours.
- **Fader** (every `input[type=range]`). A 4 px groove with a fill in the accent, a rectangular cap with one line across it (14 x 26 px); while dragged the cap and its line take the accent. Native range behaviour: click or drag, arrows step, PageUp/PageDown and Home/End. With `data-def` it goes back to its default on double-click, Alt + click and Delete/Backspace (as audio/ui's Fader). **Deviation:** the mouse wheel does not move a fader (audio/ui steps it): a live level must not change while the page is scrolled.
- **Parameter field** (`<label class="pf" data-step data-large data-small data-def [data-kind=time]">` with `.pf-l` name, input, `.pf-u` unit), after audio/ui's ParameterField: one box in the groove, the name small, uppercase and muted at the start, the value right-aligned in tabular monospace, the unit muted after it. Type and Enter, Escape drops the typing; arrows step (Shift large, Alt small), Page Up/Down large; drag the name or the unit sideways to scrub (right is more, one step every 4 px); double-click the name or the unit for the default; the wheel never changes it. A step with focus is committed when the field loses focus, a scrub when it is let go. What is no number goes back to the value before. Used for In, Out, Start delay, Level, Fade-in, Fade-out, Wait, Delay, Tempo, Beats per bar, the target of Normalize and the fades of a pad. Read-only values (Length) use `.pfro` with the same type. In a dialog the box fills its column. Other settings in dialogs (ports, sizes, limits) stay plain labelled inputs (audio/ui's setting field).
- **Readout.** Values in the monospace font with tabular numbers.
- **Meter.** Groove channel with zones, a peak-hold line in the readout colour. A channel that reached 0 dBFS or more gets a clip ring (1.5 px, `--audio-clip`, `data-clipped` as in audio/ui) until the meter is clicked. Channel names under the bars are at least 10 px and never shortened: a bar and its gap are 20 px, as wide as «LFE».
- **Lamp.** `.lamp` and the connection dot: off = groove, on = glow (a glow belongs to lamps only).
- **Card.** Flat surface with a hairline border.
- **Waveform** (editor, overview, cue-row thumbnails; after audio/ui's waveform parts). The wave in the ink, its shade following the level (lighter where quiet, from −42 dBFS up); the played range In..Out a see-through accent area (`--cv-sel`, primary/15) with 2 px accent edges and In/Out flags; nothing outside is faded. A marked part (loop of the preview) is the same accent area once more with 1 px edges, and a 3 px bar on top of the ruler shows what repeats (accent while Loop is on, tick ink while off). Playhead 2 px in the accent; cursor 1 px ink. Markers a 1 px ink line at 50 % with a 10 px chip in inverted colours (`--cv-chip`, ink ground and page text), «Master» likewise; the beat grid faint ink; the overview's window ink like a scroll thumb. Curves: the one being edited in the accent, the others faint ink, pan dashed. Ruler: 10 px labels, 1-2-5 steps with at least 64 px per label.
- **Position bar.** Flat groove, the played part in the state colour. On the own page of a player it is 52 px high and holds the waveform (range area and edges as above, no flags); the played part is then 38 % see-through with a 2 px edge, and the time and the loop symbol sit on small chips of the canvas colour.
- **Envelope** (level and pan curve, step 4): round point handles in the accent, double-click to add or remove a point, Shift = quarter speed, Ctrl or Cmd = no rounding. Bending a segment (audio/ui's middle handle) is not done: the show file has no curve per segment, and the format stays version 1.
- **Layout** (steps 2 to 4): after the DAW app of audio/ui: a header with the transport and time display, signal-flow grouping, edit options in context instead of all at once, tooltips with the key shortcut.
