//! A short-lived desktop window. The separate shortcut helper launches this
//! mode on demand, so the editor and its renderer can both exit while idle.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures::{StreamExt as _, channel::mpsc};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keycodes::KeycodeCatalog;
use zmk_core::keymap::Binding;
use zmk_core::layout::{KeyGeometry, PhysicalLayout};
use zmk_firmware::{studio, usb::UsbIds};

use crate::keyboard::{
    KEY_GAP, KeyKind, KeyLabel, KeyboardPaint, KeyboardTransform, fill_polygon, key_outline,
    paint_layout_reference,
};
use crate::theme::{self, color};
use crate::welcome::device;

const VISIBLE: Duration = Duration::from_secs(4);
const FADE: Duration = Duration::from_millis(180);
const LOAD_TIMEOUT: Duration = Duration::from_secs(12);

fn cache_path() -> PathBuf {
    crate::settings::config_dir().join("layout-shortcut-last-seen.json")
}

#[derive(serde::Deserialize, serde::Serialize)]
struct CachedLayout {
    keyboard: UsbIds,
    snapshot: studio::Snapshot,
}

enum Update {
    Current(studio::Snapshot, Option<u32>),
    Layer(u32),
    Unavailable(String),
}

struct Layer {
    id: u32,
    name: String,
    keys: Rc<KeyboardPaint>,
}

struct Reference {
    title: String,
    note: String,
    layers: Vec<Layer>,
    active: Option<u32>,
    fading: bool,
    shortcuts: Vec<LayerShortcut>,
}

struct LayerShortcut {
    name: String,
    action: String,
    positions: Vec<usize>,
}

fn layer_shortcuts(snapshot: &studio::Snapshot, layers: &[Layer]) -> Vec<LayerShortcut> {
    let Some(base) = snapshot
        .layers
        .iter()
        .find(|layer| !layer.bindings.is_empty())
    else {
        return Vec::new();
    };
    let Some(base_keys) = layers.first().map(|layer| &layer.keys) else {
        return Vec::new();
    };
    let label = |position: usize| {
        base_keys
            .labels
            .get(position)
            .filter(|key| !key.main.is_empty() && !key.muted)
            .map(|key| key.main.clone())
            .unwrap_or_else(|| format!("Key {}", position + 1))
    };
    layers
        .iter()
        .skip(1)
        .filter_map(|layer| {
            for (position, binding) in base.bindings.iter().enumerate() {
                if binding.param1 != layer.id {
                    continue;
                }
                let Some(name) = snapshot.behaviors.get(&binding.behavior_id) else {
                    continue;
                };
                let action = match name.to_ascii_lowercase().as_str() {
                    "momentary layer" | "layer-tap" => "Hold",
                    "to layer" | "toggle layer" => "Press",
                    _ => continue,
                };
                let key = if action == "Hold" && name.eq_ignore_ascii_case("layer-tap") {
                    device::keycode(binding.param2)
                } else {
                    label(position)
                };
                return Some(LayerShortcut {
                    name: layer.name.clone(),
                    action: format!("{action} {key}"),
                    positions: vec![position],
                });
            }
            let chord = snapshot
                .layer_chords
                .iter()
                .filter(|chord| {
                    chord.layer == layer.id
                        && !chord.positions.is_empty()
                        && chord
                            .positions
                            .iter()
                            .all(|position| (*position as usize) < base_keys.layout.keys.len())
                })
                .min_by_key(|chord| chord.positions.len())?;
            let mut positions = chord
                .positions
                .iter()
                .map(|position| *position as usize)
                .collect::<Vec<_>>();
            positions.sort_unstable();
            positions.dedup();
            Some(LayerShortcut {
                name: layer.name.clone(),
                action: positions
                    .iter()
                    .map(|position| label(*position))
                    .collect::<Vec<_>>()
                    .join(" + "),
                positions,
            })
        })
        .collect()
}

