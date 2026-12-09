# ZMK Keymap Studio: spike spec

A native (GPUI) ZMK keymap editor. This spike proves three things on Ubuntu:

1. **Rendering**: the Corne layout (`data/corne-layout.json`) draws with its
   rotated thumb keys in the right places, and clicking any key selects exactly
   that key.
2. **Saving**: loading `fixtures/corne.keymap`, changing one key and saving
   changes exactly one line of the file. Comments, `#include`s, tabs, the
   hand-aligned columns and everything else stay byte-for-byte identical.
3. **Editing**: a keycode search box that is focused as soon as a key is
   selected and commits on Enter, plus press-to-assign that turns a real
   keystroke such as `Ctrl+Shift+T` into `&kp LC(LS(T))`.

Layout of the workspace:

| Path | What |
| --- | --- |
| `crates/zmk-core` | Pure Rust: keymap parsing/editing, physical layouts, keycode catalogue. No UI. |
| `crates/zmk-firmware` | Pure Rust, no UI: local firmware builds, UF2 flashing, restarting the keyboard over USB, git history (and the `zmk-fw` CLI). |
| `crates/zmk-firmware/module/` | A Zephyr module added to every local build: restart into the bootloader on a USB serial signal (see below). |
| `crates/studio` | The GPUI Kit app (`zmk-keymap-studio` binary). |
| `crates/studio/src/agent/` | The assistant pane: Claude Code or Codex in a built-in terminal (see below). |
| `scripts/zmk-setup.sh` | Installs the build environment (built into the binary; the app and `zmk-fw setup` run it). |
| `data/` | `corne-layout.json` (QMK-style info.json), `zmk-keycodes.json` and `zmk-behaviors.json` (ZMK, MIT, see `data/LICENSE-ZMK`), `keymap-drawer/` (keyboard-to-layout table and layouts from keymap-drawer, MIT, rebuilt by `scripts/vendor-keymap-drawer.py`). |
| `fixtures/corne.keymap` | A copy of a real hand-written Corne keymap. Never edit it in place: tests copy it. |
| `docs/gpui-kit-skill/` | GPUI Kit's own API guide (Apache-2.0 / CC BY 4.0). Read it before writing UI code. |

## `zmk_core::keymap`

Parsing uses `tree-sitter` + `tree-sitter-devicetree`. The source text is the
single source of truth: edits splice new text into byte ranges of the original
source and re-parse. Nothing is ever pretty-printed or regenerated.

```rust
pub struct Keymap { /* source: String, layers, ... */ }

pub struct Layer {
    pub node_name: String,            // e.g. "default_layer"
    pub display_name: Option<String>, // from display-name = "Base"; (also accept `label`)
    pub bindings: Vec<Binding>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub behavior: String,     // with the ampersand: "&kp", "&mo", "&bt", "&trans"
    pub params: Vec<String>,  // raw parameter text, e.g. ["LC(LS(T))"], ["BT_SEL", "0"], []
    pub span: std::ops::Range<usize>, // byte range in Keymap::source() (ignored by PartialEq is NOT required; keep it simple)
}

impl Binding {
    /// Parse "&kp LC(LS(T))" / "&bt BT_SEL 0" / "&trans". span = 0..0.
    pub fn parse(text: &str) -> Result<Binding, KeymapError>;
    /// "&kp LC(LS(T))": behavior and params joined by single spaces.
    pub fn to_source(&self) -> String;
}

#[derive(Debug)]
pub struct KeymapError { pub message: String }  // impl Display + std::error::Error

impl Keymap {
    pub fn parse(source: &str) -> Result<Keymap, KeymapError>;
    pub fn source(&self) -> &str;
    pub fn layers(&self) -> &[Layer];
    /// Replace one binding. Must change only that binding's text, on its own line.
    pub fn set_binding(&mut self, layer: usize, index: usize, binding: &Binding) -> Result<(), KeymapError>;
}
```

Rules:

- Layers are the child nodes of the node whose `compatible = "zmk,keymap"`
  that have a `bindings` property, in source order. Children without
  `bindings` (such as `extra_1 { status = "reserved"; }`) are not layers.
- Inside `bindings = < ... >`, every `&reference` starts a new binding and the
  items after it, up to the next `&reference`, are its parameters. A parameter
  can be an identifier (`Q`), a number (`0`) or a call such as `LC(LS(T))`;
  its text is taken verbatim from the source.
