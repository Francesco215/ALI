//! The firmware parts of the main window: the top bar's status pill, the
//! update sheet over the keyboard, the setup dialog, the inspector's
//! Keyboard section and the History panel.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keymap::Keymap;
use zmk_firmware::toolchain::Readiness;

use super::{ACCENT, Studio, UndoEntry};
use crate::firmware::{Access, BuildState, FlashState, PillKind, SetupState, Wait, ago};
use crate::illustration::{self, Scene};
use crate::settings::Settings;

const GOOD: Hsla = Hsla { h: 142. / 360., s: 0.69, l: 0.58, a: 1.0 };
const AMBER: Hsla = Hsla { h: 38. / 360., s: 0.95, l: 0.58, a: 1.0 };
const RED: Hsla = Hsla { h: 0., s: 0.84, l: 0.66, a: 1.0 };

/// The sheet's buttons.
#[derive(Clone, Copy, PartialEq)]
enum SheetAction {
    Close,
    Cancel,
    Retry,
    Details,
}

/// The update card's content (see `Studio::sheet_content`).
struct SheetContent {
    scene: Scene,
    title: String,
    body: String,
    /// (action, label, primary); the first is the main one (Enter).
    actions: Vec<(SheetAction, &'static str, bool)>,
    /// Build progress, in percent.
    progress: Option<f32>,
    note: Option<String>,
    /// Offer "Skip the reset button next time" when the port needs it.
    offer_access: bool,
}

/// "Base: key 12 → &mt LCTRL ESC" for one changed key, "Edit 3 keys
/// (Base, Raise)" for several: the commit message of a save.
pub fn change_summary(before: &str, after: &Keymap) -> String {
    let Ok(before) = Keymap::parse(before) else { return "Edit keymap".into() };
    let mut changes = Vec::new();
    for (li, layer) in after.layers().iter().enumerate() {
        for (ki, binding) in layer.bindings.iter().enumerate() {
            let old = before.layers().get(li).and_then(|l| l.bindings.get(ki)).map(|b| b.to_source());
            if old.as_deref() != Some(binding.to_source().as_str()) {
                changes.push((layer.title().to_string(), ki, binding.to_source()));
            }
        }
    }
    match changes.as_slice() {
        [] => "Edit keymap".into(),
        [(layer, key, binding)] => format!("{layer}: key {key} → {binding}"),
        many => {
            let mut layers: Vec<&str> = many.iter().map(|c| c.0.as_str()).collect();
            layers.dedup();
            format!("Edit {} keys ({})", many.len(), layers.join(", "))
        }
    }
}

use crate::welcome::tilde;

/// "the left half" → "The left half".
fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

impl Studio {
    pub(super) fn poll_firmware(&mut self, cx: &mut Context<Self>) {
        let (changed, status) = self.fw.poll();
        if let Some(status) = status {
            self.status = status;
            if self.history_open {
                self.reload_history();
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// The commit the saved keymap is (when every save is committed).
    pub(super) fn saved_commit(&self) -> Option<String> {
        (self.fw.git && self.fw.auto_commit).then(|| self.fw.head.clone()).flatten()
    }

    /// Save if needed, then build (if needed) and flash the keymap's half.
    pub(super) fn flash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fw.unavailable.is_some() {
            self.open_not_a_config_dialog(window, cx);
            return;
        }
        if self.dirty() && !self.save(cx) {
            return;
        }
        if self.fw.readiness != Readiness::Ready && !matches!(self.fw.setup, SetupState::Running(_)) {
            self.open_setup_dialog(true, window, cx);
            return;
        }
        self.fw.request_flash(self.saved_source.clone(), self.saved_commit());
        self.status = format!("Updating {}…", self.fw.half_label());
        cx.notify();
    }

    /// Update Keyboard on a keymap outside any zmk-config repo.
    fn open_not_a_config_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        let file = self.file_name.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let choose = view.clone();
            let cancel = view.clone();
            dialog
                .title("This Keymap Isn't Part of a Keyboard Config")
                .child(
                    v_flex()
                        .gap_2()
                        .child(format!(
                            "To put a keymap on your keyboard, open the one in your keyboard's ZMK config: \
                             the folder with config/west.yml in it. {file} is not inside one."
                        ))
                        .child(div().text_sm().text_color(muted).child(
                            "You can still edit and save this file.",
                        )),
                )
                .footer(
                    DialogFooter::new()
                        .child(Button::new("not-config-cancel").label("Cancel").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            cancel.update(cx, |this, cx| this.refocus_search(window, cx)).ok();
                        }))
                        .child(Button::new("not-config-choose").primary().label("Choose Keyboard…").on_click(
                            move |_, window, cx| {
                                window.close_dialog(cx);
                                choose.update(cx, |this, cx| this.choose_keyboard(window, cx)).ok();
                            },
                        )),
                )
        });
    }

    pub(super) fn open_setup_dialog(&mut self, then_flash: bool, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        let repo = self.fw.repo.as_ref().map(|r| tilde(&r.root)).unwrap_or_default();
        let home = tilde(&self.fw.toolchain.home);
        let outdated = self.fw.readiness == Readiness::Outdated;
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let go = view.clone();
            let cancel = view.clone();
            dialog
                .title(if outdated { "Update the Build Tools" } else { "Get Ready to Update Your Keyboard" })
                .child(
                    v_flex()
                        .gap_2()
                        .child(if outdated {
                            "Your config now asks for a different ZMK version. Keymap Studio downloads \
                             what changed."
                                .to_string()
                        } else {
                            "Keymap Studio builds your keyboard's firmware right here, so each update \
                             takes seconds and nothing goes through GitHub. It first needs ZMK and its \
                             build tools: a one-time download."
                                .to_string()
                        })
                        .child(div().text_sm().text_color(muted).child(format!(
                            "About 3 GB, a few minutes, into {home}. You can keep editing meanwhile. \
                             {repo} is not changed."
                        ))),
                )
                .footer(
                    DialogFooter::new()
                        .child(Button::new("setup-cancel").label("Not Now").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            cancel.update(cx, |this, cx| this.refocus_search(window, cx)).ok();
                        }))
                        .child(
                            Button::new("setup-go")
                                .primary()
                                .label(if outdated { "Update" } else { "Download" })
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    go.update(cx, |this, cx| {
                                        let (source, commit) = (this.saved_source.clone(), this.saved_commit());
                                        if then_flash {
                                            this.fw.request_flash(source, commit);
                                        } else {
                                            this.fw.setup_and_build(source, commit);
                                        }
                                        this.status = "Downloading the build tools…".into();
                                        this.refocus_search(window, cx);
                                        cx.notify();
                                    })
                                    .ok();
                                }),
                        ),
                )
        });
    }

    fn open_error_dialog(&mut self, title: &'static str, details: String, window: &mut Window, cx: &mut Context<Self>) {
        window.open_dialog(cx, move |dialog, _, cx| {
            let mono = cx.theme().mono_font_family.clone();
            dialog.title(title).w(px(760.)).child(
                div()
                    .id("error-details")
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .font_family(mono)
                    .text_xs()
                    .whitespace_normal()
                    .child(details.clone()),
            )
        });
    }

    pub(super) fn render_firmware_pill(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (kind, text) = self.fw.pill(&self.saved_source, self.dirty());
        let marker = match kind {
            PillKind::Busy => Spinner::new().xsmall().color(ACCENT).into_any_element(),
            other => {
                let color = match other {
                    PillKind::Off => theme.muted_foreground,
                    PillKind::Stale => AMBER,
                    PillKind::Waiting | PillKind::Ready => ACCENT,
                    PillKind::Good => GOOD,
                    PillKind::Error => RED,
                    PillKind::Busy => ACCENT,
                };
                div().size(px(8.)).rounded_full().bg(color).into_any_element()
            }
        };
        let clickable = matches!(kind, PillKind::Error) || (kind == PillKind::Off && !self.fw.busy());
        h_flex()
            .id("firmware-pill")
            .h(px(28.))
            .px_3()
            .gap_2()
            .items_center()
            .rounded(px(14.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .text_xs()
            .text_color(theme.foreground)
            .child(marker)
            .child(text)
            .when(clickable, |d| {
                d.cursor_pointer().on_click(cx.listener(|this, _, window, cx| {
                    let details = match (&this.fw.setup, &this.fw.build) {
                        (SetupState::Failed(e), _) => Some(("Setup failed", e.clone())),
                        (_, BuildState::Failed(e)) => Some(("Build failed", e.clone())),
                        _ => None,
                    };
                    match details {
                        Some((title, e)) => this.open_error_dialog(title, e, window, cx),
                        None if this.fw.unavailable.is_some() => this.open_not_a_config_dialog(window, cx),
                        None => this.open_setup_dialog(false, window, cx),
                    }
                }))
            })
            .into_any_element()
    }

    fn sheet_action(&mut self, action: SheetAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            SheetAction::Close | SheetAction::Cancel => self.fw.cancel_flow(),
            SheetAction::Retry => {
                self.fw.cancel_flow();
                self.flash(window, cx);
            }
            SheetAction::Details => {
                let details = match (&self.fw.setup, &self.fw.build, &self.fw.flash) {
                    (SetupState::Failed(e), _, _) => Some(("Download failed", e.clone())),
                    (_, BuildState::Failed(e), _) => Some(("This keymap has an error", e.clone())),
                    (_, _, FlashState::Failed(e)) => Some(("The update didn't finish", e.clone())),
                    _ => None,
                };
                if let Some((title, e)) = details {
                    self.open_error_dialog(title, e, window, cx);
                }
                return;
            }
        }
        self.refocus_search(window, cx);
        cx.notify();
    }

    /// What the update card shows for the current state.
    fn sheet_content(&self) -> SheetContent {
        let half = self.fw.half_label();
        let first_line = |e: &str| e.lines().next().unwrap_or_default().to_string();
        let mut progress = None;
        let mut note: Option<String> = None;
        let mut offer_access = false;
        let (scene, title, body, actions): (Scene, String, String, Vec<(SheetAction, &'static str, bool)>) =
            match (&self.fw.setup, &self.fw.build, &self.fw.flash) {
                (_, _, FlashState::Done { .. }) => {
                    offer_access = true;
                    if self.fw.zmk_studio {
                        note = Some(
                            "Keys didn't change? Changes made in ZMK Studio come first until you choose \
                             Restore Stock Settings there."
                                .into(),
                        );
                    }
                    (
                        Scene::Done,
                        "Your keyboard is up to date".into(),
                        format!("{} has your new keymap.", capitalized(&half)),
                        vec![(SheetAction::Close, "Done", true)],
                    )
                }
                (_, _, FlashState::Failed(e)) => (
                    Scene::Failed,
                    "The update didn't finish".into(),
                    first_line(e),
                    vec![(SheetAction::Retry, "Try Again", true), (SheetAction::Close, "Close", false)],
                ),
                (_, _, FlashState::Copying) => {
                    (Scene::Installing, "Installing…".into(), format!("Keep {half} connected."), vec![])
                }
                (_, _, FlashState::Waiting(Wait::Connect)) => (
                    Scene::Connect,
                    format!("Connect {half}"),
                    "Use a USB cable. The update continues by itself.".into(),
                    vec![(SheetAction::Cancel, "Cancel", false)],
                ),
                (_, _, FlashState::Waiting(Wait::Restarting)) => (
                    Scene::Restarting,
                    format!("Restarting {half}…"),
                    "It restarts into update mode. This takes a moment.".into(),
                    vec![(SheetAction::Cancel, "Cancel", false)],
                ),
                (_, _, FlashState::Waiting(Wait::PressReset)) => {
                    offer_access = true;
                    if self.fw.restart_failed {
                        note = Some(
                            "It didn't restart by itself: the firmware on it doesn't have Keymap Studio's \
                             restart support yet. After this update it will."
                                .into(),
                        );
                    }
                    (
                        Scene::PressReset,
                        "Press reset twice".into(),
                        format!(
                            "Press the small reset button on {half} twice, quickly, like a double-click. \
                             The update continues by itself."
                        ),
                        vec![(SheetAction::Cancel, "Cancel", false)],
                    )
                }
                (SetupState::Running(step), _, _) => (
                    Scene::Download,
                    "Getting ready".into(),
                    format!("Downloading ZMK and its build tools, once. This takes a few minutes. ({step})"),
                    vec![(SheetAction::Cancel, "Cancel", false)],
                ),
                (SetupState::Failed(e), _, _) => (
                    Scene::Failed,
                    "Couldn't download the build tools".into(),
                    crate::firmware::setup_error_line(e),
                    vec![
                        (SheetAction::Retry, "Try Again", true),
                        (SheetAction::Details, "Show Details", false),
                        (SheetAction::Close, "Close", false),
                    ],
                ),
                (_, BuildState::Failed(e), _) => (
                    Scene::Failed,
                    "This keymap has an error".into(),
                    crate::firmware::build_error_summary(e),
                    vec![(SheetAction::Close, "Close", true), (SheetAction::Details, "Show Details", false)],
                ),
                (_, BuildState::Running { done, total }, _) => {
                    let fraction = (*total > 0).then(|| *done as f32 / *total as f32);
                    progress = fraction.map(|f| f * 100.0);
                    (
                        Scene::Preparing(fraction),
                        "Preparing the update".into(),
                        format!("Building the firmware for {half}."),
                        vec![(SheetAction::Cancel, "Cancel", false)],
                    )
                }
                _ => (
                    Scene::Preparing(None),
                    "Preparing the update".into(),
                    format!("Building the firmware for {half}."),
                    vec![(SheetAction::Cancel, "Cancel", false)],
                ),
            };
        SheetContent { scene, title, body, actions, progress, note, offer_access }
    }

    /// A keystroke while the update card is up: Enter is its main button,
    /// Esc its Cancel/Close. Nothing reaches the editor behind it (typing
    /// on the freshly updated keyboard must not edit the keymap).
    pub(super) fn sheet_keystroke(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let actions = self.sheet_content().actions;
        let action = match key {
            "enter" => actions.first().map(|a| a.0),
            "escape" => actions
                .iter()
                .find(|a| matches!(a.0, SheetAction::Cancel | SheetAction::Close))
                .map(|a| a.0),
            _ => None,
        };
        if let Some(action) = action {
            self.sheet_action(action, window, cx);
        }
    }

    /// The update card, from Update Keyboard to done: a drawing of the half
    /// being updated, showing what is happening or the one thing to do, then
    /// a title, one sentence and at most one main button. Over the window,
    /// which dims behind it.
    pub(super) fn render_update_sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.fw.flow {
            return None;
        }
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let SheetContent { scene, title, body, actions, progress, note, offer_access } = self.sheet_content();
        let access_row = match (&self.fw.access, offer_access) {
            (Access::Missing, true) => Some(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .p_3()
                    .rounded(px(10.))
                    .bg(theme.secondary)
                    .child(Icon::new(Lucide::Usb).small().text_color(ACCENT))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child("Skip the reset button next time"))
                            .child(div().text_xs().text_color(muted).child(
                                "Let Keymap Studio restart the keyboard over USB. Asks for your password once.",
                            )),
                    )
                    .child(
                        Button::new("allow-restarts")
                            .small()
                            .label("Allow…")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fw.allow_restarts();
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            ),
            (Access::Asking, true) => Some(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .text_color(muted)
                    .child(Spinner::new().xsmall())
                    .child("Waiting for your password…")
                    .into_any_element(),
            ),
            (Access::Failed(e), true) => Some(
                div()
                    .text_xs()
                    .text_color(muted)
                    .text_center()
                    .child(format!("Automatic restarts are off ({e}). The reset button always works."))
                    .into_any_element(),
            ),
            _ => None,
        };
        // The journey: Prepare → Restart → Install, with where we are.
        let stage = match scene {
            Scene::Download | Scene::Preparing(_) => 0,
            Scene::Connect | Scene::Restarting | Scene::PressReset => 1,
            Scene::Installing => 2,
            Scene::Done => 3,
            Scene::Failed => match (&self.fw.setup, &self.fw.build) {
                (SetupState::Failed(_), _) | (_, BuildState::Failed(_)) => 0,
                _ => 2,
            },
        };
        let failed = scene == Scene::Failed;
        let steps = ["Prepare", "Restart", "Install"].into_iter().enumerate().map(|(i, label)| {
            let (dot, text) = if i < stage {
                (GOOD, theme.foreground)
            } else if i == stage && failed {
                (RED, theme.foreground)
            } else if i == stage {
                (ACCENT, theme.foreground)
            } else {
                (theme.border, muted)
            };
            h_flex()
                .gap_2()
                .items_center()
                .child(div().size(px(8.)).rounded_full().bg(dot))
                .child(div().text_xs().text_color(text).child(label))
        });
        let mut buttons = actions.into_iter();
        let main = buttons.next();
        let rest: Vec<_> = buttons.collect();
        let button = |action: SheetAction, label: &str, primary: bool| {
            Button::new(SharedString::from(format!("sheet-{label}")))
                .label(label.to_string())
                .when(primary, |b| b.primary().w_full())
                .when(!primary, |b| b.ghost())
                .on_click(cx.listener(move |this, _, window, cx| this.sheet_action(action, window, cx)))
        };
        let art = self.art.clone();
        let card = v_flex()
            .id("update-sheet")
            .w(px(520.))
            .px_7()
            .pt_6()
            .pb_5()
            .gap_3()
            .items_center()
            .rounded(px(22.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_lg()
            .child(illustration::illustration(art, scene, 456., 270.))
            .child(h_flex().gap_5().pb_1().children(steps))
            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).text_center().child(title))
            .child(div().text_sm().text_color(muted).text_center().child(body))
            .when_some(progress, |d, pct| {
                d.child(div().w_full().px_8().child(Progress::new("update-progress").value(pct)))
            })
            .when_some(note, |d, n| d.child(div().text_xs().text_color(muted).text_center().child(n)))
            .children(access_row)
            .child(
                v_flex()
                    .w_full()
                    .pt_2()
                    .gap_1()
                    .items_center()
                    .when_some(main, |d, (action, label, primary)| d.child(button(action, label, primary)))
                    .children(rest.into_iter().map(|(a, l, p)| button(a, l, p))),
            );
        Some(
            div()
                .id("update-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., 0.55))
                // The window behind is not clickable while the card is up.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(card)
                .into_any_element(),
        )
    }

    /// The Firmware section at the bottom of the inspector.
    pub(super) fn render_firmware_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let row = |label: &'static str, value: String| {
            h_flex()
                .gap_3()
                .justify_between()
                .text_xs()
                .child(div().flex_none().text_color(muted).child(label))
                .child(div().min_w_0().truncate().child(value))
        };
        let mut section = v_flex()
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(theme.border)
            .child(div().text_xs().text_color(muted).child("KEYBOARD"));
        let Some(repo) = &self.fw.repo else {
            return section
                .child(div().text_xs().text_color(muted).child(self.fw.unavailable.clone().unwrap_or_default()))
                .into_any_element();
        };
        let target = self
            .fw
            .target
            .as_ref()
            .map(|t| format!("{} · {}", t.name(), t.board))
            .unwrap_or_else(|| "none".into());
        let on_kb = match &self.fw.on_keyboard {
            Some(f) => format!("{} · {}", f.commit.clone().unwrap_or_else(|| "uncommitted".into()), ago(f.at)),
            None => "not updated from here yet".into(),
        };
        section = section
            .child(row("Config", tilde(&repo.root)))
            .child(row("Firmware", target))
            .child(row("On keyboard", on_kb))
            .child(
                Checkbox::new("auto-build")
                    .small()
                    .checked(self.fw.auto_build)
                    .label("Prepare the update in the background after saving")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.fw.auto_build = *checked;
                        Settings::update(|s| s.auto_build = *checked);
                        cx.notify();
                    })),
            );
        if self.fw.git {
            section = section.child(
                Checkbox::new("auto-commit")
                    .small()
                    .checked(self.fw.auto_commit)
                    .label("Keep every save in History (a local git commit)")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.fw.auto_commit = *checked;
                        Settings::update(|s| s.auto_commit = *checked);
                        cx.notify();
                    })),
            );
        }
        section.into_any_element()
    }

    pub(super) fn toggle_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_open = !self.history_open;
        if self.history_open {
            self.history_selected = 0;
            self.reload_history();
        } else {
            self.refocus_search(window, cx);
        }
        cx.notify();
    }

    pub(super) fn reload_history(&mut self) {
        self.history = self.fw.history(50);
        self.history_selected = self.history_selected.min(self.history.len().saturating_sub(1));
        self.history_diff = self
            .history
            .get(self.history_selected)
            .and_then(|c| self.fw.diff(&c.hash).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|line| {
                // "-   &kp A    &kp B" → "- &kp A &kp B": the columns don't fit the panel anyway.
                let (sign, rest) = line.split_at(1);
                format!("{sign} {}", rest.split_whitespace().collect::<Vec<_>>().join(" "))
            })
            .collect();
    }

    /// Load commit `ix`'s keymap into the editor (an undoable, unsaved edit).
    fn restore(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let commit = self.history.get(ix)?.clone();
        let loaded = self.fw.file_at(&commit.hash).and_then(|s| {
            Keymap::parse(&s).map_err(|e| zmk_firmware::Error::new(e.message))
        });
        match loaded {
            Ok(keymap) => {
                if keymap.source() != self.keymap.source() {
                    self.undo.push(UndoEntry {
                        source: self.keymap.source().to_string(),
                        layer: self.layer,
                        key: Some(self.selected.unwrap_or(0)),
                    });
                    self.keymap = keymap;
                    if self.layer >= self.keymap.layers().len() {
                        self.layer = 0;
                    }
                    self.sync_raw(window, cx);
                }
                self.status = format!("Restored {} (\"{}\"): save to keep it", commit.short, commit.subject);
                cx.notify();
                Some(format!("Restore {}: {}", commit.short, commit.subject))
            }
            Err(e) => {
                self.status = format!("Cannot restore {}: {e}", commit.short);
                cx.notify();
                None
            }
        }
    }

    pub(super) fn render_history(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let on_kb = self.fw.on_keyboard.as_ref().and_then(|f| f.commit.clone());
        let built = match &self.fw.build {
            BuildState::Done { commit, .. } => commit.clone(),
            _ => None,
        };
        let rows = self.history.iter().enumerate().map(|(ix, c)| {
            let selected = ix == self.history_selected;
            let badge = |text: &'static str, color: Hsla| {
                div().px_2().rounded(px(8.)).bg(color.opacity(0.2)).text_color(color).child(text)
            };
            v_flex()
                .id(("history", ix))
                .w_full()
                .gap_1()
                .px_3()
                .py_2()
                .rounded(px(6.))
                .border_1()
                .cursor_pointer()
                .when(selected, |d| d.border_color(ACCENT).bg(ACCENT.opacity(0.12)))
                .when(!selected, |d| d.border_color(theme.border).hover(|s| s.bg(theme.secondary)))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(c.subject.clone()))
                        .child(div().flex_none().text_xs().text_color(muted).child(ago(c.time))),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .text_xs()
                        .child(div().font_family(mono.clone()).text_color(muted).child(c.short.clone()))
                        .when(on_kb.as_deref() == Some(c.short.as_str()), |d| d.child(badge("On keyboard", GOOD)))
                        .when(built.as_deref() == Some(c.short.as_str()), |d| d.child(badge("Built", ACCENT))),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.history_selected = ix;
                    this.reload_history();
                    cx.notify();
                }))
        });
        let diff = self.history_diff.iter().take(12).map(|line| {
            let (bg, fg) = if line.starts_with('-') { (RED, RED) } else { (GOOD, GOOD) };
            div()
                .px_2()
                .bg(bg.opacity(0.12))
                .text_color(fg)
                .font_family(mono.clone())
                .text_xs()
                .truncate()
                .child(line.clone())
        });
        let has_selection = !self.history.is_empty();
        v_flex()
            .w(px(super::INSPECTOR_WIDTH))
            .flex_none()
            .h_full()
            .p_4()
            .gap_3()
            .border_l_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                h_flex()
                    .items_center()
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("History"))
                    .child(
                        Button::new("history-close")
                            .small()
                            .icon(IconName::Close)
                            .tooltip("Close (Ctrl+H)")
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_history(window, cx))),
                    ),
            )
            .child(div().text_xs().text_color(muted).child(if self.fw.git {
                "Every save is a commit in your config repo, on this computer. Nothing is pushed."
            } else {
                "The keymap is not in a git repository, so there is no history."
            }))
            .child(
                v_flex()
                    .id("history-list")
                    .flex_1()
                    .min_h_0()
                    .gap_1()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .when(has_selection, |d| {
                d.child(
                    v_flex()
                        .gap_2()
                        .p_3()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.background)
                        .child(div().text_xs().text_color(muted).child("CHANGE"))
                        .child(v_flex().children(diff))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("history-restore")
                                        .small()
                                        .flex_1()
                                        .label("Restore")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.restore(this.history_selected, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("history-flash")
                                        .small()
                                        .primary()
                                        .flex_1()
                                        .label("Put on Keyboard")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if let Some(message) = this.restore(this.history_selected, window, cx) {
                                                if this.dirty() && !this.save_with_message(Some(message), cx) {
                                                    return;
                                                }
                                                this.flash(window, cx);
                                            }
                                        })),
                                ),
                        ),
                )
            })
            .into_any_element()
    }
}
