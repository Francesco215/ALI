//! Draft forms for settings next to the keymap. Apply records one undo step.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{FocusTrapElement as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keymap::{Binding, Definition, DefinitionKind, Field, Value};

use super::Studio;
use crate::finder;
use crate::keyboard::{KeyLabel, KeyboardPaint, KeyboardTransform, paint_keyboard};
use crate::theme::{self, alpha, color};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ActionSlot {
    Combo,
    HoldTap(usize),
    Macro(Option<usize>),
    Knob(usize),
}

impl ActionSlot {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Combo => "Combo action",
            Self::HoldTap(0) => "Behavior when held",
            Self::HoldTap(_) => "Behavior when tapped",
            Self::Macro(None) => "Add a macro step",
            Self::Macro(Some(_)) => "Edit macro step",
            Self::Knob(0) => "Clockwise action",
            Self::Knob(_) => "Counterclockwise action",
        }
    }
}

enum Draft {
    Definition(Definition),
    Knob {
        layer: usize,
        index: usize,
        actions: [Option<Binding>; 2],
    },
}

pub(super) struct ConfigurationEditor {
    draft: Draft,
    before: String,
    name: Option<Entity<InputState>>,
    fields: Vec<(Field, Entity<InputState>)>,
    focus: FocusHandle,
    key_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    error: Option<String>,
    step_ids: Vec<usize>,
    next_step_id: usize,
    _subscriptions: Vec<Subscription>,
}

impl ConfigurationEditor {
    pub(super) fn assistant_context(&self, studio: &Studio, window: &Window, cx: &App) -> serde_json::Value {
        use serde_json::json;
        let fields = self.fields.iter().map(|(field, input)| {
            let input = input.read(cx);
            json!({
                "name": field.name(), "label": field_label(*field), "text": input.value().as_ref(),
                "focused": input.focus_handle(cx).contains_focused(window, cx),
            })
        }).collect::<Vec<_>>();
        let draft = match &self.draft {
            Draft::Definition(definition) => super::assistant::definition_context(&self.prepared_definition(definition, cx)),
            Draft::Knob { layer, index, actions } => json!({
                "kind": "knob", "layer": layer, "index": index,
                "clockwise": actions[0].as_ref().map(Binding::to_source),
                "counterclockwise": actions[1].as_ref().map(Binding::to_source),
            }),
        };
        let keys = if studio.editor.is_none()
            && let Some(bounds) = self.key_bounds.get()
        {
            let layout = studio.trigger_key_layout();
            let transform = KeyboardTransform::fit(bounds, layout.bounds());
            layout.keys.iter().enumerate().map(|(index, key)| json!({
                "index": index,
                "label": KeyLabel::for_binding(studio.keymap.binding(0, index), &studio.catalog).text(),
                "center": transform.to_px(key.center()),
            })).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        json!({
            "title": self.title(studio), "draft": draft, "fields": fields, "error": self.error,
            "trigger_keys": keys,
            "name": self.name.as_ref().map(|input| {
                let input = input.read(cx);
                json!({ "text": input.value().as_ref(), "focused": input.focus_handle(cx).contains_focused(window, cx) })
            }),
        })
    }

    fn new(draft: Draft, before: String, window: &mut Window, cx: &mut Context<Studio>) -> Self {
        let input = |value: &str, window: &mut Window, cx: &mut Context<Studio>| {
            cx.new(|cx| InputState::new(window, cx).default_value(value.to_string()))
        };
        let mut name = None;
        let mut fields = Vec::new();
        let mut steps = 0;
        if let Draft::Definition(definition) = &draft {
            if definition.id().is_none() {
                name = Some(input(definition.name(), window, cx));
            }
            let editable: &[Field] = match definition.kind() {
                DefinitionKind::Combo => &[Field::Keys, Field::Timeout],
                DefinitionKind::ConditionalLayer => &[],
                DefinitionKind::HoldTap => {
                    &[Field::TappingTerm, Field::QuickTap, Field::Idle, Field::HoldKeys]
                }
                DefinitionKind::Macro => &[Field::Wait, Field::TapTime],
            };
            for &field in editable {
                if !matches!(definition.value(field), Some(Value::Unsupported)) {
                    let state = input(&definition.cells(field).join(" "), window, cx);
                    state.update(cx, |input, cx| {
                        input.set_placeholder(field_hint(field), window, cx)
                    });
                    fields.push((field, state));
                }
            }
            steps = definition.bindings().len();
        }
        let subscriptions = fields
            .iter()
            .map(|(_, input)| {
                cx.subscribe_in(input, window, |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        if let Some(editor) = this.configuration.as_mut() {
                            editor.error = None;
                        }
                        cx.notify();
                    }
                })
            })
            .collect();

