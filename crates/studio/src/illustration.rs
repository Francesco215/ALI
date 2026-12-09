//! Product-style drawings of the keyboard, made from its real layout: the
//! half being updated in its case, with the controller, USB cable and reset
//! button, animated to show what is happening or what to do. Also a static
//! picture of the whole keyboard for the welcome screen.

use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;
use zmk_core::layout::{KeyGeometry, PhysicalLayout};

use crate::keyboard::{KEY_GAP, KeyboardTransform, fill_polygon, key_outline};
use crate::theme::{self, color};

fn accent() -> Hsla {
    color(theme::BLUE)
}
fn good() -> Hsla {
    color(theme::GREEN)
}
fn bad() -> Hsla {
    color(theme::RED)
}
fn case_fill() -> Hsla {
    color(theme::BG_DARK)
}
fn case_edge() -> Hsla {
    color(theme::BORDER)
}
fn key_fill() -> Hsla {
    color(theme::SURFACE)
}
fn key_edge() -> Hsla {
    color(theme::BORDER_STRONG)
}
fn board_fill() -> Hsla {
    color(0x101119)
}

/// Which part of the keyboard to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Left,
    Right,
    /// A one-piece keyboard (or a dongle setup: drawn whole).
    Whole,
}

impl Part {
    /// The part a build target is for, by its shield name: `corne_left` is
    /// the left half, `corne_right` the right, anything else (a one-piece
    /// keyboard, a dongle) the whole.
    pub fn of_target(target: &str) -> Part {
        let name = target.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
        if name.ends_with("_left") {
            Part::Left
        } else if name.ends_with("_right") {
            Part::Right
        } else {
            Part::Whole
        }
    }
}

/// What the drawing shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scene {
    /// The one-time download.
    Download,
    /// Building; `Some(fraction)` when the progress is known.
    Preparing(Option<f32>),
    /// The cable goes in, again and again.
    Connect,
    /// The controller pulses as the keyboard restarts.
    Restarting,
    /// The reset button ripples twice, again and again.
    PressReset,
    /// Data flows across the keys.
    Installing,
    /// A check mark.
    Done,
    /// An exclamation mark.
    Failed,
}

impl Scene {
    fn index(self) -> usize {
        match self {
            Scene::Download => 0,
            Scene::Preparing(_) => 1,
            Scene::Connect => 2,
            Scene::Restarting => 3,
            Scene::PressReset => 4,
            Scene::Installing => 5,
            Scene::Done => 6,
            Scene::Failed => 7,
        }
    }

    fn animation(self) -> Animation {
        match self {
            Scene::Done | Scene::Failed => {
                Animation::new(Duration::from_millis(700)).with_easing(ease_out_quint())
            }
            Scene::Connect | Scene::PressReset => Animation::new(Duration::from_millis(2200)).repeat(),
            Scene::Restarting | Scene::Download => Animation::new(Duration::from_millis(1400)).repeat(),
            Scene::Preparing(_) | Scene::Installing => Animation::new(Duration::from_millis(1600)).repeat(),
        }
    }

    /// The cable is drawn plugged in.
    fn plugged(self) -> bool {
        matches!(self, Scene::Restarting | Scene::PressReset | Scene::Installing | Scene::Done)
    }
}

/// The geometry of a drawing, in key units.
pub struct Art {
    keys: Vec<KeyGeometry>,
    /// The controller board (x0, y0, x1, y1), on the inner top of a half.
    controller: (f32, f32, f32, f32),
    /// The case around keys and controller (x0, y0, x1, y1): the area the
    /// drawing fits in.
    case: (f32, f32, f32, f32),
    /// The cases drawn: one, or one per half of a split keyboard.
    cases: Vec<(f32, f32, f32, f32)>,
    show_controller: bool,
}