impl Reference {
    fn new(snapshot: studio::Snapshot, active: Option<u32>, note: String) -> Self {
        let count = snapshot
            .layers
            .iter()
            .map(|layer| layer.bindings.len())
            .max()
            .unwrap_or(0);
        let layout = snapshot
            .layout
            .as_ref()
            .filter(|layout| {
                layout.keys.len() == count
                    && layout.keys.iter().all(|k| k.width > 0 && k.height > 0)
            })
            .map(|layout| PhysicalLayout {
                name: layout.name.clone(),
                keys: layout
                    .keys
                    .iter()
                    .map(|key| KeyGeometry {
                        label: None,
                        x: units(key.x),
                        y: units(key.y),
                        w: units(key.width),
                        h: units(key.height),
                        r: units(key.rotation),
                        rx: units(key.origin_x),
                        ry: units(key.origin_y),
                    })
                    .collect(),
                encoders: Vec::new(),
            })
            .unwrap_or_else(|| {
                let request = crate::layouts::Request {
                    ids: vec![snapshot.name.to_ascii_lowercase()],
                    key_count: count,
                    files: Vec::new(),
                };
                crate::layouts::resolve(&request, None, &crate::layouts::Cache::standard()).layout
            });
        let catalog = KeycodeCatalog::bundled();
        let layers = snapshot
            .layers
            .iter()
            .filter(|layer| !layer.bindings.is_empty())
            .collect::<Vec<_>>();
        let indices: BTreeMap<_, _> = layers
            .iter()
            .enumerate()
            .map(|(i, layer)| (layer.id, i as u32))
            .collect();
        let layers: Vec<Layer> = layers
            .into_iter()
            .enumerate()
            .map(|(i, layer)| {
                let labels: Vec<_> = layer
                    .bindings
                    .iter()
                    .map(|binding| {
                        if let Some(name) = snapshot.behaviors.get(&binding.behavior_id) {
                            let name = name.trim();
                            match name.to_ascii_lowercase().as_str() {
                                "momentary layer" | "toggle layer" | "to layer" => {
                                    let name = snapshot
                                        .layers
                                        .iter()
                                        .find(|layer| layer.id == binding.param1)
                                        .map(|layer| layer.name.trim())
                                        .filter(|name| !name.is_empty())
                                        .map(str::to_owned)
                                        .unwrap_or_else(|| format!("Layer {}", binding.param1));
                                    return KeyLabel {
                                        hint: None,
                                        main: name,
                                        muted: false,
                                        kind: KeyKind::Layer,
                                    };
                                }
                                "key press" | "transparent" | "none" | "no operation" => {}
                                _ if !name.is_empty() => {
                                    return KeyLabel {
                                        hint: None,
                                        main: name.split_whitespace().collect::<Vec<_>>().join(" "),
                                        muted: false,
                                        kind: KeyKind::Other,
                                    };
                                }
                                _ => {}
                            }
                        }
                        let text = device::binding_text(binding, &snapshot, &indices);
                        let binding = Binding::parse(&text).ok();
                        KeyLabel::for_binding(binding.as_ref(), &catalog)
                    })
                    .collect();
                let name = layer.name.trim();
                Layer {
                    id: layer.id,
                    name: if name.is_empty() {
                        format!("Layer {i}")
                    } else {
                        name.to_owned()
                    },
                    keys: Rc::new(KeyboardPaint {
                        layout: layout.clone(),
                        dimmed: labels.iter().map(|label| label.muted).collect(),
                        labels,
                        selected: None,
                        hovered: None,
                        marked: Vec::new(),
                        upper_layer: false,
                        font: font(theme::FONT),
                    }),
                }
            })
            .collect();
        let shortcuts = layer_shortcuts(&snapshot, &layers);
        Self {
            title: snapshot.name,
            note,
            layers,
            active,
            fading: false,
            shortcuts,
        }
    }

