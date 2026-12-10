//! The firmware parts of the main window: the status line's chip, the update
//! screen, the setup dialog, the Keyboard pane and the History pane.

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::base::Disableable as _;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keymap::Keymap;
use zmk_firmware::toolchain::Readiness;

use super::Studio;
use super::repository::RepositorySettings;
use crate::firmware::{Access, BuildState, FlashState, PillKind, SetupState, Wait, ago};
use crate::illustration::{self, Scene};
use crate::layout_shortcut::{self, Status as ShortcutStatus};
use crate::settings::Settings;
use crate::theme::{self, color};
use crate::tui::{self, pane};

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

/// The commit message of a save: "Base: key 12 → &mt LCTRL ESC" for one
/// changed key, "Edit 3 keys (Base, Raise)" for several, and added or renamed
/// layers by name.
pub fn change_summary(before: &str, after: &Keymap) -> String {
    let Ok(before) = Keymap::parse(before) else { return "Edit keymap".into() };
    let mut parts = Vec::new();
    for (i, layer) in after.layers().iter().enumerate() {
        match before.layers().get(i) {
            None => parts.push(format!("Add layer {}", layer.title())),
            Some(old) if old.title() != layer.title() => {
                parts.push(format!("Rename layer {} to {}", old.title(), layer.title()))
            }
            Some(_) => {}
        }
    }
    let mut changes = Vec::new();
    for (layer, old) in after.layers().iter().zip(before.layers()) {
        for (ki, binding) in layer.bindings.iter().enumerate() {
            let was = old.bindings.get(ki).map(|b| b.to_source());
            if was.as_deref() != Some(binding.to_source().as_str()) {
                changes.push((layer.title().to_string(), ki, binding.to_source()));
            }
        }
    }
    match changes.as_slice() {
        [] => {}
        [(layer, key, binding)] => parts.push(format!("{layer}: key {key} → {binding}")),
        many => {
            let mut layers: Vec<&str> = many.iter().map(|c| c.0.as_str()).collect();
            layers.dedup();
            parts.push(format!("Edit {} keys ({})", many.len(), layers.join(", ")));
        }
    }
    if parts.is_empty() { "Edit keymap".into() } else { parts.join("; ") }
}

#[cfg(test)]
mod tests {
    use super::change_summary;
    use zmk_core::keymap::{Binding, Keymap};

    #[test]
    fn saves_say_what_changed() {
        let source = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/corne.keymap"));
        let mut km = Keymap::parse(source).unwrap();
        assert_eq!(change_summary(source, &km), "Edit keymap");
        km.set_binding(0, 12, &Binding::parse("&kp TAB").unwrap()).unwrap();
        assert_eq!(change_summary(source, &km), "Base: key 12 → &kp TAB");
        km.add_layer("Nav").unwrap();
        assert_eq!(change_summary(source, &km), "Add layer Nav; Base: key 12 → &kp TAB");
        km.rename_layer(2, "Symbols").unwrap();
        assert!(change_summary(source, &km).starts_with("Rename layer Raise to Symbols; Add layer Nav"));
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
        if !self.repository_ready(cx) {
            return;
        }
        if self.fw.unavailable.is_some() {
            self.open_not_a_config_dialog(window, cx);
            return;
        }
        self.fw.refresh_readiness();
        if self.dirty() && !self.save(cx) {
            return;
        }
        if self.fw.readiness != Readiness::Ready && !matches!(self.fw.setup, SetupState::Running(_)) {
            self.open_setup_dialog(true, window, cx);
            return;
        }
        self.editor = None;
        self.line = None;
        self.capturing = false;
        if let Some(tour) = &mut self.tour {
            tour.sent = true;
        }
        self.fw.request_flash(self.saved_source.clone(), self.saved_commit());
        window.focus(&self.focus, cx);
        if !matches!(self.fw.setup, SetupState::Running(_)) {
            self.status = format!("Updating {}…", self.fw.half_label());
        }
        cx.notify();
    }

