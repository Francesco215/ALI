<p align="center">
  <img src="docs/images/ali-wings.gif" width="872" alt="Violet wings formed by the two halves of a Corne keyboard with a drifting field of ASCII characters around them">
</p>

<h1 align="center">ALI</h1>

<p align="center"><strong>A keyboard-first desktop editor for ZMK.</strong><br>
Edit keys on a drawing of your keyboard, save straight to your <code>.keymap</code>, and flash from the same app.</p>

<p align="center">
  <a href="https://github.com/Francesco215/ALI/releases/tag/mac-test-v0.1.0"><strong>macOS preview</strong></a> ·
  <a href="https://github.com/Francesco215/ALI/releases/latest/download/ALI-amd64.deb"><strong>Linux .deb</strong></a> ·
  <a href="https://github.com/Francesco215/ALI/releases/latest/download/ALI-x86_64.AppImage"><strong>Linux AppImage</strong></a>
</p>

<p align="center">
  <a href="docs/images/ali-demo.mp4?raw=true"><img src="docs/images/ali-demo.gif" width="928" alt="A Corne’s key labels change from QWERTY to Dvorak in a wave. ALI then shows the USB cable connecting, the firmware installing, and a green checkmark."></a><br>
  <sub>An illustrated remap followed by a simulated firmware update. <a href="docs/images/ali-demo.mp4?raw=true">Watch the full-quality MP4</a>.</sub>
</p>

## Install

