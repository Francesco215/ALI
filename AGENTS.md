# Working on ALI

ALI (Advanced Layout Interface) is a native ZMK keymap editor in Rust (GPUI Kit).
You may be running inside the app's own Assistant pane, helping someone test an
early version.

## Where things are

- `SPEC.md`: the design. Read the part you are changing, and update it.
- `crates/zmk-core`: keymap parsing and editing, layouts, keycodes. No UI.
- `crates/zmk-firmware`: building, flashing, git history. No UI.
- `crates/studio`: the app.
- `docs/gpui-kit-skill/`: read before writing UI code.

## Check a change

- `cargo test --workspace`
- `cargo build -p studio --release` (`./run.sh` builds and starts it)
- `scripts/xharness.py` drives the app on a private display (see its header);
  `--debug-state <file.json>` writes what is on screen.
- Never edit `fixtures/corne.keymap` in place: copy it.

## Rules

- Saving a keymap changes only the lines that were edited.
- Plain words in the UI; no jargon, no setup steps the app could do itself,
  and always a safe manual way out.

## Sending a fix back

Only when the user agrees. Branch from an up-to-date `main`, commit just the
fix, and `gh pr create`. Testers usually cannot push to this repository:
`gh repo fork --remote` first, then push the branch to their fork. Say in the description what was wrong and how
you checked it. If `gh` is not signed in, ask the user to run `gh auth login`.