- **Column alignment.** When the new binding text is shorter than the old one,
  pad it with spaces so the following bindings keep their columns. When it is
  longer, take the extra width from the whitespace that follows it, but always
  leave at least one space before the next binding. Never touch any line other
  than the binding's own line. A trailing binding at the end of a line has no
  following binding on that line: replace it without padding.
- Unsupported input (bindings that use preprocessor macros, a missing keymap
  node, etc.) returns a `KeymapError` with a clear message, never a panic.
- `Keymap::parse(s).source() == s` always (round trip is the identity).

## `zmk_core::layout`

```rust
pub struct PhysicalLayout { pub name: String, pub keys: Vec<KeyGeometry> }

pub struct KeyGeometry {
    pub label: Option<String>,
    pub x: f32, pub y: f32, pub w: f32, pub h: f32, // key units (1u = one key); w/h default 1
    pub r: f32,                                     // degrees, positive = clockwise on screen (y grows downward)
    pub rx: f32, pub ry: f32,                       // rotation origin in absolute key units
}

impl KeyGeometry {
    /// The four corners after rotation, clockwise from the unrotated top-left.
    pub fn corners(&self) -> [(f32, f32); 4];
    pub fn center(&self) -> (f32, f32);
    pub fn contains(&self, p: (f32, f32)) -> bool;
}

impl PhysicalLayout {
    /// Accepts the editor's info.json ({"layouts": {name: {"layout": [...]}}}),
    /// {"layout": [...]} or a bare [...]. `layout_name` picks one of several;
    /// None = the first in file order (for the Corne: "default_transform").
    pub fn from_json(json: &str, layout_name: Option<&str>) -> Result<PhysicalLayout, LayoutError>;
    /// (min_x, min_y, max_x, max_y) over all rotated corners.
    pub fn bounds(&self) -> (f32, f32, f32, f32);
    /// Topmost key containing the point (later keys win when they overlap), if any.
    pub fn hit_test(&self, p: (f32, f32)) -> Option<usize>;
}
```

Geometry is the QMK/KLE convention used by the hosted editor: `x`, `y` are the
unrotated top-left in absolute key units; the key is rotated by `r` degrees
around `(rx, ry)`, clockwise on screen. When `r` is set but `rx`/`ry` are
missing they default to the key's own `x`/`y`. Key index i of the layout is
binding index i of every layer.

## Which layout a keyboard is drawn with

Any keyboard can be opened; its picture comes from the first of these that
has a layout with exactly as many keys as the keymap has bindings per layer
(`studio/src/layouts.rs`, `zmk_core::catalog`):

1. `--layout <info.json>`: used for every keyboard, as given.
2. An `info.json` next to the keymap, or in the config repo's top folder:
   the user's own file wins. (A file that does not parse is reported in the
   status line and skipped.)
