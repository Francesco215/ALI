# ZMK Keymap Studio

A native desktop editor for [ZMK](https://zmk.dev) keymaps, written in Rust with
[GPUI Kit](https://crates.io/crates/gpui-kit).

- Edits your `.keymap` file in place: saving changes only the lines you touched.
  Comments, `#include`s and hand-aligned columns stay byte-for-byte identical.
- Finds your zmk-config repositories (or gets one from GitHub) and builds and flashes
  firmware locally.
- Looks and works like a terminal editor: vim-style keys, `:` commands, and a first-run
  setup that walks you through one step at a time. Everything also works with the mouse.
- Has Claude Code or Codex built in (Ctrl+Shift+A): ask for keymap changes in your own words,
  or have them fix the app itself and open a pull request. Uses the one you have installed
  and signed in to.
- Draws any keyboard, not just one: from your own `info.json` if the config repo has one,
  else from a built-in table of ZMK boards (about 170) whose layouts are bundled or downloaded
  once from QMK. See [SPEC.md](SPEC.md#which-layout-a-keyboard-is-drawn-with).

Network use: besides the one-time build tools download (and, if you choose it in the setup,
copying your config from GitHub), the app fetches a keyboard's layout
(a few KB) from keyboards.qmk.fm the first time it sees a board whose layout it does not ship.
It sends nothing but that board's name from a fixed list, and works offline without it.

See [SPEC.md](SPEC.md) for the design.

## Acknowledgements

- **[keymap-editor](https://github.com/nickcoutsos/keymap-editor)** by Nick Coutsos
  (MIT): the browser-based ZMK keymap editor this project started from. This is a
  ground-up native rewrite; the idea and the `info.json` layout format come from there.
- **[keymap-drawer](https://github.com/caksoylar/keymap-drawer)** by Cem Aksoylar (MIT):
  the table that says which layout belongs to which ZMK keyboard, and the layouts it
  ships (`data/keymap-drawer/`, with its licence). Rebuilt with `scripts/vendor-keymap-drawer.py`.
- **[QMK](https://qmk.fm)** keyboard metadata: layouts not bundled are downloaded from
  its public API.
- **[ZMK Firmware](https://github.com/zmkfirmware/zmk)** (MIT): the keycode and
  behaviour data in `data/` and the sample keymap in `fixtures/`. See `data/LICENSE-ZMK`.
- **[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono)**: the typeface, under
  the SIL Open Font License (`data/fonts/LICENSE-JetBrainsMono`).
- **[GPUI Kit](https://crates.io/crates/gpui-kit)**: the UI framework. Its API guide in
  `docs/gpui-kit-skill/` is under Apache-2.0 / CC BY 4.0.
- **[tree-sitter](https://tree-sitter.github.io)** and `tree-sitter-devicetree`: keymap parsing.

## License

[MIT](LICENSE).
