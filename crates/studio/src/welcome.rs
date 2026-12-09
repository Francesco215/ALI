//! The first screen: pick a keyboard (found automatically, or chosen with
//! the file picker), then, if this computer cannot build firmware yet,
//! offer the one-time download. Also shown by Ctrl+O to switch keyboards.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use zmk_firmware::config::ConfigRepo;
use zmk_firmware::toolchain::{Readiness, Toolchain};

use crate::debug_state::DebugStateWriter;
use crate::discover::{self, Keyboard};
use crate::illustration::{self, Art, Part, Scene};
use crate::layouts;
use crate::shell::{self, Launch};
use zmk_core::layout::PhysicalLayout;

const ACCENT: Hsla = Hsla { h: 205. / 360., s: 0.95, l: 0.62, a: 1.0 };

pub enum WelcomeEvent {
    /// Open this keymap; `setup`: start the one-time download first.
    Open { keymap: PathBuf, setup: bool },
    /// Back to the keymap that was open (Ctrl+O, then Cancel).
    Cancel,
}

#[derive(Clone)]
enum Page {
    Choose,
    /// The chosen keyboard needs the build tools first.
    Setup { keymap: PathBuf, update: bool },
}

pub struct Welcome {
    /// Shown over an open keymap (Ctrl+O): it can be cancelled.
    switching: bool,
    scanning: bool,
    keyboards: Vec<Keyboard>,
    selected: usize,
    page: Page,
    message: Option<String>,
    focus: FocusHandle,
    debug_state: Option<Rc<DebugStateWriter>>,
    /// What the command line asked for (--layout).
    launch: Launch,
    /// A picture of each found keyboard (same order as `keyboards`), drawn
    /// from its own layout when that is known without downloading anything.
    pictures: Vec<Option<Rc<Art>>>,
    /// The left half of the keyboard being set up, for the download page.
    setup_half: Option<Rc<Art>>,
    _scan: Task<()>,
}

impl EventEmitter<WelcomeEvent> for Welcome {}

