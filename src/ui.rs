use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        input::Input,
        menu::{DropdownMenu, PopupMenuItem},
        popover::Popover,
        spinner::Spinner,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    docker::{Container, GroupAction, Level},
    state::{self, DiskJob, PendingAction, State, UpdateState, View},
    strings, update,
};

const BAR: u32 = 0x16191f;
const PANEL: u32 = 0x12151b;
const LINE: u32 = 0x282d36;
const MUTED: u32 = 0x949eaf;
const GREEN: u32 = 0x49dbaa;
const AMBER: u32 = 0xf5b84b;
const RED: u32 = 0xfb7883;
const ACTIONS: f32 = 96.;
const SPLITTER: f32 = 6.;
const LIGHT_GRAY: u32 = 0xc8d0de;
struct SidebarDrag;

gpui_kit::assets::icon_assets!(ExtraIcons, [Trash, Container, Layers]);

fn row() -> Div {
    div().flex().items_center()
}

fn column() -> Div {
    div().flex().flex_col()
}

fn glyph(icon: IconName) -> Icon {
    let mut glyph = Icon::new(icon);
    if let Ok(Some(svg)) = ExtraIcons.load(&icon.path()) {
        glyph = glyph.data(&svg);
    }
    glyph
}

fn ghost(label: &'static str, icon: IconName, color: u32) -> Button {
    Button::new(label)
        .ghost()
        .small()
        .w(px(30.))
        .px_0()
        .icon(glyph(icon).text_color(rgb(color)))
        .accessibility_label(label)
        .tooltip(label)
}

fn size_text(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        strings::decimal_size(bytes as f64 / 1_000_000_000., strings::GB)
    } else {
        strings::decimal_size(bytes as f64 / 1_000_000., strings::MB)
    }
}

fn size_label(bytes: Option<u64>) -> String {
    bytes.map_or_else(|| strings::UNKNOWN.into(), size_text)
}

fn dot(color: u32, solid: bool) -> Div {
    div()
        .size(px(8.))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(rgb(color))
        .when(solid, |d| d.bg(rgb(color)))
}

fn metric(width: f32, label: impl Into<SharedString>) -> Div {
    div()
        .w(px(width))
        .flex_none()
        .text_right()
        .text_size(px(12.))
        .child(label.into())
}

impl State {
    fn compact(&self) -> bool {
        self.sidebar_width < 350.
    }

