//! The keyboard canvas: one transform from key units to window pixels, key
//! labels, and painting of rotated key caps with upright labels.
//!
//! The same [`KeyboardTransform`] is used to paint, to map mouse positions back
//! into key units for `hit_test`, and to report key positions in the debug
//! state, so all three always agree.

use gpui_kit::*;
use zmk_core::keycodes::KeycodeCatalog;
use zmk_core::keymap::Binding;
use zmk_core::layout::{EncoderGeometry, KeyGeometry, PhysicalLayout};

use crate::theme::{self, color};

/// Maximum space kept free around the keyboard inside the canvas, in logical px.
const CANVAS_PADDING: f32 = 28.0;
/// Gap between neighbouring keys, per side, in key units.
pub(crate) const KEY_GAP: f32 = 0.05;
/// Corner radius of a key, in key units.
const KEY_RADIUS: f32 = 0.12;
/// Segments used to approximate each rounded corner.
const CORNER_SEGMENTS: usize = 5;

/// Maps key units to window-relative logical pixels: scaled to fit the canvas
/// (keeping the aspect ratio) and centred in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyboardTransform {
    origin: (f32, f32),
    scale: f32,
    min: (f32, f32),
}

impl KeyboardTransform {
    /// Fit a layout with `layout_bounds` (min_x, min_y, max_x, max_y) into `canvas`.
    pub fn fit(canvas: Bounds<Pixels>, layout_bounds: (f32, f32, f32, f32)) -> Self {
        let short_side = canvas.size.width.min(canvas.size.height).as_f32();
        let padding = (short_side * 0.1).min(CANVAS_PADDING);
        Self::fit_padded(canvas, layout_bounds, padding)
    }

    /// `fit`, keeping `padding` px free on every side.
    pub fn fit_padded(canvas: Bounds<Pixels>, layout_bounds: (f32, f32, f32, f32), padding: f32) -> Self {
        let (min_x, min_y, max_x, max_y) = layout_bounds;
        let layout_w = (max_x - min_x).max(1e-3);
        let layout_h = (max_y - min_y).max(1e-3);
        let (cx, cy) = (canvas.origin.x.as_f32(), canvas.origin.y.as_f32());
        let (cw, ch) = (canvas.size.width.as_f32(), canvas.size.height.as_f32());
        let avail_w = (cw - 2.0 * padding).max(1.0);
        let avail_h = (ch - 2.0 * padding).max(1.0);
        let scale = (avail_w / layout_w).min(avail_h / layout_h);
        let origin = (cx + (cw - layout_w * scale) / 2.0, cy + (ch - layout_h * scale) / 2.0);
        KeyboardTransform { origin, scale, min: (min_x, min_y) }
    }

    /// Pixels per key unit.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Key units to window pixels.
    pub fn to_px(&self, p: (f32, f32)) -> (f32, f32) {
        (
            self.origin.0 + (p.0 - self.min.0) * self.scale,
            self.origin.1 + (p.1 - self.min.1) * self.scale,
        )
    }

    /// Window pixels to key units.
    pub fn to_units(&self, p: (f32, f32)) -> (f32, f32) {
        (
            (p.0 - self.origin.0) / self.scale + self.min.0,
            (p.1 - self.origin.1) / self.scale + self.min.1,
        )
    }
}

/// What kind of thing a key does, for its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    /// Types a key.
    Plain,
    /// A modifier when held, or for the next key.
    Hold,
    /// Changes layer.
    Layer,
    /// Everything else (Bluetooth, lights, …).
    Other,
}

/// What a key shows: an optional small behavior hint above the main label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyLabel {
    pub hint: Option<String>,
    pub main: String,
    /// Greyed out (`&trans`).
    pub muted: bool,
    pub kind: KeyKind,
}

impl KeyLabel {
    pub fn for_binding(binding: Option<&Binding>, catalog: &KeycodeCatalog) -> KeyLabel {
        let mut label = Self::for_binding_raw(binding, catalog);
        label.main = single_line(&label.main);
        label.hint = label.hint.map(|h| single_line(&h));
        label
    }

