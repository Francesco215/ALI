//! The keymap's Git graph and inline revision preview.

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keymap::Keymap;
use zmk_firmware::git::{self, Commit, HistoryCommit};

use super::{Studio, UndoEntry};
use crate::firmware::{BuildState, ago};
use crate::theme::{self, color};
use crate::tui;

const ROW_HEIGHT: Rems = rems(2.25);
const GRAPH_COLORS: [u32; 4] = [theme::BLUE, theme::PURPLE, theme::CYAN, theme::AMBER];

pub(super) struct HistoryRow {
    revision: HistoryCommit,
    lane: usize,
    incoming: bool,
    passing: Vec<usize>,
    outgoing: Vec<usize>,
}

fn graph(revisions: Vec<HistoryCommit>) -> Vec<HistoryRow> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    revisions
        .into_iter()
        .map(|revision| {
            let existing = lanes
                .iter()
                .position(|lane| lane.as_deref() == Some(&revision.commit().hash));
            let lane = existing.unwrap_or_else(|| vacant_lane(&mut lanes));
            let passing = lanes
                .iter()
                .enumerate()
                .filter_map(|(ix, hash)| (ix != lane && hash.is_some()).then_some(ix))
                .collect();
            lanes[lane] = None;
            // Keep the first parent on the commit's lane if it isn't already visible.
            let outgoing = revision
                .parents()
                .iter()
                .enumerate()
                .map(|(ix, parent)| {
                    if let Some(other) = lanes.iter().position(|slot| slot.as_ref() == Some(parent))
                    {
                        return other;
                    }
                    let slot = if ix == 0 {
                        lane
                    } else {
                        vacant_lane(&mut lanes)
                    };
                    lanes[slot] = Some(parent.clone());
                    slot
                })
                .collect();
            HistoryRow {
                revision,
                lane,
                incoming: existing.is_some(),
                passing,
                outgoing,
            }
        })
        .collect()
}

fn vacant_lane(lanes: &mut Vec<Option<String>>) -> usize {
    if let Some(ix) = lanes.iter().position(Option::is_none) {
        return ix;
    }
    lanes.push(None);
    lanes.len() - 1
}

impl HistoryRow {
    pub(super) fn commit(&self) -> &Commit {
        self.revision.commit()
    }

    fn graph_element(&self, pitch: f32, width: Rems, selected: bool) -> impl IntoElement {
        let lane = self.lane;
        let incoming = self.incoming;
        let passing = self.passing.clone();
        let outgoing = self.outgoing.clone();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let rem = window.rem_size();
                let x = |lane| bounds.origin.x + rem * (0.6875 + lane as f32 * pitch);
                let top = bounds.origin.y;
                let row_height = ROW_HEIGHT.to_pixels(rem);
                let middle = top + row_height / 2.;
                let bottom = bounds.bottom();
                let bend = bottom.min(top + row_height + rem * 0.1875);
                let lane_color = |ix: usize| color(GRAPH_COLORS[ix % GRAPH_COLORS.len()]);
                let mut line = |from: usize, to: usize, start, end| {
                    let mut path = PathBuilder::stroke(px(1.5));
                    path.move_to(point(x(from), start));
                    if from != to {
                        let half = (bend - start) / 2.;
                        path.cubic_bezier_to(
                            point(x(to), bend),
                            point(x(from), start + half),
                            point(x(to), bend - half),
                        );
                    }
                    path.line_to(point(x(to), end));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, lane_color(to));
                    }
                };
                for &ix in &passing {
                    line(ix, ix, top, bottom);
                }
                if incoming {
                    line(lane, lane, top, middle);
                }
                for &parent in &outgoing {
                    line(lane, parent, middle, bottom);
                }
                let radius = px(if selected { 4.5 } else { 3.5 });
                let node = Bounds::new(
                    point(x(lane) - radius, middle - radius),
                    size(radius * 2., radius * 2.),
                );
                let tone = lane_color(lane);
                window.paint_quad(quad(
                    node,
                    radius,
                    if selected || outgoing.len() > 1 {
                        tone
                    } else {
                        color(theme::BG)
                    },
                    px(1.5),
                    tone,
                    BorderStyle::default(),
                ));
            },
        )
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(width)
    }
}