        Self {
            draft,
            before,
            name,
            fields,
            focus: cx.focus_handle(),
            key_bounds: Rc::new(Cell::new(None)),
            error: None,
            step_ids: (0..steps).collect(),
            next_step_id: steps,
            _subscriptions: subscriptions,
        }
    }

    fn input(&self, field: Field) -> Option<&Entity<InputState>> {
        self.fields
            .iter()
            .find(|(name, _)| *name == field)
            .map(|(_, input)| input)
    }

    fn prepared_definition(&self, definition: &Definition, cx: &App) -> Definition {
        let mut prepared = definition.clone();
        if let Some(name) = &self.name {
            // The label doubles as the name to search for when assigning it.
            prepared.set_name(name.read(cx).value().trim().replace(' ', "_"));
        }
        for (field, input) in &self.fields {
            let values = cells(input.read(cx).value().as_ref());
            if values != definition.cells(*field) {
                prepared.set(*field, (!values.is_empty()).then_some(Value::Cells(values)));
            }
        }
        prepared
    }

    pub(super) fn action(&self, slot: ActionSlot) -> Option<&Binding> {
        match (&self.draft, slot) {
            (Draft::Definition(d), ActionSlot::Combo) => d.bindings().first(),
            (Draft::Definition(d), ActionSlot::HoldTap(i) | ActionSlot::Macro(Some(i))) => {
                d.bindings().get(i)
            }
            (Draft::Knob { actions, .. }, ActionSlot::Knob(i)) => actions.get(i)?.as_ref(),
            _ => None,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Studio>) {
        window.focus(&self.focus, cx);
    }

    pub(super) fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    fn set_action(&mut self, slot: ActionSlot, binding: Binding) {
        match (&mut self.draft, slot) {
            (Draft::Knob { actions, .. }, ActionSlot::Knob(i)) => actions[i] = Some(binding),
            (Draft::Definition(definition), _) => {
                let mut sequence = definition.bindings().to_vec();
                match slot {
                    ActionSlot::Combo => sequence = vec![binding],
                    ActionSlot::HoldTap(i) => {
                        while sequence.len() < 2 {
                            sequence.push(key_press_reference());
                        }
                        sequence[i] = binding;
                    }
                    ActionSlot::Macro(Some(i)) if i < sequence.len() => sequence[i] = binding,
                    ActionSlot::Macro(None) => {
                        sequence.push(binding);
                        self.step_ids.push(self.next_step_id);
                        self.next_step_id += 1;
                    }
                    _ => return,
                }
                definition.set(Field::Bindings, Some(Value::Bindings(sequence)));
            }
            _ => return,
        }
        self.error = None;
    }

    fn title(&self, studio: &Studio) -> String {
        match &self.draft {
            Draft::Definition(definition) => {
                let kind = definition_title(definition.kind());
                if definition.id().is_none() {
                    format!("New {}", kind.to_lowercase())
                } else {
                    format!("{kind} · {}", definition.name())
                }
            }
            Draft::Knob { index, .. } => format!("{} · {}", studio.knob_name(*index), studio.layer_name()),
        }
    }
}

fn key_press_reference() -> Binding {
    Binding {
        behavior: "&kp".into(),
        params: Vec::new(),
        span: 0..0,
    }
}

fn cells(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub(super) fn definition_title(kind: DefinitionKind) -> &'static str {
    match kind {
        DefinitionKind::Combo => "Combo",
        DefinitionKind::ConditionalLayer => "Layer rule",
        DefinitionKind::HoldTap => "Hold-tap",
        DefinitionKind::Macro => "Macro",
    }
}

fn field_label(field: Field) -> &'static str {
    match field {
        Field::Keys => "Key positions",
        Field::HoldKeys => "Only these keys trigger a hold",
        Field::Timeout => "Press together within (ms)",
        Field::TappingTerm => "Hold after (ms)",
        Field::QuickTap => "Repeat a tap within (ms)",
        Field::Idle => "Idle time before a hold (ms)",
        Field::Wait => "Delay between actions (ms)",
        Field::TapTime => "Tap duration (ms)",
        _ => "",
    }
}