impl Art {
    pub fn new(layout: &PhysicalLayout, part: Part) -> Art {
        let (min_x, _, max_x, _) = layout.bounds();
        let mid = (min_x + max_x) / 2.0;
        let keys: Vec<KeyGeometry> = layout
            .keys
            .iter()
            .filter(|k| match part {
                Part::Left => k.center().0 < mid,
                Part::Right => k.center().0 >= mid,
                Part::Whole => true,
            })
            .cloned()
            .collect();
        let corners: Vec<(f32, f32)> = keys.iter().flat_map(|k| k.corners()).collect();
        let bx0 = corners.iter().map(|p| p.0).fold(f32::MAX, f32::min);
        let by0 = corners.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        let bx1 = corners.iter().map(|p| p.0).fold(f32::MIN, f32::max);
        let by1 = corners.iter().map(|p| p.1).fold(f32::MIN, f32::max);
        // The main grid's inner column (unrotated keys); the controller
        // sits beside it, at the top, as on a Corne.
        let grid = keys.iter().filter(|k| k.r == 0.0);
        let controller = match part {
            Part::Left => {
                let inner = grid.map(|k| k.x + k.w).fold(bx0, f32::max);
                (inner + 0.15, by0 + 0.1, inner + 1.05, by0 + 1.85)
            }
            Part::Right => {
                let inner = grid.map(|k| k.x).fold(bx1, f32::min);
                (inner - 1.05, by0 + 0.1, inner - 0.15, by0 + 1.85)
            }
            Part::Whole => {
                let c = (bx0 + bx1) / 2.0;
                (c - 0.45, by0 - 1.9, c + 0.45, by0 - 0.15)
            }
        };
        let pad = 0.3;
        let case = (
            bx0.min(controller.0) - pad,
            by0.min(controller.1) - pad,
            bx1.max(controller.2) + pad,
            by1.max(controller.3) + pad,
        );
        Art { keys, controller, case, cases: vec![case], show_controller: part != Part::Whole }
    }

    /// The whole keyboard, as a picture: no controller or cable. A split
    /// keyboard (over half a key between its halves) gets two cases.
    pub fn picture(layout: &PhysicalLayout) -> Art {
        let mut art = Art::new(layout, Part::Whole);
        art.show_controller = false;
        let (min_x, min_y, max_x, max_y) = layout.bounds();
        let pad = 0.3;
        art.case = (min_x - pad, min_y - pad, max_x + pad, max_y + pad);
        let bbox = |keys: &[&KeyGeometry]| {
            let c: Vec<(f32, f32)> = keys.iter().flat_map(|k| k.corners()).collect();
            (
                c.iter().map(|p| p.0).fold(f32::MAX, f32::min) - pad,
                c.iter().map(|p| p.1).fold(f32::MAX, f32::min) - pad,
                c.iter().map(|p| p.0).fold(f32::MIN, f32::max) + pad,
                c.iter().map(|p| p.1).fold(f32::MIN, f32::max) + pad,
            )
        };
        let mid = (min_x + max_x) / 2.0;
        let (left, right): (Vec<&KeyGeometry>, Vec<&KeyGeometry>) =
            layout.keys.iter().partition(|k| k.center().0 < mid);
        art.cases = if left.is_empty() || right.is_empty() {
            vec![art.case]
        } else {
            let (l, r) = (bbox(&left), bbox(&right));
            // The halves' own gap (before padding) is over half a key.
            if r.0 - l.2 + 2.0 * pad > 0.5 { vec![l, r] } else { vec![art.case] }
        };
        art
    }
}

/// An animated drawing of `scene` that fills its container.
pub fn illustration(art: Rc<Art>, scene: Scene) -> AnyElement {
    div()
        .size_full()
        .with_animation(("illustration", scene.index()), scene.animation(), move |d, t| {
            let art = art.clone();
            d.child(canvas(|_, _, _| {}, move |bounds, _, window, _| paint_scene(bounds, &art, scene, t, window)).size_full())
        })
        .into_any_element()
}

/// A fixed frame for the setup card, including the USB cable and port.
pub fn connection_picture(art: Rc<Art>, connected: bool) -> impl IntoElement {
    canvas(|_, _, _| {}, move |bounds, _, window, _| {
        paint_scene(bounds, &art, Scene::Connect, if connected { 0.65 } else { 0.0 }, window);
    })
    .size_full()
}

