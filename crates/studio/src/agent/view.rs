//! The pane: the chooser, the terminal painted cell by cell, and its input.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{TermMode, point_to_viewport, viewport_to_point};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use futures::StreamExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use super::term::{GridSize, Session, encode};
use super::{Agent, Job, SHORTCUT, app_context, app_source, is_shortcut, keymap_context, keymap_folder};
use crate::theme;

const BACKGROUND: u32 = theme::BG_DARK;
const FOREGROUND: u32 = theme::TEXT;
const SELECTION: u32 = 0x33467c;
/// The 16 named colours: normal, then bright. The app's Tokyo Night colours.
const PALETTE: [u32; 16] = [
    0x15161e, theme::RED, theme::GREEN, theme::AMBER, theme::BLUE, theme::PURPLE, theme::CYAN, 0xa9b1d6,
    0x565f89, theme::RED, theme::GREEN, theme::AMBER, theme::BLUE, theme::PURPLE, theme::CYAN, theme::TEXT,
];

fn palette(index: usize) -> u32 {
    match index {
        0..=15 => PALETTE[index],
        // xterm's 6x6x6 colour cube, then its grey ramp.
        16..=231 => {
            let n = index - 16;
            let level = |v: usize| if v == 0 { 0 } else { 55 + 40 * v as u32 };
            level(n / 36) << 16 | level(n / 6 % 6) << 8 | level(n % 6)
        }
        232..=255 => {
            let v = 8 + 10 * (index as u32 - 232);
            v << 16 | v << 8 | v
        }
        257 => BACKGROUND,
        _ => FOREGROUND,
    }
}

fn color(color: Color) -> u32 {
    match color {
        Color::Spec(Rgb { r, g, b }) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
        Color::Indexed(i) => palette(i as usize),
        Color::Named(NamedColor::Background) => BACKGROUND,
        Color::Named(named) => palette(named as usize),
    }
}

/// What the rest of the window needs to know about the pane.
#[derive(Default)]
struct Status {
    focus: Option<FocusHandle>,
    snapshot: Value,
}

impl Global for Status {}

/// Whether keys are going to the assistant, so the editor must leave them.
pub fn has_focus(window: &Window, cx: &App) -> bool {
    cx.try_global::<Status>().and_then(|s| s.focus.as_ref()).is_some_and(|f| f.is_focused(window))
}

/// For `--debug-state`.
pub fn snapshot(cx: &App) -> Value {
    cx.try_global::<Status>().map(|s| s.snapshot.clone()).unwrap_or(Value::Null)
}

pub enum AgentEvent {
    /// "Restart app", after it was rebuilt.
    Restart,
    /// The pane was closed: focus goes back to the editor.
    Closed,
}

struct Running {
    agent: Agent,
    job: Job,
    folder: PathBuf,
    session: Session,
    exited: bool,
    _events: Task<()>,
}

pub struct AgentPane {
    open: bool,
    tall: bool,
    /// The keymap in the editor.
    keymap: Option<PathBuf>,
    running: Option<Running>,
    error: Option<String>,
    focus: FocusHandle,
    /// Where the terminal's cells were painted, and the size of one.
    grid: Rc<Cell<Option<(Bounds<Pixels>, Size<Pixels>)>>>,
    /// Scroll distance not yet worth a whole line.
    scroll: f32,
    selecting: bool,
    _subscription: Subscription,
}

impl EventEmitter<AgentEvent> for AgentPane {}