    fn engine_selector(&self, cx: &Context<Self>) -> AnyElement {
        let (status, color) = match self.connection {
            Ok(label) => (label, GREEN),
            Err(reason) => (reason, RED),
        };
        let Some(distro) = &self.distro else {
            return row()
                .gap_2()
                .min_w_0()
                .child(dot(color, true))
                .child(div().truncate().child(status))
                .into_any_element();
        };
        let label = strings::wsl_label(distro);
        let own_engine = distro.eq_ignore_ascii_case(crate::bridge::ENGINE);
        let online = self.connection.is_ok();
        let action = if online {
            strings::POWER_OFF
        } else {
            strings::POWER_ON
        };
        let state = cx.weak_entity();
        Button::new("engine-selector")
            .ghost()
            .small()
            .max_w(px(235.))
            .accessibility_label(label.clone())
            .tooltip(strings::detail(&label, status))
            .loading(self.engine_busy)
            .disabled(self.engine_busy)
            .when(!self.engine_busy, |button| button.child(dot(color, true)))
            .child(div().min_w_0().truncate().child(label.clone()))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let state = state.clone();
                let menu = menu.min_w(px(195.)).label(label.clone()).separator();
                let menu = if own_engine {
                    let state = state.clone();
                    menu.item(
                        PopupMenuItem::new(strings::OPEN_FOLDER).on_click(move |_, _, cx| {
                            let _ = state.update(cx, |this, cx| this.open_folder(cx));
                        }),
                    )
                } else {
                    menu
                };
                menu.item(
                    PopupMenuItem::element(move |_, _| {
                        div()
                            .text_color(rgb(if online { AMBER } else { GREEN }))
                            .child(action)
                    })
                    .accessibility_label(action)
                    .on_click(move |_, _, cx| {
                        let _ = state.update(cx, |this, cx| this.set_engine_power(!online, cx));
                    }),
                )
            })
            .into_any_element()
    }

    fn update_menu(&self, cx: &Context<Self>) -> AnyElement {
        let state = cx.weak_entity();
        let automatic = self.settings.auto_update;
        let busy = match self.updater {
            UpdateState::Checking => Some(strings::CHECKING),
            UpdateState::Downloading => Some(strings::DOWNLOADING),
            UpdateState::Installing => Some(strings::INSTALLING),
            _ => None,
        };
        let pending = !matches!(self.updater, UpdateState::Idle | UpdateState::Message(_));
        Button::new("update-menu")
            .ghost()
            .small()
            .label(busy.unwrap_or(strings::UPDATES))
            .loading(busy.is_some())
            .disabled(busy.is_some())
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let check = state.clone();
                let toggle = state.clone();
                let restore = state.clone();
                let menu = menu
                    .min_w(px(270.))
                    .item(
                        PopupMenuItem::new(strings::CHECK_UPDATES)
                            .disabled(pending)
                            .on_click(move |_, _, cx| {
                                let _ = check.update(cx, |this, cx| this.check_updates(false, cx));
                            }),
                    )
                    .item(
                        PopupMenuItem::new(strings::AUTO_UPDATE)
                            .checked(automatic)
                            .on_click(move |_, _, cx| {
                                let _ = toggle.update(cx, |this, cx| this.toggle_updates(cx));
                            }),
                    );
                if update::has_previous() {
                    menu.separator().item(
                        PopupMenuItem::new(strings::RESTORE)
                            .disabled(pending)
                            .on_click(move |_, _, cx| {
                                let _ = restore.update(cx, |this, cx| {
                                    this.updater = UpdateState::Confirm(None);
                                    cx.notify();
                                });
                            }),
                    )
                } else {
                    menu
                }
            })
            .into_any_element()
    }

    fn update_prompt(&self, cx: &Context<Self>) -> Option<Div> {
        let (message, action) = match &self.updater {
            UpdateState::Minor(release) => (
                strings::minor_update(release.tag()),
                Some(strings::DOWNLOAD),
            ),
            UpdateState::Ready(_) => (strings::READY.into(), Some(strings::INSTALL)),
            UpdateState::Confirm(file) => (
                strings::RESTART_WARNING.into(),
                Some(if file.is_some() {
                    strings::RESTART
                } else {
                    strings::RESTORE
                }),
            ),
            UpdateState::Message(text) => (text.clone(), None),
            _ => return None,
        };
        Some(
            row()
                .flex_none()
                .bg(rgb(PANEL))
                .px_5()
                .py_2()
                .gap_2()
                .child(div().flex_1().min_w_0().child(message))
                .child(
                    Button::new("cancel-update")
                        .small()
                        .ghost()
                        .label(if action.is_some() {
                            strings::CANCEL
                        } else {
                            strings::DISMISS
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.updater = UpdateState::Idle;
                            cx.notify();
                        })),
                )
                .when_some(action, |d, label| {
                    d.child(
                        Button::new("confirm-update")
                            .small()
                            .primary()
                            .label(label)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm_update(cx))),
                    )
                }),
        )
    }

    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let refresh_label = match self.view {
            View::Containers => strings::REFRESH_CONTAINERS,
            View::Images => strings::REFRESH_IMAGES,
            View::Volumes => strings::REFRESH_VOLUMES,
        };
        row()
            .h(px(64.))
            .flex_none()
            .px_5()
            .bg(rgb(BAR))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .pr_2()
                    .child(self.engine_selector(cx)),
            )
            .child(
                div().w(relative(0.4)).max_w(px(490.)).child(
                    Input::new(&self.search)
                        .prefix(
                            Icon::new(IconName::Search)
                                .size(px(15.))
                                .text_color(rgb(MUTED)),
                        )
                        .suffix(
                            div()
                                .px_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(0x393e49))
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(strings::SEARCH_KEYS),
                        ),
                ),
            )
            .child(
                row()
                    .flex_1()
                    .justify_end()
                    .child(self.update_menu(cx))
                    .child(
                        Button::new("refresh")
                            .ghost()
                            .size(px(32.))
                            .px_0()
                            .accessibility_label(refresh_label)
                            .child({
                                let icon = Icon::new(IconName::RefreshCw).size(px(16.));
                                if self.refreshing.is_some() {
                                    icon.text_color(rgb(0xf2f4fa))
                                        .with_animation(
                                            "refresh-spin",
                                            Animation::new(state::REFRESH_PERIOD).repeat(),
                                            |icon, phase| {
                                                icon.transform(Transformation::rotate(percentage(
                                                    phase,
                                                )))
                                            },
                                        )
                                        .into_any_element()
                                } else {
                                    icon.text_color(rgb(MUTED)).into_any_element()
                                }
                            })
                            .tooltip(refresh_label)
                            .disabled(
                                matches!(
                                    self.connection,
                                    Err(strings::ENGINE_OFF | strings::CONNECTING)
                                ) || self.engine_busy
                                    || (self.view != View::Containers && self.disk_job.is_some())
                                    || self.refreshing.is_some(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
    }

    fn action_button(&self, item: &Container, action: GroupAction, cx: &Context<Self>) -> Button {
        let (label, icon, color) = match action {
            GroupAction::Start => (strings::START, IconName::Play, GREEN),
            GroupAction::Restart => (strings::RESTART_CONTAINER, IconName::RotateCw, 0xabbad0),
            GroupAction::Stop => (strings::STOP, IconName::Square, LIGHT_GRAY),
        };
        let id = item.id.clone();
        ghost(label, icon, color)
            .flex_none()
            .w(px(24.))
            .disabled(self.engine_busy)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.run_one(&id, action.into(), cx);
            }))
    }

    fn group_actions(&self, group: &[Container], cx: &Context<Self>) -> impl IntoElement + use<> {
        let mut buttons = row()
            .id("stack-actions")
            .flex_none()
            .ml_auto()
            .on_click(|_, _, cx| cx.stop_propagation());
        for (action, label, icon, color) in [
            (
                GroupAction::Start,
                strings::START_STACK,
                IconName::Play,
                GREEN,
            ),
            (
                GroupAction::Restart,
                strings::RESTART_STACK,
                IconName::RotateCw,
                LIGHT_GRAY,
            ),
            (
                GroupAction::Stop,
                strings::STOP_STACK,
                IconName::Square,
                LIGHT_GRAY,
            ),
        ] {
            let mut targets = group.iter().filter(|c| action.targets(c)).peekable();
            if targets.peek().is_none() {
                continue;
            }
            let disabled =
                self.engine_busy || targets.all(|c| self.pending_actions.contains_key(&c.id));
            let project = group[0].project.clone();
            buttons = buttons.child(
                ghost(label, icon, color)
                    .disabled(disabled)
                    .when(disabled, |b| b.opacity(0.4))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.run_group(&project, action, cx);
                    })),
            );
        }
        buttons
    }

    fn delete_control(&self, id: &str, cx: &Context<Self>) -> Div {
        let prune = id.is_empty();
        let disabled = self.engine_busy
            || self.connection.is_err()
            || (self.view != View::Containers && self.disk_job.is_some());
        let id = id.to_owned();
        let controls = row().flex_none().justify_end();
        if self.confirm_delete.as_ref() == Some(&id) {
            return controls
                .child(
                    Button::new("remove")
                        .ghost()
                        .small()
                        .px_1()
                        .child(div().text_color(rgb(RED)).child(if prune {
                            strings::PRUNE
                        } else {
                            strings::DELETE
                        }))
                        .tooltip(strings::CONFIRM_DELETE)
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.confirm_removal(&id, cx);
                        })),
                )
                .child(
                    Button::new("cancel")
                        .ghost()
                        .small()
                        .px_2()
                        .label(strings::CLOSE)
                        .tooltip(strings::CANCEL)
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.confirm_delete = None;
                            cx.notify();
                        })),
                );
        }
        let button = if prune {
            let tip = if self.view == View::Images {
                strings::PRUNE_IMAGES
            } else {
                strings::PRUNE_VOLUMES
            };
            Button::new("prune")
                .ghost()
                .small()
                .px_1()
                .label(strings::PRUNE_UNUSED)
                .tooltip(tip)
        } else {
            ghost(strings::REMOVE, IconName::Trash, MUTED)
        };
        controls.child(button.disabled(disabled).on_click(cx.listener(
            move |this, _, window, cx| {
                cx.stop_propagation();
                this.confirm_delete = Some(id.clone());
                this.focus.focus(window, cx);
                cx.notify();
            },
        )))
    }

    fn info_button(&self, id: &str, cx: &Context<Self>) -> Popover {
        let open = self.inspecting.as_deref() == Some(id);
        let id = id.to_owned();
        let state = cx.weak_entity();
        Popover::new("inspection")
            .open(open)
            .w(px(360.))
            .bg(rgb(BAR))
            .trigger(ghost(strings::INSPECT, IconName::Info, MUTED).w(px(24.)))
            .on_open_change(move |open, _, cx| {
                cx.stop_propagation();
                let _ = state.update(cx, |this, cx| this.inspect(&id, *open, cx));
            })
            .when(open, |popup| popup.child(self.inspection_panel(cx)))
    }

    fn inspection_panel(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let mut content = column()
            .id("inspect-content")
            .max_h(px(340.))
            .overflow_y_scroll()
            .gap_1()
            .font_family("Consolas")
            .text_size(px(12.))
            .text_color(rgb(LIGHT_GRAY))
            .cursor_default()
            .on_click(|_, _, cx| cx.stop_propagation());
        let Some(data) = &self.inspection else {
            return content.child(strings::INSPECTING);
        };
        for (title, values) in [
            (strings::PORTS, &data.ports),
            (strings::ENVIRONMENT, &data.env),
            (strings::MOUNTS, &data.mounts),
        ] {
            content = content.child(
                div()
                    .flex_none()
                    .py_1()
                    .text_color(rgb(MUTED))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            );
            if values.is_empty() {
                content = content.child(strings::UNKNOWN);
            }
            for (i, value) in values.iter().enumerate() {
                let line = div().flex_none().w_full();
                if title == strings::ENVIRONMENT
                    && let Some(mask) = state::masked_env(value)
                {
                    let visible = self.revealed.contains(&i);
                    content = content.child(
                        line.id(("secret", i))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(LINE)))
                            .child(if visible { value.clone() } else { mask })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !this.revealed.remove(&i) {
                                    this.revealed.insert(i);
                                }
                                cx.notify();
                            })),
                    );
                } else {
                    content = content.child(line.child(value.clone()));
                }
            }
        }
        content
    }

    fn item_actions(&self, item: &Container, cx: &Context<Self>) -> impl IntoElement + use<> {
        let id = item.id.clone();
        let actions = row()
            .id("actions")
            .flex_none()
            .min_w(px(ACTIONS))
            .h_full()
            .justify_end()
            .cursor_default()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_none()
                    .w(px(24.))
                    .child(self.info_button(&id, cx)),
            );
        if let Some(action) = self.pending_actions.get(&id) {
            let (label, color) = match action {
                PendingAction::Starting => (strings::STARTING, GREEN),
                PendingAction::Stopping => (strings::STOPPING, LIGHT_GRAY),
                PendingAction::Restarting => (strings::RESTARTING, AMBER),
                PendingAction::Removing => (strings::REMOVING, RED),
            };
            return actions
                .justify_center()
                .child(Spinner::new().small().color(rgb(color).into()))
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx));
        }
        if self.confirm_delete.as_ref() == Some(&id) && !item.running {
            return actions.child(self.delete_control(&id, cx));
        }
        if item.running {
            actions
                .child(
                    ghost(strings::OPEN_SHELL, IconName::SquareTerminal, LIGHT_GRAY)
                        .flex_none()
                        .w(px(24.))
                        .disabled(self.engine_busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_shell(&id, cx);
                        })),
                )
                .child(self.action_button(item, GroupAction::Restart, cx))
                .child(self.action_button(item, GroupAction::Stop, cx))
        } else {
            actions
                .child(self.action_button(item, GroupAction::Start, cx))
                .child(self.delete_control(&id, cx))
        }
    }

    fn subtitle(&self, item: &Container) -> Div {
        row()
            .min_w_0()
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .child(div().min_w_0().truncate().child(item.image.clone()))
            .when_some(item.port, |d, port| {
                let port_text = strings::port(port);
                let d = d.child(div().flex_none().px_1().child(strings::SEPARATOR));
                if item.running && item.public_port == Some(port) {
                    let url = format!("http://localhost:{port}");
                    let tip = SharedString::from(strings::open_url(&url));
                    d.child(
                        div()
                            .id("port")
                            .flex_none()
                            .cursor_pointer()
                            .text_color(rgb(0x83b6f8))
                            .hover(|d| d.underline().text_color(rgb(0xb8d8ff)))
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            .child(port_text)
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                cx.open_url(&url);
                            }),
                    )
                } else {
                    d.child(div().flex_none().child(port_text))
                }
            })
    }

    fn item(&self, item: &Container, cx: &Context<Self>) -> impl IntoElement + use<> {
        let id = item.id.clone();
        let stats = self.metrics.get(&item.id).filter(|_| item.running);
        let cpu = stats
            .and_then(|s| s.cpu)
            .map_or_else(|| strings::UNKNOWN.into(), strings::cpu_percent);
        let ram = stats
            .and_then(|s| s.ram)
            .map_or_else(|| strings::UNKNOWN.into(), strings::ram);
        let pending = self.pending_actions.get(&item.id);
        let status = dot(if item.running { GREEN } else { MUTED }, item.running);
        row()
            .id(SharedString::from(id.clone()))
            .h(px(62.))
            .flex_none()
            .pl(px(17.))
            .pr_3()
            .border_l(px(3.))
            .border_color(rgb(PANEL))
            .when_some(self.selected.get(&id), |d, &color| {
                d.bg(rgb(0x19232e)).border_color(rgb(color))
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_logs(&id);
                cx.notify();
            }))
            .hover(|d| d.bg(rgb(0x202630)))
            .child(
                row()
                    .id("telemetry")
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap_3()
                    .when(self.compact(), |d| {
                        let details = match item.port {
                            Some(port) => strings::image_port(&item.image, port),
                            None => item.image.clone(),
                        };
                        let tip = SharedString::from(strings::telemetry(details, &cpu, &ram));
                        d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .child(if pending.is_some() {
                        status
                            .with_animation(
                                "status-pulse",
                                Animation::new(std::time::Duration::from_millis(1200)).repeat(),
                                |dot, phase| {
                                    dot.opacity(0.6 + 0.25 * (phase * std::f32::consts::TAU).cos())
                                },
                            )
                            .into_any_element()
                    } else {
                        status.into_any_element()
                    })
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(item.name.clone()),
                            )
                            .child(self.subtitle(item)),
                    ),
            )
            .when(!self.compact(), |d| {
                d.child(metric(58., cpu)).child(metric(76., ram))
            })
            .child(self.item_actions(item, cx))
    }

    fn log_panel(&self, cx: &Context<Self>) -> Div {
        let panel = column().flex_1().min_w_0().overflow_hidden().h_full();
        if self.containers.is_empty() || self.selected.is_empty() {
            return panel
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(rgb(MUTED))
                .child(
                    Icon::new(IconName::SquareTerminal)
                        .size(px(28.))
                        .text_color(rgb(0x586478)),
                )
                .child(strings::LOG_HINT);
        }
        let (status, color, action, icon) = if self.logs.paused {
            (strings::PAUSED, AMBER, strings::RESUME, IconName::Play)
        } else {
            (strings::LIVE, GREEN, strings::PAUSE, IconName::Pause)
        };
        let mut chips = row()
            .id("chips")
            .flex_1()
            .min_w_0()
            .gap_2()
            .overflow_x_scroll();
        for item in &self.containers {
            let Some(&color) = self.selected.get(&item.id) else {
                continue;
            };
            let id = item.id.clone();
            chips = chips.child(
                row()
                    .flex_none()
                    .gap_2()
                    .pl_2()
                    .pr_1()
                    .h(px(28.))
                    .rounded_md()
                    .bg(rgb(0x20242d))
                    .border_1()
                    .border_color(rgb(0x303541))
                    .child(dot(color, true))
                    .child(
                        div()
                            .text_color(rgb(color))
                            .max_w(px(160.))
                            .truncate()
                            .child(item.name.clone()),
                    )
                    .child(
                        row()
                            .id(SharedString::from(format!("close-{id}")))
                            .cursor_pointer()
                            .justify_center()
                            .size(px(19.))
                            .rounded_sm()
                            .text_color(rgb(MUTED))
                            .hover(|d| d.bg(rgb(0x383f4c)))
                            .text_size(px(16.))
                            .child(strings::CLOSE)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_logs(&id);
                                cx.notify();
                            })),
                    ),
            );
        }
        let header = row()
            .flex_none()
            .gap_2()
            .h(px(54.))
            .px_4()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(LINE))
            .w_full()
            .min_w_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(chips.w_full()),
            )
            .child(
                row()
                    .gap_2()
                    .flex_none()
                    .child(
                        row()
                            .gap_2()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(rgb(color))
                            .child(dot(color, true))
                            .child(status),
                    )
                    .child(
                        Button::new(action)
                            .ghost()
                            .small()
                            .icon(Icon::new(icon))
                            .label(action)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.logs.toggle_pause();
                                cx.notify();
                                if !this.logs.paused {
                                    this.scroll.scroll_to_bottom();
                                }
                            })),
                    )
                    .child(
                        Button::new("clear")
                            .ghost()
                            .small()
                            .label(strings::CLEAR)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.logs.clear();
                                cx.notify();
                            })),
                    ),
            );
        let mut segments = row()
            .flex_none()
            .rounded_md()
            .p(px(3.))
            .bg(rgb(0x0d1015))
            .border_1()
            .border_color(rgb(LINE));
        for (title, level, color) in [
            (strings::ALL, None, 0xe2e7f0),
            (strings::WARN, Some(Level::Warn), AMBER),
            (strings::ERROR, Some(Level::Error), RED),
        ] {
            segments = segments.child(
                row()
                    .id(title)
                    .justify_center()
                    .h(px(24.))
                    .w(px(58.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .rounded_sm()
                    .text_color(rgb(MUTED))
                    .hover(|d| d.bg(rgb(LINE)))
                    .when(self.logs.filter == level, |d| {
                        d.bg(rgb(0x2a303b)).text_color(rgb(color))
                    })
                    .child(title)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.logs.filter = level;
                        this.logs.refilter();
                        this.scroll.scroll_to_bottom();
                        cx.notify();
                    })),
            );
        }
        let filters = row()
            .w_full()
            .min_w_0()
            .h(px(54.))
            .px_4()
            .gap_4()
            .flex_none()
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div().flex_1().min_w_0().overflow_hidden().child(
                    Input::new(&self.log_input)
                        .w_full()
                        .min_w_0()
                        .small()
                        .prefix(
                            Icon::new(IconName::Search)
                                .size(px(14.))
                                .text_color(rgb(MUTED)),
                        ),
                ),
            )
            .child(segments);
        let list = uniform_list(
            "logs",
            self.logs.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                range
                    .filter_map(|i| this.logs.at(i).map(|line| (i, line)))
                    .map(|(i, line)| {
                        let message = SharedString::from(line.message.clone());
                        let color = this
                            .selected
                            .get(line.id.as_ref())
                            .copied()
                            .unwrap_or(MUTED);
                        let (label, fg, bg) = match line.level {
                            Level::Info => (strings::LOG_INFO, MUTED, 0x0e1015),
                            Level::Warn => (strings::LOG_WARN, AMBER, 0x241f17),
                            Level::Error => (strings::LOG_ERROR, RED, 0x29191f),
                        };
                        row()
                            .w_full()
                            .h(px(22.))
                            .px_4()
                            .gap_3()
                            .bg(rgb(bg))
                            .font_family("Consolas")
                            .text_size(px(12.))
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(87.))
                                    .text_color(rgb(0x808b9e))
                                    .child(line.time.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(100.))
                                    .truncate()
                                    .text_color(rgb(color))
                                    .child(line.name.to_string()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(38.))
                                    .text_color(rgb(fg))
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(message.clone())
                                    .id(("message", i))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(message.clone()).build(window, cx)
                                    }),
                            )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0()
        .w_full();
        panel.child(header).child(filters).child(list)
    }

    fn container_list(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let mut list = column()
            .id("containers")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut empty = true;
        for group in self.groups() {
            let mut visible = group
                .iter()
                .filter(|item| state::matches(item, &self.query))
                .peekable();
            if visible.peek().is_none() {
                continue;
            }
            empty = false;
            let name = group[0].project.clone();
            let collapsed = self.collapsed.contains(&name);
            let arrow = if collapsed {
                IconName::ChevronRight
            } else {
                IconName::ChevronDown
            };
            list = list.child(
                row()
                    .id(SharedString::from(format!("group-{name}")))
                    .flex_none()
                    .h(px(36.))
                    .px_3()
                    .gap_2()
                    .bg(rgb(0x1b1f27))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(LINE)))
                    .child(Icon::new(arrow).size(px(14.)).text_color(rgb(MUTED)))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(MUTED))
                            .text_size(px(12.))
                            .child(strings::running_count(state::running(group), group.len())),
                    )
                    .when(name != strings::STANDALONE, |d| {
                        d.child(self.group_actions(group, cx))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        state::toggle(&mut this.collapsed, &name);
                        cx.notify();
                    })),
            );
            if !collapsed {
                list = list.children(visible.map(|item| self.item(item, cx)));
            }
        }
        if empty {
            let can_start = self.connection.is_err() && self.distro.is_some();
            let message = if matches!(self.connection, Err(strings::WSL_REQUIRED)) {
                strings::WSL_REQUIRED
            } else if self.can_install {
                strings::NO_ENGINE
            } else if can_start {
                strings::DISCONNECTED
            } else if self.connection.is_err() {
                strings::WAITING
            } else if self.query.is_empty() {
                strings::NO_CONTAINERS
            } else {
                strings::NO_MATCHES
            };
            list = list.child(
                column()
                    .mt_8()
                    .items_center()
                    .gap_3()
                    .text_center()
                    .text_color(rgb(MUTED))
                    .child(message)
                    .when(self.can_install, |d| {
                        d.child(
                            Button::new("install-engine")
                                .primary()
                                .label(strings::INSTALL_ENGINE)
                                .loading(self.engine_busy)
                                .disabled(self.engine_busy)
                                .on_click(cx.listener(|this, _, _, cx| this.install_engine(cx))),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .px_2()
                                .child(self.install_progress.unwrap_or(strings::INSTALL_HINT)),
                        )
                    })
                    .when(can_start, |d| {
                        d.child(
                            Button::new("start-engine")
                                .primary()
                                .small()
                                .label(strings::POWER_ON)
                                .loading(self.engine_busy)
                                .disabled(self.engine_busy)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.set_engine_power(true, cx)),
                                ),
                        )
                    }),
            );
        }
        list
    }

    fn tabs(&self, cx: &Context<Self>) -> Div {
        let mut tabs = row().gap_2().h(px(28.));
        for (view, title, icon) in [
            (View::Containers, strings::CONTAINERS, IconName::Container),
            (View::Images, strings::IMAGES, IconName::Layers),
            (View::Volumes, strings::VOLUMES, IconName::HardDrive),
        ] {
            let active = self.view == view;
            let color = if active { 0xf2f4fa } else { MUTED };
            if !self.compact() && view != View::Containers {
                tabs = tabs.child(strings::SEPARATOR);
            }
            tabs = tabs.child(
                row()
                    .id(title)
                    .h_full()
                    .cursor_pointer()
                    .text_color(rgb(color))
                    .hover(|d| d.text_color(rgb(0xf2f4fa)))
                    .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(self.compact(), |d| {
                        d.w(px(30.))
                            .justify_center()
                            .rounded_md()
                            .when(active, |d| d.bg(rgb(LINE)))
                            .child(glyph(icon).size(px(16.)).text_color(rgb(color)))
                            .tooltip(move |window, cx| Tooltip::new(title).build(window, cx))
                    })
                    .when(!self.compact(), |d| d.child(title))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.switch_view(view, window, cx)),
                    ),
            );
        }
        tabs
    }

    fn summary(&self, cx: &Context<Self>) -> Div {
        let bar = row().text_size(px(12.)).h(px(28.));
        if self.view == View::Containers {
            return bar
                .child(div().flex_1().truncate().child(self.counts()))
                .when(!self.compact(), |d| {
                    d.child(metric(30., strings::CPU))
                        .child(metric(76., strings::RAM))
                        .child(div().flex_none().w(px(ACTIONS)))
                });
        }
        let (count, kind) = if self.view == View::Images {
            (
                self.images.len(),
                if self.images.len() == 1 {
                    strings::IMAGE
                } else {
                    strings::IMAGE_PLURAL
                },
            )
        } else {
            (
                self.volumes.len(),
                if self.volumes.len() == 1 {
                    strings::VOLUME
                } else {
                    strings::VOLUME_PLURAL
                },
            )
        };
        let summary =
            if self.connection.is_err() || (count == 0 && self.disk_job == Some(DiskJob::Load)) {
                strings::UNKNOWN.to_string()
            } else {
                let size = size_label(self.disk_size);
                if self.compact() {
                    strings::detail(count, size)
                } else {
                    strings::disk_count(count, kind, size)
                }
            };
        bar.child(div().flex_1().truncate().child(summary))
            .when(self.connection.is_ok(), |d| {
                if self.disk_job == Some(DiskJob::Prune(self.view)) {
                    d.child(Spinner::new().small().color(rgb(RED).into()))
                } else {
                    d.child(self.delete_control("", cx))
                }
            })
    }

    fn disk_row(&self, index: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (id, label, size, in_use) = if self.view == View::Images {
            let image = &self.images[index];
            let name = image
                .tags
                .first()
                .cloned()
                .unwrap_or_else(|| strings::untagged(image.short_id()));
            (&image.id, name, Some(image.size), image.in_use)
        } else {
            let volume = &self.volumes[index];
            (
                &volume.name,
                volume.name.clone(),
                volume.size,
                volume.in_use,
            )
        };
        let removing = matches!(&self.disk_job, Some(DiskJob::Remove(view, key)) if *view == self.view && key == id);
        let tip = SharedString::from(label.clone());
        row()
            .id(SharedString::from(id.clone()))
            .h(px(48.))
            .w_full()
            .pl_3()
            .pr_2()
            .gap_2()
            .hover(|d| d.bg(rgb(0x202630)))
            .child(
                div()
                    .id("name")
                    .flex_1()
                    .truncate()
                    .child(label)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
            )
            .when(in_use, |d| {
                d.child(
                    div()
                        .flex_none()
                        .rounded_md()
                        .px_1()
                        .py(px(2.))
                        .bg(rgb(0x21262e))
                        .text_color(rgb(MUTED))
                        .text_size(px(11.))
                        .child(strings::IN_USE),
                )
            })
            .child(metric(66., size_label(size)).text_color(rgb(LIGHT_GRAY)))
            .when(in_use, |d| d.child(div().w(px(30.)).flex_none()))
            .when(!in_use, |d| {
                if removing {
                    d.child(
                        row()
                            .id("removing")
                            .w(px(30.))
                            .justify_center()
                            .flex_none()
                            .child(Spinner::new().small().color(rgb(RED).into()))
                            .tooltip(|window, cx| {
                                Tooltip::new(strings::REMOVING).build(window, cx)
                            }),
                    )
                } else {
                    d.child(self.delete_control(id, cx))
                }
            })
    }

    fn disk_list(&self, cx: &Context<Self>) -> AnyElement {
        let images = self.view == View::Images;
        if self.disk_indices.is_empty() {
            let message = if self.disk_job.is_some() {
                strings::LOADING
            } else if !self.query.is_empty() {
                strings::NO_MATCHES
            } else if images {
                strings::NO_IMAGES
            } else {
                strings::NO_VOLUMES
            };
            return div()
                .mt_8()
                .text_center()
                .text_color(rgb(MUTED))
                .child(message)
                .into_any_element();
        }
        uniform_list(
            if images { "images" } else { "volumes" },
            self.disk_indices.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|i| this.disk_row(this.disk_indices[i], cx))
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .flex_1()
        .min_h_0()
        .into_any_element()
    }

    fn sidebar(&self, cx: &Context<Self>) -> Div {
        let message = self
            .error
            .as_ref()
            .map(|s| (RED, s))
            .or_else(|| self.notice.as_ref().map(|(s, _)| (GREEN, s)));
        column()
            .w(px(self.sidebar_width))
            .overflow_hidden()
            .h_full()
            .flex_none()
            .bg(rgb(PANEL))
            .child(
                column()
                    .justify_center()
                    .gap_1()
                    .flex_none()
                    .h(px(76.))
                    .pl_4()
                    .pr_3()
                    .text_color(rgb(MUTED))
                    .child(self.tabs(cx))
                    .child(self.summary(cx)),
            )
            .when_some(message, |d, (color, text)| {
                d.child(
                    div()
                        .px_4()
                        .py_2()
                        .text_size(px(12.))
                        .text_color(rgb(color))
                        .child(text.chars().take(180).collect::<String>()),
                )
            })
            .child(
                if self.view == View::Containers || self.connection.is_err() {
                    self.container_list(cx).into_any_element()
                } else {
                    self.disk_list(cx)
                },
            )
    }
}

