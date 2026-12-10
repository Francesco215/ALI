//! Observe and operate ALI's own window through GPUI.

use std::hash::{DefaultHasher, Hash, Hasher};

use gpui_kit::base::test_support::{snapshots, texts};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;
use serde_json::{Value, json};

use super::protocol::{AppInput, Button, Interaction, Target};

#[derive(serde::Serialize)]
struct Rect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl From<Bounds<Pixels>> for Rect {
    fn from(bounds: Bounds<Pixels>) -> Self {
        Self {
            x: bounds.origin.x.as_f32(),
            y: bounds.origin.y.as_f32(),
            width: bounds.size.width.as_f32(),
            height: bounds.size.height.as_f32(),
        }
    }
}

struct Control {
    path: String,
    role: String,
    label: Option<String>,
    value: Option<String>,
    disabled: bool,
    covered: bool,
    checked: Option<bool>,
    selected: Option<bool>,
    expanded: Option<bool>,
    bounds: Bounds<Pixels>,
}

pub(crate) struct AppSurface {
    controls: Vec<Control>,
    revision: String,
    context: Value,
}

impl AppSurface {
    /// Rebuild the interaction tree on demand, even if the latest user
    /// event or background update has not yet been presented.
    pub(crate) fn update_frame(window: &mut Window, cx: &mut App) {
        window.render_frame(cx);
        window.refresh();
    }