    fn close_after(delay: Duration, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay - FADE).await;
            this.update_in(cx, |overlay, _, cx| {
                if !cx.reduce_motion() {
                    overlay.fading = true;
                    cx.notify();
                }
            })
            .ok();
            cx.background_executor().timer(FADE).await;
            cx.update(|window, _| window.remove_window()).ok();
        })
        .detach();
    }

    fn layer_view(&self, layer: &Layer) -> Div {
        let paint = layer.keys.clone();
        let active = self.active == Some(layer.id);
        v_flex()
            .h_full()
            .flex_1()
            .min_w_0()
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(layer.name.clone()),
                    )
                    .when(active, |title| {
                        title.child(div().text_color(color(theme::GREEN)).child("Active"))
                    }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, cx| {
                        paint_layout_reference(bounds, &paint, active, window, cx);
                    },
                )
                .w_full()
                .flex_1(),
            )
    }

    fn shortcut_strip(&self, columns: usize) -> Div {
        let base = self.layers[0].keys.clone();
        v_flex()
            .border_t_1()
            .border_color(theme::alpha(theme::BORDER_STRONG, 0.65))
            .mt_2()
            .pt_2()
            .gap_1()
            .items_center()
            .children(self.shortcuts.chunks(columns).map(|row| {
                h_flex()
                    .w(relative(row.len() as f32 / columns as f32))
                    .items_start()
                    .gap_2()
                    .children(row.iter().map(|shortcut| {
                        let base = base.clone();
                        let positions = shortcut.positions.clone();
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .child(
                                div()
                                    .w_full()
                                    .text_center()
                                    .text_xs()
                                    .truncate()
                                    .child(shortcut.name.clone()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_center()
                                    .text_xs()
                                    .truncate()
                                    .text_color(color(theme::TEXT_SOFT))
                                    .child(shortcut.action.clone()),
                            )
                            .child(
                                canvas(
                                    |_, _, _| {},
                                    move |bounds, (), window, _| {
                                        let transform = KeyboardTransform::fit_padded(
                                            bounds,
                                            base.layout.drawing_bounds(),
                                            0.,
                                        );
                                        for (index, key) in base.layout.keys.iter().enumerate() {
                                            let tone = if positions.contains(&index) {
                                                color(theme::GREEN)
                                            } else {
                                                theme::alpha(theme::TEXT_DIM, 0.42)
                                            };
                                            fill_polygon(
                                                &key_outline(key, KEY_GAP, &transform),
                                                tone,
                                                window,
                                            );
                                        }
                                    },
                                )
                                .w(px(76.))
                                .max_w_full()
                                .h(px(23.)),
                            )
                    }))
            }))
    }
}

fn units(hundredths: i32) -> f32 {
    hundredths as f32 / 100.
}

impl Render for Reference {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let columns = if self.layers.len() <= 1 {
            1
        } else {
            2.max(self.layers.len().div_ceil(5))
        };
        let featured = self.layers.len() > columns && self.layers.len() % columns == 1;
        let (first, rest) = if featured {
            (self.layers.first(), &self.layers[1..])
        } else {
            (None, self.layers.as_slice())
        };
        let rows = (rest.len().div_ceil(columns) + usize::from(featured)).max(1);
        let strip_columns = ((window.viewport_size().width.as_f32() - 32.) / 90.)
            .floor()
            .clamp(2., 6.) as usize;
        let strip_rows = self.shortcuts.len().div_ceil(strip_columns);
        let strip_height = if strip_rows > 0 {
            14. + 59. * strip_rows as f32
        } else {
            0.
        };
        let available = (window.viewport_size().height.as_f32() - 72. - strip_height).max(40.);
        let height = (available / rows as f32).min(168.);
        let panel = v_flex()
            .size_full()
            .justify_center()
            .rounded_xl()
            .font_family(SharedString::new_static(theme::FONT))
            .text_color(color(theme::TEXT))
            .border_1()
            .border_color(theme::alpha(theme::BORDER_STRONG, 0.6))
            .bg(theme::alpha(theme::BG, 0.72))
            .p_4()
            .gap_1()
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(self.title.clone()),
                    )
                    .when(!self.note.is_empty(), |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(color(theme::TEXT_SOFT))
                                .child(self.note.clone()),
                        )
                    }),
            )
            .when_some(first, |panel, layer| {
                panel.child(
                    h_flex()
                        .w_full()
                        .h(px(height))
                        .justify_center()
                        .child(h_flex().w_2_3().h_full().child(self.layer_view(layer))),
                )
            })
            .children(rest.chunks(columns).map(|row| {
                h_flex()
                    .w_full()
                    .h(px(height))
                    .gap_3()
                    .children(row.iter().map(|layer| self.layer_view(layer)))
                    .children((row.len()..columns).map(|_| div().flex_1()))
            }))
            .when(strip_rows > 0, |panel| {
                panel.child(self.shortcut_strip(strip_columns))
            });
        if self.fading {
            panel
                .with_animation("layout-fade", Animation::new(FADE), |panel, progress| {
                    panel.opacity(1. - progress)
                })
                .into_any_element()
        } else {
            panel.into_any_element()
        }
    }
}

