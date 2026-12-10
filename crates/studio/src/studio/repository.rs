//! Repository settings and recovery from Git operations that need outside help.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::InputState;
use gpui_kit::component::link::Link;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_firmware::git;

use super::Studio;
use crate::github;
use crate::theme::{self, color};
use crate::tui;

impl Studio {
    pub(super) fn reload_history_github(&mut self) {
        self.history_github = self.repository.as_deref().and_then(github_remote);
    }

    pub(super) fn refresh_git_operation(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = &self.repository else { return };
        let Ok(current) = git::interrupted_operation(repo) else {
            return;
        };
        if self.git_operation == current {
            return;
        }
        let started = self.git_operation.is_none() && current.is_some();
        self.git_operation = current;
        self.git_details_copied = false;
        if self.git_operation.is_some() {
            self.fw.cancel_flow();
            self.pending_disk = None;
            if started {
                self.open_history();
            }
        } else if self.history_open {
            self.reload_history();
        }
        cx.notify();
    }

    pub(super) fn repository_ready(&mut self, cx: &mut Context<Self>) -> bool {
        self.refresh_git_operation(cx);
        if self.git_operation.is_none() {
            return true;
        }
        if !self.history_open {
            self.open_history();
            cx.notify();
        }
        false
    }

    pub(super) fn render_git_operation(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let operation = self.git_operation.as_ref()?;
        let repo = self.repository.as_ref()?.clone();
        let files = operation.files();
        let title = match files {
            [] => "Finish the Git operation".to_owned(),
            [file] => format!("Merge conflict · {file}"),
            _ => format!("Merge conflicts · {} files", files.len()),
        };
        let message = if files.is_empty() {
            "Use the MCP to let your agent finish the Git operation."
        } else {
            "Use the MCP to let your agent fix the merge conflict."
        };
        let details = format!(
            "Help me finish this Git operation. Inspect the repository with Git first, and use ALI's MCP to check the keymap after resolving it.\n\nRepository: {}\nOperation: {}\nKeymap: {}\n{}",
            repo.display(),
            operation.operation(),
            self.path.display(),
            files
                .iter()
                .map(|file| format!("Conflicted file: {file}\n"))
                .collect::<String>(),
        );
        Some(
            v_flex()
                .id("git-operation")
                .role(Role::Alert)
                .flex_none()
                .min_w_0()
                .px_2p5()
                .py_1p5()
                .gap_1()
                .border_b_1()
                .border_color(color(theme::AMBER))
                .bg(color(theme::SURFACE))
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(theme::AMBER))
                        .child(title),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(color(theme::TEXT_SOFT))
                        .child(message),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_x_3()
                        .child(
                            tui::button("git-copy-conflict")
                                .text()
                                .small()
                                .label("Copy Details")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        details.clone(),
                                    ));
                                    this.git_details_copied = true;
                                    cx.notify();
                                })),
                        )
                        .child(
                            tui::button("git-open-repository")
                                .text()
                                .small()
                                .label("Open Repository")
                                .on_click(move |_, _, cx| cx.open_with_system(&repo)),
                        ),
                )
                .when(self.git_details_copied, |notice| {
                    notice.child(
                        div()
                            .text_xs()
                            .text_color(color(theme::GREEN))
                            .child("Details copied"),
                    )
                })
                .into_any_element(),
        )
    }
}

fn github_remote(repo: &Path) -> Option<(String, String)> {
    git::remote_urls(repo).iter().find_map(|url| github::repository(url))
}

pub(super) struct RepositorySettings {
    address: Entity<InputState>,
    remote: RefCell<Option<(String, String)>>,
    error: RefCell<Option<String>>,
}

impl RepositorySettings {
    pub(super) fn new(repo: &Path, window: &mut Window, cx: &mut App) -> Rc<Self> {
        Rc::new(Self {
            address: cx.new(|cx| InputState::new(window, cx).placeholder("you/zmk-config")),
            remote: RefCell::new(github_remote(repo)),
            error: RefCell::default(),
        })
    }

    pub(super) fn render(self: &Rc<Self>, repo: &Path) -> Div {
        let section = v_flex().gap_1().pt(px(6.)).child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(theme::TEXT_DIM))
                .child("Repository"),
        );
        if let Some((url, name)) = self.remote.borrow().clone() {
            return section.child(div().text_sm().child(name)).child(
                Link::new("repository-on-github")
                    .href(url)
                    .child("Open on GitHub ↗"),
            );
        }
        let settings = self.clone();
        let repo = repo.to_owned();
        section
            .child(div().text_sm().child("GitHub repository address"))
            .child(
                tui::input(&self.address)
                    .id("repository-github-address")
                    .aria_label("GitHub repository address"),
            )
            .child(
                tui::button("repository-connect-github")
                    .text()
                    .small()
                    .label("Connect to GitHub")
                    .on_click(move |_, window, cx| {
                        let value = settings.address.read(cx).value();
                        let result = github::address(&value)
                            .ok()
                            .and_then(|(url, _)| {
                                github::repository(&url).map(|remote| (url, remote))
                            })
                            .ok_or_else(|| {
                                "Enter a GitHub repository address, such as you/zmk-config."
                                    .to_owned()
                            })
                            .and_then(|(url, remote)| {
                                git::add_remote(&repo, &url)
                                    .map(|_| remote)
                                    .map_err(|e| e.to_string())
                            });
                        match result {
                            Ok(remote) => {
                                settings.remote.replace(Some(remote));
                                settings.error.replace(None);
                            }
                            Err(error) => {
                                settings.error.replace(Some(error));
                            }
                        }
                        window.refresh();
                    }),
            )
            .when_some(self.error.borrow().clone(), |section, error| {
                section.child(div().text_sm().text_color(color(theme::AMBER)).child(error))
            })
    }
}