/// A still drawing of the keyboard (`Art::picture`).
pub fn picture(art: Rc<Art>, w: f32, h: f32, highlight: bool) -> AnyElement {
    canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let t = KeyboardTransform::fit_padded(bounds, art.case, 2.0);
        paint_case(&art, &t, window);
        for key in &art.keys {
            paint_key(key, &t, if highlight { accent().opacity(0.22) } else { key_fill() }, window);
        }
    })
    .w(px(w))
    .h(px(h))
    .into_any_element()
}

/// Room above the case for the cable.
const CABLE_ROOM: f32 = 40.0;

fn paint_scene(bounds: Bounds<Pixels>, art: &Art, scene: Scene, t: f32, window: &mut Window) {
    let room = if art.show_controller && (scene.plugged() || matches!(scene, Scene::Connect | Scene::Download)) {
        CABLE_ROOM.min(bounds.size.height.as_f32() * 0.25)
    } else {
        8.0
    };
    let inner = Bounds::new(
        point(bounds.origin.x, bounds.origin.y + px(room)),
        size(bounds.size.width, (bounds.size.height - px(room + 6.0)).max(px(1.0))),
    );
    let tr = KeyboardTransform::fit_padded(inner, art.case, 2.0);
    let u = tr.scale();
    let at = |p: (f32, f32)| {
        let (x, y) = tr.to_px(p);
        point(px(x), px(y))
    };

    paint_case(art, &tr, window);

    // Keys: lit by the scene.
    let n = art.keys.len().max(1);
    let mut order: Vec<usize> = (0..art.keys.len()).collect();
    order.sort_by(|&a, &b| art.keys[a].center().0.total_cmp(&art.keys[b].center().0));
    let (cx0, _, cx1, _) = art.case;
    for (rank, &i) in order.iter().enumerate() {
        let key = &art.keys[i];
        let x = (key.center().0 - cx0) / (cx1 - cx0).max(1e-3);
        let fill = match scene {
            Scene::Preparing(Some(p)) => {
                let lit = (rank as f32 + 0.5) / n as f32 <= p;
                if lit { mix(key_fill(), accent(), 0.45) } else { key_fill() }
            }
            Scene::Preparing(None) | Scene::Installing => {
                // A soft band of light sweeping across.
                let band = (1.0 - ((x - (t * 1.6 - 0.3)).abs() / 0.22)).clamp(0.0, 1.0);
                mix(key_fill(), accent(), 0.55 * band)
            }
            Scene::Done => mix(key_fill(), good(), 0.35 * t),
            Scene::Failed | Scene::Download => key_fill().opacity(0.55),
            _ => key_fill(),
        };
        paint_key(key, &tr, fill, window);
    }

    if !art.show_controller {
        paint_badge(art, &tr, scene, t, window);
        return;
    }

    // The controller board, with its USB port on the top edge.
    let (x0, y0, x1, y1) = art.controller;
    let glow = match scene {
        Scene::Restarting => 0.25 + 0.55 * (0.5 - 0.5 * (t * TAU).cos()),
        Scene::Installing => 0.5,
        _ => 0.0,
    };
    let board = Bounds::from_corners(at((x0, y0)), at((x1, y1)));
    window.paint_quad(quad(
        board,
        px(0.08 * u),
        mix(board_fill(), accent(), glow * 0.6),
        px(1.0),
        mix(case_edge(), accent(), glow),
        BorderStyle::default(),
    ));
    let cx = (x0 + x1) / 2.0;
    let port = Bounds::from_corners(at((cx - 0.2, y0 - 0.08)), at((cx + 0.2, y0 + 0.06)));
    let port_color = if scene.plugged() || scene == Scene::Connect && t > 0.55 { accent() } else { key_edge() };
    window.paint_quad(quad(port, px(0.05 * u), port_color, px(0.0), transparent_black(), BorderStyle::default()));

    // Restarting: a ring spreads from the controller.
    if scene == Scene::Restarting {
        let c = at((cx, (y0 + y1) / 2.0));
        ring(window, c, px(0.5 * u + 1.4 * u * t), accent().opacity(0.7 * (1.0 - t)), 2.0);
    }

    // The cable: plugs in (Connect), or stays in.
    let plug_y = match scene {
        Scene::Connect => {
            let p = (t / 0.55).min(1.0);
            let eased = 1.0 - (1.0 - p).powi(3);
            -1.0 + eased
        }
        _ if scene.plugged() => 0.0,
        _ => f32::NAN,
    };
    if !plug_y.is_nan() {
        let alpha = if scene == Scene::Connect && t > 0.85 { (1.0 - t) / 0.15 } else { 1.0 };
        let top = y0 - 0.08 + plug_y * 0.9;
        let plug = Bounds::from_corners(at((cx - 0.24, top - 0.62)), at((cx + 0.24, top)));
        let cable_x = at((cx, 0.0)).x;
        let mut path = PathBuilder::stroke(px(0.16 * u));
        path.move_to(point(cable_x, bounds.origin.y));
        path.line_to(point(cable_x, plug.origin.y + px(2.0)));
        if let Ok(p) = path.build() {
            window.paint_path(p, hsla(0., 0., 0.62, alpha));
        }
        window.paint_quad(quad(
            plug,
            px(0.1 * u),
            hsla(0., 0., 0.78, alpha),
            px(0.0),
            transparent_black(),
            BorderStyle::default(),
        ));
        // The metal tip.
        let tip = Bounds::from_corners(at((cx - 0.16, top - 0.02)), at((cx + 0.16, top + 0.1)));
        window.paint_quad(quad(
            tip,
            px(0.04 * u),
            hsla(0., 0., 0.55, alpha),
            px(0.0),
            transparent_black(),
            BorderStyle::default(),
        ));
    }

    // The reset button, just below the controller.
    let button = (cx, y1 + 0.32);
    let c = at(button);
    let r = 0.13 * u;
    let pressing = scene == Scene::PressReset;
    window.paint_quad(quad(
        Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(2.0 * r), px(2.0 * r))),
        px(r),
        if pressing { accent() } else { key_edge() },
        px(0.0),
        transparent_black(),
        BorderStyle::default(),
    ));
    if pressing {
        // Two taps: two rings, a moment apart.
        for start in [0.0f32, 0.2] {
            let p = (t - start) / 0.4;
            if (0.0..1.0).contains(&p) {
                ring(window, c, px(r + 0.8 * u * p), accent().opacity(1.0 - p), 2.0);
            }
        }
    }

    // Download: an arrow drops toward the board.
    if scene == Scene::Download {
        let bob = 0.18 * (t * TAU).sin();
        let tip = at((cx, y0 - 0.25 + bob));
        let tail = at((cx, y0 - 1.35 + bob));
        let mut path = PathBuilder::stroke(px(0.13 * u));
        path.move_to(tail);
        path.line_to(tip);
        path.move_to(point(tip.x - px(0.32 * u), tip.y - px(0.32 * u)));
        path.line_to(tip);
        path.line_to(point(tip.x + px(0.32 * u), tip.y - px(0.32 * u)));
        if let Ok(p) = path.build() {
            window.paint_path(p, accent());
        }
    }

    paint_badge(art, &tr, scene, t, window);
}

