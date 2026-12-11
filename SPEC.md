# ALI · Advanced Layout Interface

A native ZMK keymap editor built with GPUI Kit. The original Ubuntu spike
proved three things:

1. **Rendering**: the Corne layout (`data/corne-layout.json`) draws with its
   rotated thumb keys in the right places, and clicking any key selects exactly
   that key.
2. **Saving**: loading `fixtures/corne.keymap`, changing one key and saving
   changes exactly one line of the file. Comments, `#include`s, tabs, the
   hand-aligned columns and everything else stay byte-for-byte identical.
3. **Editing**: a search over keycodes and behaviors that opens with Enter on
   the selected key and commits on Enter, plus press-to-assign that turns a
   real keystroke such as `Ctrl+Shift+T` into `&kp LC(LS(T))`.

Layout of the workspace:

| Path | What |
| --- | --- |
| `crates/zmk-core` | Pure Rust: keymap parsing/editing, physical layouts, keycode catalogue. No UI. |
| `crates/zmk-firmware` | Pure Rust, no UI: local firmware builds, UF2 flashing, restarting the keyboard over USB, git history (and the `zmk-fw` CLI). |
| `crates/zmk-firmware/module/` | A Zephyr module added to every local build: restart into the bootloader on a USB serial signal (see below). |
| `crates/studio` | The GPUI Kit app (`ali` binary). |
| `crates/studio/src/agent/` | Assistant setup and the local MCP server (see below). |
| `scripts/zmk-setup.sh` | Installs the build environment (built into the binary; the app and `zmk-fw setup` run it). |
| `data/` | `corne-layout.json` (QMK-style info.json), `zmk-keycodes.json` and `zmk-behaviors.json` (ZMK, MIT, see `data/LICENSE-ZMK`), `keymap-drawer/` (keyboard-to-layout table and layouts from keymap-drawer, MIT, rebuilt by `scripts/vendor-keymap-drawer.py`), `fonts/` (JetBrains Mono, OFL, built into the binary). |
| `fixtures/corne.keymap` | A copy of a real hand-written Corne keymap. Never edit it in place: tests copy it. |
| `docs/gpui-kit-skill/` | GPUI Kit's own API guide (Apache-2.0 / CC BY 4.0). Read it before writing UI code. |

## Linux distribution

The native amd64 package for Ubuntu and Debian installs the ALI launcher and
its violet wing icons in the system applications menu and provides the `ali`
command. The package manager handles installation, removal, and upgrades to
newer downloaded packages. The package and desktop entry retain their original
IDs so upgrades and pinned launchers keep working. The native package also
keeps the previous executable path as an alias for existing integrations.

The Linux installer downloads the x86_64 AppImage from the latest release of
`Francesco215/ALI`, using GitHub CLI sign-in when needed. It verifies the SHA-256
checksum and adds a desktop launcher with the violet wing icon and an `ali`
command under `~/.local/bin`. The managed copy lives in `$XDG_DATA_HOME/ali`
(normally `~/.local/share/ali`). The installed launcher points directly to its
icon file, and the app embeds the same artwork for X11 window icons.

The managed app checks on launch or on `:update-app`. It downloads in the
background and replaces the executable only after verification. The open session
continues until the user closes it. The update check also refreshes the old
display name in an existing managed launcher. A portable copy can be updated by
hand or through Gear Lever. `:update` continues to install firmware on the keyboard.

`scripts/package-appimage.sh` writes the AppImage, SHA-256 checksum and zsync
metadata to `target/dist/`. Run `scripts/install.sh --local` to install that
AppImage from the checkout. `scripts/package-deb.sh` writes `ALI-amd64.deb`
to the same folder and accepts a package version, defaulting to the studio
crate version. The Linux release workflow builds both packages on Ubuntu 22.04.
A manual run produces a test artifact. A version tag such as `v0.1.0` runs the
tests and publishes both packages, the AppImage metadata and `install.sh` on
GitHub Releases, with the wing icon and an install link in the release notes.

## macOS distribution

