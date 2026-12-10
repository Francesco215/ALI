//! The edit row under the keyboard and its inline search.

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::behaviors;
use zmk_core::keymap::{Binding, Keymap};

use super::configuration::ActionSlot;
use super::Studio;
use crate::finder::{self, Choice, NamedFields, ParamKind, Pick};
use crate::theme::{self, color};
use crate::tui;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Action,
    Parameter(usize),
    Source,
    Apply,
}

struct Picker {
    choices: Vec<Choice>,
    highlighted: usize,
    moved: bool,
    scroll: ScrollHandle,
}

pub(super) struct Editor {
    slot: Option<ActionSlot>,
    layer_node: String,
    original: Binding,
    draft: Binding,
    named: Option<NamedFields>,
    field: Field,
    picker: Option<Picker>,
    error: Option<String>,
}

impl Editor {
    fn kinds(&self) -> Option<Vec<ParamKind>> {
        if matches!(self.slot, Some(ActionSlot::HoldTap(_))) {
            return Some(Vec::new());
        }
        if let Some(behavior) = finder::editable_behavior(&self.draft) {
            return Some(finder::params(behavior, &self.draft.params));
        }
        self.named.as_ref().filter(|fields| self.draft.params.len() <= fields.kinds.len()).map(|fields| fields.kinds.clone())
    }

    fn set_draft(&mut self, draft: Binding, keymap: &Keymap) {
        self.named = finder::named_fields(keymap, &draft.behavior);
        self.draft = draft;
    }

    fn set_value(&mut self, index: usize, value: String) {
        if finder::editable_behavior(&self.draft).is_some() {
            finder::set_parameter(&mut self.draft, index, value);
        } else if let Some(kinds) = self.kinds() {
            self.draft.params.resize(kinds.len(), String::new());
            if let Some(parameter) = self.draft.params.get_mut(index) {
                *parameter = value;
            }
        }
    }

    fn fields(&self) -> Vec<Field> {
        let mut fields = vec![Field::Action];
        match self.kinds() {
            Some(kinds) if self.field != Field::Source => {
                let mut indices: Vec<_> = (0..kinds.len()).collect();
                // In a hold-tap the file puts Hold first, but Tap is the
                // value most people edit. Keep Tab order and row order alike.
                if self.named.as_ref().is_some_and(|fields| fields.hold_tap) {
                    indices.reverse();
                } else {
                    indices.sort_by_key(|&index| kinds[index] != ParamKind::Key);
                }
                fields.extend(indices.into_iter().map(Field::Parameter));
            }
            _ => fields.push(Field::Source),
        }
        fields.push(Field::Apply);
        fields
    }

    fn primary_field(&self) -> Field {
        match self.fields()[1] {
            Field::Apply => Field::Action,
            field => field,
        }
    }

    fn next_required_field(&self) -> Field {
        self.fields()
            .into_iter()
            .find(|field| match *field {
                Field::Parameter(index) => self.draft.params.get(index).is_none_or(String::is_empty),
                Field::Source => true,
                _ => false,
            })
            .unwrap_or(Field::Apply)
    }

    fn is_key_field(&self, field: Field) -> bool {
        let Field::Parameter(index) = field else { return false };
        self.kinds().is_some_and(|kinds| kinds.get(index) == Some(&ParamKind::Key))
    }

    fn takes_text(&self, field: Field) -> bool {
        field == Field::Source || self.is_key_field(field)
    }

    fn label(&self, field: Field) -> String {
        match field {
            Field::Action => "Change action".into(),
            Field::Parameter(index) => finder::editable_behavior(&self.draft)
                .map(|behavior| finder::field_name(behavior, &self.draft.params, index))
                .unwrap_or_else(|| {
                    if self.named.as_ref().is_some_and(|fields| fields.hold_tap) {
                        if index == 0 { "hold".into() } else { "tap".into() }
                    } else {
                        format!("argument {}", index + 1)
                    }
                }),
            Field::Source => "Binding text".into(),
            Field::Apply => if self.slot.is_some() { "Use action" } else { "Apply & next" }.into(),
        }
    }

    fn value(&self, field: Field) -> String {
        match field {
            Field::Parameter(index) => self.draft.params.get(index).cloned().unwrap_or_default(),
            Field::Source => self.draft.to_source(),
            _ => String::new(),
        }
    }

    fn input_open(&self) -> bool {
        self.takes_text(self.field) || self.picker.is_some()
    }
}