    fn for_binding_raw(binding: Option<&Binding>, catalog: &KeycodeCatalog) -> KeyLabel {
        let label = |hint: Option<&str>, main: String, kind| KeyLabel {
            hint: hint.map(str::to_string),
            main,
            muted: false,
            kind,
        };
        let muted = |main: &str| KeyLabel { hint: None, main: main.into(), muted: true, kind: KeyKind::Plain };
        let Some(binding) = binding else {
            return muted("");
        };
        let name = binding.behavior.trim_start_matches('&');
        let key = |param: &str| {
            let params = [param.to_string()];
            keypad_label(&params, catalog).unwrap_or_else(|| kp_label(&params, catalog))
        };
        match (binding.behavior.as_str(), binding.params.as_slice()) {
            ("&trans", _) => muted("▽"),
            ("&none", _) => muted(""),
            ("&kp", params) => match keypad_label(params, catalog) {
                Some(main) => label(Some("KP"), main, KeyKind::Plain),
                None => label(None, kp_label(params, catalog), KeyKind::Plain),
            },
            // Hold-taps show what is tapped, with what holding does above it:
            // `SFT` over `F`, `L1` over `SPACE`.
            ("&lt", [layer, tap]) => label(Some(&format!("L{layer}")), key(tap), KeyKind::Layer),
            // `&mt`, and home-row mods the keymap defines itself.
            (_, [hold, tap]) if short_mod(hold).is_some() => label(short_mod(hold), key(tap), KeyKind::Hold),
            ("&sk", [param]) => {
                label(Some("sk"), short_mod(param).map_or_else(|| key(param), str::to_string), KeyKind::Hold)
            }
            ("&mo" | "&tog" | "&to" | "&sl", params) => label(Some(name), params.join(" "), KeyKind::Layer),
            (_, []) => label(None, name.to_string(), KeyKind::Other),
            (_, params) => label(Some(name), params.join(" "), KeyKind::Other),
        }
    }

    /// The whole label as one string: "mo 1", "TAB", "▽", "".
    pub fn text(&self) -> String {
        match &self.hint {
            Some(hint) if self.main.is_empty() => hint.clone(),
            Some(hint) => format!("{hint} {}", self.main),
            None => self.main.clone(),
        }
    }
}

/// "SFT" for a shift key's name, and so on; None for anything else.
fn short_mod(param: &str) -> Option<&'static str> {
    match param {
        "LSHFT" | "RSHFT" | "LSHIFT" | "RSHIFT" | "LEFT_SHIFT" | "RIGHT_SHIFT" => Some("SFT"),
        "LCTRL" | "RCTRL" | "LEFT_CONTROL" | "RIGHT_CONTROL" => Some("CTL"),
        "LALT" | "RALT" | "LEFT_ALT" | "RIGHT_ALT" => Some("ALT"),
        "LGUI" | "RGUI" | "LEFT_GUI" | "RIGHT_GUI" | "LCMD" | "RCMD" | "LWIN" | "RWIN" | "LMETA" | "RMETA" => {
            Some("GUI")
        }
        _ => None,
    }
}

/// Parameters are verbatim source text and may span lines (`LC(\n N7)`).
/// GPUI shapes a label as one line and panics on a newline, so collapse every
/// whitespace run to a single space.
fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `&kp` shows its parameter, or the keycode's symbol when that is a single
/// printable ASCII character (`;` for SEMI). Other symbols (⮐, ⏵, ⌘) are not
/// used: they are missing from many fonts.
fn kp_label(params: &[String], catalog: &KeycodeCatalog) -> String {
    let text = params.join(" ");
    if let [param] = params {
        if let Some(symbol) = catalog.find(param).and_then(|i| catalog.get(i).symbol.as_deref()) {
            let mut chars = symbol.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                if c.is_ascii_graphic() && !c.is_ascii_alphanumeric() {
                    return symbol.to_string();
                }
            }
        }
    }
    text
}

/// Keypad keycodes have long names (`KP_MULTIPLY`) that would shrink to an
/// unreadable size: show them as a `KP` hint over their symbol (`*`, `1`),
/// taken from the description ("* [Multiply]"), or the rest of the name
/// (`ENTER`).
fn keypad_label(params: &[String], catalog: &KeycodeCatalog) -> Option<String> {
    let [param] = params else { return None };
    let rest = param.strip_prefix("KP_")?;
    let keycode = catalog.get(catalog.find(param)?);
    let first = keycode.description.split(' ').next().unwrap_or("");
    let mut chars = first.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_graphic() {
            return Some(first.to_string());
        }
    }
    Some(rest.to_string())
}