ALI builds natively on Apple Silicon. `scripts/package-macos.sh` bundles the
binary and wing icon as `ALI.app` for macOS 15 or later. It writes
`ALI-macos-arm64.zip` and its SHA-256 checksum to `target/dist/`. The version in
the bundle comes from the release tag, or from the studio crate for local builds.
The macOS job builds and tests on Apple Silicon. A manual run produces a test
artifact. A version tag in `Francesco215/ALI` publishes the Mac download with
the Linux packages when Developer ID signing and Apple notarization are configured.

Install the bundle directly in `/Applications` or `~/Applications`. ALI checks
for updates on launch and through **ALI → Check for Updates** or `:update-app`.
The updater reads the latest GitHub release, using a local GitHub CLI sign-in
when needed, and compares its stable version against the bundle. It downloads
the ZIP and checksum from that version's tag.
It checks the archive's SHA-256 and verifies the replacement's bundle identity,
version, Developer ID team and notarization before swapping the two bundles in
one operation. The editor keeps running and shows when an update is ready.
Quitting and reopening ALI loads the new version. **ALI → Releases on GitHub**
opens the download page for manual installs and updates. Keymaps, settings and
the firmware tools are stored outside the app bundle.

The window uses macOS traffic lights. Command works for ALI shortcuts, with
Control retained for existing keyboard and assistant workflows. Use
`--debug-state` with a disposable keymap for native editor smoke checks. The
Xvfb harness remains the Linux test entry point.

## Layout shortcut

**Keyboard → Layout shortcut → Enable** registers a desktop shortcut and
starts a small login helper. The default is Ctrl+Option+K on macOS and
Ctrl+Alt+K on Linux. macOS uses the bundled login item and may ask for approval.
Linux uses an X11 key grab or the desktop's Global Shortcuts portal on Wayland.
The desktop can choose a different key combination in its portal dialog.
**Turn off** removes the login item and stops the helper.

The helper waits for desktop events. The overlay process starts only when
requested, including when the editor is closed. It reads the saved keyboard
selection and asks that keyboard for its current ZMK Studio layers, bindings
and geometry over USB. If the read fails, it can show the last successful
read for that selection with a **Last seen** label. It never writes keyboard
settings. `ali --show-layout` is the manual launcher for desktop shortcuts.

The translucent overlay shows all layers at once and closes after four
seconds. On supported firmware the active layer's assigned keys turn green.
The shortcut strip below the layer maps shows a tiny keyboard per layer with
a known shortcut, highlighting only the keys to press. It uses direct layer
bindings on Base or unrestricted momentary and switch-to-layer combos
reported by the keyboard. Combo hints are available after a compatible
firmware update.
Shortcut entries are centered on each row. Between two and six entries fit
per row, depending on the overlay width. Additional shortcuts wrap onto
more rows.
The ZMK module sends layer updates briefly after a read-only request and stays
quiet during normal typing. ALI adds the layer report to compatible local
firmware builds using a build-local copy of the Studio message schema. Stock
Studio firmware can still provide the layout.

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
    /// A layer after the last one, every key `&trans`, rows like the last
    /// layer's. Only adds lines; layer numbers do not change.
    pub fn add_layer(&mut self, display_name: &str) -> Result<(), KeymapError>;
    /// Change (or add) one `display-name` line.
    pub fn rename_layer(&mut self, layer: usize, display_name: &str) -> Result<(), KeymapError>;
    /// Summaries of combos, macro names and locally defined actions.
    pub fn combos(&self) -> &[Combo];
    pub fn macros(&self) -> &[String];
    pub fn local_behaviors(&self) -> &[(String, usize)];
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
- The configuration forms use the same source and undo history. They edit named
  declarations and individual properties or list entries using their byte ranges.
  New definitions extend an existing section or insert a new section. A form
  is applied as one edit and only after the resulting keymap has parsed.

## `zmk_core::layout`