3. The built-in table, from [keymap-drawer](https://github.com/caksoylar/keymap-drawer)
   (MIT): ZMK keyboard name (the shield, else the keymap's file name) ->
   QMK keyboard + layout. Layouts keymap-drawer ships itself (Corne, Lily58,
   Sofle, Kyria, Ferris/Sweep, Glove80, ... 49 of them) are inside the binary;
   the rest are QMK's `info.json`, downloaded once from keyboards.qmk.fm and
   kept in `$XDG_CACHE_HOME/zmk-keymap-studio/qmk-layouts`. When a variant has
   another key count (5 vs 6 column Corne) the table's other entries are tried.
4. The built-in Corne (`data/corne-layout.json`), for a Corne the table does
   not know by name.
5. A plain 12-column grid: better than a wrong picture.

Opening a keymap never waits for the network: it starts with 1-5 and, when
the table knows the keyboard but its layout is not on this computer yet, the
download runs in the background and the picture is swapped in when it arrives
(the selection is cleared, since key numbers change). Only names from the
table are ever requested, never the user's own; a keyboard QMK does not have
is not asked about again for a week; offline just keeps the stand-in.

Not supported yet (those keyboards fall through to 4/5): ZMK's shared layouts
(60/65/75% boards, `zmk_shared_layout`) and parametrised grids
(`ortho_layout`), 80 of keymap-drawer's table entries.

## `zmk_core::keycodes`

```rust
pub struct Keycode {
    pub names: Vec<String>,     // first is the canonical/longest name, others are aliases
    pub description: String,
    pub symbol: Option<String>,
    pub context: String,        // "Keyboard", "Consumer", ...
}

pub struct SearchHit { pub index: usize, pub score: i32, pub name: String } // name = the alias that matched best

pub struct KeycodeCatalog { /* ... */ }

impl KeycodeCatalog {
    /// Loads data/zmk-keycodes.json via include_str!.
    pub fn bundled() -> KeycodeCatalog;
    pub fn all(&self) -> &[Keycode];
    pub fn get(&self, index: usize) -> &Keycode;
    pub fn find(&self, name: &str) -> Option<usize>; // by any alias, case-insensitive
    /// Ranked: exact alias match > alias prefix > alias substring > description
    /// word match > fuzzy subsequence. Shorter names win ties. Empty query = all, in file order.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit>;
}

pub struct Mods { pub ctrl: bool, pub shift: bool, pub alt: bool, pub gui: bool }

/// Map a keystroke as GPUI reports it (key name + modifiers) to a ZMK &kp parameter.
/// key "t" + ctrl+shift -> "LC(LS(T))"; "enter" -> "RET"; "1" + shift -> "LS(N1)";
/// "!" (if GPUI reports the shifted symbol) -> "EXCL"; "f5" -> "F5"; "space" -> "SPACE".
/// Modifier order when wrapping, outermost first: LC, LS, LA, LG.
/// A lone modifier key ("shift", "control", "alt", "super"/"platform") -> "LSHFT"/"LCTRL"/"LALT"/"LGUI".
/// Returns None for keys with no ZMK equivalent. Every name returned must exist in the catalogue.
pub fn keystroke_to_zmk(key: &str, mods: Mods) -> Option<String>;
```

## `studio` (UI)

`zmk-keymap-studio [<path/to/file.keymap>] [--layout <info.json>] [--layout-name <name>]`.
Default layout: `data/corne-layout.json`.

- **Start**: an explicit keymap opens directly (and must load). Without one
  the app reopens the last keymap (`$XDG_CONFIG_HOME/zmk-keymap-studio/settings.json`,
  which also keeps the two firmware checkboxes), else shows the **welcome
  screen**: the zmk-config repos found under the home folder (depth 4, hidden
  folders and `node_modules`/`target`/… skipped; `$ZMK_STUDIO_SEARCH`
  overrides where to look), named by shield ("Corne · nice!nano v2"), and
  **Other Folder…** (the system file picker: a config folder or a `.keymap`).
  If this computer cannot build the chosen keyboard's firmware yet, a second
  page offers the one-time download (**Download** / **Not Now**).
- **Switching keyboards**: Ctrl+O or a click on the keyboard name in the top
  bar shows the same chooser (with Cancel/Esc back), after the unsaved-changes
  prompt when there are edits. Each keymap gets a fresh editor, so undo,
  history and background jobs never carry over; a pending flash is cancelled.
- **Top bar**: keyboard name (and file name), layer tabs (display-name, else
  node name), a dirty marker, the firmware pill, **History**, **Save** (also
  Ctrl+S) and **Update Keyboard** (Ctrl+U). Save writes the keymap source back
  to the path.
- **Keyboard**: drawn on a `canvas` so rotated keys are real rotated shapes
  (GPUI cannot rotate divs or text). Key bodies are rotated rounded
  rectangles built with `PathBuilder`; the label stays upright, centred on the
  key's rotated centre. Labels: `&kp X` shows `X` (or its symbol), other
  behaviors show `mo 1`, `bt BT_SEL 0`, `▽` for `&trans`, blank for `&none`.
  Clicking uses `PhysicalLayout::hit_test`. The selected key is highlighted.
- **Inspector** (right side panel, never a modal): the selected key's binding;
  a search input that gets focus as soon as a key is selected; a result list
  (one line per keycode: name, then the description greyed out); Up/Down move
  the highlight, Enter assigns `&kp <name>` and moves the selection to the next
  key. A raw binding field accepts any text such as `&mo 2` + Enter. A
  **Press a key** toggle (and shortcut Ctrl+K) captures the next keystroke
  with `keystroke_to_zmk` and assigns it.
- **Undo**: Ctrl+Z restores the previous source.

### Firmware: build and update the keyboard locally

When the keymap sits in a zmk-config repo (an ancestor folder holds
`config/west.yml`), the app builds and flashes it without GitHub. Otherwise
Update Keyboard explains that and offers **Choose Keyboard…**.

- **Setup** (once): `scripts/zmk-setup.sh` puts a Python venv (west, ninja,
  CMake 3.x, Zephyr's and nanopb's requirements, via `uv`), the Zephyr SDK
  (ARM toolchain only) and a west workspace for the config's `west.yml` under
  `$ZMK_STUDIO_HOME` (default `~/.cache/zmk-keymap-studio`). The config repo
  is never written to, and nothing is registered in `~/.cmake`. The app asks
  first (welcome screen, Update Keyboard, or the pill), and editing goes on
  while it runs.
- **Targets** come from `build.yaml` as GitHub's workflow reads it (board ×
  shield, then `include`). The keymap's target is the central half: a
  `*dongle*` shield, else `*_left`, else the first target.
- **Every local build** also gets `module/` (`ZMK_EXTRA_MODULES`, merged with
  the repo's own and any in `cmake-args`). Where the build has a USB serial
  port (`CONFIG_USB_CDC_ACM`, which ZMK Studio's USB transport brings: in a
  split keyboard, the central half only) it sets
  `CONFIG_KEYMAP_STUDIO_USB_RESTART`: when the host sets the port to 1200 baud
  and then, within a second, to 2400 baud, the keyboard reboots into its UF2
  bootloader (`sys_reboot(0x57)`, as `&bootloader`). Two steps because Linux
  remembers a port's last baud rate and may send it again when another
  program opens the port: a single remembered rate never triggers it. ZMK
  Studio's clients open the port at 12500 (web) and 9600 (desktop).
- **Save** (Ctrl+S) writes the file, commits *only the keymap* to the repo's
  local git history (message: `Base: key 12 → &mt LCTRL ESC`, or
  `Edit 3 keys (Base, Raise)`), then builds the keymap's target in the
  background (`west build`, mirroring `build-user-config.yml`, with
  `-DZMK_CONFIG` pointing at the real config dir). A save during a build
  queues one rebuild. Nothing is ever pushed. Both are checkboxes in the
  inspector's Keyboard section.
- **Update Keyboard** (Ctrl+U) saves if needed, builds if the build is not of
  the saved text, then waits for a UF2 bootloader drive (mounting drives
  labelled like known bootloaders through `udisksctl`) whose `INFO_UF2.TXT`
  matches the board, and copies `zmk.uf2` onto it. The drive vanishing after
  every byte is written is success. While waiting, every 300 ms:
  - if the build has the restart module and the keyboard's serial port (found
    in sysfs by the build's `CONFIG_USB_DEVICE_VID/PID/PRODUCT`) can be
    opened, it is sent the restart signal, once;
  - the sheet shows **Restarting** for up to 6 s after that (or while a
    bootloader drive is appearing), else **Press reset twice** when the
    keyboard is on USB, else **Connect** (plug in the cable).
  Firmware without the module ignores the signal, so the first update from
  here, the right half, and any failure all end at "press reset twice".
- **Permission**: serial ports are `root:dialout`. When the port exists but
  cannot be opened, the sheet offers **Skip the reset button next time →
  Allow…**: pkexec (password) installs
  `/etc/udev/rules.d/70-zmk-keymap-studio.rules` (`TAG+="uaccess"` for the
  keyboard's VID:PID, and `ID_MM_DEVICE_IGNORE` so ModemManager never probes
  it), reloads udev and re-triggers tty devices. Optional: declining keeps
  the reset button. `zmk-fw rule <repo>` prints the rule for a manual
  `sudo tee`.
- **The update card** is a modal over the dimmed editor (the top bar stays
  usable, so the window can be moved and closed). While it is up it takes the
  keyboard: Enter is its main button, Esc its Cancel/Close, other keys do
  nothing (trying the freshly updated keyboard must not edit the keymap). On top, an animated
  drawing (`illustration.rs`) made from the real layout: the half being
  updated in its case, with the controller on its inner top edge, a USB-C
  cable and the reset button below the controller. One state at a time, each
  with its own animation: Getting ready (an arrow drops onto the board) ·
  Preparing the update (keys light up with the build's progress) · Connect
  (the cable plugs in) · Restarting (the controller pulses) · Press reset
  twice (the button ripples twice) · Installing (light sweeps across the
  keys) · Your keyboard is up to date (keys turn green, a check mark) ·
  failed (a red "!"). Under the drawing, Prepare → Restart → Install shows
  where the update is; then a title, one sentence, one main button. A failed
  build says "Line 23 of corne.keymap: …"; Show Details has the full output.
  When the firmware enables ZMK Studio, the done state notes that changes
  saved in ZMK Studio come first until "Restore Stock Settings".
- **The welcome screen** draws the chosen keyboard (both halves, each in its
  case) when the layout is known to match (a Corne with the built-in layout,
  or any keyboard with `--layout`), with small drawings in the list; the
  download page shows the half with the arrow. Otherwise an icon.
- **What is on the keyboard** (commit, target, time) is remembered per repo in
  `$ZMK_STUDIO_HOME/state.json`.
- **History** (Ctrl+H) replaces the inspector: the keymap's commits with
  "On keyboard" / "Built" badges, the selected commit's changed lines, and
  **Restore** (loads it as an undoable unsaved edit) / **Put on Keyboard**
  (restore, save as `Restore <hash>: <subject>`, update).

### Debug state (for automated checks)

`--debug-state <file.json>` makes the app rewrite that file (write to
`<file>.tmp`, then rename) at the end of every frame in which anything below
changed:

```json
{
  "screen": "studio",           // or "welcome" (see below)
  "window": {"x": 0, "y": 0, "width": 1400, "height": 900},
  "layer": 0,
  "selected": 13,
  "focus": "search",            // "search" | "raw" | "capture" | "keyboard" | null
  "capturing": false,
  "query": "ent",
  "results": ["ENTER", "KP_ENTER", "..."], // first 10 visible result names, in order
  "highlighted": 0,
  "dirty": true,
  "status": "Saved corne.keymap", // last status/error message shown in the UI
  "history_open": false,
  "firmware": {"available": true, "target": "corne_left", "ready": true,
               "setup": "idle",      // "idle" | "running" | "failed"
               "build": "done",      // "none" | "running" | "done" | "failed"
               "flash": "idle",      // "idle" | "connect" | "restarting" | "press-reset"
                                     // | "copying" | "done" | "failed"
               "panel": false, "on_keyboard": "950459d",
               "access": "ok",       // serial port permission: "ok" | "missing" | "asking" | "failed"
               "restart_failed": false},
  "keys": [ {"index": 0, "label": "TAB", "center": [123.4, 210.0],
             "corners": [[x,y],[x,y],[x,y],[x,y]]}, ... ]  // window coordinates, logical px
}
```

Key positions are in window-relative logical pixels, so a test clicks at
`window.x + center.x, window.y + center.y`.

On the welcome screen the file holds `{"screen": "welcome", "switching",
"scanning", "keyboards": [{"name", "board", "root", "keymap"}], "selected",
"page": {"name": "choose"} | {"name": "setup", "keymap", "update"},
"message", "window"}`. `scripts/xharness.py start -` starts the app without a
keymap.

## The assistant pane

Ctrl+Shift+A (or **Assistant** in the top bar) opens a terminal under the
editor that runs the user's own `claude` or `codex`, with their sign-in and
their approval settings: the app holds no API key and passes no flag that
skips approvals. Programs are looked for on `PATH`, `~/.local/bin` and
`~/.npm-global/bin`; `$ZMK_STUDIO_CLAUDE` / `$ZMK_STUDIO_CODEX` override.

- **Change my keyboard** runs in the zmk-config repo and is told which keymap
  is open.
- **Fix or improve this app** runs in the source checkout the binary was built
  from (hidden when there is none). **Restart app** starts the rebuilt binary;
  **Continue last … chat** reopens the agent's most recent
  conversation in that folder (its own `--continue` / `resume --last`).
- **The keymap changing on disk** (by the agent or anything else) is picked up
  within half a second, committed and built like a save, and can be undone.
  With unsaved edits, or when the new file can't be parsed, a banner asks what
  to keep, and Save never writes over a change it has not shown.
- While the terminal has focus it gets every key except Ctrl+Shift+A;
  Ctrl+Shift+C / Ctrl+Shift+V copy and paste. Not supported: input methods and
  dead keys.

`agent/term.rs` is the terminal session (`alacritty_terminal`) and the key
encoding; `agent/view.rs` paints it.
