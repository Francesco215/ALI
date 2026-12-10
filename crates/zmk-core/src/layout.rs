//! Physical keyboard layouts (QMK `info.json` style) and their geometry.
//!
//! Geometry follows the QMK/KLE convention used by the hosted keymap editor:
//! `x`, `y` are the unrotated top-left of the key in absolute key units, `w`,
//! `h` its size (default 1). The key is then rotated by `r` degrees around
//! `(rx, ry)`, clockwise on screen (y grows downward). When `r` is given but
//! `rx`/`ry` are not, the rotation origin defaults to the key's own `x`/`y`.

use std::fmt;

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::Value;

/// Error returned when a layout cannot be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutError {
    pub message: String,
}

impl LayoutError {
    fn new(message: impl Into<String>) -> Self {
        LayoutError { message: message.into() }
    }
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "layout error: {}", self.message)
    }
}

impl std::error::Error for LayoutError {}

/// A named physical layout: key index i is binding index i of every layer.
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicalLayout {
    pub name: String,
    pub keys: Vec<KeyGeometry>,
    pub encoders: Vec<EncoderGeometry>,
}

/// A knob's centre, in key units. Its index is its sensor binding index.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct EncoderGeometry {
    pub label: Option<String>,
    pub x: f32,
    pub y: f32,
}

impl EncoderGeometry {
    pub const RADIUS: f32 = 0.38;
}

/// One key's position, size and rotation, in key units (1u = one key).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyGeometry {
    pub label: Option<String>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Degrees, positive = clockwise on screen (y grows downward).
    pub r: f32,
    /// Rotation origin in absolute key units.
    pub rx: f32,
    pub ry: f32,
}

impl KeyGeometry {
    /// An unrotated `w` x `h` key with its top-left at `(x, y)`.
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        KeyGeometry { label: None, x, y, w, h, r: 0.0, rx: x, ry: y }
    }

    /// Rotate an absolute point by `r` degrees around `(rx, ry)`, clockwise on
    /// a y-down screen.
    pub fn rotate_point(&self, p: (f32, f32)) -> (f32, f32) {
        rotate((self.rx, self.ry), self.r, p)
    }

    /// Inverse of [`rotate_point`](Self::rotate_point): maps a screen point
    /// back into the key's unrotated frame.
    pub fn unrotate_point(&self, p: (f32, f32)) -> (f32, f32) {
        rotate((self.rx, self.ry), -self.r, p)
    }

    /// The four corners after rotation, clockwise from the unrotated top-left
    /// (top-left, top-right, bottom-right, bottom-left).
    pub fn corners(&self) -> [(f32, f32); 4] {
        let (x0, y0, x1, y1) = (self.x, self.y, self.x + self.w, self.y + self.h);
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|p| self.rotate_point(p))
    }

    /// The centre of the key after rotation.
    pub fn center(&self) -> (f32, f32) {
        self.rotate_point((self.x + self.w / 2.0, self.y + self.h / 2.0))
    }

    /// Whether the point lies inside the rotated key (edges included).
    ///
    /// Points within a tiny tolerance of an edge count as on it, so the key's
    /// own corners (rounded to f32 after rotation) are always inside. The
    /// tolerance is [`EDGE_TOLERANCE`] key units, or [`EDGE_RELATIVE_TOLERANCE`]
    /// times the magnitude of the coordinates involved when that is larger
    /// (f32 rounding error grows with the coordinates).
    pub fn contains(&self, p: (f32, f32)) -> bool {
        let (ux, uy) = rotate_f64((self.rx, self.ry), -self.r, p);
        let (x0, y0) = (self.x as f64, self.y as f64);
        let (x1, y1) = ((self.x + self.w) as f64, (self.y + self.h) as f64);
        let scale = [p.0, p.1, self.rx, self.ry, self.x, self.y, self.x + self.w, self.y + self.h]
            .into_iter()
            .fold(0.0f32, |m, v| m.max(v.abs())) as f64;
        let e = (EDGE_TOLERANCE as f64).max(EDGE_RELATIVE_TOLERANCE as f64 * scale);
        ux >= x0 - e && ux <= x1 + e && uy >= y0 - e && uy <= y1 + e
    }
}

/// Minimum slack, in key units, that [`KeyGeometry::contains`] allows outside a
/// key's edges. A rotated corner is rounded to f32 and rotated back, which can
/// land a few f32 ulps (about 1e-7 at Corne coordinates) outside the
/// rectangle; 1e-5 is far above that and far below anything visible (1e-5u is
/// ~0.0002 mm).
pub const EDGE_TOLERANCE: f32 = 1e-5;

/// Slack relative to the magnitude of the coordinates, used by
/// [`KeyGeometry::contains`] when it exceeds [`EDGE_TOLERANCE`]. Rounding a
/// rotated corner to f32 moves it by at most about 0.6 * `f32::EPSILON` times
/// its magnitude per axis; 8 * `f32::EPSILON` (about 1e-6, i.e. 1e-3u at
/// 1000u) covers that with a wide margin.
pub const EDGE_RELATIVE_TOLERANCE: f32 = 8.0 * f32::EPSILON;

