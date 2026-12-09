//! The keyboard canvas: one transform from key units to window pixels, key
//! labels, and painting of rotated rounded keys with upright labels.
//!
//! The same [`KeyboardTransform`] is used to paint, to map mouse positions back
//! into key units for `hit_test`, and to report key positions in the debug
//! state, so all three always agree.

use gpui_kit::*;
use zmk_core::keycodes::KeycodeCatalog;
use zmk_core::keymap::Binding;
use zmk_core::layout::{KeyGeometry, PhysicalLayout};

/// Space kept free around the keyboard inside the canvas, in logical px.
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
        Self::fit_padded(canvas, layout_bounds, CANVAS_PADDING)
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

/// What a key shows: an optional small behavior hint above the main label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyLabel {
    pub hint: Option<String>,
    pub main: String,
    /// Greyed out (`&trans`).
    pub muted: bool,
}

impl KeyLabel {
    pub fn for_binding(binding: Option<&Binding>, catalog: &KeycodeCatalog) -> KeyLabel {
        let mut label = Self::for_binding_raw(binding, catalog);
        label.main = single_line(&label.main);
        label.hint = label.hint.map(|h| single_line(&h));
        label
    }

    fn for_binding_raw(binding: Option<&Binding>, catalog: &KeycodeCatalog) -> KeyLabel {
        let Some(binding) = binding else {
            return KeyLabel { hint: None, main: String::new(), muted: true };
        };
        let name = binding.behavior.trim_start_matches('&');
        match binding.behavior.as_str() {
            "&trans" => KeyLabel { hint: None, main: "▽".into(), muted: true },
            "&none" => KeyLabel { hint: None, main: String::new(), muted: true },
            "&kp" => match keypad_label(&binding.params, catalog) {
                Some(main) => KeyLabel { hint: Some("KP".into()), main, muted: false },
                None => KeyLabel { hint: None, main: kp_label(&binding.params, catalog), muted: false },
            },
            _ if binding.params.is_empty() => {
                KeyLabel { hint: None, main: name.to_string(), muted: false }
            }
            _ => KeyLabel {
                hint: Some(name.to_string()),
                main: binding.params.join(" "),
                muted: false,
            },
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
    pub font: Font,
    pub mono_font: Font,
}

struct Palette {
    key: Hsla,
    key_hover: Hsla,
    key_selected: Hsla,
    border: Hsla,
    border_selected: Hsla,
    text: Hsla,
    text_muted: Hsla,
    hint: Hsla,
}

fn palette() -> Palette {
    Palette {
        key: hsla(222. / 360., 0.14, 0.19, 1.0),
        key_hover: hsla(222. / 360., 0.14, 0.25, 1.0),
        key_selected: hsla(212. / 360., 0.55, 0.30, 1.0),
        border: hsla(222. / 360., 0.12, 0.30, 1.0),
        border_selected: hsla(205. / 360., 0.95, 0.62, 1.0),
        text: hsla(0.0, 0.0, 0.94, 1.0),
        text_muted: hsla(0.0, 0.0, 0.48, 1.0),
        hint: hsla(205. / 360., 0.55, 0.72, 1.0),
    }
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

/// Paint all keys into `bounds`. Returns the transform that was used.
pub fn paint_keyboard(
    bounds: Bounds<Pixels>,
    paint: &KeyboardPaint,
    window: &mut Window,
    cx: &mut App,
) -> KeyboardTransform {
    let t = KeyboardTransform::fit(bounds, paint.layout.bounds());
    let colors = palette();
    let scale = t.scale();
    let border_px = 1.5f32;
    let ring_px = 2.5f32;

    for (i, key) in paint.layout.keys.iter().enumerate() {
        let selected = paint.selected == Some(i);
        let hovered = paint.hovered == Some(i);
        let (border, body) = if selected {
            (colors.border_selected, colors.key_selected)
        } else if hovered {
            (colors.border, colors.key_hover)
        } else {
            (colors.border, colors.key)
        };
        let dim = paint.dimmed.get(i).copied().unwrap_or(false);
        let fade = |c: Hsla| if dim { c.opacity(0.3) } else { c };
        let edge = if selected { ring_px } else { border_px };
        fill_polygon(&key_outline(key, KEY_GAP, &t), fade(border), window);
        fill_polygon(&key_outline(key, KEY_GAP + edge / scale, &t), fade(body), window);
    }

    for (i, key) in paint.layout.keys.iter().enumerate() {
        let Some(label) = paint.labels.get(i) else { continue };
        let center = t.to_px(key.center());
        let max_width = ((key.w - 2.0 * KEY_GAP) * scale - 10.0).max(8.0);
        let main_size = (scale * 0.25).clamp(9.0, 17.0);
        let hint_size = (scale * 0.16).clamp(7.0, 11.0);
        let color = if label.muted { colors.text_muted } else { colors.text };
        let color = if paint.dimmed.get(i).copied().unwrap_or(false) { color.opacity(0.3) } else { color };
        match &label.hint {
            Some(hint) => {
                let hint_center = (center.0, center.1 - scale * 0.22);
                paint_centered_text(
                    hint, &paint.mono_font, hint_size, 6.0, max_width, colors.hint, hint_center,
                    window, cx,
                );
                let main_center = (center.0, center.1 + scale * 0.08);
                paint_centered_text(
                    &label.main, &paint.font, main_size * 0.9, 6.0, max_width, color, main_center,
                    window, cx,
                );
            }
            None => {
                paint_centered_text(
                    &label.main, &paint.font, main_size, 6.0, max_width, color, center, window, cx,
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
    use super::{CANVAS_PADDING, KeyLabel, KeyboardTransform, ellipsize, split_label};
    use gpui_kit::{Bounds, point, px, size};
    use zmk_core::keycodes::KeycodeCatalog;
    use zmk_core::keymap::Binding;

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
}