    pub(crate) fn read(window: &Window, state: Value) -> Self {
        let viewport = Bounds::new(Point::default(), window.viewport_size());
        let mut controls: Vec<_> = snapshots(window)
            .into_iter()
            .filter(|item| item.visible())
            .filter_map(|item| {
                let role = item.role()?;
                let bounds = item.bounds().intersect(&viewport);
                (bounds.size.width > px(0.) && bounds.size.height > px(0.)).then(|| Control {
                    path: element_path(item.path()),
                    role: format!("{role:?}"),
                    label: item
                        .label()
                        .or_else(|| item.placeholder())
                        .map(str::to_owned),
                    value: item.value().map(str::to_owned),
                    disabled: item.disabled().unwrap_or(false),
                    covered: false,
                    checked: item.checked(),
                    selected: item.selected(),
                    expanded: item.expanded(),
                    bounds,
                })
            })
            .collect();
        controls.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        // GPUI Kit puts each dialog in a monotonically numbered scope.
        // The app's settings form uses its own backdrop and focus trap.
        let dialog_id = state["dialog_open"]
            .as_bool()
            .unwrap_or(false)
            .then(|| {
                controls
                    .iter()
                    .filter_map(|control| dialog_scope(&control.path))
                    .max()
            })
            .flatten();
        // Dismissing a dialog leaves its exit animation in the last frame.
        // Its old buttons are no longer targets once it has been dismissed.
        controls.retain(|control| match dialog_scope(&control.path) {
            Some(id) => dialog_id == Some(id),
            None => true,
        });
        let settings_open = state["settings_draft"].is_object();
        let is_covered = |path: &str| match dialog_id {
            Some(id) => dialog_scope(path) != Some(id),
            None if settings_open => !path.split('/').any(|part| part == "settings-backdrop"),
            None => dialog_scope(path).is_some(),
        };
        for control in &mut controls {
            control.covered = is_covered(&control.path);
        }

        let mut state_hash = DefaultHasher::new();
        let mut bounds_hash = DefaultHasher::new();
        state.hash(&mut state_hash);
        json!(Rect::from(viewport)).hash(&mut bounds_hash);
        let targets: Vec<_> = controls
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let mut target = json!({
                    "control": index, "id": item.path, "role": item.role,
                    "label": item.label, "value": item.value, "disabled": item.disabled, "covered": item.covered,
                    "checked": item.checked, "selected": item.selected, "expanded": item.expanded,
                });
                target.hash(&mut state_hash);
                let bounds = json!(Rect::from(item.bounds));
                bounds.hash(&mut bounds_hash);
                target["bounds"] = bounds;
                target
            })
            .collect();
        let visible_text: Vec<_> = texts(window)
            .into_iter()
            .filter(|item| item.visible())
            .map(|item| {
                json!({
                    "text": item.text(), "bounds": Rect::from(item.bounds()),
                    "covered": is_covered(&element_path(item.path())),
                })
            })
            .collect();
        // A request by control follows it during animation. Coordinate
        // requests additionally check the geometry they came from.
        let revision = format!("{:016x}-{:016x}", state_hash.finish(), bounds_hash.finish());
        let context = json!({
            "app": state,
            "window": Rect::from(viewport),
            "controls": targets,
            "visible_text": visible_text,
            "revision": revision,
        });
        Self {
            controls,
            revision,
            context,
        }
    }

    pub(crate) fn into_context(self) -> Value {
        self.context
    }

    pub(crate) fn check_revision(&self, revision: &str, check_bounds: bool) -> Result<(), String> {
        let current = self.revision.split_once('-');
        let read = revision.split_once('-');
        if current
            .zip(read)
            .is_none_or(|((state, bounds), (read_state, read_bounds))| {
                state != read_state || (check_bounds && bounds != read_bounds)
            })
        {
            return Err(
                "The ALI window changed. Read the app state again before continuing.".into(),
            );
        }
        Ok(())
    }

    fn position(
        &self,
        target: Target,
        window: &Window,
        click: bool,
    ) -> Result<Point<Pixels>, String> {
        match target {
            Target::Control { control } => {
                let item = self
                    .controls
                    .get(control)
                    .ok_or("That control is not on this screen.")?;
                if click && item.disabled {
                    return Err("That control is disabled.".into());
                }
                if click && item.covered {
                    return Err("That control is behind the open form or dialog.".into());
                }
                Ok(item.bounds.center())
            }
            Target::Point { x, y } => {
                let viewport = window.viewport_size();
                if !(x >= 0.
                    && y >= 0.
                    && x < viewport.width.as_f32()
                    && y < viewport.height.as_f32())
                {
                    return Err("That point is outside the ALI window.".into());
                }
                Ok(point(px(x), px(y)))
            }
        }
    }

    pub(crate) fn interact(
        self,
        interaction: Interaction,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Value, String> {
        self.check_revision(&interaction.revision, coordinates_used(&interaction.input))?;
        let modifiers = window.modifiers();
        match interaction.input {
            AppInput::Press { key } => {
                let key = Keystroke::parse_with_os(&key, cx.platform_info().os)
                    .map_err(|error| error.to_string())?;
                // Submit and Tab run the real bindings without inserting text.
                if matches!(key.key.as_str(), "enter" | "tab") {
                    window.dispatch_event(
                        KeyDownEvent {
                            keystroke: key.clone(),
                            is_held: false,
                            prefer_character_input: false,
                        }
                        .to_platform_input(),
                        cx,
                    );
                } else {
                    window.dispatch_keystroke(key.clone(), cx);
                }
                window.dispatch_event(KeyUpEvent { keystroke: key }.to_platform_input(), cx);
            }
            AppInput::Type { text } => {
                if text.is_empty() {
                    return Err("Supply text to insert.".into());
                }
                // GPUI can match a key binding by its key_char. Send literal
                // characters so words such as "tab" cannot match named keys.
                for character in text.chars() {
                    let key = Keystroke {
                        key: String::new(),
                        key_char: Some(character.to_string()),
                        modifiers: Modifiers::none(),
                    };
                    if !window.dispatch_keystroke(key, cx) {
                        return Err("Focus a text field in ALI before entering text.".into());
                    }
                }
            }
            AppInput::Click {
                target,
                button,
                count,
            } => {
                if !(1..=3).contains(&count) {
                    return Err("Use a click count from 1 to 3.".into());
                }
                let position = self.position(target, window, true)?;
                let button = match button {
                    Button::Left => MouseButton::Left,
                    Button::Right => MouseButton::Right,
                    Button::Middle => MouseButton::Middle,
                };
                move_pointer(window, cx, position, None);
                for click_count in 1..=count {
                    window.dispatch_event(
                        MouseDownEvent {
                            button,
                            position,
                            modifiers,
                            click_count,
                            first_mouse: false,
                        }
                        .to_platform_input(),
                        cx,
                    );
                    window.dispatch_event(
                        MouseUpEvent {
                            button,
                            position,
                            modifiers,
                            click_count,
                        }
                        .to_platform_input(),
                        cx,
                    );
                }
            }
            AppInput::Hover { target } => {
                move_pointer(window, cx, self.position(target, window, false)?, None);
            }
            AppInput::Scroll { target, dx, dy } => {
                if !(dx.is_finite() && dy.is_finite()) {
                    return Err("Supply a finite scroll distance.".into());
                }
                let position = self.position(target, window, false)?;
                move_pointer(window, cx, position, None);
                window.dispatch_event(
                    ScrollEvent {
                        position,
                        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                        modifiers,
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    }
                    .to_platform_input(),
                    cx,
                );
            }
            AppInput::Drag { from, to } => {
                let from = self.position(from, window, true)?;
                let to = self.position(to, window, false)?;
                let button = MouseButton::Left;
                move_pointer(window, cx, from, None);
                window.dispatch_event(
                    MouseDownEvent {
                        button,
                        position: from,
                        modifiers,
                        click_count: 1,
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                for step in 1..=8 {
                    let progress = step as f32 / 8.;
                    let position = from + (to - from) * progress;
                    move_pointer(window, cx, position, Some(button));
                }
                window.dispatch_event(
                    MouseUpEvent {
                        button,
                        position: to,
                        modifiers,
                        click_count: 1,
                    }
                    .to_platform_input(),
                    cx,
                );
            }
        }
        Ok(json!({ "dispatched": true }))
    }
}

fn element_path(path: &[ElementId]) -> String {
    path.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("/")
}

fn dialog_scope(path: &str) -> Option<usize> {
    path.split('/')
        .find_map(|part| part.strip_prefix("dialog-instance-")?.parse().ok())
}

fn coordinates_used(input: &AppInput) -> bool {
    let is_point = |target: &Target| matches!(target, Target::Point { .. });
    match input {
        AppInput::Click { target, .. }
        | AppInput::Hover { target }
        | AppInput::Scroll { target, .. } => is_point(target),
        AppInput::Drag { from, to } => is_point(from) || is_point(to),
        AppInput::Press { .. } | AppInput::Type { .. } => false,
    }
}

fn move_pointer(
    window: &mut Window,
    cx: &mut App,
    position: Point<Pixels>,
    pressed_button: Option<MouseButton>,
) {
    window.dispatch_event(
        MouseMoveEvent {
            position,
            pressed_button,
            modifiers: window.modifiers(),
        }
        .to_platform_input(),
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::{AppSurface, Button, Target};
    use crate::agent::protocol::{AppInput, Interaction};
    use gpui_kit::component::input::{Input, InputState};
    use gpui_kit::{
        AppContext, Context, Entity, IntoElement, Render, TestAppContext, Window, WindowOptions,
    };
    use serde_json::json;

    struct Form(Entity<InputState>);

    impl Render for Form {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Input::new(&self.0).aria_label("Action search")
        }
    }

    #[gpui_kit::test]
    fn enters_literal_text_through_a_live_control(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, form) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let input = cx.new(|cx| InputState::new(window, cx));
                cx.new(|_| Form(input))
            })
            .unwrap()
        });
        handle
            .update(cx, |_, window, cx| {
                AppSurface::update_frame(window, cx);
                let surface = AppSurface::read(window, json!({ "screen": "search" }));
                let index = surface
                    .controls
                    .iter()
                    .position(|control| control.label.as_deref() == Some("Action search"))
                    .unwrap();
                let revision = surface.revision.clone();
                surface
                    .interact(
                        Interaction {
                            revision: revision.clone(),
                            input: AppInput::Click {
                                target: Target::Control { control: index },
                                button: Button::Left,
                                count: 1,
                            },
                        },
                        window,
                        cx,
                    )
                    .unwrap();
                AppSurface::update_frame(window, cx);
                let surface = AppSurface::read(window, json!({ "screen": "search" }));
                let current = surface.revision.clone();
                surface
                    .interact(
                        Interaction {
                            revision: current,
                            input: AppInput::Type { text: "tab".into() },
                        },
                        window,
                        cx,
                    )
                    .unwrap();
                assert_eq!(form.read(cx).0.read(cx).value().as_ref(), "tab");
                AppSurface::update_frame(window, cx);
                assert!(
                    AppSurface::read(window, json!({ "screen": "search" }))
                        .check_revision(&revision, false)
                        .is_err()
                );
            })
            .unwrap();
    }
}