/// Rotate `p` by `deg` degrees around `origin`, clockwise on a y-down screen.
/// Computed in f64 to keep the f32 results as exact as possible.
fn rotate(origin: (f32, f32), deg: f32, p: (f32, f32)) -> (f32, f32) {
    let (x, y) = rotate_f64(origin, deg, p);
    (x as f32, y as f32)
}

/// [`rotate`] without the final rounding to f32.
fn rotate_f64(origin: (f32, f32), deg: f32, p: (f32, f32)) -> (f64, f64) {
    let (px, py) = (p.0 as f64, p.1 as f64);
    if deg == 0.0 {
        return (px, py);
    }
    let (s, c) = (deg as f64).to_radians().sin_cos();
    let (ox, oy) = (origin.0 as f64, origin.1 as f64);
    let (dx, dy) = (px - ox, py - oy);
    (ox + dx * c - dy * s, oy + dx * s + dy * c)
}

/// One entry of a QMK `layout` array. Unknown fields (row, col, matrix...) are
/// ignored.
#[derive(Deserialize)]
pub(crate) struct RawKey {
    #[serde(default)]
    label: Option<Value>,
    x: f32,
    y: f32,
    #[serde(default, alias = "u")]
    w: Option<f32>,
    #[serde(default)]
    h: Option<f32>,
    #[serde(default)]
    r: Option<f32>,
    #[serde(default)]
    rx: Option<f32>,
    #[serde(default)]
    ry: Option<f32>,
}

impl RawKey {
    pub(crate) fn into_geometry(self) -> KeyGeometry {
        let label = match self.label {
            Some(Value::String(s)) => Some(s),
            Some(Value::Null) | None => None,
            Some(other) => Some(other.to_string()),
        };
        KeyGeometry {
            label,
            x: self.x,
            y: self.y,
            w: self.w.unwrap_or(1.0),
            h: self.h.unwrap_or(1.0),
            r: self.r.unwrap_or(0.0),
            rx: self.rx.unwrap_or(self.x),
            ry: self.ry.unwrap_or(self.y),
        }
    }
}

/// A JSON object deserialized into its entries in file order (serde_json's
/// `preserve_order` feature is not enabled, so `Map` would sort the keys).
struct OrderedObject(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for OrderedObject {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OrderedVisitor;
        impl<'de> Visitor<'de> for OrderedVisitor {
            type Value = OrderedObject;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<OrderedObject, A::Error> {
                let mut entries = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, Value>()? {
                    entries.push((k, v));
                }
                Ok(OrderedObject(entries))
            }
        }
        deserializer.deserialize_map(OrderedVisitor)
    }
}

#[derive(Deserialize)]
struct WithLayouts {
    layouts: OrderedObject,
}

fn parse_keys(layout: Value, what: &str) -> Result<Vec<KeyGeometry>, LayoutError> {
    if !layout.is_array() {
        return Err(LayoutError::new(format!("{what}: \"layout\" must be an array of keys")));
    }
    let raw: Vec<RawKey> = serde_json::from_value(layout)
        .map_err(|e| LayoutError::new(format!("{what}: invalid key entry: {e}")))?;
    Ok(raw.into_iter().map(RawKey::into_geometry).collect())
}

fn parse_layout(entry: Value, name: String, encoders: &[EncoderGeometry]) -> Result<PhysicalLayout, LayoutError> {
    let encoders = entry.get("sensors").and_then(read_encoders).unwrap_or_else(|| encoders.to_vec());
    let keys = parse_keys(layout_array(entry, &name)?, &name)?;
    Ok(PhysicalLayout { name, keys, encoders })
}

fn read_encoders(value: &Value) -> Option<Vec<EncoderGeometry>> {
    // Unknown sensor metadata belongs to the layout's producer. Ignore it
    // without changing the order of the recognized encoder positions.
    let encoders: Vec<EncoderGeometry> = serde_json::from_value(value.clone()).ok()?;
    encoders.iter().all(|encoder| encoder.x.is_finite() && encoder.y.is_finite()).then_some(encoders)
}

fn layout_array(entry: Value, name: &str) -> Result<Value, LayoutError> {
    match entry {
        Value::Object(mut obj) => obj
            .remove("layout")
            .ok_or_else(|| LayoutError::new(format!("layout \"{name}\" has no \"layout\" array"))),
        // Be lenient: {"layouts": {"name": [...]}}.
        arr @ Value::Array(_) => Ok(arr),
        _ => Err(LayoutError::new(format!("layout \"{name}\" must be an object"))),
    }
}