pub fn show() {
    let dir = crate::settings::config_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(lock) = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("layout-overlay.lock"))
    else {
        return;
    };
    if lock.try_lock().is_err() {
        return;
    }
    let ids = crate::layout_shortcut::keyboard_ids();
    let (sender, mut updates) = mpsc::unbounded();
    let cache = cache_path();
    std::thread::spawn(move || {
        let error = studio::watch_layout(
            &ids,
            VISIBLE - Duration::from_millis(100),
            |snapshot, active| {
                let cached = CachedLayout {
                    keyboard: ids.clone(),
                    snapshot,
                };
                if let Ok(bytes) = serde_json::to_vec(&cached) {
                    let _ = crate::debug_state::write_atomic(&cache, &bytes);
                }
                let _ = sender.unbounded_send(Update::Current(cached.snapshot, active));
            },
            |layer| {
                let _ = sender.unbounded_send(Update::Layer(layer));
            },
        );
        if let Err(error) = error {
            let _ = sender.unbounded_send(Update::Unavailable(error.message));
        }
    });

    let app = gpui_kit::application().with_quit_mode(QuitMode::LastWindowClosed);
    #[cfg(target_os = "macos")]
    let app = app.with_windowing(WindowingRequest::Headless);
    app.run(move |cx| {
        theme::load_font(cx);
        let display = cx.primary_display();
        let extent = display
            .as_ref()
            .map(|display| display.visible_bounds().size)
            .unwrap_or_else(|| size(px(1100.), px(720.)));
        let dimensions = size(
            px(930.).min(extent.width - px(36.)),
            px(570.).min(extent.height - px(36.)),
        );
        let display_id = display.map(|display| display.id());
        let options = WindowOptions {
            titlebar: None,
            focus: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            display_id,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                display_id, dimensions, cx,
            ))),
            ..Default::default()
        };
        if let Err(error) = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                Reference::close_after(LOAD_TIMEOUT, window, cx);
                cx.spawn_in(window, async move |this, cx| {
                    let mut has_current = false;
                    while let Some(update) = updates.next().await {
                        let cached = if matches!(update, Update::Unavailable(_)) && !has_current {
                            std::fs::read(cache_path())
                                .ok()
                                .and_then(|bytes| {
                                    serde_json::from_slice::<CachedLayout>(&bytes).ok()
                                })
                                .filter(|cached| {
                                    cached.keyboard == crate::layout_shortcut::keyboard_ids()
                                })
                        } else {
                            None
                        };
                        this.update_in(cx, |overlay, window, cx| {
                            match update {
                                Update::Current(snapshot, layer) => {
                                    has_current = true;
                                    *overlay = Reference::new(snapshot, layer, String::new());
                                    Reference::close_after(VISIBLE, window, cx);
                                }
                                Update::Layer(id) => overlay.active = Some(id),
                                Update::Unavailable(message) if !has_current => {
                                    if let Some(cached) = cached {
                                        *overlay = Reference::new(
                                            cached.snapshot,
                                            None,
                                            "Last seen".into(),
                                        );
                                    } else {
                                        overlay.note = message
                                            .split(" You can open its config")
                                            .next()
                                            .unwrap_or(&message)
                                            .into();
                                    }
                                    Reference::close_after(VISIBLE, window, cx);
                                }
                                Update::Unavailable(_) => overlay.active = None,
                            }
                            cx.notify();
                        })
                        .ok();
                    }
                })
                .detach();
                Reference {
                    title: "Keyboard layout".into(),
                    note: "Reading the keyboard…".into(),
                    layers: Vec::new(),
                    active: None,
                    fading: false,
                    shortcuts: Vec::new(),
                }
            })
        }) {
            eprintln!("Couldn't show the layout: {error}");
            cx.quit();
        }
    });
}
