# ALI landing page

An interactive walkthrough for [Advanced Layout Interface](https://github.com/francesco215/ali). This is an independent static site. It runs locally with no backend, analytics or CDN dependencies.

## Run the site

The included `dist/` directory is ready to deploy on a static host. Upload its contents, keeping the assets together. For a local preview run `python3 -m http.server 3000 --directory dist` and open http://localhost:3000. Use HTTP so the browser can load ES modules.

## Edit and build

Use Node.js 22.12+ and npm. From this directory run

```sh
npm ci
npm run dev
```

Run `npm run build` to recreate `dist/` with relative asset paths, including for GitHub Pages subdirectories. Run `npm run preview` to test that build.

## Story

The visitor follows Space from a mechanical switch, through a printed circuit board, to a tap/hold binding. The bottom playback control runs the tour automatically. Scrolling moves the camera forward or backward. The header jumps to any of the five scenes. The binding is interactive and the keyboard reassembles with the current layout.

- `index.html` contains the narrative, TUI shell and footer.
- `src/style.css` uses ALI’s Tokyo Night blue and cyan on a midnight background. Green follows the selected key, its signal and successful updates. Keep the surfaces flat, without glow effects.
- `src/main.js` controls scroll position, playback and chapter navigation.
- `src/wings.js` generates the 25° wing mark from all 42 Corne key positions. Run `npm run logo` to recreate both SVGs. `src/closing.js` animates the change from keyboard to logo in the footer.
- `src/library.js` draws a searchable gallery. `src/catalog.json` contains the first variant of each of the 49 layouts bundled in ALI’s [keymap-drawer catalog](https://github.com/francesco215/ali/blob/HEAD/data/keymap-drawer/catalog.json). The 120 FPS figure describes the desktop app’s design target.
- `src/motion.js` holds the five camera positions and the motion of each switch and keycap.
- `src/objects.js` models the keyboard, including individual keycap profiles, plugs, displays, switch stems and brass hardware.
- `src/render.js` and `src/board.js` project the Three.js model and the HTML buttons from the same camera. Software graphics use simpler lighting in motion. Browsers without WebGL2 use four renders of the same model from `public/` with live labels and signals. Reduced motion uses discrete camera positions.
- `src/matrix.js` defines the illustrated circuit routes. `src/signals.js` and `src/link.js` trace the routes and draw the connection into the TUI. These paths illustrate a key press and are not electrical design files.
- `src/layout.js` uses the key order of ALI's Corne example with the "Space holds Lower" binding from the editor demo.
- `src/demo.js` controls editing and release links. The macOS preview is pinned to mac-test-v0.1.0. Linux links follow the latest release.

## Try the editor

Select a key on the assembled board or in the Keymap chapter to edit it. Select a position in the Switches or Circuit chapters to trace its signal. Hold Space to preview Lower on the initial layout. Press 0, 1 or 2 to change layers. Click Test to try typing. Use ? for shortcuts.

The MCP example previews edits to the two index-finger home keys. Apply in demo adds both Shift holds to the current layout. Press `u` to undo the batch. The page simulates that workflow locally. For the actual connection run `:assistant` in the desktop app and follow [Assistant connections](https://github.com/francesco215/ali/blob/HEAD/SPEC.md#assistant-connections).

Edits stay in the demo. Save keeps up to twelve snapshots in browser local storage under `ali.website.history.v1`, falling back to memory when unavailable. The firmware sequence is simulated and never requests device access.

## Credits

The Corne example and ALI theme come from Francesco Sacco's MIT-licensed [ALI repository](https://github.com/francesco215/ali). The 3D model and wing mark are procedural. The keyboard data from keymap-drawer by Cem Aksoylar is MIT-licensed. Three.js is licensed under MIT and JetBrains Mono under the SIL Open Font License. See `public/licenses.txt`.