impl PhysicalLayout {
    /// Accepts the editor's info.json (`{"layouts": {name: {"layout": [...]}}}`),
    /// `{"layout": [...]}` or a bare `[...]`. `layout_name` picks one of several;
    /// `None` = the first in file order (for the Corne: "default_transform").
    ///
    /// A leading UTF-8 byte order mark is ignored (RFC 8259 allows it, and
    /// Windows editors add one). For `{"layout": [...]}` and bare arrays, which
    /// hold one unnamed layout, a `layout_name` is an error: it would otherwise
    /// go unnoticed when mistyped.
    pub fn from_json(json: &str, layout_name: Option<&str>) -> Result<PhysicalLayout, LayoutError> {
        let json = json.strip_prefix('\u{feff}').unwrap_or(json);
        let value: Value = serde_json::from_str(json)
            .map_err(|e| LayoutError::new(format!("invalid JSON: {e}")))?;
        let encoders = value.get("sensors").and_then(read_encoders).unwrap_or_default();
        match value {
            Value::Array(_) => single(value, layout_name),
            Value::Object(ref obj) if obj.contains_key("layouts") => {
                let WithLayouts { layouts } = serde_json::from_str(json)
                    .map_err(|e| LayoutError::new(format!("invalid \"layouts\": {e}")))?;
                let available = || {
                    layouts.0.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(", ")
                };
                let index = match layout_name {
                    Some(want) => layouts.0.iter().position(|(k, _)| k == want).ok_or_else(|| {
                        LayoutError::new(format!(
                            "no layout named \"{want}\" (available: {})",
                            available()
                        ))
                    })?,
                    None if layouts.0.is_empty() => {
                        return Err(LayoutError::new("\"layouts\" is empty"));
                    }
                    None => 0,
                };
                let (name, entry) = layouts.0.into_iter().nth(index).expect("index in range");
                parse_layout(entry, name, &encoders)
            }
            Value::Object(mut obj) => match obj.remove("layout") {
                Some(layout) => single(layout, layout_name).map(|layout| PhysicalLayout { encoders, ..layout }),
                None => Err(LayoutError::new(
                    "expected {\"layouts\": {...}}, {\"layout\": [...]} or a bare array of keys",
                )),
            },
            _ => Err(LayoutError::new(
                "expected {\"layouts\": {...}}, {\"layout\": [...]} or a bare array of keys",
            )),
        }
    }

    /// (min_x, min_y, max_x, max_y) over all rotated corners. All zero for an
    /// empty layout.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let mut it = self.keys.iter().flat_map(|k| k.corners());
        let Some((x, y)) = it.next() else {
            return (0.0, 0.0, 0.0, 0.0);
        };
        it.fold((x, y, x, y), |(a, b, c, d), (x, y)| (a.min(x), b.min(y), c.max(x), d.max(y)))
    }

    /// Topmost key containing the point (later keys win when they overlap), if any.
    pub fn hit_test(&self, p: (f32, f32)) -> Option<usize> {
        self.keys.iter().rposition(|k| k.contains(p))
    }

    pub fn drawing_bounds(&self) -> (f32, f32, f32, f32) {
        let r = EncoderGeometry::RADIUS;
        self.encoders.iter().fold(self.bounds(), |(a, b, c, d), knob| {
            (a.min(knob.x - r), b.min(knob.y - r), c.max(knob.x + r), d.max(knob.y + r))
        })
    }

    pub fn hit_encoder(&self, (x, y): (f32, f32)) -> Option<usize> {
        self.encoders.iter().rposition(|knob| (x - knob.x).hypot(y - knob.y) <= EncoderGeometry::RADIUS)
    }

    /// Render the layout as a standalone SVG for visually checking the maths:
    /// each key is its rotated polygon, with an upright label at its centre.
    /// `labels[i]` is used when present and non-empty, else the key's own label.
    pub fn debug_svg(&self, labels: &[String]) -> String {
        const UNIT: f32 = 60.0;
        const MARGIN: f32 = 0.5;
        let (min_x, min_y, max_x, max_y) = self.bounds();
        let tx = |x: f32| (x - min_x + MARGIN) * UNIT;
        let ty = |y: f32| (y - min_y + MARGIN) * UNIT;
        let width = (max_x - min_x + 2.0 * MARGIN) * UNIT;
        let height = (max_y - min_y + 2.0 * MARGIN) * UNIT;

        let mut out = String::new();
        out.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.1}\" height=\"{height:.1}\" \
             viewBox=\"0 0 {width:.1} {height:.1}\">\n"
        ));
        out.push_str(&format!(
            "<title>{}</title>\n<rect width=\"100%\" height=\"100%\" fill=\"#1e1e24\"/>\n",
            xml_escape(&self.name)
        ));
        for (i, key) in self.keys.iter().enumerate() {
            let points: Vec<String> = key
                .corners()
                .iter()
                .map(|&(x, y)| format!("{:.2},{:.2}", tx(x), ty(y)))
                .collect();
            let fill = if key.r != 0.0 { "#3b4f7a" } else { "#3a3a44" };
            out.push_str(&format!(
                "<polygon points=\"{}\" fill=\"{fill}\" stroke=\"#c8c8d0\" stroke-width=\"1.5\" \
                 stroke-linejoin=\"round\"/>\n",
                points.join(" ")
            ));
            let label = labels
                .get(i)
                .filter(|s| !s.is_empty())
                .map(String::as_str)
                .or(key.label.as_deref())
                .unwrap_or("");
            let (cx, cy) = key.center();
            out.push_str(&format!(
                "<text x=\"{:.2}\" y=\"{:.2}\" fill=\"#f0f0f0\" font-family=\"sans-serif\" \
                 font-size=\"14\" text-anchor=\"middle\" dominant-baseline=\"central\">{}</text>\n",
                tx(cx),
                ty(cy),
                xml_escape(label)
            ));
            out.push_str(&format!(
                "<text x=\"{:.2}\" y=\"{:.2}\" fill=\"#8a8a96\" font-family=\"sans-serif\" \
                 font-size=\"9\" text-anchor=\"middle\">{i}</text>\n",
                tx(cx),
                ty(cy) + 0.38 * UNIT
            ));
        }
        out.push_str("</svg>\n");
        out
    }
}