impl AgentPane {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        cx.set_global(Status { focus: Some(focus.clone()), snapshot: Value::Null });
        let weak = cx.entity().downgrade();
        // Before key bindings, so Tab, Esc and Ctrl+letters reach the program.
        let subscription = cx.intercept_keystrokes(move |event, window, cx| {
            let Some(view) = weak.upgrade() else { return };
            if view.update(cx, |this, cx| this.keystroke(&event.keystroke, window, cx)) {
                cx.stop_propagation();
            }
        });
        AgentPane {
            open: false,
            tall: false,
            keymap: None,
            running: None,
            error: None,
            focus,
            grid: Rc::new(Cell::new(None)),
            scroll: 0.0,
            selecting: false,
            _subscription: subscription,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The share of the window the open pane takes.
    pub fn height(&self) -> f32 {
        if self.tall { 0.75 } else { 0.44 }
    }

    pub fn set_keymap(&mut self, keymap: Option<PathBuf>, cx: &mut Context<Self>) {
        self.keymap = keymap.map(|k| std::fs::canonicalize(&k).unwrap_or(k));
        cx.notify();
    }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = !self.open;
        if self.open {
            window.focus(&self.focus, cx);
        } else {
            cx.emit(AgentEvent::Closed);
        }
        // A hidden pane does not render, so say so here.
        if !self.open {
            cx.update_global::<Status, _>(|status, _| status.snapshot = json!({ "open": false }));
        }
        cx.notify();
    }