/// Everything the canvas needs for one frame.
pub struct KeyboardPaint {
    pub layout: PhysicalLayout,
    pub labels: Vec<KeyLabel>,
    pub selected: Option<usize>,
    pub hovered: Option<usize>,
    /// Keys drawn faded (the half that is not being flashed).
    pub dimmed: Vec<bool>,
    /// Keys ringed (what a search found).
    pub marked: Vec<bool>,
    /// A layer above the first: what it changes is tinted.
    pub upper_layer: bool,
    pub font: Font,
}

/// The key next to `from` going `direction` (a unit step in key units, y down),
/// for moving the selection with the keyboard.
pub fn neighbor(layout: &PhysicalLayout, from: usize, direction: (f32, f32)) -> Option<usize> {
    let a = layout.keys.get(from)?.center();
    layout
        .keys
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != from)
        .filter_map(|(i, key)| {
            let b = key.center();
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let along = dx * direction.0 + dy * direction.1;
            let across = (dx * direction.1 - dy * direction.0).abs();
            // Ahead, and not mostly off to one side; nearest first.
            (along > 0.25 && across <= along * 1.5 + 0.6).then_some((i, along + across * 2.5))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The rounded rectangle of a key, inset by `inset` key units, rotated, in pixels.
pub(crate) fn key_outline(key: &KeyGeometry, inset: f32, t: &KeyboardTransform) -> Vec<Point<Pixels>> {
    let (x0, y0) = (key.x + inset, key.y + inset);
    let (x1, y1) = (key.x + key.w - inset, key.y + key.h - inset);
    let r = KEY_RADIUS.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0).max(0.0);
    // Corner centres with their start angle, clockwise on a y-down screen.
    let corners = [
        ((x0 + r, y0 + r), 180.0f32),
        ((x1 - r, y0 + r), 270.0),
        ((x1 - r, y1 - r), 0.0),
        ((x0 + r, y1 - r), 90.0),
    ];
    let mut points = Vec::with_capacity(4 * (CORNER_SEGMENTS + 1));
    for ((cx, cy), start) in corners {
        for s in 0..=CORNER_SEGMENTS {
            let a = (start + 90.0 * s as f32 / CORNER_SEGMENTS as f32).to_radians();
            let p = key.rotate_point((cx + r * a.cos(), cy + r * a.sin()));
            let (px_x, px_y) = t.to_px(p);
            points.push(point(px(px_x), px(px_y)));
        }
    }
    points
}

pub(crate) fn fill_polygon(points: &[Point<Pixels>], color: Hsla, window: &mut Window) {
    let mut builder = PathBuilder::fill();
    builder.add_polygon(points, true);
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// Paint `text` centred on `center` within `max_width`: shrink the font
/// (down to `min_size`); if it still does not fit, wrap it onto two lines at
/// the `_` or space closest to its middle; and as a last resort cut it with
/// an ellipsis. A label never runs over its neighbours.
#[allow(clippy::too_many_arguments)]
fn paint_centered_text(
    text: &str,
    font: &Font,
    size: f32,
    min_size: f32,
    max_width: f32,
    color: Hsla,
    center: (f32, f32),
    window: &mut Window,
    cx: &mut App,
) {
    if text.is_empty() {
        return;
    }
    // Last line of defence against shape_line's newline assertion.
    let text = &single_line(text);
    let shape = |text: &str, size: f32, window: &mut Window| {
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window.text_system().shape_line(SharedString::from(text.to_string()), px(size), &[run], None)
    };
    // Text width does not scale exactly with the font size (hinting), so a
    // label shrunk in proportion can still be a fraction of a pixel too wide.
    let fits = |width: f32| width <= max_width + 0.5;
    // The size at which `text` fits, or `min_size` if it does not fit at all.
    let fitting_size = |text: &str, window: &mut Window| {
        let mut size = size;
        for _ in 0..4 {
            let width = shape(text, size, window).width.as_f32();
            if fits(width) || size <= min_size {
                break;
            }
            size = (size * max_width / width).max(min_size);
        }
        size
    };

    let mut lines = vec![text.to_string()];
    let mut size_used = fitting_size(text, window);
    if !fits(shape(text, size_used, window).width.as_f32()) {
        if let Some((first, second)) = split_label(text) {
            size_used = fitting_size(&first, window).min(fitting_size(&second, window));
            lines = vec![first, second];
        }
    }
    let line_height = size_used * 1.25;
    let top = center.1 - line_height * lines.len() as f32 / 2.0;
    for (i, text) in lines.iter().enumerate() {
        let mut line = shape(text, size_used, window);
        if !fits(line.width.as_f32()) {
            let fits = |t: &str| fits(shape(t, size_used, window).width.as_f32());
            let cut = ellipsize(text, fits);
            line = shape(&cut, size_used, window);
        }
        let width = line.width.as_f32();
        let origin = point(px(center.0 - width / 2.0), px(top + line_height * i as f32));
        let _ = line.paint(origin, px(line_height), TextAlign::Left, None, window, cx);
    }
}

/// Split a long label in two at the `_` or space closest to its middle
/// (`C_ALTERNATE_` / `AUDIO_INCREMENT`). The `_` stays at the end of the
/// first line; a space is dropped.
fn split_label(text: &str) -> Option<(String, String)> {
    let middle = text.len() as f32 / 2.0;
    let (pos, c) = text
        .char_indices()
        .filter(|&(i, c)| (c == '_' || c == ' ') && i > 0 && i + 1 < text.len())
        .min_by(|a, b| (a.0 as f32 + 0.5 - middle).abs().total_cmp(&(b.0 as f32 + 0.5 - middle).abs()))?;
    let (first, second) = if c == '_' { text.split_at(pos + 1) } else { (&text[..pos], &text[pos + 1..]) };
    Some((first.to_string(), second.to_string()))
}

/// The longest prefix of `text` followed by `…` that `fits`, or just `…`.
fn ellipsize(text: &str, mut fits: impl FnMut(&str) -> bool) -> String {
    let mut end = text.len();
    while end > 0 {
        end = text[..end].char_indices().last().map(|(i, _)| i).unwrap_or(0);
        let candidate = format!("{}…", &text[..end]);
        if fits(&candidate) {
            return candidate;
        }
    }
    "…".to_string()
}

fn shifted(points: Vec<Point<Pixels>>, dy: f32) -> Vec<Point<Pixels>> {
    points.into_iter().map(|p| point(p.x, p.y + px(dy))).collect()
}

/// Paint all keys into `bounds`. Returns the transform that was used.
pub fn paint_keyboard(
    bounds: Bounds<Pixels>,
    paint: &KeyboardPaint,
    window: &mut Window,
    cx: &mut App,
) -> KeyboardTransform {
    paint_keyboard_frame(bounds, paint, None, window, cx)
}

pub fn paint_layout_reference(
    bounds: Bounds<Pixels>,
    paint: &KeyboardPaint,
    active: bool,
    window: &mut Window,
    cx: &mut App,
) {
    paint_keyboard_frame(bounds, paint, Some(active), window, cx);
}

fn paint_keyboard_frame(
    bounds: Bounds<Pixels>,
    paint: &KeyboardPaint,
    reference_active: Option<bool>,
    window: &mut Window,
    cx: &mut App,
) -> KeyboardTransform {
    let t = if reference_active.is_some() {
        KeyboardTransform::fit_padded(bounds, paint.layout.drawing_bounds(), 3.)
    } else {
        KeyboardTransform::fit(bounds, paint.layout.drawing_bounds())
    };
    let scale = t.scale();
    let is_active = |i| reference_active == Some(true)
        && paint.labels.get(i).is_some_and(|label: &KeyLabel| !label.muted && !label.main.is_empty());
    // How much of a cap's side shows below its face.
    let side = (scale * 0.055).clamp(2.0, 5.0);
    let lift = |i: usize| if paint.selected == Some(i) { -side * 0.6 } else { 0.0 };

    for (i, key) in paint.layout.keys.iter().enumerate() {
        let selected = paint.selected == Some(i) || is_active(i);
        let marked = paint.marked.get(i).copied().unwrap_or(false);
        let face = if selected {
            color(theme::GREEN)
        } else if paint.hovered == Some(i) {
            color(0x2f344d)
        } else {
            if reference_active.is_some() { theme::alpha(theme::SURFACE, 0.62) } else { color(theme::SURFACE) }
        };
        let dim = paint.dimmed.get(i).copied().unwrap_or(false);
        let fade = |c: Hsla| if dim { c.opacity(0.3) } else { c };
        let outline = |inset: f32, dy: f32| shifted(key_outline(key, inset, &t), dy);
        fill_polygon(&outline(KEY_GAP, side + lift(i)), fade(color(0x0e0f16)), window);
        let face_inset = if selected {
            KEY_GAP
        } else {
            let (rim, edge) = if marked {
                (color(theme::AMBER), 2.0)
            } else {
                (color(theme::BORDER_STRONG), 1.0)
            };
            fill_polygon(&outline(KEY_GAP, lift(i)), fade(rim), window);
            KEY_GAP + edge / scale
        };
        fill_polygon(&outline(face_inset, lift(i)), fade(face), window);
    }

    for (index, knob) in paint.layout.encoders.iter().enumerate() {
        let center = t.to_px((knob.x, knob.y));
        let radius = EncoderGeometry::RADIUS * scale;
        let cap = Bounds::new(point(px(center.0 - radius), px(center.1 - radius)), size(px(2.0 * radius), px(2.0 * radius)));
        window.paint_quad(quad(cap, px(radius), color(theme::SURFACE), px(1.), color(theme::BORDER_STRONG), BorderStyle::default()));
        if scale >= 20. {
            paint_centered_text(&(index + 1).to_string(), &paint.font, (scale * 0.23).min(16.), 6., radius * 2., color(theme::CYAN), center, window, cx);
        }
    }

    // Below this size the legends run together, even at their smallest font.
    if scale < 10.0 {
        return t;
    }

    let bold = Font { weight: FontWeight::BOLD, ..paint.font.clone() };
    for (i, key) in paint.layout.keys.iter().enumerate() {
        let Some(label) = paint.labels.get(i) else { continue };
        let center = t.to_px(key.center());
        let center = (center.0, center.1 + lift(i));
        let max_width = ((key.w - 2.0 * KEY_GAP) * scale - 8.0).max(8.0);
        let main_size = (scale * 0.24).clamp(9.0, 17.0);
        let hint_size = (scale * 0.155).clamp(7.0, 11.0);
        let selected = paint.selected == Some(i) || is_active(i);
        let main_color = if selected {
            color(theme::BG)
        } else if label.muted {
            color(theme::TEXT_DIM)
        } else if paint.upper_layer && label.kind == KeyKind::Plain {
            color(theme::CYAN)
        } else {
            color(theme::TEXT)
        };
        let hint_color = if selected {
            color(theme::BG)
        } else {
            color(match label.kind {
                KeyKind::Hold => theme::AMBER,
                KeyKind::Layer => theme::PURPLE,
                KeyKind::Plain | KeyKind::Other => theme::BLUE,
            })
        };
        let dim = paint.dimmed.get(i).copied().unwrap_or(false);
        let fade = |c: Hsla| if dim { c.opacity(0.3) } else { c };
        match &label.hint {
            Some(hint) => {
                let hint_center = (center.0, center.1 - scale * 0.22);
                paint_centered_text(
                    hint, &paint.font, hint_size, 6.0, max_width, fade(hint_color), hint_center, window, cx,
                );
                let main_center = (center.0, center.1 + scale * 0.09);
                paint_centered_text(
                    &label.main, &bold, main_size * 0.95, 6.0, max_width, fade(main_color), main_center, window, cx,
                );
            }
            None => {
                paint_centered_text(
                    &label.main, &bold, main_size, 6.0, max_width, fade(main_color), center, window, cx,
                );
            }
        }
    }
    t
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: the GPUI glob re-exports a `test` attribute that
    // would shadow Rust's own `#[test]`.
    use super::{CANVAS_PADDING, KeyKind, KeyLabel, KeyboardTransform, ellipsize, neighbor, split_label};
    use gpui_kit::{Bounds, point, px, size};
    use zmk_core::keycodes::KeycodeCatalog;
    use zmk_core::keymap::Binding;
    use zmk_core::layout::PhysicalLayout;

    #[test]
    fn transform_round_trips_and_keeps_aspect() {
        let canvas = Bounds::new(point(px(10.), px(50.)), size(px(1000.), px(600.)));
        let t = KeyboardTransform::fit(canvas, (0.0, 0.0, 15.0, 5.0));
        let p = t.to_px((7.5, 2.5));
        // Centred.
        assert!((p.0 - (10.0 + 500.0)).abs() < 1e-3);
        assert!((p.1 - (50.0 + 300.0)).abs() < 1e-3);
        let back = t.to_units(p);
        assert!((back.0 - 7.5).abs() < 1e-4 && (back.1 - 2.5).abs() < 1e-4);
        // Width-limited: 15u across 1000 - 2 * padding.
        assert!((t.scale() - (1000.0 - 2.0 * CANVAS_PADDING) / 15.0).abs() < 1e-3);

        let compact = Bounds::new(point(px(0.), px(0.)), size(px(500.), px(75.)));
        let t = KeyboardTransform::fit(compact, (0.0, 0.0, 15.0, 5.0));
        assert_eq!(t.to_px((0.0, 0.0)), (160.0, 7.5));
        assert_eq!(t.to_px((15.0, 5.0)), (340.0, 67.5));
    }

    #[test]
    fn long_labels_split_near_the_middle() {
        let split = split_label;
        assert_eq!(
            split("C_ALTERNATE_AUDIO_INCREMENT"),
            Some(("C_ALTERNATE_".to_string(), "AUDIO_INCREMENT".to_string()))
        );
        assert_eq!(split("BT_SEL 0"), Some(("BT_".to_string(), "SEL 0".to_string())));
        assert_eq!(split("LC(LS(T))"), None);
        assert_eq!(split("_A"), None);
        assert_eq!(ellipsize("INCREMENT", |t| t.chars().count() <= 5), "INCR…");
        assert_eq!(ellipsize("ABC", |_| false), "…");
    }

    #[test]
    fn multi_line_params_give_single_line_labels() {
        let catalog = KeycodeCatalog::bundled();
        let kp = Binding { behavior: "&kp".into(), params: vec!["LC(\n                N7)".into()], span: 0..0 };
        assert_eq!(KeyLabel::for_binding(Some(&kp), &catalog).text(), "LC( N7)");
        let bt = Binding { behavior: "&bt".into(), params: vec!["BT_SEL".into(), "/* a\n b */ 0".into()], span: 0..0 };
        assert!(!KeyLabel::for_binding(Some(&bt), &catalog).text().contains('\n'));
    }

    #[test]
    fn labels() {
        let catalog = KeycodeCatalog::bundled();
        let l = |s: &str| KeyLabel::for_binding(Some(&Binding::parse(s).unwrap()), &catalog).text();
        assert_eq!(l("&kp TAB"), "TAB");
        assert_eq!(l("&kp SEMI"), ";");
        assert_eq!(l("&kp KP_MULTIPLY"), "KP *");
        assert_eq!(l("&kp KP_N1"), "KP 1");
        assert_eq!(l("&kp KP_ENTER"), "KP ENTER");
        assert_eq!(l("&kp LC(LS(T))"), "LC(LS(T))");
        assert_eq!(l("&mo 1"), "mo 1");
        assert_eq!(l("&bt BT_SEL 0"), "bt BT_SEL 0");
        assert_eq!(l("&trans"), "▽");
        assert_eq!(l("&none"), "");
    }

    #[test]
    fn hold_taps_show_the_tap_with_the_hold_above() {
        let catalog = KeycodeCatalog::bundled();
        let l = |s: &str| KeyLabel::for_binding(Some(&Binding::parse(s).unwrap()), &catalog);
        assert_eq!(l("&mt LSHFT F").text(), "SFT F");
        assert_eq!(l("&mt LCTRL SEMI").text(), "CTL ;");
        assert_eq!(l("&lt 1 SPACE").text(), "L1 SPACE");
        assert_eq!(l("&sk LGUI").text(), "sk GUI");
        assert_eq!(l("&mt LSHFT F").kind, KeyKind::Hold);
        assert_eq!(l("&mo 1").kind, KeyKind::Layer);
        assert_eq!(l("&kp A").kind, KeyKind::Plain);
        assert_eq!(l("&bt BT_CLR").kind, KeyKind::Other);
    }

    #[test]
    fn moving_the_selection_on_a_corne() {
        let json = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/corne-layout.json"));
        let layout = PhysicalLayout::from_json(json, None).unwrap();
        let (left, right, up, down) = ((-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0));
        assert_eq!(neighbor(&layout, 0, right), Some(1));
        assert_eq!(neighbor(&layout, 1, left), Some(0));
        assert_eq!(neighbor(&layout, 1, down), Some(13));
        assert_eq!(neighbor(&layout, 13, up), Some(1));
        // Across the gap between the halves.
        assert_eq!(neighbor(&layout, 17, right), Some(18));
        assert_eq!(neighbor(&layout, 0, left), None);
        assert_eq!(neighbor(&layout, 0, up), None);
        // Down from the bottom row reaches the thumbs.
        assert!(neighbor(&layout, 28, down).is_some_and(|i| i >= 36));
    }
}