impl serde::Serialize for OrderedObject {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

/// Every layout of one `info.json`, in file order, plus its aliases (QMK's
/// `layout_aliases`: alternative names for a layout).
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutSet {
    pub layouts: Vec<PhysicalLayout>,
    pub aliases: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct RawSet {
    layouts: OrderedObject,
    #[serde(default)]
    sensors: Value,
    #[serde(default)]
    layout_aliases: std::collections::BTreeMap<String, String>,
}

impl LayoutSet {
    /// An `info.json` (`{"layouts": {name: {"layout": [...]}}}`), with or
    /// without `layout_aliases`. The layouts keep the file's order.
    pub fn from_json(json: &str) -> Result<LayoutSet, LayoutError> {
        let json = json.strip_prefix('\u{feff}').unwrap_or(json);
        let raw: RawSet = serde_json::from_str(json)
            .map_err(|e| LayoutError::new(format!("invalid layout file: {e}")))?;
        let mut layouts = Vec::new();
        let encoders = read_encoders(&raw.sensors).unwrap_or_default();
        for (name, entry) in raw.layouts.0 {
            layouts.push(parse_layout(entry, name, &encoders)?);
        }
        let aliases = raw.layout_aliases.into_iter().collect();
        Ok(LayoutSet { layouts, aliases })
    }

    /// The layout called `name` (or its alias).
    pub fn named(&self, name: &str) -> Option<&PhysicalLayout> {
        let name = self.aliases.iter().find(|(from, _)| from == name).map_or(name, |(_, to)| to.as_str());
        self.layouts.iter().find(|l| l.name == name)
    }

    /// The first layout with exactly `key_count` keys.
    pub fn with_key_count(&self, key_count: usize) -> Option<&PhysicalLayout> {
        self.layouts.iter().find(|l| l.keys.len() == key_count)
    }
}

/// Cut a QMK keyboard-metadata API answer (`{"keyboards": {name: {...}}}`)
/// down to what [`LayoutSet::from_json`] reads, keeping the layouts in order
/// (they are what decides the default one).
pub fn trim_qmk_api(json: &str) -> Result<String, LayoutError> {
    #[derive(Deserialize)]
    struct Entry {
        layouts: OrderedObject,
        #[serde(default)]
        layout_aliases: std::collections::BTreeMap<String, String>,
    }
    #[derive(Deserialize)]
    struct Answer {
        keyboards: OrderedObjectOf<Entry>,
    }
    #[derive(serde::Serialize)]
    struct Trimmed<'a> {
        layouts: &'a OrderedObject,
        layout_aliases: &'a std::collections::BTreeMap<String, String>,
    }
    let answer: Answer =
        serde_json::from_str(json).map_err(|e| LayoutError::new(format!("unexpected QMK answer: {e}")))?;
    let (_, entry) = answer
        .keyboards
        .0
        .into_iter()
        .next()
        .ok_or_else(|| LayoutError::new("QMK answer holds no keyboard"))?;
    serde_json::to_string(&Trimmed { layouts: &entry.layouts, layout_aliases: &entry.layout_aliases })
        .map_err(|e| LayoutError::new(e.to_string()))
}

/// Like [`OrderedObject`], with typed values.
struct OrderedObjectOf<T>(Vec<(String, T)>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for OrderedObjectOf<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = OrderedObjectOf<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry::<String, T>()? {
                    entries.push(entry);
                }
                Ok(OrderedObjectOf(entries))
            }
        }
        deserializer.deserialize_map(V(std::marker::PhantomData))
    }
}

impl PhysicalLayout {
    /// A plain grid of `count` one-unit keys, `columns` to a row: what a
    /// keyboard is drawn as when nothing better is known about its shape.
    pub fn grid(count: usize, columns: usize) -> PhysicalLayout {
        let columns = columns.max(1);
        let keys = (0..count).map(|i| KeyGeometry::new((i % columns) as f32, (i / columns) as f32, 1.0, 1.0)).collect();
        PhysicalLayout { name: "Generic grid".to_string(), keys, encoders: Vec::new() }
    }
}