fn field_hint(field: Field) -> &'static str {
    match field {
        Field::HoldKeys => "Any key",
        Field::QuickTap | Field::Idle => "Off",
        Field::Keys => "Click keys above or enter their numbers",
        _ => "Default",
    }
}

impl Studio {
    pub(super) fn edit_definition(
        &mut self,
        kind: DefinitionKind,
        id: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let definition = if let Some(id) = id {
            let Some(definition) = self
                .keymap
                .definitions()
                .iter()
                .find(|d| d.id() == Some(id) && d.kind() == kind)
            else {
                self.say("That setting has changed. Open it again.".into(), cx);
                return;
            };
            definition.clone()
        } else {
            self.keymap.new_definition(kind)
        };
        self.open_configuration(Draft::Definition(definition), window, cx);
    }

    fn open_configuration(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        self.capturing = false;
        self.line = None;
        self.editor = None;
        let editor = ConfigurationEditor::new(draft, self.keymap.source().into(), window, cx);
        if let Some(name) = &editor.name {
            name.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        } else {
            editor.focus(window, cx);
        }
        self.configuration = Some(editor);
        cx.notify();
    }

    pub(super) fn knob_name(&self, index: usize) -> String {
        self.layout
            .encoders
            .get(index)
            .and_then(|knob| knob.label.clone())
            .or_else(|| self.keymap.encoder_name(index).map(|s| s.replace('_', " ")))
            .unwrap_or_else(|| format!("Knob {}", index + 1))
    }

    pub(super) fn knob_count(&self) -> usize {
        self.keymap.encoder_count().max(self.layout.encoders.len())
    }