/// Done: a green check; failed: a red "!". Large, over the middle of the
/// keys.
fn paint_badge(art: &Art, tr: &KeyboardTransform, scene: Scene, t: f32, window: &mut Window) {
    let color = match scene {
        Scene::Done => good(),
        Scene::Failed => bad(),
        _ => return,
    };
    let n = art.keys.len().max(1) as f32;
    let (sx, sy) = art.keys.iter().map(|k| k.center()).fold((0.0, 0.0), |(x, y), c| (x + c.0, y + c.1));
    let (bx, by) = tr.to_px((sx / n, sy / n));
    let size_px = (tr.scale() * 1.15).min(34.0);
    let r = size_px * t.clamp(0.0, 1.0);
    if r < 1.0 {
        return;
    }
    let c = point(px(bx), px(by));
    window.paint_quad(quad(
        Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(2.0 * r), px(2.0 * r))),
        px(r),
        color,
        px(4.0),
        case_fill(),
        BorderStyle::default(),
    ));
    let s = r / 26.0;
    let at = |dx: f32, dy: f32| point(c.x + px(dx * s), c.y + px(dy * s));
    let mut path = PathBuilder::stroke(px(4.0 * s));
    if scene == Scene::Done {
        path.move_to(at(-10.0, 1.0));
        path.line_to(at(-3.0, 8.0));
        path.line_to(at(11.0, -7.0));
    } else {
        path.move_to(at(0.0, -11.0));
        path.line_to(at(0.0, 3.0));
        path.move_to(at(0.0, 8.0));
        path.line_to(at(0.0, 10.0));
    }
    if let Ok(p) = path.build() {
        window.paint_path(p, hsla(0., 0., 0.08, 1.0));
    }
}

