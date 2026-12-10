<p align="center">
  <img src="docs/images/ali-wings.gif" width="872" alt="Violet bitmap wings with a drifting field of ASCII characters around them">
</p>

# ALI · Advanced Layout Interface

A keyboard-first desktop editor for ZMK. Pick a key on a drawing of your board,
change what it does, and save it straight back to your `.keymap` file.
Your comments, includes, and hand-aligned columns stay where you put them.

*Ali* means *wings* in Italian. The mark is a split keyboard with its wings spread.

## Give Space a second job

Say you want your right thumb to type a space when tapped and open layer 1 when held.
Click **Space**, type `&lt 1 SPACE`, and press **Enter**.
You'll see both jobs on the keycap. Press **Ctrl+S** to save.

![ALI editing a Corne keymap. The right thumb key shows layer 1 above Space, and the inspector shows its binding.](docs/images/corne-editor.png)

## Install on macOS

On an Apple Silicon Mac with macOS 15 or later, download **ALI-macos-arm64.zip**
from [Releases](https://github.com/Francesco215/ALI/releases). Unzip it, drag
**ALI.app** to **Applications**, and open it from there. You can also use the
Applications folder in your home folder.

ALI checks for updates when it opens. You can also choose **ALI → Check for
Updates** or type `:update-app` in the editor. When an update is ready, quit and
reopen ALI. For a private release, sign in with `gh auth login --hostname
github.com` once to let ALI use your GitHub CLI account. You can also sign in
to GitHub in your browser, get the ZIP from Releases, and replace ALI.app in
Applications. Your keymaps and settings stay where they are.

## Install on Linux

On Ubuntu or Debian with a 64-bit Intel or AMD processor, download
**ALI-amd64.deb** from [Releases](https://github.com/Francesco215/ALI/releases).
Open it in your software installer or run `sudo apt install ./ALI-amd64.deb`
from the download folder. Open **ALI** from your applications menu by its violet
wing icon, or run `ali`. Install a newer package to update.

For a per-user install on 64-bit Intel or AMD Linux, use the AppImage installer.
For a private release, sign in with `gh auth login`, then download and run it.

```sh
gh release download --repo Francesco215/ALI --pattern install.sh
bash install.sh
```

For a public release, the installer is also available directly.

```sh
curl -fsSL https://github.com/Francesco215/ALI/releases/latest/download/install.sh | bash
```

Open **ALI** from your applications, or run `ali` if
`~/.local/bin` is on your PATH. ALI checks for updates when it opens. When an
update is ready, close and reopen ALI to use it. Type `:update-app` in the
editor to check again. You can also rerun the install command.

For a portable copy, download **ALI-x86_64.AppImage**, enable **Allow executing
file as program** in its file properties, and double-click it. To update that
copy, replace the file or use Gear Lever. [Releases](https://github.com/Francesco215/ALI/releases)

From a checkout with a built AppImage, run `./scripts/install.sh --local` to install that build.

## Run from source

Install current stable Rust. On macOS, install the Xcode Command Line Tools
with `xcode-select --install` if needed. Then run this from the checkout.

```sh
./run.sh
```

On first launch, drop your config folder or `.keymap` file into ALI, paste its
path or GitHub URL, or choose **I just have the keyboard** to open a local copy
from a USB keyboard running ZMK Studio. A private GitHub config can use your
existing `gh` sign-in. To edit custom firmware behaviors, open the source config.
To open your own keymap directly, pass its path. To try the Corne pictured above,
work on a disposable copy.

```sh
demo_dir=$(mktemp -d)
cp fixtures/corne.keymap "$demo_dir/corne.keymap"
./run.sh "$demo_dir/corne.keymap"
```

## Around the editor

Click a key to select it or double-click to edit. For a keyboard-only session,
these shortcuts cover the usual moves. On macOS, Command works for ALI's
Control shortcuts.

| What you want to do | Keys |
| --- | --- |
| Move across the board | Arrow keys or `h` `j` `k` `l` |
| Jump to a layer or find a binding | `0`–`9` for layers, `/` to search |
| Change a key | Click it or press `Enter` on the selection. Type a key name and press `Enter` to apply and move to the next key |
| Change what a key does | `Alt+A` or click the action in the edit row |
| Undo a change or inspect past saves | `u` or `:history` |
| Build and update a connected keyboard | `:flash` |
| Show the commands | `?` |

Use the sidebar to edit combos, macros, conditional layer rules, and custom
hold-taps. Open a knob from the keyboard drawing or type `:knob` to change what
turning it does on the current layer. **Apply** stages a change for undo and
**Save** writes it into the keymap.

**From source to keyboard.** ALI finds local ZMK config repositories or helps you
clone one from GitHub. In a supported config, saving can commit the keymap to
local Git history and build firmware in the background. The first build needs
a one-time tools download, which ALI offers during setup. Both auto-commit and
auto-build are optional. You
choose when to flash, and `:manual` opens the folder with the built firmware.

**Your board on screen.** ALI reads your layout file or looks up the board in a
catalog covering about 170 ZMK keyboards. When a known layout is missing locally,
it requests the board name from QMK and caches the result. Editing works offline.
[How layouts are chosen](SPEC.md#which-layout-a-keyboard-is-drawn-with)

**Use your own assistant.** Press `Ctrl+Shift+A` or type `:assistant` to copy
ALI’s MCP setup command. Paste it into your assistant, or prefix it with your
assistant’s CLI name if it supports `mcp add`. Keep ALI open while using the tools.
Your assistant can see your current screen, talk you through the next step, or
operate ALI for you. It can edit keys, layers, combos, macros, layer rules,
hold-taps and knobs, open keymaps, save, and use **Update Keyboard**. [Assistant tools](SPEC.md#assistant-connections)

ALI is written in Rust with GPUI Kit. [Design and implementation](SPEC.md)

## Package a macOS release

Run `scripts/package-macos.sh` on Apple Silicon to build a test ZIP in
`target/dist/`. The `ALI packages` workflow also builds a macOS test artifact
when run manually. To publish a signed, notarized Mac ZIP with a version tag in
`Francesco215/ALI`, configure these GitHub Actions secrets.

| Secret | Value |
| --- | --- |
| `MACOS_CERTIFICATE_P12` | Base64-encoded Developer ID Application certificate and private key export |
| `MACOS_CERTIFICATE_PASSWORD` | Password for the `.p12` export |
| `MACOS_NOTARY_API_KEY` | Base64-encoded App Store Connect team API private key (`.p8`) |
| `MACOS_NOTARY_KEY_ID` | App Store Connect API key ID |
| `MACOS_NOTARY_ISSUER` | App Store Connect API issuer ID |

The workflow publishes the Mac ZIP and its checksum with the Linux downloads
after signing and notarization succeed. Keep the same Apple Developer Team for
future Mac releases so installed copies can verify their updates.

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