    pub(super) fn edit_knob(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bindings) = self.keymap.encoder_bindings(self.layer) else {
            self.say(
                "Open the keymap in a text editor to edit this layer's knob assignments.".into(),
                cx,
            );
            return;
        };
        if index > bindings.len() {
            self.say("Assign the earlier knobs on this layer first.".into(), cx);
            return;
        }
        let actions = self
            .keymap
            .encoder_actions(self.layer, index)
            .map_or([None, None], |actions| actions.map(Some));
        self.open_configuration(
            Draft::Knob {
                layer: self.layer,
                index,
                actions,
            },
            window,
            cx,
        );
    }

    pub(super) fn close_configuration(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.configuration = None;
        self.editor = None;
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub(super) fn configure_action(&mut self, slot: ActionSlot, binding: Binding, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.configuration {
            editor.set_action(slot, binding);
            cx.notify();
        }
    }

    fn apply_configuration(&mut self, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.configuration else { return };
        let result = if self.keymap.source() != editor.before {
            Err("The keymap changed while this form was open. Close it and open it again.".into())
        } else {
            match &editor.draft {
                Draft::Definition(definition) if remove => {
                    let Some(id) = definition.id() else { return };
                    self.keymap.remove_definition(id).map_err(|e| e.message)
                }
                Draft::Definition(definition) => self
                    .keymap
                    .set_definition(&editor.prepared_definition(definition, cx))
                    .map_err(|e| e.message),
                Draft::Knob { layer, index, .. } if remove => self
                    .keymap
                    .set_encoder(*layer, *index, None)
                    .map_err(|e| e.message),
                Draft::Knob {
                    layer,
                    index,
                    actions,
                } => match actions {
                    [Some(cw), Some(ccw)] => self
                        .keymap
                        .set_encoder(*layer, *index, Some(&[cw.clone(), ccw.clone()]))
                        .map_err(|e| e.message),
                    _ => Err("Choose an action for each direction.".into()),
                },
            }
        };
        match result {
            Ok(()) => {
                let Some(editor) = self.configuration.take() else {
                    return;
                };
                if editor.before != self.keymap.source() {
                    let what = match &editor.draft {
                        Draft::Definition(d) => definition_title(d.kind()),
                        Draft::Knob { .. } => "Knob",
                    };
                    self.undo.push(super::UndoEntry {
                        source: editor.before,
                        layer: self.layer,
                        key: None,
                    });
                    self.say(format!("{what} updated. Save to write the keymap."), cx);
                }
                self.close_configuration(window, cx);
            }
            Err(error) => {
                if let Some(editor) = &mut self.configuration {
                    editor.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    pub(super) fn configuration_keystroke(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.editor.is_some() {
            return self.editor_keystroke(key, window, cx);
        }
        match key.key.as_str() {
            "escape" if !key.modifiers.modified() => self.close_configuration(window, cx),
            "enter"
                if key.modifiers.control
                    && !key.modifiers.alt
                    && !key.modifiers.platform
                    && !key.modifiers.shift =>
            {
                self.apply_configuration(false, window, cx)
            }
            _ => return false,
        }
        true
    }

    pub(super) fn finish_configuration_first(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(editor) = &mut self.configuration else {
            return false;
        };
        editor.error = Some("Apply or cancel these changes before closing the keymap.".into());
        cx.notify();
        true
    }

    pub(super) fn render_configuration(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.configuration.as_ref()?;
        let action_editor = self.render_key_editor(crate::tui::editor_text(window), cx);
        let picking_action = action_editor.is_some();
        let (body, remove, height) =
            match &editor.draft {
                Draft::Definition(definition) => (
                    self.render_definition(definition, editor, cx),
                    definition.id().map(|_| "Remove"),
                    match definition.kind() {
                        DefinitionKind::Combo => 41.,
                        DefinitionKind::ConditionalLayer => 23.,
                        DefinitionKind::HoldTap => 49.,
                        DefinitionKind::Macro => (24. + 2.5 * definition.bindings().len() as f32).min(45.),
                    },
                ),
                Draft::Knob { layer, index, .. } => {
                    let binding = self.keymap.encoder_bindings(*layer).and_then(|b| b.get(*index));
                    let notice = match binding {
                        None if *layer > 0 => Some(
                            "This knob uses the active layer below until you assign both directions.".into(),
                        ),
                        Some(binding) if editor.action(ActionSlot::Knob(0)).is_none() => Some(format!(
                            "Current assignment is {}. Choose both directions to replace it.",
                            binding.to_source()
                        )),
                        _ => None,
                    };
                    let last = self
                        .keymap
                        .encoder_bindings(*layer)
                        .is_some_and(|b| b.len() == index + 1);
                    (
                        v_flex()
                            .gap_3()
                            .children(notice.map(|notice| {
                                div().text_sm().text_color(color(theme::TEXT_SOFT)).child(notice)
                            }))
                            .child(self.action_button(ActionSlot::Knob(0), "Clockwise", cx))
                            .child(self.action_button(ActionSlot::Knob(1), "Counterclockwise", cx)),
                        last.then_some(if *layer == 0 {
                            "Clear assignment"
                        } else {
                            "Use layer below"
                        }),
                        21.,
                    )
                }
            };
        let controls =
            h_flex()
                .flex_none()
                .w_full()
                .justify_between()
                .gap_2()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(color(theme::BORDER))
                .child(div().children(remove.map(|label| {
                    Button::new("remove-setting").ghost().label(label).on_click(
                        cx.listener(|this, _, window, cx| this.apply_configuration(true, window, cx)),
                    )
                })))
                .child(
                    h_flex()
                        .gap_2()
                        .child(Button::new("cancel-setting").ghost().label("Cancel").on_click(
                            cx.listener(|this, _, window, cx| this.close_configuration(window, cx)),
                        ))
                        .child(Button::new("apply-setting").primary().label("Apply").on_click(
                            cx.listener(|this, _, window, cx| this.apply_configuration(false, window, cx)),
                        )),
                );
        let form = v_flex()
            .min_h_0()
            .flex_1()
            .child(
                div()
                    .px_4()
                    .pt_3()
                    .pb_2()
                    .flex_none()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.action_editor_title().map_or_else(|| editor.title(self), str::to_string)),
            )
            .when(!picking_action, |form| form.child(
                div()
                    .id("settings-scroll")
                    .role(Role::Region)
                    .aria_label("Settings form")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .gap_3()
                            .px_4()
                            .pb_4()
                            .children(
                                editor
                                    .name
                                    .as_ref()
                                    .map(|input| setting_label("Name", Input::new(input).id("setting-name").aria_label("Name").small())),
                            )
                            .child(body),
                    ),
            ))
            .children(action_editor)
            .children(editor.error.clone().map(|error| {
                div()
                    .px_4()
                    .py_2()
                    .text_sm()
                    .text_color(color(theme::RED))
                    .child(error)
            }))
            .when(!picking_action, |d| d.child(controls));
        let width = (window.rem_size() * 48.).min(window.viewport_size().width * 0.96);
        Some(
            div()
                .id("settings-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p_2()
                .bg(alpha(theme::BG_DARK, 0.78))
                .child(
                    v_flex()
                        .min_h_0()
                        .child(form)
                        .focus_trap("settings-focus", &editor.focus)
                        .w(width)
                        .h(rems(height))
                        .max_h(relative(0.96))
                        .border_1()
                        .border_color(color(theme::BORDER_STRONG))
                        .rounded_lg()
                        .bg(color(theme::BG))
                        .shadow_lg(),
                )
                .into_any_element(),
        )
    }

    fn render_definition(
        &self,
        definition: &Definition,
        editor: &ConfigurationEditor,
        cx: &mut Context<Self>,
    ) -> Div {
        use Field::*;
        let form = v_flex().gap_3();
        let action = |slot, label, cx: &mut Context<Self>| {
            if matches!(definition.value(Bindings), Some(Value::Unsupported)) {
                source_setting(label)
            } else {
                self.action_button(slot, label, cx)
            }
        };
        match definition.kind() {
            DefinitionKind::Combo => form
                .child(self.positions_field(editor, Keys, cx))
                .child(action(ActionSlot::Combo, "Action", cx))
                .child(
                    h_flex()
                        .gap_3()
                        .flex_wrap()
                        .child(number_field(editor, Timeout))
                        .child(self.flag_field(definition, SlowRelease, "Release after all keys lift", cx)),
                )
                .child(self.layer_field(definition, Layers, "Available on these layers", cx)),
            DefinitionKind::ConditionalLayer => form
                .child(self.layer_field(definition, IfLayers, "When all these layers are active", cx))
                .child(self.layer_field(definition, ThenLayer, "Turn on this layer", cx)),
            DefinitionKind::HoldTap => form
                .child(
                    h_flex()
                        .items_start()
                        .gap_3()
                        .child(action(ActionSlot::HoldTap(0), "When held", cx))
                        .child(action(ActionSlot::HoldTap(1), "When tapped", cx)),
                )
                .child(self.flavor_field(definition, cx))
                .child(
                    h_flex()
                        .items_start()
                        .gap_3()
                        .flex_wrap()
                        .child(number_field(editor, TappingTerm))
                        .child(number_field(editor, QuickTap))
                        .child(number_field(editor, Idle)),
                )
                .child(self.positions_field(editor, HoldKeys, cx))
                .child(self.flag_field(
                    definition,
                    HoldOnRelease,
                    "Check the trigger key when it is released",
                    cx,
                )),
            DefinitionKind::Macro => form
                .child(
                    h_flex()
                        .gap_3()
                        .flex_wrap()
                        .child(number_field(editor, Wait))
                        .child(number_field(editor, TapTime)),
                )
                .child(self.macro_steps(definition, editor, cx)),
        }
    }

    fn action_button(&self, slot: ActionSlot, label: &'static str, cx: &mut Context<Self>) -> Div {
        let value = self
            .configuration
            .as_ref()
            .and_then(|editor| editor.action(slot))
            .map(Binding::to_source)
            .unwrap_or_else(|| "Choose…".into());
        setting_label(
            label,
            Button::new(label)
                .outline()
                .label(value)
                .on_click(cx.listener(move |this, _, window, cx| this.open_action_picker(slot, window, cx))),
        )
    }

    fn toggle_value(&mut self, field: Field, value: Option<Value>, cx: &mut Context<Self>) {
        if let Some(ConfigurationEditor {
            draft: Draft::Definition(definition),
            error,
            ..
        }) = &mut self.configuration
        {
            definition.set(field, value);
            *error = None;
            cx.notify();
        }
    }

    fn flag_field(
        &self,
        definition: &Definition,
        field: Field,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if matches!(definition.value(field), Some(Value::Unsupported)) {
            return source_setting(label).into_any_element();
        }
        Checkbox::new(label)
            .label(label)
            .checked(matches!(definition.value(field), Some(Value::Flag)))
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                this.toggle_value(field, checked.then_some(Value::Flag), cx);
            }))
            .into_any_element()
    }

    fn layer_field(
        &self,
        definition: &Definition,
        field: Field,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let values = definition.cells(field);
        if matches!(definition.value(field), Some(Value::Unsupported))
            || values.iter().any(|v| {
                self.keymap
                    .cell_number(v)
                    .is_none_or(|n| !self.keymap.layer_number_is_selectable(n))
            })
        {
            return source_setting(label);
        }
        let buttons = self
            .keymap
            .layers()
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                self.keymap.layer_number_is_selectable(*index) && (field != Field::ThenLayer || *index != 0)
            })
            .map(|(index, layer)| {
                let selected = values
                    .iter()
                    .any(|value| self.keymap.cell_number(value) == Some(index));
                let mut next = values.to_vec();
                if field == Field::ThenLayer && !selected {
                    next = vec![index.to_string()];
                } else if selected {
                    next.retain(|v| self.keymap.cell_number(v) != Some(index));
                } else {
                    next.push(index.to_string());
                }
                Button::new((label, index))
                    .small()
                    .outline()
                    .selected(selected)
                    .label(layer.title().to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_value(field, (!next.is_empty()).then(|| Value::Cells(next.clone())), cx);
                    }))
            });
        let options = h_flex().gap_1().flex_wrap().children(buttons);
        setting_label(label, options).children((field == Field::Layers && values.is_empty()).then(|| {
            div()
                .text_xs()
                .text_color(color(theme::TEXT_SOFT))
                .child("All layers")
        }))
    }

    fn flavor_field(&self, definition: &Definition, cx: &mut Context<Self>) -> Div {
        if matches!(definition.value(Field::Flavor), Some(Value::Unsupported)) {
            return source_setting("When another key is pressed");
        }
        let current = match definition.value(Field::Flavor) {
            Some(Value::Text(s)) => s.as_str(),
            _ => "hold-preferred",
        };
        let options = [
            ("balanced", "Hold on a press and release"),
            ("hold-preferred", "Hold on a press"),
            ("tap-preferred", "Wait for the hold time"),
            ("tap-unless-interrupted", "Tap unless another key is pressed"),
        ];
        setting_label(
            "When another key is pressed",
            h_flex()
                .gap_1()
                .flex_wrap()
                .children(options.map(|(code, label)| {
                    Button::new(code)
                        .small()
                        .outline()
                        .selected(code == current)
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_value(Field::Flavor, Some(Value::Text(code.into())), cx);
                        }))
                })),
        )
    }

    fn trigger_key_layout(&self) -> zmk_core::layout::PhysicalLayout {
        let key_count = self.keymap.layers().first().map_or(0, |l| l.bindings.len());
        if self.layout.keys.len() != key_count {
            return zmk_core::layout::PhysicalLayout::grid(key_count, 12);
        }
        let mut layout = self.layout.clone();
        layout.encoders.clear();
        layout
    }

    fn positions_field(&self, editor: &ConfigurationEditor, field: Field, cx: &mut Context<Self>) -> Div {
        let Some(input) = editor.input(field) else {
            return source_setting(field_label(field));
        };
        let layout = self.trigger_key_layout();
        let key_count = layout.keys.len();
        let positions = cells(input.read(cx).value().as_ref());
        let keys: Vec<_> = positions
            .iter()
            .filter_map(|s| self.keymap.cell_number(s))
            .collect();
        let paint = KeyboardPaint {
            labels: (0..key_count)
                .map(|i| KeyLabel::for_binding(self.keymap.binding(0, i), &self.catalog))
                .collect(),
            selected: None,
            hovered: None,
            dimmed: Vec::new(),
            marked: (0..key_count).map(|i| keys.contains(&i)).collect(),
            upper_layer: false,
            font: font(theme::FONT),
            layout,
        };
        let hit_layout = paint.layout.clone();
        let bounds = editor.key_bounds.clone();
        let read_bounds = bounds.clone();
        let input_handle = input.clone();
        setting_label(
            if field == Field::Keys {
                "Press these keys together"
            } else {
                field_label(field)
            },
            v_flex()
                .gap_1()
                .child(
                    div()
                        .id("position-keys")
                        .h(rems(13.))
                        .w_full()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                let Some(bounds) = read_bounds.get() else { return };
                                let transform = KeyboardTransform::fit(bounds, hit_layout.bounds());
                                let xy = (event.position.x.as_f32(), event.position.y.as_f32());
                                let Some(key) = hit_layout.hit_test(transform.to_units(xy)) else {
                                    return;
                                };
                                // Read the input again in case several clicks arrive before a redraw.
                                let mut positions = cells(input_handle.read(cx).value().as_ref());
                                if positions.iter().any(|v| this.keymap.cell_number(v) == Some(key)) {
                                    positions.retain(|v| this.keymap.cell_number(v) != Some(key));
                                } else {
                                    positions.push(key.to_string());
                                }
                                input_handle
                                    .update(cx, |input, cx| input.set_value(positions.join(" "), window, cx));
                            }),
                        )
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |area, _, window, cx| {
                                    bounds.set(Some(area));
                                    paint_keyboard(area, &paint, window, cx);
                                },
                            )
                            .size_full(),
                        ),
                )
                .child(setting_label("Key positions (from 0)", Input::new(input).id(field.name()).aria_label(field_label(field)).small())),
        )
    }

    fn macro_steps(
        &self,
        definition: &Definition,
        editor: &ConfigurationEditor,
        cx: &mut Context<Self>,
    ) -> Div {
        if matches!(definition.value(Field::Bindings), Some(Value::Unsupported)) {
            return source_setting("Steps");
        }
        let rows = definition.bindings().iter().enumerate().map(|(index, binding)| {
            let id = editor.step_ids[index];
            let label = finder::macro_control_label(&binding.behavior).map_or_else(
                || binding.to_source(),
                |s| {
                    if binding.params.is_empty() {
                        s.to_string()
                    } else {
                        format!("{s} · {}", binding.params.join(" "))
                    }
                },
            );
            h_flex()
                .id(("macro-step", id))
                .gap_1()
                .child(
                    Button::new(("edit-step", id))
                        .outline()
                        .flex_1()
                        .min_w_0()
                        .label(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_action_picker(ActionSlot::Macro(Some(index)), window, cx)
                        })),
                )
                .when(index > 0, |d| {
                    d.child(
                        Button::new(("step-up", id))
                            .ghost()
                            .label("↑")
                            .accessibility_label("Move step up")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.move_macro_step(index, Some(index - 1), cx)
                            })),
                    )
                })
                .when(index + 1 < definition.bindings().len(), |d| {
                    d.child(
                        Button::new(("step-down", id))
                            .ghost()
                            .label("↓")
                            .accessibility_label("Move step down")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.move_macro_step(index, Some(index + 1), cx)
                            })),
                    )
                })
                .child(
                    Button::new(("remove-step", id))
                        .ghost()
                        .label("×")
                        .accessibility_label("Remove step")
                        .on_click(cx.listener(move |this, _, _, cx| this.move_macro_step(index, None, cx))),
                )
        });
        setting_label(
            "Steps",
            v_flex().gap_1().children(rows).child(
                Button::new("add-step")
                    .outline()
                    .label("Add step…")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_action_picker(ActionSlot::Macro(None), window, cx)
                    })),
            ),
        )
    }

    fn move_macro_step(&mut self, index: usize, destination: Option<usize>, cx: &mut Context<Self>) {
        let Some(ConfigurationEditor {
            draft: Draft::Definition(definition),
            error,
            step_ids,
            ..
        }) = &mut self.configuration
        else {
            return;
        };
        let mut steps = definition.bindings().to_vec();
        if index >= steps.len() {
            return;
        }
        if let Some(destination) = destination.filter(|&n| n < steps.len()) {
            steps.swap(index, destination);
            step_ids.swap(index, destination);
        } else {
            steps.remove(index);
            step_ids.remove(index);
        }
        definition.set(Field::Bindings, Some(Value::Bindings(steps)));
        *error = None;
        cx.notify();
    }
}

fn number_field(editor: &ConfigurationEditor, field: Field) -> Div {
    match editor.input(field) {
        Some(input) => setting_label(field_label(field), Input::new(input).id(field.name()).aria_label(field_label(field)).small()),
        None => source_setting(field_label(field)),
    }
}

fn setting_label(label: &'static str, body: impl IntoElement) -> Div {
    v_flex()
        .gap_1()
        .child(div().text_sm().text_color(color(theme::TEXT_SOFT)).child(label))
        .child(body)
}

fn source_setting(label: &'static str) -> Div {
    setting_label(
        label,
        div()
            .text_sm()
            .text_color(color(theme::TEXT_DIM))
            .child("Edit this value in the keymap file."),
    )
}