impl Welcome {
    pub fn new(
        switching: bool,
        message: Option<String>,
        debug_state: Option<Rc<DebugStateWriter>>,
        launch: Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let scan_launch = launch.clone();
        let scan = cx.spawn(async move |this, cx| {
            let (found, layouts) = cx
                .background_executor()
                .spawn(async move {
                    let explicit = shell::load_explicit(&scan_launch).ok().flatten();
                    let found = discover::find_keyboards(&discover::search_roots());
                    let layouts: Vec<Option<PhysicalLayout>> =
                        found.iter().map(|k| layouts::picture_layout(&k.keymap, explicit.as_ref())).collect();
                    (found, layouts)
                })
                .await;
            this.update(cx, |this, cx| {
                this.pictures = layouts.iter().map(|l| l.as_ref().map(|l| Rc::new(Art::picture(l)))).collect();
                this.keyboards = found;
                this.scanning = false;
                cx.notify();
            })
            .ok();
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Welcome {
            switching,
            scanning: true,
            keyboards: Vec::new(),
            selected: 0,
            page: Page::Choose,
            message,
            focus,
            debug_state,
            launch,
            pictures: Vec::new(),
            setup_half: None,
            _scan: scan,
        }
    }

    /// Open `keymap`, by way of the setup page when this computer cannot
    /// build its firmware yet.
    fn choose(&mut self, keymap: PathBuf, cx: &mut Context<Self>) {
        let repo = ConfigRepo::discover(&keymap);
        let part = repo.as_ref().and_then(|r| r.keymap_target()).map_or(Part::Whole, |t| Part::of_target(t.name()));
        let readiness = repo.map(|repo| Toolchain::default().readiness(&repo));
        match readiness {
            Some(Readiness::Ready) | None => cx.emit(WelcomeEvent::Open { keymap, setup: false }),
            Some(r) => {
                let explicit = shell::load_explicit(&self.launch).ok().flatten();
                self.setup_half = layouts::picture_layout(&keymap, explicit.as_ref())
                    .map(|l| Rc::new(Art::new(&l, part)));
                self.page = Page::Setup { keymap, update: r == Readiness::Outdated };
                cx.notify();
            }
        }
    }

    fn continue_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(k) = self.keyboards.get(self.selected) {
            let keymap = k.keymap.clone();
            self.choose(keymap, cx);
        }
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| this.open_path(path, cx)).ok();
        })
        .detach();
    }

    /// A file or folder from the picker (or the command line).
    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match discover::keymap_for(&path) {
            Some(keymap) => self.choose(keymap, cx),
            None => {
                self.message = Some(format!(
                    "No keymap in {}. Choose your zmk-config folder, or a .keymap file.",
                    path.display()
                ));
                cx.notify();
            }
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if std::env::var_os("STUDIO_TRACE_KEYS").is_some() {
            eprintln!("welcome key {:?}", event.keystroke);
        }
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if m.modified() && !(m.control && key == "o") {
            return;
        }
        match (&self.page, key) {
            (Page::Choose, "up") if self.selected > 0 => self.selected -= 1,
            (Page::Choose, "down") if self.selected + 1 < self.keyboards.len() => self.selected += 1,
            (Page::Choose, "enter") => return self.continue_selected(cx),
            (Page::Choose, "o") => return self.browse(cx),
            (Page::Choose, "escape") if self.switching => return cx.emit(WelcomeEvent::Cancel),
            (Page::Setup { keymap, .. }, "enter") => {
                let keymap = keymap.clone();
                return cx.emit(WelcomeEvent::Open { keymap, setup: true });
            }
            (Page::Setup { .. }, "escape") => self.page = Page::Choose,
            _ => return,
        }
        cx.notify();
    }

    fn write_debug_state(&self, window: &Window) {
        let Some(writer) = &self.debug_state else { return };
        let page = match &self.page {
            Page::Choose => json!({ "name": "choose" }),
            Page::Setup { keymap, update } => json!({ "name": "setup", "keymap": keymap, "update": update }),
        };
        writer.write_value(
            window.bounds(),
            json!({
                "screen": "welcome",
                "switching": self.switching,
                "scanning": self.scanning,
                "keyboards": self.keyboards.iter().map(|k| json!({
                    "name": k.name, "board": k.board, "root": k.root, "keymap": k.keymap,
                })).collect::<Vec<_>>(),
                "selected": self.selected,
                "page": page,
                "message": self.message,
            }),
        );
    }

    /// The picture of keyboard number `ix`, if its layout is known.
    fn picture(&self, ix: usize) -> Option<&Rc<Art>> {
        self.pictures.get(ix)?.as_ref()
    }

    fn render_choose(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows = self.keyboards.iter().enumerate().map(|(ix, k)| {
            let selected = ix == self.selected;
            h_flex()
                .id(("keyboard", ix))
                .w_full()
                .gap_3()
                .px_4()
                .py_3()
                .items_center()
                .rounded(px(10.))
                .border_1()
                .cursor_pointer()
                .when(selected, |d| d.border_color(ACCENT).bg(ACCENT.opacity(0.12)))
                .when(!selected, |d| d.border_color(theme.border).hover(|s| s.bg(theme.secondary)))
                .child(match self.picture(ix) {
                    Some(art) => div()
                        .flex_none()
                        .child(illustration::picture(art.clone(), 84., 34., selected))
                        .into_any_element(),
                    None => Icon::new(Lucide::Keyboard)
                        .size(px(22.))
                        .text_color(if selected { ACCENT } else { muted })
                        .into_any_element(),
                })
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(k.name.clone()))
                                .child(div().text_sm().text_color(muted).child(k.board.clone())),
                        )
                        .child(div().text_xs().text_color(muted).truncate().child(tilde(&k.root))),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    this.selected = ix;
                    if event.click_count() > 1 {
                        this.continue_selected(cx);
                    }
                    cx.notify();
                }))
        });
        let body = if self.scanning {
            h_flex()
                .gap_2()
                .py_6()
                .justify_center()
                .text_sm()
                .text_color(muted)
                .child(Spinner::new().small())
                .child("Looking for your keyboards…")
                .into_any_element()
        } else if self.keyboards.is_empty() {
            v_flex()
                .gap_1()
                .py_4()
                .px_4()
                .rounded(px(10.))
                .border_1()
                .border_color(theme.border)
                .text_sm()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("No keyboards found"))
                .child(div().text_color(muted).child(
                    "Keymap Studio works with your keyboard's ZMK config: the folder with \
                     config/west.yml in it, usually a clone of your zmk-config repository.",
                ))
                .into_any_element()
        } else {
            v_flex().id("keyboards").gap_2().max_h(px(320.)).overflow_y_scroll().children(rows).into_any_element()
        };
        let title = if self.switching { "Choose a Keyboard" } else { "Welcome to Keymap Studio" };
        let subtitle = if self.switching {
            "Open another keyboard's keymap."
        } else {
            "Change what every key does, then put it on your keyboard with one click."
        };
        // The chosen keyboard, drawn; else the generic icon.
        let visual = match self.picture(self.selected) {
            Some(art) => illustration::picture(art.clone(), 440., 160., false),
            None => icon_tile(Lucide::Keyboard),
        };
        v_flex()
            .gap_5()
            .child(hero(visual, title, subtitle, cx))
            .child(body)
            .when_some(self.message.clone(), |d, m| d.child(div().text_sm().text_color(hsla(0., 0.84, 0.66, 1.)).child(m)))
            .child(
                v_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("continue")
                            .primary()
                            .w_full()
                            .label("Continue")
                            .disabled(self.keyboards.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.continue_selected(cx))),
                    )
                    .child(
                        Button::new("browse")
                            .ghost()
                            .label("Other Folder…")
                            .tooltip("Choose a zmk-config folder or a .keymap file (Ctrl+O)")
                            .on_click(cx.listener(|this, _, _, cx| this.browse(cx))),
                    )
                    .when(self.switching, |d| {
                        d.child(
                            Button::new("cancel")
                                .ghost()
                                .label("Cancel")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::Cancel))),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_setup(&self, keymap: PathBuf, update: bool, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let (title, subtitle, detail) = if update {
            (
                "Update the Build Tools",
                "Your config now asks for a different ZMK version.",
                "Keymap Studio downloads what changed. You can edit your keymap meanwhile.",
            )
        } else {
            (
                "Get Ready to Update Your Keyboard",
                "Keymap Studio builds your keyboard's firmware right here, so each update takes \
                 seconds and nothing goes through GitHub.",
                "It first needs ZMK and its build tools: a one-time download of about 3 GB, which \
                 takes a few minutes. You can edit your keymap meanwhile. Your config folder is \
                 not changed.",
            )
        };
        let later = keymap.clone();
        let visual = match &self.setup_half {
            Some(art) => illustration::illustration(art.clone(), Scene::Download, 320., 200.),
            None => icon_tile(Lucide::Download),
        };
        v_flex()
            .gap_5()
            .child(hero(visual, title, subtitle, cx))
            .child(div().text_sm().text_center().text_color(muted).child(detail))
            .child(
                v_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("download")
                            .primary()
                            .w_full()
                            .label(if update { "Update" } else { "Download (3 GB)" })
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(WelcomeEvent::Open { keymap: keymap.clone(), setup: true })
                            })),
                    )
                    .child(Button::new("not-now").ghost().label("Not Now").on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(WelcomeEvent::Open { keymap: later.clone(), setup: false })
                    })))
                    .child(
                        Button::new("back")
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .label("Back")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.page = Page::Choose;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }
}

/// The picture, title and subtitle at the top of a page.
fn hero(visual: AnyElement, title: &'static str, subtitle: &'static str, cx: &App) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .gap_3()
        .items_center()
        .child(visual)
        .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_center().text_color(muted).child(subtitle))
}

/// An icon on a tinted tile: the picture when the keyboard can't be drawn.
fn icon_tile(icon: Lucide) -> AnyElement {
    div()
        .size(px(64.))
        .rounded(px(16.))
        .bg(ACCENT.opacity(0.15))
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new(icon).size(px(34.)).text_color(ACCENT))
        .into_any_element()
}

pub fn tilde(path: &std::path::Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let s = path.display().to_string();
    match s.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => s,
    }
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.write_debug_state(window);
        let page = match self.page.clone() {
            Page::Choose => self.render_choose(cx),
            Page::Setup { keymap, update } => self.render_setup(keymap, update, cx),
        };
        let theme = cx.theme();
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.on_key(event, cx)))
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(TitleBar::new().h(px(44.)).child(div()))
            .child(
                div().flex_1().min_h_0().flex().items_center().justify_center().child(
                    div()
                        .w(px(560.))
                        .p_8()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.secondary.opacity(0.4))
                        .child(page),
                ),
            )
    }
}
