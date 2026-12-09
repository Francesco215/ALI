//! The first-launch mark: two fixed bitmap wings over a quiet field of moving type.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::keyboard::fill_polygon;
use crate::theme::{self, color};

// The two stepped feathers of the left wing, in percentages of its bounds.
// Mirroring these points leaves the same gap as the approved split-keyboard mark.
const FEATHERS: [&[(u8, u8)]; 2] = [
    &[(0, 9), (52, 9), (52, 24), (71, 24), (71, 39), (87, 39), (87, 54),
      (100, 54), (100, 80), (85, 80), (85, 69), (72, 69), (72, 54), (56, 54),
      (56, 38), (21, 38), (21, 24), (8, 24), (8, 17), (0, 17)],
    &[(27, 49), (51, 49), (51, 65), (66, 65), (66, 80), (80, 80), (80, 94),
      (62, 94), (62, 86), (48, 86), (48, 72), (34, 72), (34, 60), (27, 60)],
];

pub(super) fn artwork(frame: u8) -> Div {
    let wings = canvas(|_, _, _| {}, |bounds, _, window, _| {
        let wing_width = bounds.size.width * 0.475;
        for side in [0, 1] {
            for feather in FEATHERS {
                let points: Vec<_> = feather.iter().map(|&(x, y)| {
                    let inset = wing_width * (f32::from(x) / 100.);
                    let x = if side == 0 { inset } else { bounds.size.width - inset };
                    bounds.origin + point(x, bounds.size.height * (f32::from(y) / 100.))
                }).collect();
                fill_polygon(&points, color(theme::PURPLE), window);
            }
        }
    }).w(px(223.)).max_w_full().h(px(80.));
    let name = h_flex().text_size(px(27.)).font_weight(FontWeight::BOLD)
        .text_color(color(theme::TEXT)).child("ALI")
        .child(div().text_color(color(theme::PURPLE)).child("_"));
    v_flex().flex_1().min_h_0().relative().overflow_hidden().items_center().justify_center()
        .child(canvas(|_, _, _| {}, move |bounds, _, window, cx| {
            paint_field(bounds, usize::from(frame), window, cx);
        }).absolute().inset_0().size_full())
        .child(v_flex().items_center().gap(px(19.)).child(wings).child(name))
}

fn paint_field(bounds: Bounds<Pixels>, frame: usize, window: &mut Window, cx: &mut App) {
    const COLS: usize = 105;
    const ROWS: usize = 19;
    let origin = bounds.center() - point(px(COLS as f32 * 3.6), px(ROWS as f32 * 7.));
    let [dot, dash, trace_dot, trace_dash, spark, scan_dot, scan_bar] = [
        (".", theme::TEXT_DIM, 0.6), ("-", theme::TEXT_DIM, 0.6),
        (".", theme::PURPLE, 0.65), ("-", theme::PURPLE, 0.65), ("+", theme::AMBER, 1.),
        (".", theme::CYAN, 0.5), ("|", theme::CYAN, 0.5),
    ].map(|(glyph, tone, opacity)| {
        let run = TextRun {
            len: 1, font: font(theme::FONT), color: color(tone).opacity(opacity),
            background_color: None, underline: None, strikethrough: None,
        };
        window.text_system().shape_line(glyph.into(), px(12.), &[run], None)
    });
    let mut field = [[None; COLS]; ROWS];
    for (y, row) in field.iter_mut().enumerate() {
        for x in 0..COLS {
            let seed = (x * 53 + y * 79 + x * y * 7) % 191;
            if seed < 9 {
                let column = (x + frame / (6 + y % 5)) % COLS;
                row[column] = Some(if seed < 2 { &dash } else { &dot });
            }
        }
    }
    for trace in 0..3 {
        for x in 0..COLS {
            let phase = x as i32 - frame as i32 + trace * 11;
            let y = ((5 + trace * 4) as f32 + 1.4 * (phase as f32 / 8.).sin()).round() as usize;
            if phase % 31 == 0 {
                field[y][x] = Some(&spark);
            } else if phase % 7 == 0 {
                field[y][x] = Some(&trace_dash);
            } else if phase % 3 == 0 {
                field[y][x] = Some(&trace_dot);
            }
        }
    }
    for (i, x) in [15, 30, 75, 88].into_iter().enumerate() {
        let y = 2 + (frame / 2 + i * 6) % 14;
        field[y - 1][x] = Some(&scan_dot);
        field[y][x] = Some(&scan_bar);
        if i % 2 == 0 {
            field[y + 1][x] = Some(&scan_bar);
        }
    }
    for (y, row) in field.iter().enumerate() {
        for (x, cell) in row.iter().enumerate() {
            // Leave room for both the wings and the word below.
            if x.abs_diff(COLS / 2) < 17 && (4..=13).contains(&y) { continue; }
            if let Some(glyph) = cell {
                let at = origin + point(px(x as f32 * 7.2), px(y as f32 * 14.));
                let _ = glyph.paint(at, px(14.), TextAlign::Left, None, window, cx);
            }
        }
    }
}