    fn start(&mut self, agent: Agent, job: Job, resume: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let started = (|| {
            let program = agent.find().ok_or_else(|| format!("{} is not installed.", agent.name()))?;
            let (folder, context) = match job {
                Job::Keymap => {
                    let keymap = self.keymap.as_ref().ok_or("Open a keyboard first.")?;
                    (keymap_folder(keymap), keymap_context(keymap))
                }
                Job::App => {
                    let source = app_source().ok_or("The app's source code is not on this computer.")?;
                    let context = app_context(&source);
                    (source, context)
                }
            };
            Session::spawn(&program, agent.args(&context, resume), &folder)
                .map(|(session, events)| (session, events, folder))
                .map_err(|e| format!("Could not start {}: {e}", agent.name()))
        })();
        match started {
            Ok((session, mut events, folder)) => {
                let task = cx.spawn(async move |this, cx| {
                    while let Some(event) = events.next().await {
                        if this.update(cx, |this, cx| this.event(event, cx)).is_err() {
                            break;
                        }
                    }
                });
                self.running = Some(Running { agent, job, folder, session, exited: false, _events: task });
                window.focus(&self.focus, cx);
            }
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }

    fn event(&mut self, event: Event, cx: &mut Context<Self>) {
        let cell = self.grid.get().map(|(_, c)| (c.width.as_f32() as u16, c.height.as_f32() as u16));
        let Some(running) = &mut self.running else { return };
        let session = &running.session;
        match event {
            Event::PtyWrite(text) => session.write(text.into_bytes()),
            Event::ColorRequest(index, format) => {
                let c = palette(index);
                let rgb = Rgb { r: (c >> 16) as u8, g: (c >> 8) as u8, b: c as u8 };
                session.write(format(rgb).into_bytes());
            }
            Event::TextAreaSizeRequest(format) => {
                let (cell_width, cell_height) = cell.unwrap_or((8, 17));
                let size = session.size;
                let window = WindowSize {
                    num_lines: size.lines as u16,
                    num_cols: size.columns as u16,
                    cell_width,
                    cell_height,
                };
                session.write(format(window).into_bytes());
            }
            Event::ClipboardStore(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Event::ChildExit(_) | Event::Exit => running.exited = true,
            _ => {}
        }
        cx.notify();
    }

    /// Returns whether the keystroke was taken.
    fn keystroke(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open || !self.focus.is_focused(window) || window.has_active_dialog(cx) || is_shortcut(keystroke) {
            return false;
        }
        let Some(running) = self.running.as_ref().filter(|r| !r.exited) else { return false };
        let session = &running.session;
        let m = keystroke.modifiers;
        let key = keystroke.key.to_ascii_lowercase();
        if m.control && m.shift && key == "c" {
            if let Some(text) = session.term.lock().selection_to_string() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        } else if (m.control && m.shift && key == "v") || (m.shift && key == "insert") {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                session.paste(&text);
            }
        } else {
            let Some(bytes) = encode(keystroke, session.mode()) else { return false };
            {
                let mut term = session.term.lock();
                term.selection = None;
                term.scroll_display(Scroll::Bottom);
            }
            session.write(bytes);
        }
        cx.notify();
        true
    }

    /// The painted area changed: tell the program its new size.
    fn fit(&mut self, bounds: Bounds<Pixels>, cell: Size<Pixels>) {
        self.grid.set(Some((bounds, cell)));
        if let Some(running) = &mut self.running {
            let size = GridSize {
                columns: (bounds.size.width / cell.width).floor() as usize,
                lines: (bounds.size.height / cell.height).floor() as usize,
            };
            running.session.resize(size, (cell.width.as_f32() as u16, cell.height.as_f32() as u16));
        }
    }

    /// The cell under `position`, in viewport coordinates, and which half of it.
    fn cell_at(&self, position: Point<Pixels>) -> Option<(usize, usize, Side)> {
        let (bounds, cell) = self.grid.get()?;
        let size = self.running.as_ref()?.session.size;
        let x = ((position.x - bounds.origin.x) / cell.width).max(0.0);
        let y = ((position.y - bounds.origin.y) / cell.height).max(0.0);
        let column = (x as usize).min(size.columns - 1);
        let line = (y as usize).min(size.lines - 1);
        Some((column, line, if x.fract() < 0.5 { Side::Left } else { Side::Right }))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some((column, line, side)) = self.cell_at(event.position) else { return };
        let Some(running) = &self.running else { return };
        let mut term = running.session.term.lock();
        let point = viewport_to_point(term.grid().display_offset(), GridPoint::new(line, Column(column)));
        let kind = match event.click_count {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        term.selection = Some(Selection::new(kind, point, side));
        drop(term);
        self.selecting = true;
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
            return;
        }
        let Some((column, line, side)) = self.cell_at(event.position) else { return };
        let Some(running) = &self.running else { return };
        let mut term = running.session.term.lock();
        let point = viewport_to_point(term.grid().display_offset(), GridPoint::new(line, Column(column)));
        if let Some(selection) = &mut term.selection {
            selection.update(point, side);
        }
        drop(term);
        cx.notify();
    }

    fn wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some((_, cell)) = self.grid.get() else { return };
        let Some((column, line, _)) = self.cell_at(event.position) else { return };
        self.scroll += match event.delta {
            ScrollDelta::Lines(delta) => delta.y,
            ScrollDelta::Pixels(delta) => delta.y / cell.height,
        };
        let lines = self.scroll.trunc() as i32;
        self.scroll -= lines as f32;
        let Some(running) = &self.running else { return };
        if lines == 0 {
            return;
        }
        let session = &running.session;
        let mode = session.mode();
        let up = lines > 0;
        let times = lines.unsigned_abs() as usize;
        if mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE) {
            let button = if up { 64 } else { 65 };
            session.write(format!("\x1b[<{button};{};{}M", column + 1, line + 1).repeat(times).into_bytes());
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let arrow = if up { "\x1bOA" } else { "\x1bOB" };
            session.write(arrow.repeat(times).into_bytes());
        } else {
            session.term.lock().scroll_display(Scroll::Delta(lines));
        }
        cx.notify();
    }

    /// The screen's text, for `--debug-state`.
    fn text(&self) -> Vec<String> {
        let Some(running) = &self.running else { return Vec::new() };
        let term = running.session.term.lock();
        let content = term.renderable_content();
        let mut lines = vec![String::new(); running.session.size.lines];
        for cell in content.display_iter {
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            if let Some(point) = point_to_viewport(content.display_offset, cell.point) {
                if let Some(line) = lines.get_mut(point.line) {
                    line.push(cell.c);
                }
            }
        }
        lines.iter().map(|l| l.trim_end().to_string()).collect()
    }

    fn render_chooser(&self, cx: &mut Context<Self>) -> AnyElement {
        let installed: Vec<Agent> = Agent::ALL.into_iter().filter(|a| a.find().is_some()).collect();
        let muted = cx.theme().muted_foreground;
        let mut column = v_flex().size_full().items_center().justify_center().gap_4();
        if installed.is_empty() {
            return column
                .child("Neither Claude Code nor Codex is installed on this computer.")
                .child(div().text_color(muted).child("Install one of them, sign in, then open this pane again."))
                .into_any_element();
        }
        let jobs = [
            (Job::Keymap, "Change my keyboard", "Ask for changes in your own words.", self.keymap.is_some()),
            (Job::App, "Fix or improve this app", "Work on the app's code and send the fix back.", app_source().is_some()),
        ];
        for (job_index, (job, title, hint, available)) in jobs.into_iter().enumerate() {
            if !available {
                continue;
            }
            let mut buttons = h_flex().gap_2();
            for (agent_index, &agent) in installed.iter().enumerate() {
                let id = job_index * 4 + agent_index * 2;
                buttons = buttons
                    .child(
                        Button::new(("agent-start", id))
                            .primary()
                            .small()
                            .label(agent.name())
                            .on_click(cx.listener(move |this, _, window, cx| this.start(agent, job, false, window, cx))),
                    )
                    .child(
                        Button::new(("agent-resume", id + 1))
                            .ghost()
                            .small()
                            .label(format!("Continue last {} chat", agent.name()))
                            .on_click(cx.listener(move |this, _, window, cx| this.start(agent, job, true, window, cx))),
                    );
            }
            column = column.child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_sm().text_color(muted).child(hint))
                    .child(buttons),
            );
        }
        column
            .children(self.error.clone().map(|e| div().text_color(cx.theme().danger).child(e)))
            .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let title = match &self.running {
            Some(r) => {
                let job = match r.job {
                    Job::Keymap => "your keyboard",
                    Job::App => "the app",
                };
                let ended = if r.exited { " · ended" } else { "" };
                format!("{} · {job} · {}{ended}", r.agent.name(), r.folder.display())
            }
            None => "Assistant".to_string(),
        };
        h_flex()
            .flex_none()
            .h(px(32.))
            .px_3()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_sm()
            .child(div().flex_1().min_w_0().truncate().child(title))
            .when(self.running.as_ref().is_some_and(|r| r.job == Job::App), |row| {
                row.child(
                    Button::new("agent-restart")
                        .small()
                        .label("Restart app")
                        .tooltip("Close and open the app again, with the changes built")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(AgentEvent::Restart))),
                )
            })
            .when_some(self.running.as_ref().map(|r| r.exited), |row, exited| {
                row.child(
                    Button::new("agent-end")
                        .ghost()
                        .small()
                        .label(if exited { "Start another" } else { "End session" })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.running = None;
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("agent-tall")
                    .ghost()
                    .small()
                    .label(if self.tall { "Shorter" } else { "Taller" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tall = !this.tall;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("agent-close")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .tooltip(format!("Hide ({SHORTCUT}); the session keeps running"))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx))),
            )
            .into_any_element()
    }

    fn render_terminal(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let focus = self.focus.clone();
        div()
            .size_full()
            .px_2()
            .py_1()
            .bg(rgb(BACKGROUND))
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, cx| this.mouse_down(e, window, cx)))
            .on_mouse_move(cx.listener(|this, e, _, cx| this.mouse_move(e, cx)))
            .on_scroll(cx.listener(|this, e, _, cx| this.wheel(e, cx)))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| paint(&view, &focus, bounds, window, cx),
                )
                .size_full(),
            )
            .into_any_element()
    }
}