impl Studio {
    pub(super) fn key_draft_context(&self, cx: &App) -> Option<serde_json::Value> {
        use serde_json::json;
        let editor = self.editor.as_ref()?;
        let fields = editor.fields().into_iter().map(|field| json!({
            "label": editor.label(field), "value": editor.value(field), "selected": editor.field == field,
        })).collect::<Vec<_>>();
        Some(json!({
            "binding": editor.draft.to_source(), "fields": fields,
            "settings_action": editor.slot.map(ActionSlot::title),
            "search_open": editor.picker.is_some(),
            "text": self.search.read(cx).value().as_ref(),
        }))
    }

    pub(super) fn open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.line = None;
        if self.selected.is_none() && self.key_count() > 0 {
            self.select_key(0, cx);
        }
        let Some(binding) = self.current_binding().cloned() else {
            self.say("There is no binding for this key on this layer".into(), cx);
            self.focus_editor(window, cx);
            return;
        };
        self.capturing = false;
        let editor = Editor {
            slot: None,
            layer_node: self.keymap.layers()[self.layer].node_name.clone(),
            original: binding.clone(),
            named: finder::named_fields(&self.keymap, &binding.behavior),
            draft: binding,
            field: Field::Action,
            picker: None,
            error: None,
        };
        let field = editor.primary_field();
        self.editor = Some(editor);
        self.focus_editor_field(field, false, window, cx);
    }

    pub(super) fn open_action_picker(&mut self, slot: ActionSlot, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.configuration else { return };
        let binding = form.action(slot).cloned().unwrap_or(Binding {
            behavior: String::new(), params: Vec::new(), span: 0..0,
        });
        self.editor = Some(Editor {
            slot: Some(slot),
            layer_node: String::new(),
            original: binding.clone(),
            named: finder::named_fields(&self.keymap, &binding.behavior),
            draft: binding,
            field: Field::Action,
            picker: None,
            error: None,
        });
        self.focus_editor_field(Field::Action, true, window, cx);
    }

    pub(super) fn focus_key_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.as_ref().is_some_and(Editor::input_open) {
            self.search.update(cx, |input, cx| input.focus(window, cx));
        } else if let Some(form) = &self.configuration {
            form.focus(window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    fn focus_editor_field(&mut self, field: Field, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else { return };
        editor.field = field;
        editor.picker = None;
        editor.error = None;
        if editor.takes_text(field) {
            let value = editor.value(field);
            let placeholder = if field == Field::Source { "&kp ESC" } else { "Find a key" };
            self.search.update(cx, |input, cx| {
                input.set_value(value, window, cx);
                input.set_placeholder(placeholder, window, cx);
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        } else if open && field != Field::Apply {
            self.search.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.set_placeholder("Type to search", window, cx);
                input.focus(window, cx);
            });
            self.refresh_editor_picker("", cx);
        } else {
            self.focus_key_editor(window, cx);
        }
        cx.notify();
    }

    fn refresh_editor_picker(&mut self, query: &str, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let mut choices = match editor.field {
            Field::Action if editor.slot.is_some() => finder::definition_choices(
                query, &self.keymap, &self.catalog, &editor.draft,
                matches!(editor.slot, Some(ActionSlot::HoldTap(_))),
                matches!(editor.slot, Some(ActionSlot::Macro(_))),
            ),
            Field::Action => finder::action_choices(query, &self.keymap, &editor.draft),
            field if editor.is_key_field(field) => {
                if query.trim().is_empty() {
                    Vec::new()
                } else {
                    finder::key_choices(query, &self.catalog)
                }
            }
            Field::Parameter(index) => finder::editable_behavior(&editor.draft)
                .map(|spec| finder::parameter_choices(spec, &editor.draft.params, index, &self.layer_names(), query))
                .or_else(|| {
                    let kind = *editor.named.as_ref()?.kinds.get(index)?;
                    let current = editor.draft.params.get(index).map(|p| (p.as_str(), p.clone()));
                    Some(finder::choices_for_kind(kind, None, current, &self.layer_names(), query))
                })
                .unwrap_or_default(),
            _ => return,
        };
        let word = query.trim().to_ascii_lowercase();
        if matches!(editor.slot, Some(ActionSlot::Macro(_))) && matches!(editor.field, Field::Parameter(_))
            && !word.is_empty() && ("macro argument".contains(&word) || "macro_placeholder".contains(&word))
        {
            choices.insert(0, Choice {
                name: "Macro argument".into(), about: "Use the forwarded value".into(),
                pick: Pick::Value("MACRO_PLACEHOLDER".into()),
            });
        }
        let editor = self.editor.as_mut().unwrap();
        let scroll = editor.picker.take().map(|picker| picker.scroll).unwrap_or_default();
        scroll.scroll_to_item(0);
        editor.picker = Some(Picker { choices, highlighted: 0, moved: false, scroll });
        editor.error = None;
        cx.notify();
    }

    pub(super) fn editor_query_changed(&mut self, query: &str, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else { return };
        if editor.field == Field::Source {
            if editor.error.take().is_some() {
                cx.notify();
            }
        } else if editor.is_key_field(editor.field) || editor.picker.is_some() {
            self.refresh_editor_picker(query, cx);
        }
    }

    fn move_editor_highlight(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(picker) = self.editor.as_mut().and_then(|editor| editor.picker.as_mut()) else { return };
        let Some(last) = picker.choices.len().checked_sub(1) else { return };
        picker.highlighted = (picker.highlighted as isize + delta).clamp(0, last as isize) as usize;
        picker.moved = true;
        picker.scroll.scroll_to_item(picker.highlighted);
        cx.notify();
    }

    /// Keep a typed or highlighted value in the draft when leaving an input.
    fn keep_text(&mut self, cx: &App) -> Result<(), String> {
        let Some(editor) = &mut self.editor else { return Ok(()) };
        let query = self.search.read(cx).value();
        let query = query.trim();
        match editor.field {
            Field::Source if query != editor.draft.to_source() => {
                let draft = Binding::parse(query).map_err(|error| error.message)?;
                editor.set_draft(draft, &self.keymap);
            }
            Field::Parameter(index) if editor.is_key_field(editor.field) => {
                let picker = editor.picker.as_ref();
                if query == editor.value(editor.field) && !picker.is_some_and(|picker| picker.moved) {
                    return Ok(());
                }
                let choice = picker.and_then(|picker| picker.choices.get(picker.highlighted));
                match choice.map(|choice| &choice.pick) {
                    Some(Pick::Value(value)) => editor.set_value(index, value.clone()),
                    Some(Pick::Bind(binding)) => editor.set_draft(binding.clone(), &self.keymap),
                    _ if query.is_empty() => return Err(format!("Choose a {}", editor.label(editor.field))),
                    _ => return Err(format!("No key matches {query:?}")),
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn editor_error(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor {
            editor.error = Some(message);
        }
        cx.notify();
    }

    fn apply_editor(&mut self, explicit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(message) = self.keep_text(cx) {
            self.editor_error(message, cx);
            return;
        }
        self.commit_editor(explicit, window, cx);
    }

    fn commit_editor(&mut self, explicit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        if editor.slot.is_none() && (self.keymap.layers().get(self.layer).is_none_or(|layer| layer.node_name != editor.layer_node)
            || !self.current_binding().is_some_and(|binding| binding.same_value(&editor.original)))
        {
            self.editor_error("This key changed. Select it again to edit the new value.".into(), cx);
            return;
        }
        let unchanged = editor.draft.same_value(&editor.original);
        if unchanged && !explicit {
            // After advancing, a second Enter (including a held key) has
            // nothing to apply on the next key until the user edits it.
            return;
        }
        if !unchanged || editor.slot.is_some() {
            if let Some(kinds) = editor.kinds() {
                let missing = (0..kinds.len())
                    .find(|&index| editor.draft.params.get(index).is_none_or(String::is_empty));
                if let Some(index) = missing {
                    let field = Field::Parameter(index);
                    self.focus_editor_field(field, true, window, cx);
                    let label = self.editor.as_ref().unwrap().label(field);
                    self.editor_error(format!("Choose a {label}"), cx);
                    return;
                }
            }
            let parsed = if matches!(editor.slot, Some(ActionSlot::HoldTap(_))) && editor.draft.params.is_empty() {
                Ok(editor.draft.clone())
            } else {
                Binding::parse(&editor.draft.to_source())
            };
            let binding = match parsed {
                Ok(binding) => binding,
                Err(error) => {
                    self.editor_error(error.message, cx);
                    return;
                }
            };
            if !matches!(editor.slot, Some(ActionSlot::HoldTap(_))) && binding.params.is_empty()
                && self
                    .keymap
                    .local_behaviors()
                    .iter()
                    .any(|(label, count)| *count > 0 && binding.behavior.strip_prefix('&') == Some(label))
            {
                self.editor_error("Add the action's values in the binding text".into(), cx);
                return;
            }
            if let Some(slot) = editor.slot {
                self.configure_action(slot, binding, cx);
                self.editor = None;
                self.focus_editor(window, cx);
                return;
            }
            if !self.assign(&binding, cx) {
                self.editor_error(self.status.clone(), cx);
                return;
            }
        }
        let editable_keys = self.key_count().min(self.keymap.layers()[self.layer].bindings.len());
        let next = (self.selected.unwrap_or(0) + 1) % editable_keys.max(1);
        self.select_key(next, cx);
        self.open_editor(window, cx);
    }

    fn choose_editor_option(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else { return };
        match pick {
            Pick::Bind(binding) => {
                editor.set_draft(binding, &self.keymap);
                self.commit_editor(true, window, cx);
            }
            Pick::Behavior(behavior) => {
                let draft = finder::change_action(&editor.draft, behavior);
                editor.set_draft(draft, &self.keymap);
                let needed = editor.next_required_field();
                let field = if needed == Field::Apply && editor.primary_field() != Field::Action {
                    editor.primary_field()
                } else {
                    needed
                };
                self.focus_editor_field(field, needed != Field::Apply, window, cx);
            }
            Pick::Named(code) => {
                if editor.draft.behavior != code {
                    editor.set_draft(Binding { behavior: code, params: Vec::new(), span: 0..0 }, &self.keymap);
                }
                if editor.named.is_some() {
                    let field = editor.next_required_field();
                    if field == Field::Apply && editor.slot.is_some() {
                        self.commit_editor(true, window, cx);
                    } else {
                        self.focus_editor_field(field, true, window, cx);
                    }
                } else {
                    self.focus_editor_field(Field::Source, false, window, cx);
                }
            }
            Pick::Value(value) => {
                let Field::Parameter(index) = editor.field else { return };
                let is_key = editor.is_key_field(editor.field);
                editor.set_value(index, value);
                if is_key {
                    self.commit_editor(true, window, cx);
                } else {
                    let field = editor.next_required_field();
                    self.focus_editor_field(field, true, window, cx);
                }
            }
            Pick::Source => self.focus_editor_field(Field::Source, false, window, cx),
        }
    }

    fn editor_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        if editor.takes_text(editor.field) || editor.field == Field::Apply {
            let explicit = editor.slot.is_some()
                || editor.is_key_field(editor.field) && editor.picker.as_ref().is_some_and(|picker| !picker.choices.is_empty());
            self.apply_editor(explicit, window, cx);
        } else if let Some(picker) = &editor.picker {
            if !picker.moved && self.search.read(cx).value().trim().is_empty() {
                return;
            }
            match picker.choices.get(picker.highlighted).map(|choice| choice.pick.clone()) {
                Some(pick) => self.choose_editor_option(pick, window, cx),
                None => self.editor_error("No matches".into(), cx),
            }
        } else {
            self.focus_editor_field(editor.field, true, window, cx);
        }
    }

    fn move_editor_field(&mut self, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(message) = self.keep_text(cx) {
            self.editor_error(message, cx);
            return;
        }
        let Some(editor) = &self.editor else { return };
        let fields = editor.fields();
        let current = fields.iter().position(|field| *field == editor.field).unwrap_or(0);
        let next = if backwards { fields.len() - 1 } else { 1 };
        self.focus_editor_field(fields[(current + next) % fields.len()], false, window, cx);
    }

    fn click_editor_field(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        // A click can leave an invalid query. Keep the last valid value so a
        // typo does not trap the user in the search.
        let _ = self.keep_text(cx);
        let Some(editor) = &self.editor else { return };
        if editor.fields().contains(&field) {
            self.focus_editor_field(field, true, window, cx);
        } else {
            self.focus_editor_field(editor.primary_field(), false, window, cx);
        }
    }

    pub(super) fn editor_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = &self.editor else { return false };
        let m = keystroke.modifiers;
        let key = keystroke.key.as_str();
        let in_search = self.search.read(cx).focus_handle(cx).contains_focused(window, cx);
        if !in_search && !self.focus.is_focused(window) && !self.configuration.as_ref().is_some_and(|form| form.is_focused(window)) {
            return false;
        }
        if m.alt && !m.control && !m.shift && !m.platform && !m.function && key == "a" {
            self.click_editor_field(Field::Action, window, cx);
            return true;
        }
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        match key {
            "escape" if editor.picker.is_some() => self.focus_editor_field(editor.field, false, window, cx),
            "escape" => {
                self.editor = None;
                self.focus_editor(window, cx);
                cx.notify();
            }
            "tab" => self.move_editor_field(m.shift, window, cx),
            "up" | "down" if editor.picker.is_some() || editor.is_key_field(editor.field) => {
                if editor.picker.is_none() {
                    let query = self.search.read(cx).value().to_string();
                    self.refresh_editor_picker(&query, cx);
                } else {
                    self.move_editor_highlight(if key == "down" { 1 } else { -1 }, cx);
                }
            }
            "enter" => self.editor_enter(window, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn key_editor_search_state(&self, cx: &App) -> Option<(String, Vec<String>, usize)> {
        let editor = self.editor.as_ref()?;
        let query = if editor.input_open() { self.search.read(cx).value().to_string() } else { String::new() };
        let (choices, highlighted) = editor.picker.as_ref().map_or_else(
            || (Vec::new(), 0),
            |picker| (picker.choices.iter().take(10).map(|choice| choice.name.clone()).collect(), picker.highlighted),
        );
        Some((query, choices, highlighted))
    }

    pub(super) fn action_editor_title(&self) -> Option<&'static str> {
        self.editor.as_ref()?.slot.map(ActionSlot::title)
    }

    pub(super) fn render_key_editor_hints(&self, bar: Div) -> AnyElement {
        let editor = self.editor.as_ref().unwrap();
        let picking = editor.picker.is_some() && !editor.takes_text(editor.field);
        let enter = if picking || !editor.takes_text(editor.field) && editor.field != Field::Apply {
            "choose"
        } else {
            if editor.slot.is_some() { "use action" } else { "apply & next" }
        };
        bar.child(tui::hint("alt+a", "action"))
            .child(tui::hint("tab", "fields"))
            .when(editor.picker.is_some(), |bar| bar.child(tui::hint("↑ ↓", "choose")))
            .child(tui::hint("enter", enter))
            .child(tui::hint("esc", if editor.picker.is_some() { "back" } else { "cancel" }))
            .into_any_element()
    }

    pub(super) fn render_key_editor(&self, text: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.editor.as_ref()?;
        let text = text.min(px(17.));
        let control_height = text * 1.85;
        let layers = self.layer_names();
        let row = h_flex().flex_wrap().gap(text * 0.62).px(text * 0.68).py(text * 0.48).children(
            editor.fields().into_iter().map(|field| {
                let focused = editor.field == field;
                let label = editor.label(field);
                let takes_text = editor.takes_text(field);
                let show_label = matches!(field, Field::Parameter(_) | Field::Source)
                    && !(editor.draft.behavior == "&kp" && takes_text);
                if takes_text && focused {
                    let input = tui::input(&self.search).aria_label(label.clone()).small().text_size(text * 0.9);
                    return h_flex()
                        .gap_2()
                        .min_w_0()
                        .when(field == Field::Source, |row| row.flex_1().min_w(px(170.)))
                        .when(show_label, |row| row.child(div().text_color(color(theme::TEXT_SOFT)).child(label)))
                        .child(
                            div()
                                .min_w_0()
                                .when(field == Field::Source, |d| d.flex_1())
                                .when(field != Field::Source, |d| d.w(text * 9.5))
                                .child(input),
                        )
                        .into_any_element();
                }

                if field == Field::Apply {
                    return h_flex()
                        .flex_1()
                        .justify_end()
                        .child(
                            tui::button("apply-key")
                                .text()
                                .compact()
                                .h(control_height)
                                .tab_stop(false)
                                .accessibility_label(if editor.slot.is_some() { "Use action" } else { "Apply and move to the next key" })
                                .child(
                                    div()
                                        .text_size(text * 0.9)
                                        .text_color(color(theme::GREEN))
                                        .when(focused, |d| d.underline())
                                        .child(if editor.slot.is_some() { "Use action ↵" } else { "Apply & next ↵" }),
                                )
                                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                    if event.click_count() == 1 {
                                        this.apply_editor(true, window, cx);
                                    }
                                })),
                        )
                        .into_any_element();
                }
                let value = match field {
                    Field::Action => behaviors::behavior(&editor.draft.behavior)
                        .map_or_else(|| editor.draft.behavior.clone(), |spec| finder::action_name(spec).into()),
                    Field::Parameter(index) => finder::editable_behavior(&editor.draft)
                        .map(|spec| finder::display_value(spec, &editor.draft.params, index, &layers))
                        .unwrap_or_else(|| editor.value(field)),
                    _ => editor.value(field),
                };
                let id = match field {
                    Field::Action => 0,
                    Field::Source => 1,
                    Field::Parameter(index) => index + 2,
                    Field::Apply => unreachable!(),
                };
                let value = if value.is_empty() { "Choose…".into() } else { value };
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .when(show_label, |row| row.child(div().text_color(color(theme::TEXT_SOFT)).child(label.clone())))
                    .child(
                        tui::button(("key-field", id))
                            .text()
                            .compact()
                            .h(control_height)
                            .tab_stop(false)
                            .max_w(text * 14.)
                            .accessibility_label(format!("{label}: {value}"))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(text * 0.9)
                                    .when(field == Field::Action, |d| d.text_color(color(theme::AMBER)))
                                    .when(focused, |d| d.underline())
                                    .child(format!("[{value}]")),
                            )
                            .on_click(
                                cx.listener(move |this, _, window, cx| this.click_editor_field(field, window, cx)),
                            ),
                    )
                    .into_any_element()
            }),
        );

        Some(
            v_flex()
                .flex_none()
                .w_full()
                .text_size(text)
                .border_t_1()
                .border_color(color(theme::BORDER))
                .child(row)
                .children(
                    editor
                        .error
                        .clone()
                        .map(|message| div().px_3().pb_2().text_sm().text_color(color(theme::RED)).child(message)),
                )
                .children(editor.picker.as_ref().map(|picker| self.render_editor_picker(editor, picker, text, cx)))
                .into_any_element(),
        )
    }

    fn render_editor_picker(&self, editor: &Editor, picker: &Picker, text: Pixels, cx: &mut Context<Self>) -> Div {
        let labels_in_row = editor.is_key_field(editor.field);
        let row_height = text * 1.52;
        let rows = picker.choices.iter().enumerate().map(|(index, choice)| {
            let selected = picker.highlighted == index;
            let pick = choice.pick.clone();
            tui::button(SharedString::from(format!("editor-choice-{}-{}", choice.name, choice.about)))
                .ghost()
                .compact()
                .tab_stop(false)
                .selected(selected)
                .w_full()
                .h(row_height)
                .accessibility_label(format!("{} {}", choice.name, choice.about).trim_end().to_string())
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .text_size(text * 0.9)
                        .child(div().w_3().flex_none().child(if selected { "▸" } else { "" }))
                        .child(
                            div()
                                .max_w(relative(0.65))
                                .truncate()
                                .when(selected, |d| d.text_color(color(theme::AMBER)))
                                .child(choice.name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_color(color(theme::TEXT_DIM))
                                .child(choice.about.clone()),
                        ),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    // The row may point to another key after the first click.
                    if event.click_count() == 1 {
                        this.choose_editor_option(pick.clone(), window, cx);
                    }
                }))
        });
        v_flex()
            .bg(color(theme::BG_DARK))
            .border_t_1()
            .border_color(color(theme::BORDER))
            .when(!labels_in_row, |panel| {
                panel.child(
                    h_flex()
                        .gap_2()
                        .px_3()
                        .child(div().text_color(color(theme::AMBER)).child(editor.label(editor.field)))
                        .child(
                            div().flex_1().min_w_0().child(
                                tui::input(&self.search)
                                    .aria_label(editor.label(editor.field))
                                    .small()
                                    .text_size(text * 0.9),
                            ),
                        ),
                )
            })
            .child(
                div()
                    .id("edit-choices")
                    .h(row_height * 5.)
                    .overflow_y_scroll()
                    .track_scroll(&picker.scroll)
                    .when(picker.choices.is_empty(), |d| {
                        let message = if labels_in_row && self.search.read(cx).value().trim().is_empty() {
                            "Type a key name or symbol"
                        } else {
                            "No matches"
                        };
                        d.child(div().px_3().py_1().text_color(color(theme::TEXT_SOFT)).child(message))
                    })
                    .children(rows),
            )
    }
}