impl Studio {
    pub(super) fn toggle_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.history_open {
            self.history_open = false;
            self.focus_editor(window, cx);
        } else {
            self.open_history();
            window.focus(&self.history_focus, cx);
        }
        cx.notify();
    }

    pub(super) fn open_history(&mut self) {
        if !self.history_open {
            self.history_open = true;
            self.history_selected = 0;
            self.reload_history_github();
            self.reload_history();
            self.history_scroll.scroll_to_item(0);
        }
    }

    pub(super) fn reload_history(&mut self) {
        let revisions = self
            .repository
            .as_ref()
            .and_then(|repo| git::history(repo, &self.path, 50).ok())
            .unwrap_or_default();
        self.history = graph(revisions);
        self.select_history(
            self.history_selected
                .min(self.history.len().saturating_sub(1)),
        );
    }

    fn select_history(&mut self, ix: usize) {
        self.history_selected = ix;
        self.history_diff = self
            .history
            .get(ix)
            .and_then(|row| {
                git::diff_lines(
                    self.repository.as_ref()?,
                    &row.revision.commit().hash,
                    &self.path,
                )
                .ok()
            })
            .unwrap_or_default()
            .into_iter()
            .map(|line| {
                let (sign, rest) = line.split_at(1);
                format!(
                    "{sign} {}",
                    rest.split_whitespace().collect::<Vec<_>>().join(" ")
                )
            })
            .collect();
    }

    pub(super) fn move_history_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let ix = self
            .history_selected
            .saturating_add_signed(delta)
            .min(self.history.len().saturating_sub(1));
        if ix != self.history_selected {
            self.select_history(ix);
            self.history_scroll.scroll_to_item(ix);
            cx.notify();
        }
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        if !self.repository_ready(cx) {
            return None;
        }
        let commit = self
            .history
            .get(self.history_selected)?
            .revision
            .commit()
            .clone();
        let loaded = git::show_file(self.repository.as_ref()?, &commit.hash, &self.path).and_then(
            |source| Keymap::parse(&source).map_err(|e| zmk_firmware::Error::new(e.message)),
        );
        match loaded {
            Ok(keymap) => {
                if keymap.source() != self.keymap.source() {
                    self.undo.push(UndoEntry {
                        source: self.keymap.source().to_string(),
                        layer: self.layer,
                        key: Some(self.selected.unwrap_or(0)),
                    });
                    self.keymap = keymap;
                    if self.layer >= self.keymap.layers().len() {
                        self.layer = 0;
                    }
                    self.editor = None;
                    self.focus_editor(window, cx);
                }
                self.say(
                    format!(
                        "Restored {} (\"{}\"): save to keep it",
                        commit.short, commit.subject
                    ),
                    cx,
                );
                Some(format!("Restore {}: {}", commit.short, commit.subject))
            }
            Err(error) => {
                self.say(format!("Cannot restore {}: {error}", commit.short), cx);
                None
            }
        }
    }

    fn render_history_detail(&self, short: &str, gutter: Rems, cx: &mut Context<Self>) -> Div {
        let on_keyboard = self
            .fw
            .on_keyboard
            .as_ref()
            .and_then(|flash| flash.commit.as_deref())
            == Some(short);
        let built =
            matches!(&self.fw.build, BuildState::Done { commit: Some(hash), .. } if hash == short);
        v_flex()
            .pl(gutter)
            .pr_2p5()
            .pt_1()
            .pb_2()
            .gap_1()
            .text_xs()
            .child(
                h_flex()
                    .gap_2()
                    .text_color(color(theme::TEXT_DIM))
                    .child(short.to_owned())
                    .when(on_keyboard, |row| {
                        row.child(div().text_color(color(theme::GREEN)).child("● on keyboard"))
                    })
                    .when(built && !on_keyboard, |row| {
                        row.child(div().text_color(color(theme::BLUE)).child("● built"))
                    }),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .bg(color(theme::BG_DARK))
                    .px_1p5()
                    .py_1()
                    .text_sm()
                    .when(self.history_diff.is_empty(), |diff| {
                        diff.child(
                            div()
                                .text_color(color(theme::TEXT_DIM))
                                .child("No changed lines"),
                        )
                    })
                    .children(self.history_diff.iter().take(12).map(|line| {
                        let tone = if line.starts_with('-') {
                            theme::RED
                        } else {
                            theme::GREEN
                        };
                        div()
                            .whitespace_normal()
                            .text_color(color(tone))
                            .child(line.clone())
                    })),
            )
            .when(self.git_operation.is_none(), |detail| {
                detail.child(
                    h_flex()
                        .gap_3()
                        .child(
                            tui::button("history-restore")
                                .text()
                                .small()
                                .label("Restore")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.restore(window, cx);
                                })),
                        )
                        .when(self.fw.available(), |actions| {
                            actions.child(
                                tui::text_action("history-flash", "Put on Keyboard", theme::GREEN)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(message) = this.restore(window, cx) {
                                            if this.dirty()
                                                && !this.save_with_message(Some(message), cx)
                                            {
                                                return;
                                            }
                                            this.flash(window, cx);
                                        }
                                    })),
                            )
                        }),
                )
            })
    }

    pub(super) fn render_history(&self, cx: &mut Context<Self>) -> AnyElement {
        let last_lane = self
            .history
            .iter()
            .flat_map(|row| std::iter::once(row.lane).chain(row.outgoing.iter().copied()))
            .max()
            .unwrap_or_default() as f32;
        let pitch = (4.25 / last_lane.max(1.)).min(0.875);
        let gutter = rems(1.5 + pitch * last_lane);
        let rows = self
            .history
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                let commit = row.revision.commit();
                let selected = ix == self.history_selected;
                let head = h_flex()
                    .id(SharedString::from(format!("history-{}", commit.hash)))
                    .role(Role::Button)
                    .aria_label(format!("{} · {}", commit.short, commit.subject))
                    .aria_selected(selected)
                    .test_support()
                    .h(ROW_HEIGHT)
                    .pl(gutter)
                    .pr_2p5()
                    .gap_2()
                    .border_l_2()
                    .border_color(if selected {
                        color(theme::BLUE)
                    } else {
                        theme::alpha(theme::BLUE, 0.)
                    })
                    .cursor_pointer()
                    .when(selected, |head| head.bg(color(theme::BG_HIGHLIGHT)))
                    .when(!selected, |head| {
                        head.hover(|style| style.bg(color(theme::SURFACE)))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(commit.subject.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(color(theme::TEXT_DIM))
                            .child(ago(commit.time)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.history_selected != ix {
                            this.select_history(ix);
                        }
                        window.focus(&this.history_focus, cx);
                        cx.notify();
                    }));
                v_flex()
                    .relative()
                    .flex_none()
                    .child(head)
                    .when(selected, |entry| {
                        entry.child(self.render_history_detail(
                            &commit.short,
                            gutter + rems(0.125),
                            cx,
                        ))
                    })
                    .child(row.graph_element(pitch, gutter, selected))
            })
            .collect::<Vec<_>>();
        let body = v_flex()
            .id("history-pane")
            .track_focus(&self.history_focus)
            .tab_stop(true)
            .flex_1()
            .min_h_0()
            .w_full()
            .pt_3()
            .child(
                h_flex()
                    .justify_between()
                    .px_2p5()
                    .text_xs()
                    .child(
                        div()
                            .text_color(color(theme::TEXT_DIM))
                            .child(self.file_name.clone()),
                    )
                    .child(
                        tui::button("history-close")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip(tui::shortcut_label("Close (Ctrl+H)"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_history(window, cx)),
                            ),
                    ),
            )
            .when(self.repository.is_some(), |pane| {
                let destination = div().min_w_0().px_2p5().pb_2().text_sm();
                pane.child(match &self.history_github {
                    Some((url, name)) => destination.child(
                        gpui_kit::component::link::Link::new("history-github")
                            .href(url.clone())
                            .truncate()
                            .child(name.clone()),
                    ),
                    None => destination.child(
                        tui::text_action("history-connect-github", "Connect to GitHub", theme::BLUE)
                            .on_click(cx.listener(|this, _, window, cx| this.open_keyboard_details(window, cx))),
                    ),
                })
            })
            .children(self.render_git_operation(cx))
            .when(self.history.is_empty(), |pane| {
                let message = if self.repository.is_none() {
                    "This keymap isn't in a Git repository."
                } else {
                    "No saved versions yet."
                };
                pane.child(
                    div()
                        .px_2p5()
                        .py_1p5()
                        .text_sm()
                        .text_color(color(theme::TEXT_DIM))
                        .child(message),
                )
            })
            .child(
                v_flex()
                    .id("history-list")
                    .role(Role::Region)
                    .aria_label("Saved versions")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.history_scroll)
                    .children(rows),
            )
            .when(!self.history.is_empty(), |pane| {
                pane.child(
                    h_flex()
                        .px_2p5()
                        .py_1()
                        .gap_3()
                        .bg(color(theme::BG_DARK))
                        .border_t_1()
                        .border_color(color(theme::BORDER))
                        .child(tui::hint("↑↓", "select"))
                        .child(tui::hint("esc", "close")),
                )
            });
        tui::pane("History", theme::PURPLE, body)
            .w(rems(20.625))
            .flex_none()
            .h_full()
            .min_h_0()
            .into_any_element()
    }
}