/// One stretch of same-looking cells, painted as one line of text.
struct Span {
    line: usize,
    column: usize,
    /// The next column this span can grow into.
    end: usize,
    text: String,
    color: u32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
}

fn paint(view: &Entity<AgentPane>, focus: &FocusHandle, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let family = cx.theme().mono_font_family.clone();
    let font_size = cx.theme().mono_font_size;
    let mono = font(family);
    let run = |len: usize, font: Font, color: u32, underline: bool, strike: bool| TextRun {
        len,
        font,
        color: rgb(color).into(),
        background_color: None,
        underline: underline.then(|| UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
        strikethrough: strike.then(|| StrikethroughStyle { thickness: px(1.), color: None }),
    };
    let probe = window.text_system().shape_line(
        "MMMMMMMMMM".into(),
        font_size,
        &[run(10, mono.clone(), FOREGROUND, false, false)],
        None,
    );
    let cell = size(probe.width / 10.0, (font_size * 1.35).round());
    view.update(cx, |this, _| this.fit(bounds, cell));

    let mut backgrounds: Vec<(usize, usize, usize, u32)> = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut cursor = None;
    if let Some(running) = &view.read(cx).running {
        let term = running.session.term.lock();
        let content = term.renderable_content();
        let selection = content.selection;
        let offset = content.display_offset;
        if content.cursor.shape != CursorShape::Hidden {
            cursor = point_to_viewport(offset, content.cursor.point);
        }
        for indexed in content.display_iter {
            let flags = indexed.flags;
            let Some(at) = point_to_viewport(offset, indexed.point) else { continue };
            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let width = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            let (line, column) = (at.line, at.column.0);
            let mut fg = color(indexed.fg);
            let mut bg = color(indexed.bg);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(Flags::DIM) {
                fg = (fg >> 1) & 0x7f7f7f;
                fg += (bg >> 2) & 0x3f3f3f;
            }
            if selection.is_some_and(|s| s.contains(indexed.point)) {
                bg = SELECTION;
            }
            if bg != BACKGROUND {
                match backgrounds.last_mut() {
                    Some((l, start, len, c)) if *l == line && *start + *len == column && *c == bg => *len += width,
                    _ => backgrounds.push((line, column, width, bg)),
                }
            }
            let underline = flags.intersects(Flags::ALL_UNDERLINES);
            let strike = flags.contains(Flags::STRIKEOUT);
            if (indexed.c == ' ' && !underline && !strike) || flags.contains(Flags::HIDDEN) {
                continue;
            }
            let bold = flags.contains(Flags::BOLD);
            let italic = flags.contains(Flags::ITALIC);
            // Only plain ASCII is certain to be one cell wide in the font, so
            // everything else is placed on its own.
            let alone = !indexed.c.is_ascii() || indexed.zerowidth().is_some();
            let mut text = indexed.c.to_string();
            text.extend(indexed.zerowidth().into_iter().flatten());
            match spans.last_mut() {
                Some(s)
                    if !alone
                        && s.text.is_ascii()
                        && s.line == line
                        && s.end == column
                        && (s.color, s.bold, s.italic, s.underline, s.strike)
                            == (fg, bold, italic, underline, strike) =>
                {
                    s.text.push_str(&text);
                    s.end += width;
                }
                _ => spans.push(Span {
                    line,
                    column,
                    end: column + width,
                    text,
                    color: fg,
                    bold,
                    italic,
                    underline,
                    strike,
                }),
            }
        }
    }

    let origin = |line: usize, column: usize| {
        point(bounds.origin.x + cell.width * column as f32, bounds.origin.y + cell.height * line as f32)
    };
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for (line, column, len, bg) in backgrounds {
            let area = Bounds::new(origin(line, column), size(cell.width * len as f32, cell.height));
            window.paint_quad(fill(area, rgb(bg)));
        }
        if let Some(at) = cursor {
            let mut area = Bounds::new(origin(at.line, at.column.0), cell);
            if !focus.is_focused(window) {
                area.size.width = px(1.);
            }
            window.paint_quad(fill(area, rgba(0x8ab4f8a0)));
        }
        for span in spans {
            let mut face = mono.clone();
            if span.bold {
                face.weight = FontWeight::BOLD;
            }
            if span.italic {
                face.style = FontStyle::Italic;
            }
            let runs = [run(span.text.len(), face, span.color, span.underline, span.strike)];
            let at = origin(span.line, span.column);
            let shaped = window.text_system().shape_line(span.text.into(), font_size, &runs, None);
            let _ = shaped.paint(at, cell.height, TextAlign::Left, None, window, cx);
        }
    });
}

impl Render for AgentPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = json!({
            "open": self.open,
            "running": self.running.as_ref().filter(|r| !r.exited).map(|r| r.agent.name()),
            "text": self.text(),
        });
        cx.update_global::<Status, _>(|status, _| status.snapshot = snapshot);
        let header = self.render_header(cx);
        let body = if self.running.is_some() { self.render_terminal(cx) } else { self.render_chooser(cx) };
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(header)
            .child(div().flex_1().min_h_0().w_full().child(body))
    }
}