impl gpui_kit::Render for crate::state::State {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        column()
            .size_full()
            .bg(rgb(0x0e1015))
            .text_color(rgb(0xe2e7f0))
            .text_size(px(13.))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.confirm_delete.take().is_some() {
                    cx.notify();
                    cx.stop_propagation();
                    window.prevent_default();
                } else if event.keystroke.modifiers.control && event.keystroke.key == "k" {
                    this.search.update(cx, |input, cx| input.focus(window, cx));
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .child(self.toolbar(cx))
            .when_some(self.update_prompt(cx), |d, prompt| d.child(prompt))
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .child(self.sidebar(cx))
                    .child(
                        div()
                            .id("sidebar-splitter")
                            .group("splitter")
                            .w(px(SPLITTER))
                            .flex_none()
                            .h_full()
                            .flex()
                            .justify_center()
                            .cursor_col_resize()
                            .child(
                                div()
                                    .w(px(1.))
                                    .h_full()
                                    .group_hover("splitter", |d| d.bg(rgb(0x849dc0)))
                                    .when(
                                        cx.active_drag_cursor_style()
                                            == Some(CursorStyle::ResizeColumn),
                                        |d| d.bg(rgb(0x849dc0)),
                                    ),
                            )
                            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                                if event.click_count() == 2 {
                                    this.sidebar_width = state::DEFAULT_SIDEBAR_WIDTH;
                                    cx.notify();
                                }
                            }))
                            .on_drag(SidebarDrag, |_, _, _, cx| {
                                cx.stop_propagation();
                                cx.new(|_| EmptyView)
                            })
                            .on_drag_move(cx.listener(
                                |this, e: &DragMoveEvent<SidebarDrag>, _, cx| {
                                    let width = state::sidebar_width(
                                        f32::from(e.event.position.x) - SPLITTER / 2.,
                                    );
                                    if this.sidebar_width != width {
                                        this.sidebar_width = width;
                                        cx.notify();
                                    }
                                },
                            )),
                    )
                    .child(self.log_panel(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{size_label, size_text};

    #[test]
    fn decimal_sizes_and_unknown_usage() {
        assert_eq!(size_text(0), "0.0 MB");
        assert_eq!(size_text(999_999), "1.0 MB");
        assert_eq!(size_text(1_500_000_000), "1.5 GB");
        assert_eq!(size_label(None), "—");
    }
}