- **macOS 15+ on Apple Silicon.** Unzip `ALI-macos-arm64.zip` and drag `ALI.app` to Applications.
  See the release for first-launch instructions. To update the preview, download and replace the app.
  [macOS preview](https://github.com/Francesco215/ALI/releases/tag/mac-test-v0.1.0)
- **Ubuntu or Debian on x86-64.** Open `ALI-amd64.deb` in your software installer or run
  `sudo apt install ./ALI-amd64.deb`. Install a newer package to update.
  [Linux releases](https://github.com/Francesco215/ALI/releases/latest)
- **Portable Linux on x86-64.** In the file’s properties, allow `ALI-x86_64.AppImage` to execute as a
  program and open it. Replace the AppImage to update. For a per-user launcher and automatic updates,
  download `install.sh` from Releases and run `bash install.sh`.
  [Linux releases](https://github.com/Francesco215/ALI/releases/latest)

## Open a keymap

Drop a `.keymap` or a ZMK config folder onto ALI, or paste its path or GitHub URL. For a private config,
ALI can use your existing Git or GitHub CLI credentials.

If you have the board handy, plug it in over USB and choose **I just have the keyboard** to import
an editable copy of its layers and bindings from compatible ZMK Studio firmware. Open the full
config to edit custom behavior definitions or build firmware.

Click a key, find the action you want, and press <kbd>Enter</kbd> to apply and move to the next key.
**Save** writes the edits to your source file and preserves comments, includes, and surrounding formatting.

## What you can do

<table>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/images/feature-edit.png"><img src="docs/images/feature-edit.png" alt="The Corne editor shows Space selected, with Space on tap and Lower on hold."></a>
      <h3>Edit on the board</h3>
      <p>Click a key to edit its tap and hold actions. Use built-in layouts such as Corne, Lily58, Sofle, and Glove80, or bring your own <code>info.json</code>. Set up combos, macros, layer rules, and knobs, or enter raw ZMK bindings. Editing works offline.</p>
      <a href="SPEC.md#which-layout-a-keyboard-is-drawn-with">Board layouts</a> · <a href="SPEC.md#combos-macros-layer-rules-hold-taps-and-knobs">Behavior editors</a>
    </td>
    <td width="50%" valign="top">
      <a href="docs/images/feature-flash.png"><img src="docs/images/feature-flash.png" alt="ALI’s firmware update screen shows the Corne connected by USB with a green checkmark."></a>
      <h3>Flash over USB</h3>
      <p>Open a supported ZMK config and choose <strong>Update Keyboard</strong>. ALI sets up the build tools in the background and guides you through installing. Enable builds on save, find the UF2 with <code>:manual</code>, or try the new mapping in <strong>Test</strong>.</p>
      <a href="SPEC.md#firmware-build-and-update-the-keyboard-locally">Firmware workflow</a>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/images/feature-layers.png"><img src="docs/images/feature-layers.png" alt="The Corne overlay shows five layers and a strip of key combinations for reaching them."></a>
      <h3>See every layer at a glance</h3>
      <p>Enable <strong>Layout shortcut</strong> under <strong>Keyboard</strong>. Press <kbd>Ctrl</kbd>+<kbd>Option</kbd>+<kbd>K</kbd> on macOS or <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>K</kbd> on Linux by default, even with the editor closed. The overlay reads a ZMK Studio keyboard over USB and can highlight the active layer on compatible firmware.</p>
      <a href="SPEC.md#layout-shortcut">Layout shortcut</a>
    </td>
    <td width="50%" valign="top">
      <a href="docs/images/feature-history.png"><img src="docs/images/feature-history.png" alt="The History panel shows a branching Git graph, changed line counts, and Restore and Put on Keyboard actions."></a>
      <h3>Go back to a layout you liked</h3>
      <p>Enable Git commits on save to keep a local history. Browse the graph and see which version is built or on the board. Choose <strong>Restore</strong> to keep editing an older version, or <strong>Put on Keyboard</strong> to flash it again.</p>
      <a href="SPEC.md#firmware-build-and-update-the-keyboard-locally">Keymap history</a>
    </td>
  </tr>
</table>

**Use your own assistant.** Run `:assistant` and copy the MCP setup command. With ALI open, a
connected client can read the keymap, explain what’s on screen, and preview or apply a batch of
edits as one undoable change. [Assistant connections](SPEC.md#assistant-connections)

## Keyboard shortcuts

| Action | Shortcut |
| --- | --- |
| Move across the board | Arrow keys or <kbd>H</kbd> <kbd>J</kbd> <kbd>K</kbd> <kbd>L</kbd> |
| Switch layers | <kbd>0</kbd>–<kbd>9</kbd> |
| Find a binding | <kbd>/</kbd> |
| Edit the selected key | <kbd>Enter</kbd> |
| Assign a key or shortcut by pressing it | <kbd>Ctrl</kbd>+<kbd>K</kbd> |
| Undo or save | <kbd>U</kbd> to undo, <kbd>Ctrl</kbd>+<kbd>S</kbd> to save |
| Update the keyboard | `:flash` |
| See all shortcuts | <kbd>?</kbd> |

On macOS, use <kbd>Command</kbd> for <kbd>Ctrl</kbd> shortcuts in the editor.

## Run from source

With stable Rust installed, run `./run.sh` to build and start ALI. On macOS, install the Xcode
Command Line Tools with `xcode-select --install` if needed.

Try the sample Corne on a disposable copy.

```sh
demo_dir=$(mktemp -d)
cp fixtures/corne.keymap "$demo_dir/corne.keymap"
./run.sh "$demo_dir/corne.keymap"
```

ALI is written in Rust with GPUI Kit. Run `cargo test --workspace` to test it.
[Design and implementation](SPEC.md) · [Contributor notes](AGENTS.md)

<details>
<summary>Release packaging</summary>

Run the release workflow manually to produce test artifacts. Build packages locally with
`scripts/package-appimage.sh`, `scripts/package-deb.sh`, or `scripts/package-macos.sh` on the target
platform. Packages go to `target/dist/`. Run `scripts/install.sh --local` to install a locally built
AppImage. [Release workflow](.github/workflows/release.yml)

For a signed and notarized Mac ZIP on a version tag, configure these GitHub Actions secrets.

| Secret | Value |
| --- | --- |
| `MACOS_CERTIFICATE_P12` | Base64-encoded Developer ID Application certificate and private key export |
| `MACOS_CERTIFICATE_PASSWORD` | Password for the `.p12` export |
| `MACOS_NOTARY_API_KEY` | Base64-encoded App Store Connect team API private key (`.p8`) |
| `MACOS_NOTARY_KEY_ID` | App Store Connect API key ID |
| `MACOS_NOTARY_ISSUER` | App Store Connect API issuer ID |

Keep the same Apple Developer Team for future signed releases so installed copies can verify their updates.

</details>

## Credits

ALI stands for Advanced Layout Interface. *Ali* means *wings* in Italian, and the logo turns the two halves of a 42-key Corne by 25° to form a pair of wings.

- Nick Coutsos’s browser-based **keymap-editor** inspired ALI and its use of `info.json` layouts.
  [keymap-editor](https://github.com/nickcoutsos/keymap-editor)
- Cem Aksoylar’s **keymap-drawer** provides the board catalog and bundled layout data. **QMK** provides
  additional board layouts. [keymap-drawer](https://github.com/caksoylar/keymap-drawer) · [Layout data license](data/keymap-drawer/LICENSE) · [QMK](https://qmk.fm)
- **ZMK Firmware** provides keycode and behavior data and the Corne example.
  [ZMK](https://github.com/zmkfirmware/zmk) · [Data license](data/LICENSE-ZMK)
- **JetBrains Mono** is the typeface, **GPUI Kit** is the UI framework, and **Tree-sitter** parses
  keymaps with its devicetree grammar.
  [Font license](data/fonts/LICENSE-JetBrainsMono) · [GPUI Kit guide](docs/gpui-kit-skill/) · [Tree-sitter](https://tree-sitter.github.io)

[MIT License](LICENSE)