fn paint_case(art: &Art, tr: &KeyboardTransform, window: &mut Window) {
    for &(x0, y0, x1, y1) in &art.cases {
        let (ax, ay) = tr.to_px((x0, y0));
        let (bx, by) = tr.to_px((x1, y1));
        window.paint_quad(quad(
            Bounds::from_corners(point(px(ax), px(ay)), point(px(bx), px(by))),
            px(0.35 * tr.scale()),
            case_fill(),
            px(1.0),
            case_edge(),
            BorderStyle::default(),
        ));
    }
}

fn paint_key(key: &KeyGeometry, tr: &KeyboardTransform, fill: Hsla, window: &mut Window) {
    fill_polygon(&key_outline(key, KEY_GAP, tr), key_edge(), window);
    fill_polygon(&key_outline(key, KEY_GAP + 1.0 / tr.scale(), tr), fill, window);
}

fn ring(window: &mut Window, c: Point<Pixels>, r: Pixels, color: Hsla, width: f32) {
    window.paint_quad(quad(
        Bounds::new(point(c.x - r, c.y - r), size(r * 2.0, r * 2.0)),
        r,
        transparent_black(),
        px(width),
        color,
        BorderStyle::default(),
    ));
}

fn mix(a: Hsla, b: Hsla, f: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let f = f.clamp(0.0, 1.0);
    Rgba {
        r: a.r + (b.r - a.r) * f,
        g: a.g + (b.g - a.g) * f,
        b: a.b + (b.b - a.b) * f,
        a: a.a + (b.a - a.a) * f,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::{Art, Part};
    use zmk_core::layout::PhysicalLayout;

    #[test]
    fn the_part_follows_the_shield_name() {
        assert_eq!(Part::of_target("corne_left nice_view_adapter nice_view"), Part::Left);
        assert_eq!(Part::of_target("Corne_Right"), Part::Right);
        assert_eq!(Part::of_target("planck_rev6"), Part::Whole);
        assert_eq!(Part::of_target("corne_dongle"), Part::Whole);
        assert_eq!(Part::of_target(""), Part::Whole);
    }

    fn corne() -> PhysicalLayout {
        let json = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/corne-layout.json"));
        PhysicalLayout::from_json(json, None).unwrap()
    }

    #[test]
    fn halves_split_the_keys_and_place_the_controller_inside() {
        let layout = corne();
        let (left, right) = (Art::new(&layout, Part::Left), Art::new(&layout, Part::Right));
        assert_eq!(left.keys.len() + right.keys.len(), layout.keys.len());
        assert_eq!(left.keys.len(), right.keys.len());
        // The left half's controller is on its right (inner) side.
        let left_grid_max = left.keys.iter().filter(|k| k.r == 0.0).map(|k| k.x + k.w).fold(0.0, f32::max);
        assert!(left.controller.0 > left_grid_max);
        let right_grid_min = right.keys.iter().filter(|k| k.r == 0.0).map(|k| k.x).fold(f32::MAX, f32::min);
        assert!(right.controller.2 < right_grid_min);
        // The case holds the controller.
        assert!(left.case.2 >= left.controller.2 && left.case.1 <= left.controller.1);
        // The Corne is split: two cases in the picture.
        assert_eq!(Art::picture(&layout).cases.len(), 2);
    }
}
