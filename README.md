# ZMK Keymap Studio

A native desktop editor for [ZMK](https://zmk.dev) keymaps, written in Rust with
[GPUI Kit](https://crates.io/crates/gpui-kit).

- Edits your `.keymap` file in place: saving changes only the lines you touched.
  Comments, `#include`s and hand-aligned columns stay byte-for-byte identical.
- Finds your zmk-config repositories and builds and flashes firmware locally.
- Draws the keyboard from a physical layout (QMK-style `info.json`).

See [SPEC.md](SPEC.md) for the design.

## Acknowledgements

- **[keymap-editor](https://github.com/nickcoutsos/keymap-editor)** by Nick Coutsos
  (MIT): the browser-based ZMK keymap editor this project started from. This is a
  ground-up native rewrite; the idea and the `info.json` layout format come from there.
- **[ZMK Firmware](https://github.com/zmkfirmware/zmk)** (MIT): the keycode and
  behaviour data in `data/` and the sample keymap in `fixtures/`. See `data/LICENSE-ZMK`.
- **[GPUI Kit](https://crates.io/crates/gpui-kit)**: the UI framework. Its API guide in
  `docs/gpui-kit-skill/` is under Apache-2.0 / CC BY 4.0.
- **[tree-sitter](https://tree-sitter.github.io)** and `tree-sitter-devicetree`: keymap parsing.

## License

[MIT](LICENSE).