```rust
pub struct PhysicalLayout {
    pub name: String,
    pub keys: Vec<KeyGeometry>,
    pub encoders: Vec<EncoderGeometry>,
}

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

`ali [<path/to/file.keymap>] [--layout <info.json>] [--layout-name <name>]`.
Default layout: `data/corne-layout.json`.

The window title is **ALI** on startup and includes the keymap filename in
the editor.

The look is a terminal-style editor (`theme.rs`, `tui.rs`): Tokyo Night
colours, JetBrains Mono, square panes with their titles in the border, the current
**mode** top left and the keys that work now along the bottom. The same
colours are given to gpui-component's theme, so its inputs, buttons,
checkboxes and dialogs match. Inputs use a baseline and a caret. Keyboard
focus underlines the labels of buttons and checkboxes. The keyboard is drawn
as physical keycaps.

All app screens, menus, forms, and dialogs use the theme's shared rem scale.
At the default 16 px base, page headings use 20 px, dialog and form titles
use 16 px, and pane titles, body text, and controls use 14 px. Shortcuts and
secondary metadata use 12 px. Resizing changes how much content fits on
screen. The text sizes stay steady.

- **Start**: an explicit keymap opens directly (and must load). Without one
  the app reopens the last keymap (`$XDG_CONFIG_HOME/zmk-keymap-studio/settings.json`,
  which also keeps the two firmware checkboxes and chosen layout files). If
  nothing was ever opened here, the **setup** runs; if the last keymap no
  longer loads, the **chooser** shows why. The first launch into setup opens
  with the landing page’s Corne wings tinted violet in the app (42 keys, each half
  rotated 25°) and a quiet, drifting ASCII field. After
  about 2.4 seconds it goes to the USB connection step. Enter, Escape, or **Skip intro**
  continues immediately. With reduced motion the field stays still. A
  `first-launch` marker beside the settings file records the visit even if
  the window closes before a keymap is chosen.
- **Setup** (`welcome.rs`, also `:setup` and the chooser's "Set up step by
  step"): a centered card shows the current step, its progress, and at most
  two short sentences of guidance. The card scrolls in short windows. The USB drawing shows where the cable
  plugs in and folder and cloud icons distinguish the two keymap sources.
  1. Ask whether the user has their config. **I just have the keyboard**
     attempts a read over USB using the ZMK Studio protocol. Plugging in a
     supported keyboard also retries the connection. A successful read opens
     a local copy of its layers and bindings under the app's settings folder
     and uses its active physical layout when available. Device-specific
     bindings keep their numeric parameters. The original source and Git
     history come from a config. **Open a config** is available if the device
     cannot be read.
  2. Open the config and confirm the shape. Drop a folder or `.keymap` file,
     paste a local path or GitHub URL, or choose **Browse files**. A selected
     parent folder is searched for configs. One match opens immediately and
     multiple matches are listed. Linux also searches the home folder to
     depth 4. Set `$ZMK_STUDIO_SEARCH` to supply explicit search roots on either
     platform. GitHub repositories are cloned into the home folder, reusing
     an existing clone of the same repository when present. Git tries existing
     credentials first and can use a local `gh` sign-in for private GitHub
     repositories. On macOS, cloning and local history use an installed Git
     directly when Finder's PATH points to the system launcher. Leaving the
     GitHub step or editing the address lets the
     current download finish without taking the user away from their choice.
     **Other key settings…** lets the user switch to another keymap.
     **Choose another shape…** (`n`) opens a gallery of bundled keyboards
     under **Setup · 2 of 2**. Search comes first. The cards have names in
     their borders and center a large preview of each shape. Only the title
     and keycaps turn green on the highlighted card. The current shape is
     highlighted first when it is in the gallery. Browse compatible shapes
     first, with other key counts below for reference. Typing filters to
     compatible matches and accepts single-character typos in board names.
     Click a compatible card or use ↑ and ↓ to highlight it. Enter or
     **Use [keyboard]** confirms it, and Esc returns to the previous
     shape preview. The footer shows those shortcuts and offers a custom
     layout file.
     Studio remembers the selected layout for this keymap. An explicit choice
     in setup also overrides the launch layout when setup opens the editor.
  In the editor, the first-change tour shows one centered instruction above
  the keyboard at a time: select a key, edit it, then use `:flash` (or `:w`
  for a standalone keymap). The tour can be skipped or replayed with `:tour`.
- **Chooser** (Ctrl+O, a click on the keyboard name, `:open`): the found
  keyboards, **other folder…**, and the setup. After the unsaved-changes
  prompt when there are edits.
  Each keymap gets a fresh editor, so undo, history and background jobs never
  carry over; a pending flash is cancelled.
- **Editor**: The title bar shows the mode, the keyboard and file picker,
  an unsaved marker when needed, and **History**, **Save** and green
  **Update Keyboard** actions. The sidebar highlights the active layer.
  Click a layer or press `0`–`9` to switch, and use **+ add a layer** to
  add one. **Combos**, **Macros**, **Layer rules** and **Hold-taps** sit beneath
  Layers. Click a row to edit it or use the Add button.
  The keyboard fills the main pane and stays in place on selection. Keycap
  legends scale with the drawing.
  Right-click a key to see what it does, review its binding and parameters,
  **Edit**, or **Press a key**.
- **Test**: A small text area below the keymap shows what the connected keyboard
  types. Click it or focus it with Tab to type and edit practice text. The field
  takes the keystrokes while focused, and Esc returns to the editor. Practice
  text lives in the current editor session.
- **Footer**: Normal mode shows clickable Find, Command, Undo and Help
  shortcuts, action feedback and firmware status, and **Activity** for
  past messages and the startup summary. **Keyboard** opens config details
  and the two checkboxes.
  The standalone keymap label explains how to open a config for updates.
  Assistant setup is in Help, and modes with active input show their own
  shortcuts.
- **Keyboard**: drawn on a `canvas` so rotated keys are real rotated shapes
  (GPUI cannot rotate divs or text). Each cap has a side below its face.
  The selected cap lifts slightly and has a solid green face with dark
  upright labels. Hold-taps show the tap with the hold above (`SFT` over
  `F`, `L1` over `SPACE`). On unselected caps, colour says the kind
  (amber hold, purple layer). Clicking uses
  `PhysicalLayout::hit_test`.
- **Normal mode** (no field focused): `h j k l` / arrows select,
  Enter edits the selection, and a click both selects and edits. `0`–`9`
  shows a layer, `/` finds a key, `:`
  opens the command line, `u` undoes, `?` lists everything. Ctrl+S save,
  Ctrl+U update the keyboard, Ctrl+H history, Ctrl+O chooser, Ctrl+Z undo,
  Ctrl+K press-to-assign.
- **Edit mode** (`studio/key_editor.rs`, `finder.rs`): a row under the
  keyboard shows the selected key's action and its current values. On a
  hold-tap, Tap is focused first, and Hold keeps its value when Tap changes.
  Typing a key name, alias or symbol opens the fuzzy keycode results below
  the row. For example, `pgdn` finds `PG_DN`. Click a result or use ↑ and ↓
  and Enter to apply it and edit the next key, wrapping at the end of the
  layer. **Apply & next** does the same. A repeated Enter on an untouched
  key leaves it alone.
  Click the action or press Alt+A to search for a different action. Changing
  a key press to a hold-tap keeps the key press as Tap. Matching fields
  retain their values when the new action uses them. Choices such as
  Bluetooth commands, slots, mouse buttons and layers use the same search
  panel. The slot is shown only when the Bluetooth command takes one.
  Tab and Shift+Tab move between fields. Esc closes the search first,
  then cancels the draft. Selecting another key or layer discards the draft.
  Local custom actions can be assigned by name. The row can show the arguments
  of macros and custom hold-taps from their definitions. **Edit binding text** in the
  action search accepts raw bindings, and a whole binding such as
  `&mo 2` can also be typed directly in the key search.
- **Command line** (`commands.rs`), with completions above it: `:w`, `:wq`,
  `:q`, `:flash`, `:manual` (open the folder with the built firmware),
  `:layer <name|n>`, `:layer new <name>`, `:layer rename <name>`,
  `:bind <binding>`, `:combo`, `:macro`, `:layer-rule`, `:hold-tap`, `:knob`,
  `:undo`, `:history`, `:open`, `:assistant`, `:doctor`,
  `:tour`, `:setup`, `:help`.
- **Find** (`/`): jumps to the best match on this layer, else another; ↑ ↓
  go through the matches, Esc goes back.
- **Undo**: Ctrl+Z or `u` restores the previous source. Adding or renaming a
  layer or applying a configuration form is one undo step.

### Combos, macros, layer rules, hold-taps and knobs

- **Combos**: pick two or more positions on a copy of the base layer drawing,
  or enter their numbers. Use the binding picker for the action. Set the time
  within which the keys must be pressed, restrict the combo to specific layers,
  or have it release after all its keys lift.
- **Macros**: add, replace, move and remove steps with the binding picker. Set
  the initial delay and tap duration. The picker offers macro controls for
  pressing, tapping, releasing, waiting for release, changing timings and
  forwarding arguments into the next action. Use the **macro argument** result
  as the value to be filled in at runtime. ALI updates the declaration for zero,
  one or two arguments and checks for assignments in this file before changing
  its argument count. Named macros appear in the binding picker, which can infer
  argument types from the actions they are forwarded to.
- **Layer rules**: choose the layers that must all be active, then choose the
  layer that turns on. The layer buttons use IDs common to builds with and
  without ZMK Studio. Rules that reference ambiguous IDs can be edited in the
  source file.
- **Hold-taps**: pick the behavior on hold and on tap, choose how another key
  affects that decision, and set the tapping term, quick-tap time or prior idle
  time. Use the drawing to select positions for home-row mods. Assign the named
  hold-tap from the binding picker and choose its two arguments.
- **Knobs**: select a knob near the keyboard and set its clockwise and
  counterclockwise actions for the current layer. Optional layout metadata
  `"sensors": [{"label":"Left knob", "x":2, "y":3}]` gives knob centers in key
  units in sensor binding order. It may appear on a layout or at the top level
  of an `info.json`. Knobs with known bindings or sensor declarations are also
  listed as buttons below the drawing. `:knob` opens the first knob when its
  hardware is defined in another file. `:knob 2` opens the second. Assign knobs
  in order on each layer. Clearing the last assignment lets that knob fall
  through to a lower active layer. Shared rotation definitions retain their
  settings when an assignment changes on one layer.

The forms reuse the key editor's action search. **Use action** returns to the
form, and **Apply** (Ctrl+Enter) keeps the change in the editor. Save (Ctrl+S) writes it to
the keymap. Escape closes the picker or cancels the form. These forms work with
explicit definitions in the open file. Definitions assembled by the C
preprocessor or brought in through includes can be changed in their source
files. ALI leaves unsupported properties and their comments in place when
you edit other settings.

### Firmware: build and update the keyboard locally

When the keymap sits in a zmk-config repo (an ancestor folder holds
`config/west.yml`), the app builds and flashes it without GitHub. Otherwise
Update Keyboard explains that and offers **Choose Keyboard…**.

- **Local build setup** starts on request from **Update Keyboard** or the
  firmware status chip. Opening a keymap goes straight to the editor. The
  setup dialog explains that download size depends on what is already installed
  and offers **Not Now**. After confirmation, setup runs silently in the
  background and the editor stays available.
- `scripts/zmk-setup.sh` prepares a Python environment (west, Ninja, CMake 3.x,
  Zephyr's and nanopb's requirements, via `uv`) and a west workspace for the
  config's `west.yml` under `$ZMK_STUDIO_HOME` (default
  `~/.cache/zmk-keymap-studio`). On macOS and Linux, it checks
  `ZEPHYR_SDK_INSTALL_DIR`, its managed cache and standard Zephyr SDK locations.
  It reuses the requested SDK version after an ARM compile, link and binary
  conversion check. Otherwise it installs the managed ARM-only SDK for the
  host and required version. Setup publishes the selected SDK only after
  success. The app and CLI serialize work on the shared workspace, and changing
  SDKs refreshes the build directory's CMake configuration. The config
  repository and the user's CMake package registry are read-only to setup.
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
  queues one rebuild. Nothing is ever pushed. Both are checkboxes in
  **Keyboard details**, opened from the footer.
- **Update Keyboard** (Ctrl+U, Cmd+U on macOS) saves if needed, builds if the
  build is not of the saved text, then waits for a UF2 bootloader drive whose
  `INFO_UF2.TXT` matches the board, and copies `zmk.uf2` onto it. Linux mounts
  drives labelled like known bootloaders through `udisksctl`. macOS discovers
  already-mounted FAT volumes in `/Volumes`. The drive vanishing after
  every byte is written is success. While waiting, every 300 ms:
  - if the build has the restart module and the keyboard's serial port can
    be opened, it is sent the restart signal once. The app matches the build's
    `CONFIG_USB_DEVICE_VID/PID/PRODUCT` using sysfs on Linux and IOKit on macOS;
  - the sheet shows **Restarting** for up to 6 s after that (or while a
    bootloader drive is appearing), else **Press reset twice** when the
    keyboard is on USB, else **Connect** (plug in the cable).
  Firmware without the module ignores the signal, so the first update from
  here, the right half, and any failure all end at "press reset twice".
- **Permission on Linux**: serial ports are `root:dialout`. When the port exists but
  cannot be opened, the sheet offers **Skip the reset button next time →
  Allow…**: pkexec (password) installs
  `/etc/udev/rules.d/70-zmk-keymap-studio.rules` (`TAG+="uaccess"` for the
  keyboard's VID:PID, and `ID_MM_DEVICE_IGNORE` so ModemManager never probes
  it), reloads udev and re-triggers tty devices. Optional: declining keeps
  the reset button. `zmk-fw rule <repo>` prints the rule for a manual
  `sudo tee`. On macOS, the app uses the keyboard's serial callout port when it
  can open it. The reset button and `:manual` work in both flows.
- **The update screen** (FLASH mode) covers everything but the status line,
  so the window can be moved and closed: the steps on the left (Prepare, Plug
  in, Restart, Install, Done), the log below, and in the middle an animated
  drawing (`illustration.rs`) made from the real layout: the half being
  updated in its case, with the controller on its inner top edge, a USB-C
  cable and the reset button below the controller. One state at a time, each
  with its own animation: Getting ready (an arrow drops onto the board) ·
  Preparing the update (keys light up with the build's progress) · Connect
  (the cable plugs in) · Restarting (the controller pulses) · Press reset
  twice (the button ripples twice) · Installing (light sweeps across the
  keys) · Your keyboard is up to date (keys turn green, a check mark) ·
  failed (a red "!"). Under it, a title, one sentence, one main button, and
  once built, `m` to copy the firmware by hand. In a short window the drawing
  and log use less space so the update state and controls stay visible. Enter
  activates the main button, Esc cancels or closes the screen, and other keys do nothing (trying the
  freshly updated keyboard must not edit the keymap). A failed build says
  "Line 23 of corne.keymap: …"; Show Details has the full output. When the
  firmware enables ZMK Studio, the done state notes that changes saved in ZMK
  Studio come first until "Restore Stock Settings".
- **The chooser** draws small pictures of the keyboards when the layout is
  known to match; the download page shows the half with the arrow.
- **What is on the keyboard** (commit, target, time) is remembered per repo in
  `$ZMK_STUDIO_HOME/state.json`.
- **History** (Ctrl+H, `:history`) draws the current branch's keymap history
  in the right pane. A narrow graph follows the commits, including branches
  that touched the keymap and were merged. Click a row or use ↑/↓ (or j/k)
  while the pane has focus. The selected row opens inline with the hash,
  "on keyboard" or "built" status, green added and red removed keymap line
  counts (for example, `+5 -2`), and **Restore** (loads it as an undoable
  unsaved edit). In a keyboard config, **Put on Keyboard** restores, saves as
  `Restore <hash>: <subject>` and updates the keyboard. Escape closes the pane.
  Saves that add or rename a layer say so in the commit message.
- **Keyboard** details show the GitHub repository when the work tree has a
  GitHub remote. **Connect to GitHub** adds a remote for an existing GitHub
  repository. History links to the repository or opens Keyboard details
  to connect one. Saving remains local.
- A Git conflict or unfinished merge operation pauses saving and keyboard
  updates and opens History. The notice suggests using the MCP to let an
  agent fix the merge conflict and offers **Copy Details** and **Open
  Repository**.
  When opening a conflicted keymap, ALI can show the last committed version
  while the operation is in progress.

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
  "focus": "search",            // "search" (key editor) | "command" | "capture" | "keyboard" | "test" | null
  "mode": "edit",               // "normal" | "edit" | "command" | "find" | "press a key" | "flash" | "test"
  "capturing": false,
  "query": "ent",               // typed in the key editor or the command line
  "results": ["ENTER", "KP_ENTER", "..."], // first 10 choices (editor) or completions (command)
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

On the welcome screens the file holds `{"screen": "welcome", "switching",
"scanning", "keyboards": [{"name", "board", "root", "keymap"}], "selected",
"page": {"name": "choose"} | {"name": "setup", "keymap", "update"} (the
download page) | {"name": "plug" | "keymap" | "shape" | "gallery" | "tools"}
(setup steps), "message", "connected": ["Corne"], "window"}`.
The gallery page includes the search query, compatible matches, the name
of the highlighted shape, and the number of visible shapes with other key
counts.
The first-launch splash reports `{"screen": "splash", "window": ...}`.
`scripts/xharness.py start -` starts the app without a keymap.

## Assistant connections

**Assistant setup** in Help, Ctrl+Shift+A, or `:assistant` shows one `mcp add` command with a
**Copy** button. The user can paste it into their assistant or prefix it with the
assistant’s CLI name where supported. The command includes the path to the
current ALI executable (the outer AppImage when installed) and the editor socket.

The assistant starts `ali --mcp <socket>` as its stdio server. The
server forwards tool calls to the running editor over a socket in a private
directory. One ALI instance owns that connection at a time.

- `read_keymap` returns the physical layout, layers, bindings, and revision,
  including any unsaved applied edits. It also returns editable settings
  definitions and each layer's knob assignments. Layer and key indices start at zero.
- `preview_keymap_changes` validates a batch of binding edits against that
  revision and returns the previous and proposed bindings.
- `apply_keymap_changes` puts a validated batch into the editor as a single
  undoable edit. The revision prevents a stale request from applying after the
  keyboard or keymap changes. The user reviews the edit and saves it through the
  usual editor path, which preserves formatting and handles external changes.

For guidance and interaction, `read_app_state` reports the welcome or editor
screen, current controls and text, keyboard positions, open drafts, search
results, dialogs, activity messages, history and firmware progress. It works
with the app as launched normally. The assistant can read it to give the user
one instruction at a time or operate the controls on request.

`interact_with_app` presses a key or shortcut, types into the focused field,
clicks, hovers, scrolls, or drags inside ALI. A target can be a control number
from the current screen or a point in window-relative logical pixels. Read the
screen again after an interaction and use its new revision. If another action
has changed the screen, a request with the old revision is rejected.
The same handlers run as when the user clicks or types. Edits use ALI's
validation and undo. Save, switching keymaps, restoring history, and updating
firmware follow the usual dialogs and status messages.

`choose_local_path` supplies an absolute path to the keyboard chooser or
layout gallery in place of the system file picker. System prompts and physical
steps, such as connecting a keyboard or pressing its reset button, remain
visible to the user. The assistant can guide the user from ALI's current status.

Direct edits made on disk are picked up by the existing file watcher. If the
editor has unsaved changes or the new file cannot be parsed, a banner asks the
user what to keep.