fn single(layout: Value, layout_name: Option<&str>) -> Result<PhysicalLayout, LayoutError> {
    if let Some(want) = layout_name {
        return Err(LayoutError::new(format!(
            "no layout named \"{want}\": the file holds a single unnamed layout, omit the layout name"
        )));
    }
    let name = "layout".to_string();
    let keys = parse_keys(layout, &name)?;
    Ok(PhysicalLayout { name, keys, encoders: Vec::new() })
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CORNE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/corne-layout.json"));

    fn corne() -> PhysicalLayout {
        PhysicalLayout::from_json(CORNE, None).expect("corne layout loads")
    }

    #[test]
    fn grid_has_the_asked_number_of_keys() {
        let g = PhysicalLayout::grid(58, 12);
        assert_eq!(g.keys.len(), 58);
        assert_eq!(g.bounds(), (0.0, 0.0, 12.0, 5.0));
        assert_eq!(PhysicalLayout::grid(3, 0).keys.len(), 3);
    }

    #[test]
    fn layout_sets_keep_file_order_and_resolve_aliases() {
        let json = r#"{"layouts": {
            "LAYOUT_z": {"layout": [{"x":0,"y":0}]},
            "LAYOUT_a": {"layout": [{"x":0,"y":0},{"x":1,"y":0}]}
        }, "layout_aliases": {"LAYOUT": "LAYOUT_a"}}"#;
        let set = LayoutSet::from_json(json).unwrap();
        assert_eq!(set.layouts[0].name, "LAYOUT_z");
        assert_eq!(set.named("LAYOUT").unwrap().name, "LAYOUT_a");
        assert_eq!(set.with_key_count(2).unwrap().name, "LAYOUT_a");
        assert!(set.with_key_count(3).is_none());
    }

    #[test]
    fn qmk_answers_are_trimmed_without_reordering_layouts() {
        let answer = r#"{"keyboards": {"x/y": {"keyboard_name": "X", "layouts": {
            "LAYOUT_z": {"layout": [{"matrix":[0,0],"x":0,"y":0}]},
            "LAYOUT_a": {"layout": [{"matrix":[0,0],"x":0,"y":0,"w":2}]}
        }}}, "last_updated": "now"}"#;
        let trimmed = trim_qmk_api(answer).unwrap();
        let set = LayoutSet::from_json(&trimmed).unwrap();
        assert_eq!(set.layouts.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["LAYOUT_z", "LAYOUT_a"]);
        assert_eq!(set.layouts[1].keys[0].w, 2.0);
        assert!(trim_qmk_api("{}").is_err());
        assert!(trim_qmk_api(r#"{"keyboards": {}}"#).is_err());
    }

    fn close(a: (f32, f32), b: (f32, f32), eps: f32) -> bool {
        (a.0 - b.0).abs() <= eps && (a.1 - b.1).abs() <= eps
    }

    fn assert_close(a: (f32, f32), b: (f32, f32), what: &str) {
        assert!(close(a, b, 1e-4), "{what}: got {a:?}, expected {b:?}");
    }

    fn index_of(layout: &PhysicalLayout, label: &str) -> usize {
        layout.keys.iter().position(|k| k.label.as_deref() == Some(label)).unwrap()
    }

    #[test]
    fn corne_loads_first_layout_in_file_order() {
        let l = corne();
        // "default_transform" precedes "five_column_transform" in the file, but
        // also sorts first; the synthetic test below proves file order.
        assert_eq!(l.name, "default_transform");
        assert_eq!(l.keys.len(), 42);
        assert_eq!(l.keys[0].label.as_deref(), Some("Tab"));
        assert_eq!(l.keys[41].label.as_deref(), Some("ALT"));
        let tab = &l.keys[0];
        assert_eq!((tab.x, tab.y, tab.w, tab.h, tab.r), (0.0, 0.36, 1.0, 1.0, 0.0));
    }

    #[test]
    fn corne_named_layout() {
        let l = PhysicalLayout::from_json(CORNE, Some("five_column_transform")).unwrap();
        assert_eq!(l.name, "five_column_transform");
        assert_eq!(l.keys.len(), 36);
        let err = PhysicalLayout::from_json(CORNE, Some("nope")).unwrap_err();
        assert!(err.message.contains("nope"), "{err}");
        assert!(err.message.contains("default_transform"), "{err}");
    }

    #[test]
    fn layouts_keep_file_order_not_alphabetical() {
        let json = r#"{"layouts": {
            "zeta": {"layout": [{"x": 0, "y": 0}, {"x": 1, "y": 0}]},
            "alpha": {"layout": [{"x": 0, "y": 0}]}
        }}"#;
        let l = PhysicalLayout::from_json(json, None).unwrap();
        assert_eq!(l.name, "zeta");
        assert_eq!(l.keys.len(), 2);
        let a = PhysicalLayout::from_json(json, Some("alpha")).unwrap();
        assert_eq!(a.keys.len(), 1);
    }

    #[test]
    fn accepts_layout_object_and_bare_array() {
        let obj = PhysicalLayout::from_json(r#"{"layout": [{"x": 1, "y": 2, "w": 1.5}]}"#, None)
            .unwrap();
        assert_eq!(obj.keys.len(), 1);
        assert_eq!((obj.keys[0].x, obj.keys[0].y, obj.keys[0].w, obj.keys[0].h), (1.0, 2.0, 1.5, 1.0));
        let bare = PhysicalLayout::from_json(r#"[{"x": 0, "y": 0}, {"x": 1, "y": 0, "label": "B"}]"#, None)
            .unwrap();
        assert_eq!(bare.keys.len(), 2);
        assert_eq!(bare.keys[0].label, None);
        assert_eq!(bare.keys[1].label.as_deref(), Some("B"));
    }

    #[test]
    fn rejects_bad_input_without_panicking() {
        for bad in [
            "",
            "not json",
            "42",
            r#"{"foo": 1}"#,
            r#"{"layout": 3}"#,
            r#"{"layout": [{"y": 0}]}"#,
            r#"{"layouts": {}}"#,
            r#"{"layouts": []}"#,
            r#"{"layouts": {"a": {"nolayout": []}}}"#,
        ] {
            assert!(PhysicalLayout::from_json(bad, None).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn rotation_origin_defaults_to_key_position() {
        let l = PhysicalLayout::from_json(r#"[{"x": 2, "y": 3, "r": 90}, {"x": 5, "y": 6}]"#, None)
            .unwrap();
        assert_eq!((l.keys[0].rx, l.keys[0].ry), (2.0, 3.0));
        // Rotating 90 deg clockwise about the top-left swings the key to the left.
        let c = l.keys[0].corners();
        assert_close(c[0], (2.0, 3.0), "pivot corner stays");
        assert_close(c[1], (2.0, 4.0), "top-right goes below");
        assert_close(c[2], (1.0, 4.0), "bottom-right goes left-below");
        assert_close(c[3], (1.0, 3.0), "bottom-left goes left");
        assert_eq!(l.keys[1].r, 0.0);
    }

    #[test]
    fn positive_rotation_is_clockwise_on_screen() {
        // A point directly above the pivot, rotated by +90, ends up to its right.
        let k = KeyGeometry { r: 90.0, rx: 0.0, ry: 0.0, ..KeyGeometry::new(0.0, 0.0, 1.0, 1.0) };
        assert_close(k.rotate_point((0.0, -1.0)), (1.0, 0.0), "above -> right");
        assert_close(k.rotate_point((1.0, 0.0)), (0.0, 1.0), "right -> below");
        assert_close(k.unrotate_point(k.rotate_point((0.3, -0.7))), (0.3, -0.7), "inverse");
    }

    #[test]
    fn rotation_about_own_centre_uses_the_angle() {
        // A unit key spun 45 degrees about its centre: a diamond.
        let k = KeyGeometry { r: 45.0, rx: 0.5, ry: 0.5, ..KeyGeometry::new(0.0, 0.0, 1.0, 1.0) };
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let c = k.corners();
        assert_close(c[0], (0.5, 0.5 - h), "top-left -> top tip");
        assert_close(c[1], (0.5 + h, 0.5), "top-right -> right tip");
        assert_close(c[2], (0.5, 0.5 + h), "bottom-right -> bottom tip");
        assert_close(c[3], (0.5 - h, 0.5), "bottom-left -> left tip");
        assert_close(k.center(), (0.5, 0.5), "centre fixed");
        // Near the top tip: inside the diamond, outside the unrotated square.
        assert!(k.contains((0.5, 0.5 - 0.95 * h)));
        assert!(!KeyGeometry::new(0.0, 0.0, 1.0, 1.0).contains((0.5, 0.5 - 0.95 * h)));
        // Near the unrotated corner: inside the square, outside the diamond.
        assert!(!k.contains((0.03, 0.03)));
    }

    #[test]
    fn corne_thumb_keys_by_hand() {
        let l = corne();
        let (s15, c15) = (15f64.to_radians().sin() as f32, 15f64.to_radians().cos() as f32);
        let (s30, c30) = (0.5f32, 3f32.sqrt() / 2.0);

        // Each thumb's unrotated centre lies straight above its pivot, so the
        // rotated centre is pivot + d * (sin r, -cos r) with d = distance above.
        let lwr = &l.keys[index_of(&l, "LWR")];
        assert_eq!((lwr.r, lwr.rx, lwr.ry, lwr.h), (15.0, 3.98, 7.88, 1.0));
        let d = 7.88 - 3.63; // 4.25
        assert_close(lwr.center(), (3.98 + d * s15, 7.88 - d * c15), "LWR centre");
        assert_close(lwr.center(), (5.07998, 3.77481), "LWR centre (numeric)");
        // LWR top-left corner: (3.48, 3.13) is (-0.5, -4.75) from the pivot.
        assert_close(
            lwr.corners()[0],
            (3.98 - 0.5 * c15 + 4.75 * s15, 7.88 - 0.5 * s15 - 4.75 * c15),
            "LWR top-left",
        );

        let spc = &l.keys[index_of(&l, "SPC")];
        assert_eq!((spc.r, spc.h), (30.0, 1.5));
        let d = 7.88 - (2.63 + 0.75); // 4.5
        assert_close(spc.center(), (3.98 + d * s30, 7.88 - d * c30), "SPC centre");
        assert_close(spc.center(), (6.23, 3.98289), "SPC centre (numeric)");

        let ent = &l.keys[index_of(&l, "ENT")];
        assert_eq!((ent.r, ent.h, ent.rx), (-30.0, 1.5, 11.02));
        assert_close(ent.center(), (11.02 - d * s30, 7.88 - d * c30), "ENT centre");
        assert_close(ent.center(), (8.77, 3.98289), "ENT centre (numeric)");

        let rse = &l.keys[index_of(&l, "RSE")];
        assert_eq!(rse.r, -15.0);
        let d = 4.25;
        assert_close(rse.center(), (11.02 - d * s15, 7.88 - d * c15), "RSE centre");

        // Sanity: thumbs fan outwards from the inner keys.
        assert!(spc.center().0 > lwr.center().0);
        assert!(ent.center().0 < rse.center().0);
        assert!(spc.center().1 > lwr.center().1, "SPC sits lower than LWR");
        let gui = &l.keys[index_of(&l, "GUI")];
        assert!(lwr.center().0 > gui.center().0);
    }

    #[test]
    fn corne_halves_mirror_about_vertical_centre() {
        let l = corne();
        let (min_x, _, max_x, _) = l.bounds();
        let mid = (min_x + max_x) / 2.0;
        assert!((mid - 7.5).abs() < 1e-4, "centre line at {mid}");
        let mirror = |p: (f32, f32)| (2.0 * mid - p.0, p.1);
        for (i, k) in l.keys.iter().enumerate() {
            let target = mirror(k.center());
            let j = l
                .keys
                .iter()
                .position(|o| close(o.center(), target, 0.01))
                .unwrap_or_else(|| panic!("key {i} ({:?}) has no mirror image", k.label));
            assert_ne!(i, j, "no key sits on the centre line");
            // The whole outline mirrors too (rotations are opposite).
            for c in k.corners() {
                let t = mirror(c);
                assert!(
                    l.keys[j].corners().iter().any(|&o| close(o, t, 0.01)),
                    "corner {c:?} of key {i} not mirrored by key {j}"
                );
            }
        }
    }

    #[test]
    fn corne_keys_do_not_overlap() {
        let l = corne();
        for (i, k) in l.keys.iter().enumerate() {
            let owners: Vec<usize> =
                (0..l.keys.len()).filter(|&j| l.keys[j].contains(k.center())).collect();
            assert_eq!(owners, vec![i], "centre of key {i} ({:?})", k.label);
        }
    }

    #[test]
    fn hit_test_finds_every_key_centre() {
        let l = corne();
        for (i, k) in l.keys.iter().enumerate() {
            assert_eq!(l.hit_test(k.center()), Some(i), "key {i} ({:?})", k.label);
        }
        assert_eq!(l.hit_test((-50.0, -50.0)), None);
        assert_eq!(l.hit_test((100.0, 3.0)), None);
        // The gap between the halves.
        assert_eq!(l.hit_test((7.5, 1.0)), None);
    }

    #[test]
    fn hit_test_uses_rotation_near_corners() {
        let l = corne();
        let mut rotated = 0;
        for (i, k) in l.keys.iter().enumerate().filter(|(_, k)| k.r != 0.0) {
            rotated += 1;
            let unrotated = KeyGeometry { r: 0.0, ..k.clone() };
            let (cx, cy) = k.center();
            for (n, (x, y)) in k.corners().into_iter().enumerate() {
                let p = (cx + 0.95 * (x - cx), cy + 0.95 * (y - cy));
                assert!(k.contains(p), "key {i} corner {n}");
                assert_eq!(l.hit_test(p), Some(i), "key {i} ({:?}) corner {n}", k.label);
                assert!(!unrotated.contains(p), "key {i} corner {n} also in unrotated rect");
            }
        }
        assert_eq!(rotated, 4, "LWR, SPC, ENT, RSE");
    }

    /// Regression: SPC's top-left corner came back ~1e-7 outside its own rect.
    #[test]
    fn rotated_corner_is_contained_edges_inclusive() {
        let l = PhysicalLayout::from_json(CORNE, None).unwrap();
        let spc = l.keys.iter().find(|k| k.label.as_deref() == Some("SPC")).unwrap();
        let tl = spc.corners()[0];
        assert!(spc.contains(tl), "SPC does not contain its own top-left corner {tl:?}");
    }

    #[test]
    fn every_key_contains_its_own_corners() {
        for name in ["default_transform", "five_column_transform"] {
            let l = PhysicalLayout::from_json(CORNE, Some(name)).unwrap();
            for (i, k) in l.keys.iter().enumerate() {
                for (n, c) in k.corners().into_iter().enumerate() {
                    assert!(k.contains(c), "{name} key {i} ({:?}) corner {n} {c:?}", k.label);
                }
            }
        }
    }

    #[test]
    fn contains_tolerance_is_tiny() {
        let l = corne();
        for (i, k) in l.keys.iter().enumerate() {
            let (cx, cy) = k.center();
            for (n, (x, y)) in k.corners().into_iter().enumerate() {
                // 1e-3 of the way beyond the corner along the diagonal: clearly outside.
                let p = (cx + 1.001 * (x - cx), cy + 1.001 * (y - cy));
                assert!(!k.contains(p), "key {i} ({:?}) corner {n} {p:?}", k.label);
            }
        }
        let k = KeyGeometry::new(0.0, 0.0, 1.0, 1.0);
        assert!(k.contains((1.0, 1.0)));
        assert!(!k.contains((1.0001, 0.5)));
        assert!(!k.contains((0.5, -0.0001)));
    }

    #[test]
    fn later_keys_win_when_overlapping() {
        let json = r#"[{"x": 0, "y": 0, "w": 2}, {"x": 1, "y": 0}]"#;
        let l = PhysicalLayout::from_json(json, None).unwrap();
        assert_eq!(l.hit_test((1.5, 0.5)), Some(1));
        assert_eq!(l.hit_test((0.5, 0.5)), Some(0));
    }

    #[test]
    fn bounds_contain_every_corner() {
        let l = corne();
        let (min_x, min_y, max_x, max_y) = l.bounds();
        for k in &l.keys {
            for (x, y) in k.corners() {
                assert!(x >= min_x && x <= max_x && y >= min_y && y <= max_y, "{x},{y}");
            }
        }
        assert_eq!(min_x, 0.0);
        assert_eq!(max_x, 15.0);
        assert_eq!(min_y, -0.015);
        // The bottom is the lowest rotated thumb corner, below the 3.36 key rows.
        assert!(max_y > 4.13 && max_y < 5.0, "max_y = {max_y}");
        let empty = PhysicalLayout { name: String::new(), keys: vec![], encoders: vec![] };
        assert_eq!(empty.bounds(), (0.0, 0.0, 0.0, 0.0));
    }

    #[test]
    fn debug_svg_draws_every_key() {
        let l = corne();
        let mut labels: Vec<String> = vec![String::new(); l.keys.len()];
        labels[0] = "<&>".into();
        let svg = l.debug_svg(&labels);
        assert!(svg.starts_with("<svg"));
        assert_eq!(svg.matches("<polygon").count(), 42);
        assert!(svg.contains("&lt;&amp;&gt;"));
        assert!(svg.contains(">SPC<"), "falls back to the layout label");

        // ZMK_LAYOUT_SVG=/path/to/out.svg cargo test  -> write the plain layout
        // for a visual check.
        if let Ok(path) = std::env::var("ZMK_LAYOUT_SVG") {
            std::fs::write(&path, l.debug_svg(&[])).unwrap();
        }
    }

    // Regression tests for an independent tester's findings.

    #[test]
    fn leading_bom_is_ignored() {
        let s = format!("\u{feff}{}", CORNE);
        let l = PhysicalLayout::from_json(&s, None);
        assert!(l.is_ok(), "{l:?}");
        let l = l.unwrap();
        assert_eq!(l.name, "default_transform");
        assert_eq!(l.keys.len(), 42);
        let bare = PhysicalLayout::from_json("\u{feff}[{\"x\": 0, \"y\": 0}]", None).unwrap();
        assert_eq!(bare.keys.len(), 1);
        // Only a leading BOM: one elsewhere is still invalid JSON.
        assert!(PhysicalLayout::from_json("[\u{feff}{\"x\": 0, \"y\": 0}]", None).is_err());
    }

    #[test]
    fn unknown_layout_name_on_single_layout_is_an_error() {
        let r = PhysicalLayout::from_json(r#"{"layout":[{"x":0,"y":0}]}"#, Some("does_not_exist"));
        assert!(r.is_err(), "{r:?}");
        assert!(r.unwrap_err().message.contains("does_not_exist"));
        let r = PhysicalLayout::from_json(r#"[{"x":0,"y":0}]"#, Some("does_not_exist"));
        assert!(r.is_err(), "{r:?}");
        // Without a name both still load, named "layout".
        for json in [r#"{"layout":[{"x":0,"y":0}]}"#, r#"[{"x":0,"y":0}]"#] {
            let l = PhysicalLayout::from_json(json, None).unwrap();
            assert_eq!((l.name.as_str(), l.keys.len()), ("layout", 1));
        }
    }

    #[test]
    fn far_corners_contained() {
        let mut bad = vec![];
        for (x, y) in [(200.0f32, 300.0f32), (450.3, 499.7), (1000.1, 1000.7)] {
            for r in [7.0f32, 15.0, 30.0, -30.0, 45.0, 123.4] {
                let k = KeyGeometry { label: None, x, y, w: 1.0, h: 1.5, r, rx: 0.0, ry: 0.0 };
                for c in k.corners() {
                    if !k.contains(c) {
                        bad.push((x, y, r, c));
                    }
                }
                // The relative tolerance stays far below a visible distance.
                let (cx, cy) = k.center();
                for (n, (px, py)) in k.corners().into_iter().enumerate() {
                    let p = (cx + 1.01 * (px - cx), cy + 1.01 * (py - cy));
                    assert!(!k.contains(p), "x={x} y={y} r={r} corner {n} pushed out {p:?}");
                }
            }
        }
        assert!(bad.is_empty(), "{} corners not contained, e.g. {:?}", bad.len(), bad.first());
    }
}