    /// Update Keyboard on a keymap outside any zmk-config repo.
    fn open_not_a_config_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        let file = self.file_name.clone();
        tui::open_dialog(window, cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let choose = view.clone();
            let cancel = view.clone();
            dialog
                .title(tui::screen_text("This Keymap Isn't Part of a Keyboard Config"))
                .child(
                    v_flex()
                        .gap_2()
                        .child(tui::screen_text(format!(
                            "To put a keymap on your keyboard, open the one in your keyboard's ZMK config: \
                             the folder with config/west.yml in it. {file} is not inside one."
                        )))
                        .child(div().text_sm().text_color(muted).child(tui::screen_text(
                            "You can still edit and save this file.",
                        ))),
                )
                .footer(
                    DialogFooter::new()
                        .child(tui::button("not-config-cancel").label("Cancel").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            cancel.update(cx, |this, cx| this.focus_editor(window, cx)).ok();
                        }))
                        .child(tui::button("not-config-choose").primary().label("Choose Keyboard…").on_click(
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
        let home = tilde(&self.fw.toolchain.home);
        let outdated = self.fw.readiness == Readiness::Outdated;
        tui::open_dialog(window, cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let go = view.clone();
            let cancel = view.clone();
            dialog
                .title(tui::screen_text(if outdated { "Update build tools" } else { "Set up local builds" }))
                .child(
                    v_flex()
                        .gap_2()
                        .child(tui::screen_text(if outdated {
                            "This keyboard needs a different build setup. ALI will reuse compatible tools and download what’s missing."
                        } else {
                            "ALI builds firmware on this computer. It will reuse compatible tools and download any missing tools or firmware sources."
                        }))
                        .child(div().text_sm().text_color(muted).child(tui::screen_text(format!(
                            "Build files are stored in {home}. You can keep editing during setup."
                        )))),
                )
                .footer(
                    DialogFooter::new()
                        .child(tui::button("setup-cancel").label("Not Now").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            cancel.update(cx, |this, cx| this.focus_editor(window, cx)).ok();
                        }))
                        .child(
                            tui::button("setup-go")
                                .primary()
                                .label(if outdated { "Update tools" } else { "Set up" })
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    go.update(cx, |this, cx| {
                                        if !this.repository_ready(cx) {
                                            this.focus_editor(window, cx);
                                            return;
                                        }
                                        this.fw.refresh_readiness();
                                        let (source, commit) = (this.saved_source.clone(), this.saved_commit());
                                        if then_flash {
                                            if let Some(tour) = &mut this.tour {
                                                tour.sent = true;
                                            }
                                            this.fw.request_flash(source, commit);
                                        } else {
                                            this.fw.setup_and_build(source, commit);
                                        }
                                        if !matches!(this.fw.setup, SetupState::Running(_)) {
                                            this.status = "Preparing to build…".into();
                                        }
                                        this.focus_editor(window, cx);
                                        cx.notify();
                                    })
                                    .ok();
                                }),
                        ),
                )
        });
    }

    fn open_error_dialog(&mut self, title: &'static str, details: String, window: &mut Window, cx: &mut Context<Self>) {
        tui::open_dialog(window, cx, move |dialog, window, cx| {
            let mono = cx.theme().mono_font_family.clone();
            dialog.title(tui::screen_text(title)).w(rems(47.5).to_pixels(window.rem_size())).child(
                div()
                    .id("error-details")
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .font_family(mono)
                    .whitespace_normal()
                    .child(tui::screen_text(details.clone())),
            )
        });
    }

    pub(super) fn render_firmware_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.fw.repo.is_none() {
            return Some(
                tui::text_action("standalone-keymap", "Standalone keymap", theme::TEXT_SOFT)
                    .tooltip("Open a keyboard config to send updates")
                    .on_click(cx.listener(|this, _, window, cx| this.open_not_a_config_dialog(window, cx)))
                    .into_any_element(),
            );
        }
        if matches!(self.fw.setup, SetupState::Running(_)) {
            return None;
        }
        let (kind, text) = self.fw.pill(&self.saved_source, self.dirty());
        if matches!(kind, PillKind::Stale) && self.dirty() {
            return None;
        }
        let dot = match kind {
            PillKind::Off => theme::TEXT_DIM,
            PillKind::Stale | PillKind::Busy => theme::AMBER,
            PillKind::Waiting | PillKind::Ready => theme::BLUE,
            PillKind::Good => theme::GREEN,
            PillKind::Error => theme::RED,
        };
        let marker = match kind {
            PillKind::Busy => Spinner::new().xsmall().color(color(dot)).into_any_element(),
            _ => div().flex_none().size(px(7.)).bg(color(dot)).into_any_element(),
        };
        let clickable = matches!(kind, PillKind::Error) || (kind == PillKind::Off && !self.fw.busy());
        Some(h_flex()
            .id("firmware-pill")
            .when(clickable, |d| d.role(Role::Button).aria_label(text.clone()))
            .test_support()
            .flex_shrink_1()
            .min_w_0()
            .h_6()
            .px_2()
            .gap_2()
            .items_center()
            .text_xs()
            .child(marker)
            .child(div().min_w_0().truncate().child(text))
            .when(clickable, |d| {
                d.cursor_pointer().hover(|s| s.bg(color(theme::BG_HIGHLIGHT))).on_click(cx.listener(
                    |this, _, window, cx| {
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
                    },
                ))
            })
            .into_any_element())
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
                    (SetupState::Failed(e), _, _) => Some(("Build setup failed", e.clone())),
                    (_, BuildState::Failed(e), _) => Some(("Build failed", e.clone())),
                    (_, _, FlashState::Failed(e)) => Some(("The update didn't finish", e.clone())),
                    _ => None,
                };
                if let Some((title, e)) = details {
                    self.open_error_dialog(title, e, window, cx);
                }
                return;
            }
        }
        self.focus_editor(window, cx);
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
                (SetupState::Failed(e), _, _) => (
                    Scene::Failed,
                    "Couldn't set up build tools".into(),
                    crate::firmware::setup_error_line(e),
                    vec![
                        (SheetAction::Retry, "Try Again", true),
                        (SheetAction::Details, "Show Details", false),
                        (SheetAction::Close, "Close", false),
                    ],
                ),
                (_, BuildState::Failed(e), _) => (
                    Scene::Failed,
                    "Couldn't build the firmware".into(),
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
        if key == "m" {
            self.open_manual(cx);
            return;
        }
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

    /// The update screen, from Update Keyboard to done: where it is (left),
    /// a drawing of the half being updated showing what is happening or the
    /// one thing to do, then a title, one sentence and at most one main
    /// button, and the log. Over everything but the status line, so the
    /// window can still be moved and closed.
    pub(super) fn render_update_screen(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.fw.show_update_screen() {
            return None;
        }
        let SheetContent { scene, title, body, actions, progress, note, offer_access } = self.sheet_content();
        let access_row = match (&self.fw.access, offer_access) {
            (Access::Missing, true) => Some(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .p_3()
                    .border_1()
                    .border_color(color(theme::BORDER))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child("Skip the reset button next time"))
                            .child(div().text_xs().text_color(color(theme::TEXT_DIM)).child(
                                "Let Keymap Studio restart the keyboard over USB. Asks for your password once.",
                            )),
                    )
                    .child(
                        tui::button("allow-restarts")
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
                    .text_color(color(theme::TEXT_DIM))
                    .child(Spinner::new().xsmall())
                    .child("Waiting for your password…")
                    .into_any_element(),
            ),
            (Access::Failed(e), true) => Some(
                div()
                    .text_xs()
                    .text_color(color(theme::TEXT_DIM))
                    .text_center()
                    .child(format!("Automatic restarts are off ({e}). The reset button always works."))
                    .into_any_element(),
            ),
            _ => None,
        };
        // The journey, with where we are.
        let stage = match scene {
            Scene::Preparing(_) => 0,
            Scene::Connect => 1,
            Scene::Restarting | Scene::PressReset => 2,
            Scene::Installing => 3,
            Scene::Done => 4,
            Scene::Failed => match (&self.fw.setup, &self.fw.build) {
                (SetupState::Failed(_), _) | (_, BuildState::Failed(_)) => 0,
                _ => 3,
            },
        };
        let failed = scene == Scene::Failed;
        let steps = ["Prepare the update", "Plug it in", "Restart it", "Install", "Done"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let (mark, mark_color) = if i < stage || scene == Scene::Done {
                    ("✓", theme::GREEN)
                } else if i == stage && failed {
                    ("✗", theme::RED)
                } else if i == stage {
                    ("▸", theme::PURPLE)
                } else {
                    ("○", theme::TEXT_DIM)
                };
                h_flex()
                    .w_full()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(6.))
                    .text_sm()
                    .when(i == stage, |d| d.bg(color(theme::BG_HIGHLIGHT)))
                    .when(i > stage, |d| d.text_color(color(theme::TEXT_DIM)))
                    .child(div().w(px(14.)).flex_none().text_color(color(mark_color)).child(mark))
                    .child(label)
            });
        let mut buttons = actions.into_iter();
        let main = buttons.next();
        let rest: Vec<_> = buttons.collect();
        let button = |action: SheetAction, label: &str, primary: bool| {
            tui::button(SharedString::from(format!("sheet-{label}")))
                .label(label.to_string())
                .when(primary, |b| b.primary())
                .when(!primary, |b| b.ghost())
                .on_click(cx.listener(move |this, _, window, cx| this.sheet_action(action, window, cx)))
        };
        // Copying the file by hand works whenever there is a file.
        let by_hand = matches!(self.fw.build, BuildState::Done { .. }) && scene != Scene::Done;
        let details = v_flex()
            .id("update-details")
            .flex_none()
            .w_full()
            .max_h(relative(0.65))
            .overflow_y_scroll()
            .items_center()
            .gap(px(8.))
            .child(tui::page_heading(title).flex_none().text_center())
            .child(div().max_w(px(560.)).text_sm().text_color(color(theme::TEXT_SOFT)).text_center().child(tui::screen_text(body)))
            .when_some(progress, |d, pct| {
                d.child(
                    h_flex()
                        .w(px(420.))
                        .gap(px(10.))
                        .items_center()
                        .child(tui::bar(pct / 100.0))
                        .child(div().flex_none().text_sm().text_color(color(theme::AMBER)).child(format!("{pct:.0}%"))),
                )
            })
            .when_some(note, |d, n| {
                d.child(div().max_w(rems(35.)).text_sm().text_color(color(theme::TEXT_SOFT)).text_center().child(tui::screen_text(n)))
            })
            .when_some(access_row, |d, row| d.child(div().w(px(520.)).child(row)))
            .when(by_hand, |d| {
                d.child(
                    div()
                        .max_w(rems(35.))
                        .pt_1p5()
                        .text_sm()
                        .text_center()
                        .text_color(color(theme::TEXT_DIM))
                        .child(
                            "No luck with the reset button? Press m to open the folder with the firmware \
                             file, and drag it onto the keyboard's drive yourself.",
                        ),
                )
            });
        let content = v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .px(px(24.))
            .py(px(10.))
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .max_h(px(240.))
                    .w_full()
                    .max_w(px(456.))
                    .overflow_hidden()
                    .child(illustration::illustration(self.art.clone(), scene)),
            )
            .child(details)
            .when_some(main, |d, (action, label, primary)| {
                d.child(
                    h_flex()
                        .flex_none()
                        .gap(px(10.))
                        .child(button(action, label, primary))
                        .children(rest.into_iter().map(|(a, l, p)| button(a, l, p))),
                )
            });
        let log = self.log.iter().rev().take(5).rev().map(|(time, text)| {
            h_flex()
                .flex_none()
                .gap_2()
                .line_height(rems(1.25))
                .child(div().flex_none().text_xs().text_color(color(theme::TEXT_DIM)).child(time.clone()))
                .child(div().flex_1().min_w_0().truncate().child(text.clone()))
        });
        Some(
            h_flex()
                .id("update-screen")
                .absolute()
                .inset_0()
                .items_stretch()
                .gap(px(10.))
                .p(px(10.))
                .pt(px(14.))
                .bg(color(theme::BG))
                // The window behind is not clickable while this is up.
                .occlude()
                .child(
                    pane("Steps", theme::PURPLE, v_flex().w_full().pt(px(14.)).px(px(6.)).gap(px(2.)).children(steps))
                        .w(px(250.))
                        .flex_none()
                        .h_full(),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .gap(px(14.))
                        .child(
                            pane(format!("Update {}", self.fw.half_label()), theme::PURPLE, content)
                                .flex_1()
                                .min_h_0(),
                        )
                        .child(
                            pane(
                                "Log",
                                theme::TEXT_DIM,
                                v_flex().flex_1().min_h_0().overflow_hidden().justify_end().px(px(14.)).py(px(8.)).children(log),
                            )
                            .flex_basis(relative(0.22))
                            .max_h(px(132.))
                            .min_h(px(48.)),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn open_keyboard_details(&self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        let repository = self.repository.as_ref().map(|repo| (repo.clone(), RepositorySettings::new(repo, window, cx)));
        tui::open_dialog(window, cx, move |dialog, window, cx| {
            let closed = view.clone();
            let dialog = dialog.title(tui::screen_text("Keyboard details")).w(rems(35.).to_pixels(window.rem_size()))
                .on_close(move |_, _, cx| {
                    closed.update(cx, |studio, cx| {
                        if studio.history_open {
                            studio.reload_history_github();
                            cx.notify();
                        }
                    }).ok();
                });
            let Some(editor) = view.upgrade() else { return dialog };
            dialog.child(editor.read(cx).render_keyboard_details(&view)
                .when_some(repository.as_ref(), |body, (repo, settings)| body.child(settings.render(repo))))
        });
    }

    fn render_keyboard_details(&self, view: &WeakEntity<Self>) -> Div {
        let row = |label: &'static str, value: String| {
            h_flex()
                .gap_2()
                .child(div().w_24().flex_none().whitespace_nowrap().text_color(color(theme::TEXT_DIM)).child(label))
                .child(div().flex_1().min_w_0().child(value))
        };
        let mut section = v_flex().w_full().gap_2().child(self.render_layout_shortcut(view));
        let Some(repo) = &self.fw.repo else { return section };
        let target = self.fw.target.as_ref().map(|t| t.name().to_string()).unwrap_or_else(|| "none".into());
        let on_kb = match &self.fw.on_keyboard {
            Some(f) => format!("{} · {}", f.commit.clone().unwrap_or_else(|| "uncommitted".into()), ago(f.at)),
            None => "not from here yet".into(),
        };
        section = section
            .child(row("Config", tilde(&repo.root)))
            .child(row("Firmware", target))
            .child(row("Installed", on_kb))
            .when_some(self.fw.unavailable.clone(), |d, message| {
                d.child(div().text_sm().text_color(color(theme::AMBER)).child(message))
            })
            .child(
                tui::checkbox("auto-build")
                    .small()
                    .checked(self.fw.auto_build)
                    .label("Prepare after saving")
                    .on_click({
                        let view = view.clone();
                        move |checked, _, cx| {
                            view.update(cx, |this, cx| {
                                this.fw.auto_build = *checked;
                                Settings::update(|s| s.auto_build = *checked);
                                cx.notify();
                            }).ok();
                        }
                    }),
            );
        if self.fw.git {
            section = section.child(
                tui::checkbox("auto-commit")
                    .small()
                    .checked(self.fw.auto_commit)
                    .label("Keep saves in History")
                    .on_click({
                        let view = view.clone();
                        move |checked, _, cx| {
                            view.update(cx, |this, cx| {
                                this.fw.auto_commit = *checked;
                                Settings::update(|s| s.auto_commit = *checked);
                                cx.notify();
                            }).ok();
                        }
                    }),
            );
        }
        section
    }

    fn render_layout_shortcut(&self, view: &WeakEntity<Self>) -> Div {
        let status = layout_shortcut::status();
        let enabled = layout_shortcut::enabled(status);
        let view = view.clone();
        let description: String = match status {
            ShortcutStatus::Off => "Show your layout over other apps, even when ALI is closed.".into(),
            ShortcutStatus::Enabled => format!("Press {} in any app.", layout_shortcut::hint()),
            #[cfg(target_os = "macos")]
            ShortcutStatus::Approval => "Allow ALI Layout Shortcut in Login Items.".into(),
            ShortcutStatus::Unavailable => "Available in the installed ALI app.".into(),
        };
        #[cfg(target_os = "linux")]
        let description = if enabled { layout_shortcut::error().unwrap_or(description) } else { description };
        let section = h_flex().items_start().gap_3()
            .child(v_flex().flex_1().min_w_0().gap_1()
                .child(tui::screen_text("Layout shortcut"))
                .child(div().text_xs().text_color(color(theme::TEXT_SOFT)).child(tui::screen_text(description))))
            .child(tui::text_action(
                "layout-shortcut-enable", if enabled { "Turn off" } else { "Enable" }, theme::GREEN,
            ).disabled(status == ShortcutStatus::Unavailable).on_click(move |_, _, cx| {
                view.update(cx, |studio, cx| {
                    if let Err(message) = layout_shortcut::set_enabled(!enabled, &studio.fw.usb_ids()) {
                        studio.status = message;
                    }
                    cx.notify();
                }).ok();
            }));
        #[cfg(target_os = "macos")]
        let section = section.when(status == ShortcutStatus::Approval, |row| {
            row.child(tui::text_action("layout-shortcut-approval", "Open Login Items", theme::BLUE)
                .on_click(|_, _, _| layout_shortcut::open_settings()))
        });
        section
    }
}
