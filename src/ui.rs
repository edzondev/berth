pub mod forms;
pub mod kubernetes;

use std::{path::PathBuf, time::Duration};

use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, FocusTrapElement, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        spinner::Spinner,
        switch::Switch,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    bridge::{DiskSpace, Tool},
    cluster::Job,
    consts::{STANDALONE, WORTH_SHRINKING},
    docker::{Container, GroupAction, Level},
    sandbox::{AGENTS, Sandbox, Sandboxes},
    state::{
        self, Dialog, DiskJob, DockerState, LOG_ROW, Moving, PAUSE_LIMIT, PendingAction, Sbx,
        State, UpdateState, View,
    },
    strings,
    theme::{MONO, Palette, REM, SANS, palette},
    transfer::Transfer,
};

const SIDEBAR: f32 = 188.;
const RAIL: f32 = 56.;
/// At this width the sidebar shrinks to icons and the log buttons lose their text.
const NARROW: f32 = 1040.;
// Bytes of a log line worth laying out in one row: more than the widest can show.
const LOG_BYTES: usize = 1000;
const SPLITTER: f32 = 6.;
const PORT: f32 = 58.;
const CPU: f32 = 50.;
const RAM: f32 = 74.;
const ACTION: f32 = 40.;
/// The widest that a page of settings or actions gets.
const PAGE: f32 = 800.;
struct ListDrag;

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        Bot, CircleStop, Container, Download, Eraser, KeyRound, Layers, Package, Pencil, Plus,
        Power, Terminal, TextWrap, Trash, Upload, X
    ]
);

fn row() -> Div {
    div().flex().items_center()
}

fn column() -> Div {
    div().flex().flex_col()
}

fn grow() -> Div {
    div().flex_1().min_w_0()
}

fn glyph(icon: IconName) -> Icon {
    let mut glyph = Icon::new(icon);
    if let Ok(Some(svg)) = ExtraIcons.load(&icon.path()) {
        glyph = glyph.data(&svg);
    }
    glyph
}

/// The logo of Kubernetes, which the set of icons does not have.
fn ship_wheel() -> Icon {
    Icon::default().data(include_bytes!("../assets/ship-wheel.svg"))
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .secondary()
        .label(label)
        .h(px(32.))
        .px_3()
        .font_weight(FontWeight::MEDIUM)
}

fn icon_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: impl Into<Icon>,
) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .size(px(28.))
        .px_0()
        .icon(icon.into().size(px(16.)))
        .accessibility_label(label.clone())
        .tooltip(label)
}

fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// Reachable with Tab and pressed with Enter or Space, like a button.
fn pressable(element: Stateful<Div>, p: &Palette) -> Stateful<Div> {
    element
        .cursor_pointer()
        .role(Role::Button)
        .tab_index(0)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(|d| d.border_color(rgb(p.blue)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Empty,
    Running,
    Busy,
    Failed,
}

/// Berth's sign for a state: a filled berth is running, an empty one is not.
fn slot(p: &Palette, kind: Slot, size: f32) -> Div {
    let color = rgb(match kind {
        Slot::Empty => p.muted,
        Slot::Running => p.blue,
        Slot::Busy => p.amber,
        Slot::Failed => p.red,
    });
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(2.))
        .border_1()
        .border_color(color)
        .when(kind != Slot::Empty, |d| d.bg(color))
}

/// The app mark: two brackets around a square that fills up.
fn mark(p: &Palette, size: f32, fill: f32) -> Div {
    let line = px(size * 0.08);
    let bracket = || {
        div()
            .w(px(size * 0.24))
            .h_full()
            .border_color(rgb(p.muted))
            .border_t(line)
            .border_b(line)
    };
    row()
        .flex_none()
        .size(px(size))
        .justify_between()
        .child(bracket().border_l(line))
        .child(
            div()
                .size(px(size * 0.36))
                .flex()
                .items_end()
                .border_1()
                .border_color(rgb(if fill == 1. { p.blue } else { p.edge }))
                .child(div().w_full().h(relative(fill)).bg(rgb(p.blue))),
        )
        .child(bracket().border_r(line))
}

fn cell(width: f32) -> Div {
    div().w(px(width)).flex_none()
}

fn size_label(bytes: Option<u64>) -> String {
    bytes.map_or_else(|| strings::UNKNOWN.into(), strings::size_text)
}

fn title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

/// A page of settings or actions, under its name.
fn page(heading: &'static str, action: Option<Button>, content: Div) -> Div {
    let content = content.max_w(px(PAGE)).gap(px(32.)).px_5().pt_2().pb_8();
    column()
        .flex_1()
        .min_h_0()
        .child(
            row()
                .flex_none()
                .h(px(56.))
                .max_w(px(PAGE))
                .px_5()
                .justify_between()
                .child(title(heading))
                .children(action),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .child(content.size_full().overflow_y_scrollbar()),
        )
}

fn subtitle(text: &'static str) -> Div {
    div()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn section(heading: &'static str) -> Div {
    column().flex_none().gap(px(14.)).child(subtitle(heading))
}

/// A section that says what it is for.
fn explained(p: &Palette, heading: &'static str, hint: &'static str) -> Div {
    let heading = column()
        .child(subtitle(heading))
        .child(div().text_color(rgb(p.muted)).child(hint));
    column().flex_none().gap(px(14.)).child(heading)
}

fn panel(p: &Palette) -> Div {
    column()
        .rounded(px(12.))
        .border_1()
        .border_color(rgb(p.line))
}

/// A line under the first one of a panel, for a switch or a button.
fn option(p: &Palette, text: &'static str) -> Div {
    row()
        .min_h(px(48.))
        .gap(px(14.))
        .pl(px(14.))
        .pr(px(12.))
        .border_t_1()
        .border_color(rgb(p.line))
        .child(grow().child(text))
}

/// A square for an icon, which is lit while what it stands for is on.
fn tile(p: &Palette, lit: bool, icon: impl IntoElement) -> Div {
    let (back, front) = if lit {
        (p.selected, p.text)
    } else {
        (p.raise, p.muted)
    };
    row()
        .relative()
        .flex_none()
        .size(px(40.))
        .justify_center()
        .rounded(px(10.))
        .bg(rgb(back))
        .text_color(rgb(front))
        .child(icon)
}

/// The state of what a tile stands for, in its corner.
fn badge(p: &Palette, kind: Slot) -> Div {
    div()
        .absolute()
        .right(px(-3.))
        .bottom(px(-3.))
        .p(px(2.))
        .rounded(px(4.))
        .bg(rgb(p.panel))
        .child(slot(p, kind, 9.))
}

/// The name of something, and what there is to know about it.
fn about(p: &Palette, name: impl Into<SharedString>, note: impl Into<SharedString>) -> Div {
    grow()
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(name.into()),
        )
        .child(div().text_color(rgb(p.muted)).child(note.into()))
}

/// The logo of an agent, or a robot for the ones that Berth does not know.
fn agent_logo(svg: Option<&'static [u8]>, size: f32) -> Icon {
    svg.map_or_else(|| glyph(IconName::Bot), |svg| Icon::default().data(svg))
        .size(px(size))
}

/// What a line of a page is about. Its control goes next to it.
fn segments(p: &Palette) -> Div {
    row()
        .flex_none()
        .h(px(32.))
        .p(px(2.))
        .rounded_md()
        .bg(rgb(p.raise))
}

fn action_icon(action: GroupAction) -> Icon {
    glyph(match action {
        GroupAction::Start => IconName::Play,
        GroupAction::Stop => IconName::CircleStop,
        GroupAction::Restart => IconName::RotateCw,
    })
}

/// What the interface needs from an image or a volume.
struct DiskRow<'a> {
    id: &'a str,
    label: String,
    size: Option<u64>,
    in_use: bool,
    used_by: &'a str,
}

impl State {
    fn palette(&self) -> &'static Palette {
        palette(self.settings.light)
    }

    fn slot_of(&self, item: &Container) -> Slot {
        if self.pending_actions.contains_key(&item.id) {
            Slot::Busy
        } else if self.failures.contains_key(&item.id) {
            Slot::Failed
        } else if item.running {
            Slot::Running
        } else {
            Slot::Empty
        }
    }

    // Sidebar

    fn nav(
        &self,
        view: View,
        label: &'static str,
        icon: Icon,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette();
        let active = self.view == view;
        let news = view == View::Settings
            && (matches!(self.updater, UpdateState::Minor(_) | UpdateState::Ready(_))
                || self.docker.is_outdated());
        pressable(row().id(label), p)
            .aria_label(label)
            .aria_selected(active)
            .h(px(34.))
            .flex_none()
            .gap(px(10.))
            .px(px(9.))
            .rounded_md()
            .text_color(rgb(if active { p.text } else { p.muted }))
            .when(active, |d| {
                d.bg(rgb(p.raise)).font_weight(FontWeight::MEDIUM)
            })
            .hover(|d| d.bg(rgb(p.raise)).text_color(rgb(p.text)))
            .child(
                icon.size(px(16.))
                    .text_color(rgb(if active { p.blue } else { p.muted })),
            )
            .map(|d| {
                if narrow {
                    d.justify_center().tooltip(tip(label))
                } else {
                    d.child(grow().child(label))
                }
            })
            .when(news, |d| d.child(slot(p, Slot::Running, 7.)))
            .on_click(cx.listener(move |this, _, window, cx| this.switch_view(view, window, cx)))
    }

    fn sidebar(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let group = |label: &'static str| {
            column()
                .flex_none()
                .gap(px(2.))
                .mb(px(18.))
                .when(!narrow, |d| {
                    d.child(
                        div()
                            .px(px(10.))
                            .pb_1()
                            .text_size(px(12.))
                            .text_color(rgb(p.muted))
                            .child(label),
                    )
                })
        };
        column()
            .w(px(if narrow { RAIL } else { SIDEBAR }))
            .flex_none()
            .h_full()
            .px(px(if narrow { 8. } else { 10. }))
            .pb(px(10.))
            .child(
                row()
                    .flex_none()
                    .h(px(56.))
                    .gap(px(10.))
                    .px(px(9.))
                    .child(mark(p, 20., 1.))
                    .when(!narrow, |d| d.child(title(strings::APP))),
            )
            .child(
                group(strings::WORKLOADS)
                    .child(self.nav(
                        View::Containers,
                        strings::CONTAINERS,
                        glyph(IconName::Container),
                        narrow,
                        cx,
                    ))
                    .when(self.has_cluster || self.view == View::Kubernetes, |d| {
                        d.child(self.nav(
                            View::Kubernetes,
                            strings::KUBERNETES,
                            ship_wheel(),
                            narrow,
                            cx,
                        ))
                    })
                    .child(self.nav(
                        View::Sandboxes,
                        strings::SANDBOXES,
                        glyph(IconName::Bot),
                        narrow,
                        cx,
                    )),
            )
            .child(
                group(strings::STORAGE)
                    .child(self.nav(
                        View::Images,
                        strings::IMAGES,
                        glyph(IconName::Layers),
                        narrow,
                        cx,
                    ))
                    .child(self.nav(
                        View::Volumes,
                        strings::VOLUMES,
                        glyph(IconName::HardDrive),
                        narrow,
                        cx,
                    )),
            )
            .child(div().flex_1())
            .child(self.nav(
                View::Settings,
                strings::SETTINGS,
                glyph(IconName::Settings),
                narrow,
                cx,
            ))
            .child(self.engine(narrow, cx))
    }

    fn engine(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let online = self.connection.is_ok();
        let (kind, status) = match (self.engine_busy, online) {
            (true, _) if self.install_progress.is_some() => (Slot::Busy, strings::INSTALLING),
            (true, true) => (Slot::Busy, strings::STOPPING),
            (true, false) if self.connection == Err(strings::SHRINKING) => {
                (Slot::Busy, strings::ENGINE_IS_OFF)
            }
            (true, false) if self.updating_docker() => (Slot::Busy, strings::UPDATING),
            (true, false) => (Slot::Busy, strings::STARTING),
            (false, true) => (Slot::Running, strings::ENGINE_ON),
            (false, false) => (Slot::Empty, strings::ENGINE_IS_OFF),
        };
        let detail = match (self.connection, &self.distro) {
            (Err(reason), _) if reason != strings::ENGINE_OFF && !self.updating_docker() => reason,
            (_, Some(distro)) => distro.as_str(),
            (Ok(text) | Err(text), None) => text,
        }
        .to_owned();
        let action = if online {
            strings::POWER_OFF
        } else {
            strings::POWER_ON
        };
        row()
            .flex_none()
            .mt_2()
            .pt(px(10.))
            .gap(px(10.))
            .border_t_1()
            .border_color(rgb(p.line))
            .when(narrow, |d| d.justify_center())
            .when(!narrow, |d| {
                d.pl(px(10.)).child(slot(p, kind, 10.)).child(
                    grow()
                        .child(div().font_weight(FontWeight::MEDIUM).child(status))
                        .child(
                            div()
                                .id("engine-detail")
                                .truncate()
                                .text_size(px(12.))
                                .text_color(rgb(p.muted))
                                .tooltip(tip(detail.clone()))
                                .child(detail),
                        ),
                )
            })
            // Another program owns the engine when there is no distribution to power.
            .when(self.distro.is_some(), |d| {
                d.child(
                    icon_button("engine-power", action, glyph(IconName::Power))
                        .loading(self.engine_busy)
                        .disabled(self.engine_busy || self.is_occupied())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if online && state::running(&this.containers) > 0 {
                                this.ask(Dialog::StopEngine, cx);
                            } else {
                                this.set_engine_power(!online, cx);
                            }
                        })),
                )
            })
    }

    // Shared pieces

    fn banner(&self, cx: &Context<Self>) -> Option<Div> {
        let p = self.palette();
        let strip = |text: &str, bg: u32, fg: u32| {
            row()
                .flex_none()
                .gap_3()
                .pl_4()
                .pr_2()
                .min_h(px(40.))
                .bg(rgb(bg))
                .text_color(rgb(fg))
                .child(
                    grow()
                        .py_2()
                        .child(text.chars().take(180).collect::<String>()),
                )
        };
        let dismiss = |clear: fn(&mut Self)| {
            icon_button("dismiss", strings::DISMISS, glyph(IconName::X)).on_click(cx.listener(
                move |this, _, _, cx| {
                    clear(this);
                    cx.notify();
                },
            ))
        };
        if let Some(error) = &self.error {
            let strip = strip(error, p.red_bg, p.red);
            return Some(strip.child(dismiss(|this| this.error = None)));
        }
        if let Some((notice, _)) = &self.notice {
            return Some(strip(notice, p.selected, p.text));
        }
        let text = strings::loaded_latest(self.loaded.as_ref()?);
        Some(
            strip(&text, p.selected, p.text)
                .child(
                    div()
                        .flex_none()
                        .font_family(MONO)
                        .text_size(px(12.))
                        .child(strings::PULL_POLICY),
                )
                .child(self.copy_button(strings::PULL_POLICY, cx))
                .child(dismiss(|this| this.loaded = None)),
        )
    }

    fn copy_button(&self, text: impl Into<SharedString>, cx: &Context<Self>) -> Button {
        let text = text.into();
        icon_button(text.clone(), strings::COPY, IconName::Copy).on_click(cx.listener(
            move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                this.show_notice(strings::COPIED.into(), cx);
                cx.notify();
            },
        ))
    }

    fn find(&self, input: &Entity<InputState>) -> Input {
        let p = self.palette();
        Input::new(input).h(px(34.)).bg(rgb(p.raise)).prefix(
            Icon::new(IconName::Search)
                .size(px(15.))
                .text_color(rgb(p.muted)),
        )
    }

    fn find_items(&self) -> Input {
        self.find(&self.search).suffix(
            div()
                .text_size(px(12.))
                .text_color(rgb(self.palette().muted))
                .child(strings::SEARCH_KEYS),
        )
    }

    fn segment(
        &self,
        label: impl Into<SharedString>,
        active: bool,
        pick: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette();
        let label = label.into();
        pressable(row().id(label.clone()), p)
            .aria_selected(active)
            .h_full()
            .px(px(9.))
            .rounded(px(5.))
            .whitespace_nowrap()
            .text_color(rgb(if active { p.text } else { p.muted }))
            .hover(|d| d.text_color(rgb(p.text)))
            .when(active, |d| {
                d.bg(rgb(p.panel)).font_weight(FontWeight::MEDIUM)
            })
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                pick(this, cx);
                cx.notify();
            }))
    }

    fn refresh_button(&self, cx: &Context<Self>) -> Button {
        let icon = Icon::new(IconName::RefreshCw).size(px(16.));
        Button::new("refresh")
            .ghost()
            .size(px(28.))
            .px_0()
            .accessibility_label(strings::REFRESH)
            .tooltip(strings::REFRESH)
            .child(if self.refreshing.is_some() {
                icon.with_animation(
                    "refresh-spin",
                    Animation::new(state::REFRESH_PERIOD).repeat(),
                    |icon, phase| icon.transform(Transformation::rotate(percentage(phase))),
                )
                .into_any_element()
            } else {
                icon.into_any_element()
            })
            .disabled(
                !self.can_refresh
                    || self.engine_busy
                    || (self.view.is_disk() && self.disk_job.is_some())
                    || self.refreshing.is_some(),
            )
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
    }

    fn empty(&self, text: impl Into<SharedString>) -> Div {
        div()
            .px_4()
            .py_6()
            .text_center()
            .text_color(rgb(self.palette().muted))
            .child(text.into())
    }

    // The whole pane while there is no engine to talk to

    fn gate(&self, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let step = self
            .install_progress
            .and_then(|text| strings::INSTALL_STEPS.iter().position(|s| *s == text));
        let (heading, text) = if step.is_some() {
            (strings::INSTALLING_ENGINE, strings::INSTALLING_HINT)
        } else if self.wsl_required {
            (strings::WSL_MISSING, strings::WSL_REQUIRED)
        } else if self.can_install {
            (strings::INSTALL_ENGINE, strings::INSTALL_HINT)
        } else if self.distro.is_some() {
            let heading = match self.connection {
                Err(text @ (strings::SHRINKING | strings::UPDATING_DOCKER)) => text,
                _ if self.engine_busy => strings::STARTING_ENGINE,
                Ok(text) | Err(text) => text,
            };
            (heading, strings::SAFE_ON_DISK)
        } else {
            let (Ok(text) | Err(text)) = self.connection;
            (text, strings::WAITING)
        };
        let fill = match step {
            Some(step) => (step as f32 + 0.5) / strings::INSTALL_STEPS.len() as f32,
            None if self.engine_busy => 0.5,
            None => 0.,
        };
        column()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap_3()
            .p_8()
            .text_center()
            .child(mark(p, 100., fill).mb_2())
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(heading),
            )
            .child(
                div()
                    .max_w(px(420.))
                    .text_size(px(14.))
                    .text_color(rgb(p.muted))
                    .child(text),
            )
            .map(|d| {
                if let Some(step) = step {
                    return d.child(self.install_steps(step));
                }
                let (id, label) = if self.can_install {
                    ("install-engine", strings::INSTALL)
                } else if self.distro.is_some() {
                    ("start-engine", strings::POWER_ON)
                } else {
                    return d;
                };
                d.child(
                    button(id, label)
                        .primary()
                        .mt_2()
                        .h(px(38.))
                        .loading(self.engine_busy)
                        .disabled(self.engine_busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.can_install {
                                this.install_engine(cx);
                            } else {
                                this.set_engine_power(true, cx);
                            }
                        })),
                )
            })
    }

    fn install_steps(&self, current: usize) -> Div {
        let p = self.palette();
        column()
            .mt_2()
            .gap(px(10.))
            .children(strings::INSTALL_STEPS.iter().enumerate().map(|(i, step)| {
                row()
                    .gap(px(10.))
                    .text_color(rgb(if i > current { p.muted } else { p.text }))
                    .child(row().w(px(16.)).justify_center().child(if i < current {
                        Icon::new(IconName::Check)
                            .size(px(16.))
                            .text_color(rgb(p.blue))
                            .into_any_element()
                    } else {
                        let kind = if i == current {
                            Slot::Busy
                        } else {
                            Slot::Empty
                        };
                        slot(p, kind, 10.).into_any_element()
                    }))
                    .child(step.trim_end_matches('…'))
            }))
    }

    // Containers: the list

    fn container_row(&self, item: &Container, cx: &Context<Self>) -> impl IntoElement + use<> {
        let p = self.palette();
        let id = item.id.clone();
        let metrics = self.metrics.get(&id);
        let pending = self.pending_actions.get(&id).copied();
        let picked = self.project.is_none() && self.selected.contains_key(&id);
        let kind = self.slot_of(item);
        let (detail, color) = match (pending, self.failures.get(&id)) {
            (Some(action), _) => (strings::doing(action).to_owned(), p.amber),
            (_, Some((action, _))) => (strings::did_not(*action).to_owned(), p.red),
            _ => (item.image.clone(), p.muted),
        };
        let port = item.port.map(|port| {
            let text = strings::port(port);
            if item.running && item.public_port == Some(port) {
                let url = strings::localhost(port);
                div()
                    .id("port")
                    .cursor_pointer()
                    .text_color(rgb(p.blue))
                    .hover(|d| d.underline())
                    .tooltip(tip(strings::open_url(&url)))
                    .child(text)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        cx.open_url(&url);
                    })
                    .into_any_element()
            } else {
                div()
                    .text_color(rgb(p.muted))
                    .child(text)
                    .into_any_element()
            }
        });
        let action = if item.running {
            GroupAction::Stop
        } else {
            GroupAction::Start
        };
        let (pick, run) = (id.clone(), id.clone());
        pressable(row().id(SharedString::from(id)), p)
            .aria_label(item.name.clone())
            .aria_selected(picked)
            .group("row")
            .flex_none()
            .h(px(48.))
            .pl(px(37.))
            .when(picked, |d| d.bg(rgb(p.selected)))
            .when(!picked, |d| d.hover(|d| d.bg(rgb(p.raise))))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.select(&pick, event.modifiers().control, cx);
            }))
            .child(if pending.is_some() {
                slot(p, kind, 10.)
                    .with_animation(
                        "status-pulse",
                        Animation::new(Duration::from_millis(1200)).repeat(),
                        |slot, phase| {
                            slot.opacity(0.6 + 0.25 * (phase * std::f32::consts::TAU).cos())
                        },
                    )
                    .into_any_element()
            } else {
                slot(p, kind, 10.).into_any_element()
            })
            .child(
                grow()
                    .ml(px(11.))
                    .child(
                        div()
                            .id("name")
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .tooltip(tip(item.name.clone()))
                            .child(item.label().to_owned()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(color))
                            .child(detail),
                    ),
            )
            .child(cell(PORT).pl_2().children(port))
            .child(
                cell(CPU)
                    .text_right()
                    .children(metrics.and_then(|m| m.cpu).map(strings::cpu_percent)),
            )
            .child(
                cell(RAM)
                    .text_right()
                    .children(metrics.and_then(|m| m.ram).map(strings::ram)),
            )
            .child(
                row()
                    .w(px(ACTION))
                    .flex_none()
                    .justify_center()
                    .when(!picked, |d| {
                        d.invisible().group_hover("row", |d| d.visible())
                    })
                    .when(pending.is_none(), |d| {
                        d.child(
                            icon_button(
                                "toggle",
                                strings::act_on(action, item.label()),
                                action_icon(action),
                            )
                            .disabled(self.engine_busy)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.run_one(&run, action.into(), cx);
                                },
                            )),
                        )
                    }),
            )
    }

    fn project_row(&self, group: &[Container], cx: &Context<Self>) -> impl IntoElement + use<> {
        let p = self.palette();
        let name = group[0].project.clone();
        let loose = name == STANDALONE;
        let label = if loose { strings::NO_PROJECT } else { &name };
        let picked = self.project.as_ref() == Some(&name);
        let collapsed = self.collapsed.contains(&name);
        let running = state::running(group);
        let action = if running > 0 {
            GroupAction::Stop
        } else {
            GroupAction::Start
        };
        let busy = self.engine_busy
            || group
                .iter()
                .any(|c| self.pending_actions.contains_key(&c.id));
        let (pick, fold, run) = (name.clone(), name.clone(), name.clone());
        pressable(row().id(SharedString::from(format!("project-{name}"))), p)
            .aria_label(label.to_owned())
            .aria_selected(picked)
            .group("project")
            .flex_none()
            .h(px(38.))
            .gap_2()
            .pl(px(9.))
            .when(picked, |d| d.bg(rgb(p.selected)))
            .when(!picked, |d| d.hover(|d| d.bg(rgb(p.raise))))
            .on_click(cx.listener(move |this, _, _, cx| this.select_project(&pick, cx)))
            .child(
                icon_button(
                    "fold",
                    if collapsed {
                        strings::EXPAND
                    } else {
                        strings::COLLAPSE
                    },
                    if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    },
                )
                .size(px(20.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    state::toggle(&mut this.collapsed, &fold);
                    cx.notify();
                })),
            )
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label.to_owned()),
            )
            .child(
                row()
                    .id("tally")
                    .flex_none()
                    .gap(px(3.))
                    .tooltip(tip(strings::running_of(running, group.len())))
                    .children(group.iter().map(|c| slot(p, self.slot_of(c), 7.))),
            )
            .child(div().flex_1())
            .when(!loose, |d| {
                d.child(
                    row()
                        .w(px(ACTION))
                        .flex_none()
                        .justify_center()
                        .when(!picked, |d| {
                            d.invisible().group_hover("project", |d| d.visible())
                        })
                        .child(
                            icon_button(
                                "toggle",
                                strings::act_on(action, &name),
                                action_icon(action),
                            )
                            .disabled(busy)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.run_project(&run, action, cx);
                                },
                            )),
                        ),
                )
            })
    }

    fn container_list(&self, width: f32, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let mut list = column().pb_3();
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
            list = list.child(self.project_row(group, cx));
            if !self.collapsed.contains(&group[0].project) {
                list = list.children(visible.map(|item| self.container_row(item, cx)));
            }
        }
        if empty {
            list = list.child(self.empty(if self.query.is_empty() {
                strings::NO_CONTAINERS
            } else {
                strings::NO_MATCHES
            }));
        }
        column()
            .w(px(width))
            .flex_none()
            .h_full()
            .child(
                row()
                    .flex_none()
                    .h(px(56.))
                    .gap(px(10.))
                    .pl_4()
                    .pr_3()
                    .child(title(strings::CONTAINERS))
                    .child(
                        div()
                            .text_color(rgb(p.muted))
                            .child(strings::running(state::running(&self.containers))),
                    )
                    .child(div().flex_1())
                    .child(self.refresh_button(cx)),
            )
            .child(div().flex_none().pl_4().pr_3().child(self.find_items()))
            .child(
                row()
                    .flex_none()
                    .h(px(36.))
                    .pl(px(38.))
                    .text_size(px(12.))
                    .text_color(rgb(p.muted))
                    .child(grow().child(strings::NAME))
                    .child(cell(PORT).pl_2().child(strings::PORT))
                    .child(cell(CPU).text_right().child(strings::CPU))
                    .child(cell(RAM).text_right().child(strings::RAM))
                    .child(cell(ACTION)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(list.size_full().overflow_y_scrollbar()),
            )
    }

    /// Lies over the line between the list and the detail, wider than the line
    /// so it is easy to grab.
    fn splitter(&self, list: f32, sidebar: f32, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette();
        let dragging = cx.active_drag_cursor_style() == Some(CursorStyle::ResizeColumn);
        div()
            .id("list-splitter")
            .group("splitter")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(list - SPLITTER / 2.))
            .w(px(SPLITTER))
            .flex()
            .justify_center()
            .cursor_col_resize()
            .child(
                div()
                    .w(px(1.))
                    .h_full()
                    .group_hover("splitter", |d| d.bg(rgb(p.blue)))
                    .when(dragging, |d| d.bg(rgb(p.blue))),
            )
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.list_width = None;
                    cx.notify();
                }
            }))
            .on_drag(ListDrag, |_, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| EmptyView)
            })
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<ListDrag>, _, cx| {
                    let width = Some(state::list_width(f32::from(e.event.position.x) - sidebar));
                    if this.list_width != width {
                        this.list_width = width;
                        cx.notify();
                    }
                }),
            )
    }

    // Containers: the detail

    fn detail(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let pane = column()
            .flex_1()
            .min_w_0()
            .h_full()
            .border_l_1()
            .border_color(rgb(p.line));
        let chosen: Vec<_> = self.chosen().collect();
        let [first, ..] = chosen[..] else {
            return pane
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(rgb(p.muted))
                .child(mark(p, 48., 0.))
                .child(div().max_w(px(300.)).text_center().child(strings::LOG_HINT));
        };
        let single = self.single();
        let failures = chosen.iter().filter_map(|c| {
            let (action, message) = self.failures.get(&c.id)?;
            Some(self.failure(c, *action, message))
        });
        let failures: Vec<_> = failures.collect();
        let bar = row()
            .flex_none()
            .min_h(px(40.))
            .px_4()
            .border_b_1()
            .border_color(rgb(p.line));
        let bar = if single.is_some() {
            bar.gap_5()
                .child(self.tab(strings::LOGS, false, cx))
                .child(self.tab(strings::DETAILS, true, cx))
        } else {
            bar.gap(px(6.))
                .pb_2()
                .flex_wrap()
                .children(chosen.iter().map(|c| self.chip(c, cx)))
        };
        pane.child(self.detail_header(first, &chosen, single, cx))
            .children(failures)
            .child(bar)
            .map(|d| match single {
                Some(item) if self.details => d.child(self.container_details(item, cx)),
                _ => d.child(self.log_bar(narrow, cx)).child(self.log_list(cx)),
            })
    }

    fn detail_header(
        &self,
        first: &Container,
        chosen: &[&Container],
        single: Option<&Container>,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.palette();
        let running = state::running(chosen.iter().copied());
        let stopped = chosen.len() - running;
        let busy = self.engine_busy
            || chosen
                .iter()
                .any(|c| self.pending_actions.contains_key(&c.id));
        let (heading, status) = match (single, self.project.as_deref()) {
            (Some(item), _) => (
                item.label().to_owned(),
                match self.pending_actions.get(&item.id) {
                    Some(action) => strings::doing(*action).to_owned(),
                    None => strings::status(&item.status, &item.image),
                },
            ),
            (None, project) => (
                match project {
                    Some(STANDALONE) => strings::NO_PROJECT.into(),
                    Some(project) => project.into(),
                    None => strings::containers(chosen.len()),
                },
                strings::running_of(running, chosen.len()),
            ),
        };
        let kind = match single {
            Some(item) => self.slot_of(item),
            None if busy => Slot::Busy,
            None if running > 0 => Slot::Running,
            None => Slot::Empty,
        };
        let act = |action: GroupAction, label: String| {
            button(strings::act(action), label)
                .icon(action_icon(action).size(px(14.)))
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.run_chosen(action, cx)))
        };
        let start = match (running, stopped) {
            (0, _) if self.failures.contains_key(&first.id) && single.is_some() => {
                strings::TRY_AGAIN.into()
            }
            (0, _) => strings::act(GroupAction::Start).into(),
            (_, 1) => {
                let item = chosen.iter().find(|c| !c.running).unwrap_or(&chosen[0]);
                strings::act_on(GroupAction::Start, item.label())
            }
            _ => strings::start_stopped(stopped),
        };
        row()
            .flex_none()
            .h(px(72.))
            .px_4()
            .gap_3()
            .child(
                grow().child(title(heading).truncate()).child(
                    row()
                        .gap_2()
                        .text_color(rgb(p.muted))
                        .child(slot(p, kind, 10.))
                        .child(grow().truncate().child(status)),
                ),
            )
            .child(
                row()
                    .flex_none()
                    .gap(px(6.))
                    .when(stopped > 0, |d| {
                        d.child(act(GroupAction::Start, start).when(running == 0, |b| b.primary()))
                    })
                    .when_some(single.filter(|c| c.running), |d, item| {
                        let id = item.id.clone();
                        d.child(
                            button("shell", strings::SHELL)
                                .icon(Icon::new(IconName::SquareTerminal).size(px(14.)))
                                .tooltip(strings::OPEN_SHELL)
                                .disabled(busy)
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.open_shell(&id, cx)),
                                ),
                        )
                    })
                    .when(running > 0, |d| {
                        d.children(
                            [GroupAction::Restart, GroupAction::Stop]
                                .map(|action| act(action, strings::act(action).into())),
                        )
                    })
                    .children(single.map(|item| self.more_menu(item, busy, cx))),
            )
    }

    fn more_menu(
        &self,
        item: &Container,
        busy: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = cx.weak_entity();
        let (id, running) = (item.id.clone(), item.running);
        Button::new("more")
            .secondary()
            .size(px(32.))
            .px_0()
            .icon(Icon::new(IconName::Ellipsis).size(px(16.)))
            .accessibility_label(strings::MORE)
            .tooltip(strings::MORE)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let (copy, delete, state) = (id.clone(), id.clone(), state.clone());
                menu.min_w(px(220.))
                    .item(
                        PopupMenuItem::new(strings::COPY_ID)
                            .icon(IconName::Copy)
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            }),
                    )
                    .item(
                        PopupMenuItem::new(if running {
                            strings::STOP_TO_DELETE
                        } else {
                            strings::DELETE_CONTAINER
                        })
                        .icon(glyph(IconName::Trash))
                        .danger()
                        .disabled(running || busy)
                        .on_click(move |_, _, cx| {
                            let _ = state.update(cx, |this, cx| {
                                this.ask(Dialog::Delete(delete.clone()), cx);
                            });
                        }),
                    )
            })
    }

    fn failure(&self, item: &Container, action: PendingAction, message: &str) -> Div {
        let p = self.palette();
        let (heading, hint) = if strings::is_port_conflict(message) {
            (strings::PORT_TAKEN, Some(strings::PORT_TAKEN_HINT))
        } else {
            (strings::did_not(action), None)
        };
        div()
            .flex()
            .flex_none()
            .gap_3()
            .mx_4()
            .mb_3()
            .px(px(14.))
            .py_3()
            .rounded_lg()
            .bg(rgb(p.red_bg))
            .child(
                Icon::new(IconName::TriangleAlert)
                    .size(px(16.))
                    .mt(px(1.))
                    .text_color(rgb(p.red)),
            )
            .child(
                grow()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(strings::detail(item.label(), heading)),
                    )
                    .children(hint)
                    .child(
                        div()
                            .font_family(MONO)
                            .text_size(px(12.))
                            .text_color(rgb(p.muted))
                            .child(message.chars().take(400).collect::<String>()),
                    ),
            )
    }

    fn tab(&self, label: &'static str, details: bool, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette();
        let active = self.details == details;
        pressable(row().id(label), p)
            .role(Role::Tab)
            .aria_selected(active)
            .h(px(40.))
            .px(px(2.))
            .text_color(rgb(if active { p.text } else { p.muted }))
            .hover(|d| d.text_color(rgb(p.text)))
            .border_b_2()
            .when(active, |d| {
                d.font_weight(FontWeight::MEDIUM)
                    .border_color(rgb(p.blue))
                    .border_t_0()
                    .border_l_0()
                    .border_r_0()
            })
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.show_details(details, cx)))
    }

    fn chip(&self, item: &Container, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette();
        let color = self.selected.get(&item.id).map(|&i| p.series[i]);
        let id = item.id.clone();
        pressable(row().id(SharedString::from(format!("chip-{id}"))), p)
            .aria_label(item.label().to_owned())
            .aria_toggled(if color.is_some() {
                Toggled::True
            } else {
                Toggled::False
            })
            .flex_none()
            .h(px(26.))
            .px_2()
            .gap(px(7.))
            .rounded(px(5.))
            .map(|d| match color {
                Some(_) => d.bg(rgb(p.raise)),
                None => d.text_color(rgb(p.muted)).line_through(),
            })
            .hover(|d| d.bg(rgb(p.line)))
            .tooltip(tip(strings::toggle_logs(item.label(), color.is_some())))
            .child(
                div()
                    .size(px(8.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(color.unwrap_or(p.edge))),
            )
            .child(item.label().to_owned())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_logs(&id);
                cx.notify();
            }))
    }

    fn log_bar(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let paused = self.logs.paused;
        let (label, icon) = if paused {
            (strings::RESUME, IconName::Play)
        } else {
            (strings::PAUSE, IconName::Pause)
        };
        let tool = |id: &'static str, label: &'static str, icon: Icon| {
            let icon = icon.size(px(14.));
            if narrow {
                Button::new(id)
                    .secondary()
                    .size(px(32.))
                    .px_0()
                    .accessibility_label(label)
                    .tooltip(label)
                    .icon(icon)
            } else {
                button(id, label).icon(icon)
            }
        };
        let level = |label: String, level: Option<Level>| {
            self.segment(
                label,
                self.logs.filter == level,
                move |this, _| {
                    this.logs.filter = level;
                    this.logs.refilter();
                },
                cx,
            )
        };
        column()
            .flex_none()
            .child(
                row()
                    .h(px(52.))
                    .px_4()
                    .gap_2()
                    .child(grow().child(self.find(&self.log_input)))
                    .child(
                        segments(p)
                            .child(level(strings::ALL.into(), None))
                            .child(level(
                                strings::warnings(self.logs.count(Level::Warn)),
                                Some(Level::Warn),
                            ))
                            .child(level(
                                strings::errors(self.logs.count(Level::Error)),
                                Some(Level::Error),
                            )),
                    )
                    .child(
                        Button::new("wrap")
                            .secondary()
                            .size(px(32.))
                            .px_0()
                            .accessibility_label(strings::WRAP_LINES)
                            .tooltip(strings::WRAP_LINES)
                            .toggled(self.wrap_logs)
                            .selected(self.wrap_logs)
                            .icon(glyph(IconName::TextWrap).size(px(14.)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.wrap_logs = !this.wrap_logs;
                                this.logs.list.remeasure();
                                cx.notify();
                            })),
                    )
                    .child(self.copy_logs_button(cx))
                    .child(tool("pause", label, Icon::new(icon)).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.logs.toggle_pause();
                            cx.notify();
                        },
                    )))
                    .child(
                        tool("clear", strings::CLEAR, glyph(IconName::Eraser)).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.logs.clear();
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .when(paused, |d| {
                d.child(
                    div()
                        .px_4()
                        .py(px(6.))
                        .bg(rgb(p.amber_bg))
                        .text_color(rgb(p.amber))
                        .child(strings::paused(self.logs.waiting(), PAUSE_LIMIT)),
                )
            })
    }

    fn copy_logs_button(&self, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let icon = if self.copied.is_some() {
            Icon::new(IconName::Check).text_color(rgb(p.blue))
        } else {
            Icon::new(IconName::Copy)
        };
        div()
            .relative()
            .flex_none()
            .child(
                Button::new("copy-logs")
                    .secondary()
                    .size(px(32.))
                    .px_0()
                    .accessibility_label(strings::COPY_LOGS)
                    .tooltip(strings::COPY_LOGS)
                    .icon(icon.size(px(14.)))
                    .disabled(self.logs.len() == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_logs(cx))),
            )
            .children(self.copied.as_ref().map(|(lines, _)| {
                // Above the log lines, which are drawn later.
                deferred(
                    div()
                        .absolute()
                        .top(px(38.))
                        .right_0()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(p.edge))
                        .bg(rgb(p.raise))
                        .text_size(px(12.))
                        .whitespace_nowrap()
                        .child(strings::copied(*lines)),
                )
            }))
    }

    fn log_list(&self, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let area = div().relative().flex_1().min_h_0().w_full();
        if self.logs.len() == 0 {
            return area.child(self.empty(if self.logs.has_lines() {
                strings::NO_MATCHES
            } else if self.view == View::Kubernetes && self.selected.is_empty() {
                strings::APP_NO_LOGS
            } else {
                strings::NO_LOGS
            }));
        }
        let single = self.is_one_source();
        let wrap = self.wrap_logs;
        area.child(
            list(
                self.logs.list.clone(),
                cx.processor(move |this, i: usize, _, _| {
                    let Some(line) = this.logs.at(i) else {
                        return Empty.into_any_element();
                    };
                    let message = SharedString::from(line.message.clone());
                    let color = this
                        .selected
                        .get(line.id.as_ref())
                        .map_or(p.muted, |&i| p.series[i]);
                    let level = match line.level {
                        Level::Info => None,
                        Level::Warn => Some((strings::LOG_WARN, p.amber, p.amber_bg)),
                        Level::Error => Some((strings::LOG_ERROR, p.red, p.red_bg)),
                    };
                    div()
                        .flex()
                        .items_start()
                        .id(i)
                        .w_full()
                        .min_h(px(LOG_ROW))
                        .px_4()
                        .py(px(2.))
                        .gap_3()
                        .font_family(MONO)
                        .text_size(px(12.))
                        .line_height(px(LOG_ROW - 4.))
                        .hover(|d| d.bg(rgb(p.raise)))
                        .when_some(level, |d, (_, _, bg)| d.bg(rgb(bg)))
                        .child(
                            div()
                                .flex_none()
                                .w(px(88.))
                                .text_color(rgb(p.muted))
                                .child(line.time.clone()),
                        )
                        .when(!single, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .w(px(80.))
                                    .truncate()
                                    .text_color(rgb(color))
                                    .child(SharedString::from(line.name.clone())),
                            )
                        })
                        .when_some(level, |d, (label, fg, _)| {
                            d.child(div().flex_none().text_color(rgb(fg)).child(label))
                        })
                        .child(if wrap {
                            grow().child(message).into_any_element()
                        } else {
                            let shown = &message[..message.floor_char_boundary(LOG_BYTES)];
                            grow()
                                .id("message")
                                .truncate()
                                .child(shown.to_owned())
                                .tooltip(tip(message))
                                .into_any_element()
                        })
                        .into_any_element()
                }),
            )
            .size_full(),
        )
        .vertical_scrollbar(&self.logs.list)
    }

    fn container_details(&self, item: &Container, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let section = |heading: &'static str, none: &'static str, rows: Vec<Div>| {
            column()
                .flex_none()
                .child(
                    div()
                        .mb_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(heading),
                )
                .when(rows.is_empty(), |d| {
                    d.child(div().text_color(rgb(p.muted)).child(none))
                })
                .children(rows)
        };
        let entry = |key: &str, value: &str| {
            div()
                .flex()
                .flex_none()
                .gap_3()
                .py(px(7.))
                .border_b_1()
                .border_color(rgb(p.line))
                .child(
                    div()
                        .w(relative(0.38))
                        .flex_none()
                        .font_family(MONO)
                        .text_size(px(12.))
                        .text_color(rgb(p.muted))
                        .child(key.to_owned()),
                )
                .child(
                    grow()
                        .font_family(MONO)
                        .text_size(px(12.))
                        .child(value.to_owned()),
                )
        };
        let mut content = column()
            .gap(px(26.))
            .px_4()
            .pt(px(18.))
            .pb_6()
            .child(section(
                strings::CONTAINER,
                strings::UNKNOWN,
                vec![
                    entry(strings::NAME, &item.name),
                    entry(strings::IMAGE, &item.image),
                ],
            ));
        if let Some(data) = &self.inspection {
            let link = |id: SharedString, label: &'static str| {
                pressable(div().id(id), p)
                    .flex_none()
                    .px_1()
                    .rounded_sm()
                    .text_color(rgb(p.blue))
                    .hover(|d| d.underline())
                    .child(label)
            };
            let ports = data.ports.iter().map(|(host, private)| {
                let port = host.rsplit(':').next().and_then(|n| n.parse::<u16>().ok());
                entry(host, private).when_some(
                    port.filter(|_| private.ends_with("/tcp")),
                    |d, port| {
                        let url = strings::localhost(port);
                        d.child(
                            link(format!("open-{port}").into(), strings::OPEN)
                                .tooltip(tip(strings::open_url(&url)))
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    },
                )
            });
            let env = data.env.iter().enumerate().map(|(i, line)| {
                let (key, value) = line.split_once('=').unwrap_or((line, ""));
                if !state::is_secret(key, value) {
                    return entry(key, value);
                }
                let shown = self.revealed.contains(&i);
                let (value, label) = if shown {
                    (value, strings::HIDE)
                } else {
                    (strings::MASKED_VALUE, strings::SHOW)
                };
                entry(key, value).child(
                    link(format!("secret-{i}").into(), label)
                        .aria_label(strings::reveal(label, key))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.revealed.remove(&i) {
                                this.revealed.insert(i);
                            }
                            cx.notify();
                        })),
                )
            });
            let mounts = data.mounts.iter().map(|(from, to)| entry(from, to));
            content = content
                .child(section(strings::PORTS, strings::NO_PORTS, ports.collect()))
                .child(section(
                    strings::ENVIRONMENT,
                    strings::NO_ENVIRONMENT,
                    env.collect(),
                ))
                .child(section(
                    strings::MOUNTS,
                    strings::NO_MOUNTS,
                    mounts.collect(),
                ));
        } else {
            content = content.child(div().text_color(rgb(p.muted)).child(
                if self.inspecting.is_some() {
                    strings::LOADING
                } else {
                    strings::INSPECT_FAILED
                },
            ));
        }
        div()
            .flex_1()
            .min_h_0()
            .child(content.size_full().overflow_y_scrollbar())
    }

    // Images and volumes

    fn disk_row_data(&self, index: usize) -> Option<DiskRow<'_>> {
        Some(if self.view == View::Images {
            let image = self.images.get(index)?;
            DiskRow {
                id: &image.id,
                label: image
                    .tags
                    .first()
                    .cloned()
                    .unwrap_or_else(|| strings::untagged(image.short_id())),
                size: Some(image.size),
                in_use: image.in_use,
                used_by: &image.used_by,
            }
        } else {
            let volume = self.volumes.get(index)?;
            DiskRow {
                id: &volume.name,
                label: volume.name.clone(),
                size: volume.size,
                in_use: volume.in_use,
                used_by: &volume.used_by,
            }
        })
    }

    /// What "Delete unused" would take: any unused volume, or any image that is
    /// neither used nor tagged.
    fn prunable(&self) -> Vec<DiskRow<'_>> {
        let count = if self.view == View::Images {
            self.images.len()
        } else {
            self.volumes.len()
        };
        (0..count)
            .filter(|&i| self.view != View::Images || self.images[i].tags.is_empty())
            .filter_map(|i| self.disk_row_data(i))
            .filter(|row| !row.in_use)
            .collect()
    }

    fn disk_columns() -> [Div; 4] {
        [
            div().w(relative(0.42)).min_w_0().pl_5().pr_2(),
            grow().pr_2(),
            cell(100.).text_right(),
            cell(100.).flex().justify_end().gap(px(2.)).pr_2(),
        ]
    }

    /// What is on its way to or from the list on screen.
    fn moving(&self) -> Option<&Moving> {
        // While its dialog is open, Docker is still looking for the image.
        self.transfer.as_ref().filter(|moving| {
            let image = matches!(moving.job, Transfer::Pull(_) | Transfer::Load(_));
            self.form.is_none() && image == (self.view == View::Images)
        })
    }

    fn is_moving(&self, index: usize) -> bool {
        self.moving().is_some_and(|moving| {
            let name = moving.job.name();
            if self.view == View::Images {
                let image = self.images.get(index);
                image.is_some_and(|image| image.tags.iter().any(|tag| tag == name))
            } else {
                self.volumes.get(index).is_some_and(|v| v.name == name)
            }
        })
    }

    /// The row of something that is on its way, in place of its own.
    fn moving_row(&self, moving: &Moving, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette();
        let progress = moving.progress;
        let doing = match moving.job {
            _ if moving.cancelling => strings::CANCELLING,
            Transfer::Pull(_) if progress.is_full() => strings::UNPACKING,
            Transfer::Pull(_) => strings::DOWNLOADING,
            Transfer::Load(_) => strings::LOADING_IMAGE,
            Transfer::Export { .. } => strings::EXPORTING,
            Transfer::Import { .. } => strings::IMPORTING,
        };
        // It never leaves Linux, which does not say how far it is.
        let measured = !matches!(moving.job, Transfer::Load(_));
        let [name, user, size, action] = Self::disk_columns();
        row()
            .id("moving")
            .h(px(48.))
            .w_full()
            .flex_none()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                name.child(
                    row().gap(px(11.)).child(slot(p, Slot::Busy, 10.)).child(
                        grow()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(moving.job.name().to_owned()),
                    ),
                ),
            )
            .child(
                user.child(
                    row()
                        .gap_3()
                        .pr_4()
                        .child(div().flex_none().child(doing))
                        .when(measured, |d| {
                            d.child(
                                grow()
                                    .h(px(6.))
                                    .rounded(px(3.))
                                    .overflow_hidden()
                                    .bg(rgb(p.edge))
                                    .child(
                                        div().h_full().w(relative(progress.share)).bg(rgb(p.blue)),
                                    ),
                            )
                        }),
                ),
            )
            .child(size.when(measured, |d| {
                d.child(strings::size_of(progress.done, progress.total))
            }))
            .child(
                action.child(
                    icon_button("cancel-transfer", strings::CANCEL, glyph(IconName::X))
                        .disabled(moving.cancelling)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_transfer(cx))),
                ),
            )
    }

    fn disk_row(&self, index: usize, cx: &Context<Self>) -> Option<Stateful<Div>> {
        if let Some(moving) = self.moving().filter(|_| self.is_moving(index)) {
            return Some(self.moving_row(moving, cx));
        }
        let p = self.palette();
        let item = self.disk_row_data(index)?;
        let id = item.id.to_owned();
        let removing = matches!(&self.disk_job, Some(DiskJob::Remove(view, key)) if *view == self.view && *key == id);
        let kind = match (removing, item.in_use) {
            (true, _) => Slot::Busy,
            (_, true) => Slot::Running,
            _ => Slot::Empty,
        };
        let used_by = match (item.in_use, item.used_by) {
            (false, _) => strings::NOTHING,
            (true, "") => strings::IN_USE,
            (true, names) => names,
        }
        .to_owned();
        let label = SharedString::from(item.label);
        let main = if self.view == View::Images {
            let id = id.clone();
            Some(
                icon_button("run", strings::run(&label), IconName::Play)
                    .disabled(self.engine_busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_run(&id, window, cx);
                    })),
            )
        } else if self.distro.is_some() {
            let id = id.clone();
            Some(
                icon_button("export", strings::export(&label), glyph(IconName::Download))
                    .disabled(self.engine_busy || self.transfer.is_some())
                    .on_click(cx.listener(move |this, _, _, cx| this.export(id.clone(), cx))),
            )
        } else {
            // Berth can only read the files of an engine that runs in WSL.
            None
        };
        let image = self
            .images
            .get(index)
            .filter(|_| self.view == View::Images && self.is_cluster_ready());
        let load = image
            .and_then(|image| image.tags.first())
            .map(|tag| self.image_menu(tag.clone(), cx));
        let [name, user, size, action] = Self::disk_columns();
        Some(
            row()
                .id(SharedString::from(id.clone()))
                .h(px(48.))
                .w_full()
                .border_b_1()
                .border_color(rgb(p.line))
                .hover(|d| d.bg(rgb(p.raise)))
                .child(
                    name.child(
                        row().gap(px(11.)).child(slot(p, kind, 10.)).child(
                            grow()
                                .id("name")
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .tooltip(tip(label.clone()))
                                .child(label.clone()),
                        ),
                    ),
                )
                .child(
                    user.child(
                        div()
                            .id("used-by")
                            .truncate()
                            .text_color(rgb(if item.in_use { p.text } else { p.muted }))
                            .tooltip(tip(used_by.clone()))
                            .child(used_by),
                    ),
                )
                .child(size.child(size_label(item.size)))
                .child(
                    action
                        .when(!item.in_use, |d| {
                            d.child(if removing {
                                cell(28.)
                                    .flex()
                                    .justify_center()
                                    .child(Spinner::new().small().color(rgb(p.red).into()))
                                    .into_any_element()
                            } else {
                                icon_button(
                                    "delete",
                                    strings::delete(&label),
                                    glyph(IconName::Trash),
                                )
                                .disabled(self.engine_busy || self.disk_job.is_some())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ask(Dialog::Delete(id.clone()), cx);
                                }))
                                .into_any_element()
                            })
                        })
                        .children(load.filter(|_| !removing))
                        .children(main.filter(|_| !removing)),
                ),
        )
    }

    fn disk(&self, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let images = self.view == View::Images;
        let (heading, count, prune) = if images {
            (strings::IMAGES, self.images.len(), strings::PRUNE_IMAGES)
        } else {
            (strings::VOLUMES, self.volumes.len(), strings::PRUNE_VOLUMES)
        };
        let loading = count == 0 && self.disk_job == Some(DiskJob::Load);
        let pruning = self.disk_job == Some(DiskJob::Prune(self.view));
        let total = size_label(self.disk_usage.map(|(used, free)| used + free));
        let header = row()
            .flex_none()
            .h(px(56.))
            .gap(px(10.))
            .pl_5()
            .pr_4()
            .child(title(heading))
            .when(!loading, |d| {
                d.child(
                    div()
                        .text_color(rgb(p.muted))
                        .child(strings::disk_total(total, count, images)),
                )
            })
            .child(div().flex_1())
            .child(self.refresh_button(cx))
            .when(images && self.build_cache > 0, |d| {
                let label = strings::clear_cache(strings::size_text(self.build_cache));
                d.child(
                    button("clear-build-cache", label)
                        .loading(self.disk_job == Some(DiskJob::ClearBuildCache))
                        .disabled(self.engine_busy || self.disk_job.is_some())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ask(Dialog::ClearBuildCache, cx);
                        })),
                )
            })
            .child(
                button("prune", prune)
                    .icon(glyph(IconName::Trash).size(px(14.)))
                    .loading(pruning)
                    .disabled(
                        self.engine_busy
                            || self.disk_job.is_some()
                            || self.transfer.is_some()
                            || self.prunable().is_empty(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.ask(Dialog::Prune, cx))),
            )
            .when(images, |d| {
                d.child(
                    button("pull", strings::PULL_IMAGE)
                        .icon(glyph(IconName::Download).size(px(14.)))
                        .primary()
                        .disabled(self.engine_busy || self.transfer.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.open_pull(window, cx))),
                )
            })
            .when(!images && self.distro.is_some(), |d| {
                d.child(
                    button("import", strings::IMPORT)
                        .icon(glyph(IconName::Upload).size(px(14.)))
                        .disabled(self.engine_busy || self.transfer.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.open_import(window, cx))),
                )
            });
        let tools = row()
            .flex_none()
            .gap_6()
            .px_5()
            .pb(px(14.))
            .child(div().w(px(340.)).min_w(px(180.)).child(self.find_items()))
            .child(div().flex_1())
            .children(self.disk_usage.filter(|_| count > 0).map(|(used, free)| {
                let share = used as f32 / (used + free).max(1) as f32;
                column()
                    .w(px(300.))
                    .gap(px(6.))
                    .child(
                        row()
                            .h(px(6.))
                            .rounded(px(2.))
                            .overflow_hidden()
                            .bg(rgb(p.edge))
                            .child(div().h_full().w(relative(share)).bg(rgb(p.blue))),
                    )
                    .child(
                        row()
                            .justify_between()
                            .text_size(px(12.))
                            .child(strings::used(strings::size_text(used)))
                            .child(
                                div()
                                    .text_color(rgb(p.muted))
                                    .child(strings::unused(strings::size_text(free))),
                            ),
                    )
            }));
        let [name, user, size, action] = Self::disk_columns();
        let columns = row()
            .flex_none()
            .h(px(32.))
            .text_size(px(12.))
            .text_color(rgb(p.muted))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(name.child(strings::NAME))
            .child(user.child(strings::USED_BY))
            .child(size.child(strings::SIZE))
            .child(action);
        let list = if self.disk_indices.is_empty() {
            self.empty(if self.disk_job.is_some() {
                strings::LOADING
            } else if !self.query.is_empty() {
                strings::NO_MATCHES
            } else if images {
                strings::NO_IMAGES
            } else {
                strings::NO_VOLUMES
            })
            .into_any_element()
        } else {
            uniform_list(
                heading,
                self.disk_indices.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|i| this.disk_row(this.disk_indices[i], cx))
                        .collect::<Vec<_>>()
                }),
            )
            .size_full()
            .into_any_element()
        };
        column()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(tools)
            .child(columns)
            // What is new has no row in the list yet.
            .children(
                self.moving()
                    .filter(|_| !self.disk_indices.iter().any(|&i| self.is_moving(i)))
                    .map(|moving| self.moving_row(moving, cx)),
            )
            .child(div().flex_1().min_h_0().child(list))
    }

    // Sandboxes

    fn sandboxes_view(&self, cx: &Context<Self>) -> Div {
        let (action, content) = match self.sbx {
            Sbx::Checking => (
                None,
                div()
                    .text_color(rgb(self.palette().muted))
                    .child(strings::CHECKING),
            ),
            Sbx::Missing => (None, column().child(self.sandbox_setup(cx))),
            Sbx::Ready(_) => (
                Some(
                    button("add-key", strings::ADD_KEY)
                        .icon(glyph(IconName::KeyRound).size(px(14.)))
                        .tooltip(strings::API_KEYS_HINT)
                        .disabled(self.stopping_sandboxes)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let args = vec!["secret".into(), "set".into()];
                            this.open_sbx(strings::API_KEYS, args, cx);
                        })),
                ),
                column().child(self.sandbox_agents(cx)).children(
                    self.sandboxes
                        .as_ref()
                        .map(|all| self.sandbox_list(all, cx)),
                ),
            ),
        };
        page(strings::SANDBOXES, action, content)
    }

    fn sandbox_setup(&self, cx: &Context<Self>) -> Div {
        let p = self.palette();
        section(strings::SET_UP_SANDBOXES)
            .child(
                div()
                    .text_color(rgb(p.muted))
                    .child(strings::SANDBOXES_HINT),
            )
            .children(strings::SANDBOX_STEPS.map(|(label, command)| {
                row()
                    .gap_4()
                    .child(
                        grow().child(label).child(
                            div()
                                .font_family(MONO)
                                .text_size(px(12.))
                                .text_color(rgb(p.muted))
                                .child(command),
                        ),
                    )
                    .child(self.copy_button(command, cx))
            }))
            .child(
                row().child(
                    button("find-sandboxes", strings::CHECK_AGAIN)
                        .on_click(cx.listener(|this, _, _, cx| this.find_sandboxes(cx))),
                ),
            )
    }

    fn sandbox_agents(&self, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let own = self.own_agents.as_deref().unwrap_or_default();
        let (icon, label) = if self.own_agents.as_ref().is_ok_and(Vec::is_empty) {
            (IconName::Plus, strings::ADD_AGENT)
        } else {
            (IconName::Pencil, strings::EDIT_AGENTS)
        };
        let cards = AGENTS.iter().map(|agent| {
            let logo = agent_logo(Some(agent.logo), 28.);
            self.agent_card(agent.id, agent.name, logo)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let args =
                        move |folder: PathBuf| vec!["run".into(), agent.id.into(), folder.into()];
                    this.open_agent(agent.name.into(), args, cx);
                }))
        });
        let own_cards = own.iter().enumerate().map(|(ix, agent)| {
            let logo = agent_logo(agent.logo(), 28.);
            let (name, agent) = (SharedString::from(agent.name.clone()), agent.clone());
            self.agent_card(("own-agent", ix), name.clone(), logo)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let agent = agent.clone();
                    this.open_agent(name.clone(), move |folder| agent.run(folder), cx);
                }))
        });
        section(strings::START_AGENT)
            .child(
                div()
                    .grid()
                    .grid_cols(5)
                    .gap_2()
                    .children(cards)
                    .children(own_cards)
                    .child(
                        self.agent_card("edit-agents", label, glyph(icon).size(px(20.)))
                            .bg(transparent_black())
                            .border_dashed()
                            .border_color(rgb(p.edge))
                            .text_color(rgb(p.muted))
                            .on_click(cx.listener(|this, _, _, cx| this.edit_agents(cx))),
                    ),
            )
            .children(
                self.own_agents
                    .as_ref()
                    .err()
                    .map(|error| div().text_color(rgb(p.red)).child(error.clone())),
            )
            .child(
                row()
                    .gap_2()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .size(px(16.))
                            .text_color(rgb(p.amber)),
                    )
                    .child(
                        grow()
                            .text_color(rgb(p.muted))
                            .child(strings::AGENT_WARNING),
                    ),
            )
    }

    fn agent_card(
        &self,
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        icon: Icon,
    ) -> Stateful<Div> {
        let p = self.palette();
        let name = name.into();
        pressable(column().id(id), p)
            .aria_label(name.clone())
            .items_center()
            .justify_center()
            .gap(px(10.))
            .h(px(92.))
            .rounded(px(10.))
            .bg(rgb(p.raise))
            .border_color(rgb(p.line))
            .font_weight(FontWeight::MEDIUM)
            .when(self.stopping_sandboxes, |d| d.opacity(0.5))
            .hover(|d| d.bg(rgb(p.selected)).border_color(rgb(p.blue)))
            .child(icon)
            .child(div().max_w_full().px_2().truncate().child(name))
    }

    fn sandbox_list(&self, all: &Sandboxes, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let running = all.running().next().is_some();
        let (memory, label, icon) = if running {
            let memory = all.memory.map(strings::size_text);
            let memory = memory.map(strings::using_memory);
            (memory, strings::STOP_ALL, IconName::CircleStop)
        } else {
            let memory = all.memory.map(strings::size_text);
            let memory = memory.map(strings::still_using_memory);
            (memory, strings::FREE_MEMORY, IconName::Moon)
        };
        let header = row()
            .min_h(px(32.))
            .gap_3()
            .child(subtitle(strings::YOUR_SANDBOXES).flex_1())
            // With the service off there is nothing to stop.
            .when_some(memory, |d, memory| {
                d.child(div().text_color(rgb(p.muted)).child(memory)).child(
                    button("stop-sandboxes", label)
                        .icon(glyph(icon).size(px(14.)))
                        .loading(self.stopping_sandboxes)
                        .disabled(self.stopping_sandboxes || !self.sandbox_actions.is_empty())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if running {
                                this.ask(Dialog::StopSandboxes, cx);
                            } else {
                                this.free_memory(cx);
                            }
                        })),
                )
            });
        let content = if !all.list.is_empty() {
            let rows = all.list.iter().enumerate().map(|(ix, item)| {
                self.sandbox_row(item, cx)
                    .when(ix > 0, |d| d.border_t_1().border_color(rgb(p.line)))
            });
            Some(panel(p).children(rows))
        } else if all.error.is_none() {
            Some(self.sandbox_steps())
        } else {
            None
        };
        column()
            .flex_none()
            .gap(px(12.))
            .child(header)
            .children(
                all.error
                    .as_ref()
                    .map(|error| div().text_color(rgb(p.red)).child(error.clone())),
            )
            .children(content)
    }

    fn sandbox_row(&self, item: &Sandbox, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette();
        let (agent, logo) = item.agent(self.own_agents.as_deref().unwrap_or_default());
        let action = self.sandbox_actions.get(&item.name).copied().or_else(|| {
            (self.stopping_sandboxes && item.running).then_some(PendingAction::Stopping)
        });
        let (kind, state, color) = match action {
            Some(action) => (Slot::Busy, strings::doing(action), p.amber),
            None if item.running => (Slot::Running, strings::RUNNING, p.muted),
            None => (Slot::Empty, strings::STOPPED, p.muted),
        };
        let (open, stop, delete) = (item.name.clone(), item.name.clone(), item.name.clone());
        row()
            .id(SharedString::from(item.name.clone()))
            .flex_none()
            .h(px(64.))
            .gap(px(14.))
            .pl(px(14.))
            .pr(px(12.))
            .child(tile(p, kind != Slot::Empty, agent_logo(logo, 20.)).child(badge(p, kind)))
            .child(
                grow()
                    .child(
                        div()
                            .id("name")
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .tooltip(tip(item.folder.display().to_string()))
                            .child(item.label().to_owned()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(color))
                            .child(strings::sandbox_state(agent, state)),
                    ),
            )
            .when(action.is_none(), |d| {
                d.child(
                    button("open", strings::OPEN)
                        .icon(Icon::new(IconName::SquareTerminal).size(px(14.)))
                        .disabled(self.stopping_sandboxes)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_sandbox(&open, cx);
                        })),
                )
                .child(
                    row()
                        .flex_none()
                        .w(px(58.))
                        .gap(px(2.))
                        .justify_end()
                        .when(item.running, |d| {
                            d.child(
                                icon_button(
                                    "stop",
                                    strings::act_on(GroupAction::Stop, item.label()),
                                    action_icon(GroupAction::Stop),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.run_sandbox(stop.clone(), PendingAction::Stopping, cx);
                                    },
                                )),
                            )
                        })
                        .child(
                            icon_button(
                                "delete",
                                strings::delete(item.label()),
                                glyph(IconName::Trash),
                            )
                            .disabled(self.stopping_sandboxes)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.ask(Dialog::Delete(delete.clone()), cx);
                                },
                            )),
                        ),
                )
            })
    }

    /// How to get the first sandbox, in the place where it will be.
    fn sandbox_steps(&self) -> Div {
        let p = self.palette();
        let steps = [
            (IconName::Bot, strings::PICK_AGENT),
            (IconName::FolderOpen, strings::CHOOSE_FOLDER),
            (IconName::SquareTerminal, strings::WORK_IN_TERMINAL),
        ];
        let steps = steps.into_iter().enumerate().map(|(ix, (icon, label))| {
            row()
                .gap_4()
                .when(ix > 0, |d| {
                    d.child(
                        Icon::new(IconName::ArrowRight)
                            .size(px(16.))
                            .text_color(rgb(p.muted)),
                    )
                })
                .child(
                    row()
                        .gap(px(10.))
                        .child(tile(p, true, glyph(icon).size(px(20.))))
                        .child(label),
                )
        });
        panel(p)
            .items_center()
            .gap(px(18.))
            .px_5()
            .py_6()
            .child(row().gap_4().children(steps))
            .child(div().text_color(rgb(p.muted)).child(strings::NO_SANDBOXES))
    }

    // Settings

    fn settings_view(&self, cx: &Context<Self>) -> Div {
        let themes = row()
            .gap_4()
            .child(self.theme_card(strings::DARK, false, cx))
            .child(self.theme_card(strings::LIGHT, true, cx));
        let content = column()
            .child(section(strings::APPEARANCE).child(themes))
            .children(self.linux_section(cx))
            .children(self.own_engine().then(|| self.cluster_section(cx)))
            .children(
                self.own_engine()
                    .then(|| section(strings::DISK_SPACE).child(self.disk_panel(cx))),
            )
            .child(section(strings::UPDATES).child(self.updates_panel(cx)));
        page(strings::SETTINGS, None, content)
    }

    /// A small window with the colors of a theme.
    fn theme_card(&self, label: &'static str, light: bool, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let theme = palette(light);
        let on = self.settings.light == light;
        let bar = |width| {
            div()
                .h(px(6.))
                .w(relative(width))
                .rounded(px(3.))
                .bg(rgb(theme.edge))
        };
        let card = || {
            div()
                .flex_1()
                .h(px(24.))
                .rounded(px(5.))
                .bg(rgb(theme.edge))
        };
        let sidebar = column()
            .flex_none()
            .w(px(52.))
            .h_full()
            .gap_2()
            .px(px(9.))
            .py_3()
            .rounded_l(px(8.))
            .bg(rgb(theme.shell))
            .child(slot(theme, Slot::Running, 10.))
            .children([1., 0.8, 0.9].map(bar));
        let content = column()
            .flex_1()
            .h_full()
            .gap(px(9.))
            .px_3()
            .py(px(14.))
            .rounded_r(px(8.))
            .bg(rgb(theme.panel))
            .child(bar(0.45))
            .child(row().gap(px(6.)).children([card(), card(), card()]))
            .children([1., 0.7].map(bar));
        column()
            .gap_2()
            .child(
                pressable(row().id(label), p)
                    .aria_label(label)
                    .aria_selected(on)
                    .w(px(190.))
                    .h(px(112.))
                    .rounded(px(10.))
                    .border_2()
                    .border_color(rgb(if on { p.blue } else { p.line }))
                    .hover(|d| d.border_color(rgb(if on { p.blue } else { p.edge })))
                    .child(sidebar)
                    .child(content)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_light(light, cx))),
            )
            .child(row().h(px(20.)).gap(px(6.)).child(label).when(on, |d| {
                d.child(
                    Icon::new(IconName::Check)
                        .size(px(16.))
                        .text_color(rgb(p.blue)),
                )
            }))
    }

    fn linux_section(&self, cx: &Context<Self>) -> Option<Div> {
        if !self.own_engine() || self.distributions.is_empty() {
            return None;
        }
        let p = self.palette();
        let rows = self.distributions.iter().enumerate();
        Some(
            explained(p, strings::LINUX, strings::LINUX_HINT)
                .child(panel(p).children(rows.map(|(i, name)| self.linux_row(i, name, cx)))),
        )
    }

    fn linux_row(&self, index: usize, name: &str, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let current = self.settings.linux.as_deref();
        let on = current == Some(name);
        let changing = self
            .changing_linux
            .as_ref()
            .and_then(|(other, will)| (other == name).then_some(*will));
        let refused = self.refused.get(name).copied();
        let engine_on = self.connection.is_ok();
        let (note, kind) = match changing {
            Some(false) => (strings::LINUX_REMOVING, Some(Slot::Busy)),
            Some(true) if on => (strings::CONNECTING, Some(Slot::Busy)),
            Some(true) => (strings::LINUX_ADDING, Some(Slot::Busy)),
            None if on && engine_on => (strings::LINUX_READY, Some(Slot::Running)),
            None if on => (strings::LINUX_WAITING, Some(Slot::Empty)),
            None => (refused.unwrap_or(strings::LINUX_DOWNLOAD), None),
        };
        let note = match current {
            Some(other) if kind.is_none() && refused.is_none() => strings::one_at_a_time(other),
            _ => note.to_owned(),
        };
        let owned = name.to_owned();
        row()
            .min_h(px(68.))
            .gap(px(14.))
            .pl(px(14.))
            .pr(px(12.))
            .py_2()
            .when(index > 0, |d| d.border_t_1().border_color(rgb(p.line)))
            .child(
                tile(p, on, glyph(IconName::Terminal).size(px(20.)))
                    .children(kind.map(|kind| badge(p, kind))),
            )
            .child(about(p, name.to_owned(), note))
            .when(refused.is_none(), |d| {
                d.child(
                    Switch::new(("linux", index))
                        .checked(changing.unwrap_or(on))
                        .disabled(self.changing_linux.is_some() || self.engine_busy)
                        .accessibility_label(strings::use_docker_in(name))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_linux(owned.clone(), cx);
                        })),
                )
            })
    }

    fn cluster_section(&self, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let cluster = self.cluster();
        let running = cluster.is_some_and(|c| c.running);
        let pending = cluster.and_then(|c| self.pending_actions.get(&c.id).copied());
        let busy = self.cluster_job.is_some() || pending.is_some();
        let on = match (self.cluster_job, pending) {
            (Some(job), _) => job == Job::Start,
            (None, Some(action)) => {
                matches!(action, PendingAction::Starting | PendingAction::Restarting)
            }
            (None, None) => running,
        };
        let kind = match cluster {
            _ if busy => Some(Slot::Busy),
            _ if running => Some(Slot::Running),
            cluster => cluster.map(|_| Slot::Empty),
        };
        let blocked = self.engine_busy || self.is_occupied() || pending.is_some();
        let power = row()
            .min_h(px(68.))
            .gap(px(14.))
            .pl(px(14.))
            .pr(px(12.))
            .py_2()
            .child(
                tile(p, on, ship_wheel().size(px(20.))).children(kind.map(|kind| badge(p, kind))),
            )
            .child(about(
                p,
                strings::KUBERNETES_VERSION,
                self.cluster_note().to_owned(),
            ))
            .child(
                Switch::new("kubernetes")
                    .checked(on)
                    .disabled(blocked || self.connection.is_err())
                    .accessibility_label(strings::KUBERNETES)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_cluster(cx))),
            );
        let command = option(p, strings::TRY_CLUSTER)
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(12.))
                    .text_color(rgb(p.muted))
                    .child(strings::CLUSTER_COMMAND),
            )
            .child(self.copy_button(strings::CLUSTER_COMMAND, cx));
        let delete = option(p, strings::START_OVER).child(
            button("delete-cluster", strings::DELETE_CLUSTER)
                .icon(glyph(IconName::Trash).size(px(14.)))
                .disabled(blocked)
                .on_click(cx.listener(|this, _, _, cx| this.ask(Dialog::DeleteCluster, cx))),
        );
        explained(p, strings::KUBERNETES, strings::KUBERNETES_HINT).child(
            panel(p)
                .child(power)
                .when(running && !busy, |d| d.child(command))
                .when(cluster.is_some(), |d| d.child(delete)),
        )
    }

    fn cluster_note(&self) -> &str {
        match self.cluster_job {
            Some(Job::Start) if self.is_cluster_current() => return strings::STARTING,
            Some(Job::Start) => return strings::CLUSTER_DOWNLOADING,
            Some(Job::Delete) => return strings::doing(PendingAction::Removing),
            None => {}
        }
        let Some(cluster) = self.cluster() else {
            return if self.connection.is_ok() {
                strings::CLUSTER_NONE
            } else {
                strings::CLUSTER_WAITING
            };
        };
        if let Some(action) = self.pending_actions.get(&cluster.id) {
            strings::doing(*action)
        } else if let Some((_, message)) = self.failures.get(&cluster.id) {
            message
        } else if cluster.running {
            strings::RUNNING
        } else {
            strings::CLUSTER_OFF
        }
    }

    fn disk_panel(&self, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let space = self.disk_space;
        let total = size_label(space.map(|space| space.total));
        // The engine always keeps some empty space, which would only look like a problem.
        let usage = space
            .and_then(|space| Some((space, space.used?, space.empty()?)))
            .filter(|(_, _, empty)| *empty >= WORTH_SHRINKING);
        let blue = Background::from(rgb(p.blue));
        let hatch = pattern_slash(rgb(p.edge), 2., 5.);
        let key = |color: Background, text: String| {
            row()
                .gap_2()
                .child(div().size(px(10.)).rounded(px(3.)).bg(color))
                .child(text)
        };
        panel(p)
            .gap_4()
            .p(px(14.))
            .child(
                row()
                    .gap(px(14.))
                    .child(tile(p, true, Icon::new(IconName::HardDrive).size(px(20.))))
                    .child(about(p, strings::docker_uses(total), strings::DISK_HINT))
                    .child(
                        button("open-folder", strings::OPEN_FOLDER)
                            .icon(Icon::new(IconName::FolderOpen).size(px(14.)))
                            .on_click(cx.listener(|this, _, _, cx| this.open_folder(cx))),
                    ),
            )
            .when_some(usage, |d, (space, used, empty)| {
                d.child(
                    row()
                        .h(px(12.))
                        .gap(px(2.))
                        .child(
                            div()
                                .h_full()
                                .w(relative(used as f32 / space.total.max(1) as f32))
                                .rounded_l(px(6.))
                                .bg(blue),
                        )
                        .child(div().h_full().flex_1().rounded_r(px(6.)).bg(hatch)),
                )
                .child(
                    row()
                        .min_h(px(32.))
                        .gap_5()
                        .child(key(blue, strings::used(strings::size_text(used))))
                        .child(key(hatch, strings::empty(strings::size_text(empty))))
                        .child(div().flex_1())
                        .child(
                            button("shrink-disk", strings::get_back(strings::size_text(empty)))
                                .primary()
                                .disabled(
                                    self.engine_busy
                                        || self.disk_job.is_some()
                                        || self.is_occupied()
                                        || self.connection.is_err(),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ask(Dialog::ShrinkDisk, cx);
                                })),
                        ),
                )
            })
            .when(self.connection == Err(strings::SHRINKING), |d| {
                d.child(
                    row()
                        .gap_2()
                        .text_color(rgb(p.muted))
                        .child(Spinner::new().small())
                        .child(strings::SHRINKING),
                )
            })
    }

    fn updates_panel(&self, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let (heading, note) = self.update_text();
        let found = matches!(
            self.updater,
            UpdateState::Minor(_) | UpdateState::Ready(_) | UpdateState::Confirm(Some(_))
        );
        panel(p)
            .child(
                row()
                    .min_h(px(68.))
                    .gap(px(14.))
                    .pl(px(14.))
                    .pr(px(12.))
                    .py_2()
                    .rounded_t(px(11.))
                    .when(found, |d| d.bg(rgb(p.selected)))
                    .child(tile(p, true, mark(p, 20., 1.)))
                    .child(about(p, heading, note))
                    .child(self.update_button(cx)),
            )
            .children(self.own_engine().then(|| self.docker_row(cx)))
            .child(
                option(p, strings::AUTO_UPDATE).child(
                    Switch::new("auto-update")
                        .checked(self.settings.auto_update)
                        .accessibility_label(strings::AUTO_UPDATE)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_updates(cx))),
                ),
            )
            .when(self.has_previous, |d| {
                d.child(
                    option(p, strings::PREVIOUS_VERSION).child(
                        button("restore", strings::RESTORE)
                            .icon(Icon::new(IconName::Undo2).size(px(14.)))
                            .disabled(!self.can_check_updates())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.updater = UpdateState::Confirm(None);
                                cx.notify();
                            })),
                    ),
                )
            })
    }

    fn updating_docker(&self) -> bool {
        self.connection == Err(strings::UPDATING_DOCKER)
    }

    fn docker_row(&self, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let updating = self.updating_docker();
        let found = self.docker.is_outdated();
        let (heading, note) = self.docker_text();
        row()
            .min_h(px(68.))
            .gap(px(14.))
            .pl(px(14.))
            .pr(px(12.))
            .py_2()
            .border_t_1()
            .border_color(rgb(p.line))
            .when(found, |d| d.bg(rgb(p.selected)))
            .child(
                tile(p, true, glyph(IconName::Container).size(px(20.)))
                    .children(updating.then(|| badge(p, Slot::Busy))),
            )
            .child(about(p, heading, note))
            .when(found, |d| {
                d.child(
                    button("update-docker", strings::UPDATE)
                        .icon(glyph(IconName::Download).size(px(14.)))
                        .primary()
                        .disabled(
                            self.engine_busy
                                || self.disk_job.is_some()
                                || self.is_occupied()
                                || self.changing_linux.is_some()
                                || self.connection.is_err(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ask(Dialog::UpdateDocker, cx);
                        })),
                )
            })
    }

    fn docker_text(&self) -> (String, String) {
        if self.updating_docker() {
            return (
                strings::UPDATING_DOCKER.into(),
                strings::UPDATING_DOCKER_HINT.into(),
            );
        }
        let now = |note: &str| (strings::DOCKER.to_owned(), note.to_owned());
        match &self.docker {
            DockerState::Idle => now(strings::DOCKER_HINT),
            DockerState::Due => now(strings::DOCKER_WAITING),
            DockerState::Checking => now(strings::CHECKING),
            DockerState::Message(text) => now(text),
            DockerState::Tools(tools) if !self.docker.is_outdated() => {
                let parts = tools
                    .iter()
                    .filter(|tool| strings::DOCKER_PARTS.contains(&tool.name))
                    .map(|tool| format!("{} {}", tool.name, tool.have))
                    .collect::<Vec<_>>();
                (strings::DOCKER_UP_TO_DATE.into(), parts.join(", "))
            }
            DockerState::Tools(_) => {
                let effect = if self.docker.needs_restart() {
                    strings::DOCKER_STOPS
                } else {
                    strings::DOCKER_KEEPS_RUNNING
                };
                let engine = |tool: &&Tool| tool.name == strings::DOCKER_ENGINE;
                match self.docker.outdated().find(engine) {
                    Some(tool) => (
                        strings::docker_ready(&tool.new),
                        strings::you_have(&tool.have, effect),
                    ),
                    None => (strings::DOCKER_READY.into(), effect.into()),
                }
            }
        }
    }

    fn update_text(&self) -> (String, String) {
        let now = |note: &str| (strings::VERSION.to_owned(), note.to_owned());
        let checked = || strings::checked(self.settings.days_since_check());
        match &self.updater {
            UpdateState::Idle => (strings::APP.into(), checked()),
            UpdateState::UpToDate => (strings::UP_TO_DATE.into(), checked()),
            UpdateState::Checking => now(strings::CHECKING),
            UpdateState::Minor(release) => (
                strings::update_available(release.tag()),
                strings::MINOR_UPDATE.into(),
            ),
            UpdateState::Downloading => now(strings::DOWNLOADING),
            UpdateState::Ready(file) | UpdateState::Confirm(Some(file)) => (
                strings::update_ready(&file.tag),
                strings::before_installing(),
            ),
            UpdateState::Confirm(None) | UpdateState::Installing => now(strings::INSTALLING),
            UpdateState::Message(text) => now(text),
        }
    }

    fn update_button(&self, cx: &Context<Self>) -> Button {
        let (label, icon, primary) = match &self.updater {
            UpdateState::Minor(_) => (strings::DOWNLOAD, IconName::Download, true),
            UpdateState::Ready(_) | UpdateState::Confirm(Some(_)) => {
                (strings::INSTALL_UPDATE, IconName::Download, true)
            }
            _ => (strings::CHECK_UPDATES, IconName::RefreshCw, false),
        };
        let busy = matches!(
            self.updater,
            UpdateState::Checking | UpdateState::Downloading | UpdateState::Installing
        );
        button("update", label)
            .icon(glyph(icon).size(px(14.)))
            .when(primary, |b| b.primary())
            .loading(busy)
            // Installing restarts Berth, which would cut off what is on its way.
            .disabled(busy || primary && self.is_occupied())
            .on_click(cx.listener(move |this, _, _, cx| {
                if primary {
                    this.confirm_update(cx);
                } else {
                    this.check_updates(cx);
                }
            }))
    }

    // Dialogs

    fn dialog(&self, cx: &Context<Self>) -> Option<Div> {
        if let Some(form) = &self.form {
            return Some(self.form_dialog(form, cx));
        }
        if !self.is_asking() {
            return None;
        }
        let p = self.palette();
        let mut detail = None;
        let images = self.view == View::Images;
        let line = |label: String, value: String| {
            row()
                .flex_none()
                .gap_4()
                .py(px(5.))
                .child(grow().truncate().child(label))
                .child(div().flex_none().text_color(rgb(p.muted)).child(value))
        };
        let disk_item = |item: DiskRow| line(item.label, size_label(item.size));
        let sandbox_item = |item: &Sandbox| {
            let (agent, logo) = item.agent(self.own_agents.as_deref().unwrap_or_default());
            row()
                .flex_none()
                .gap_3()
                .py(px(6.))
                .child(tile(p, true, agent_logo(logo, 20.)))
                .child(about(p, item.label().to_owned(), agent.to_owned()))
        };
        let sandboxes = self.sandboxes.iter().flat_map(|all| &all.list);
        let mut items = Vec::new();
        let (heading, text, confirm) = match &self.dialog {
            None => (
                strings::RESTART_ASK.to_owned(),
                strings::RESTART_WARNING,
                strings::RESTART.to_owned(),
            ),
            Some(Dialog::StopEngine) => (
                strings::STOP_ENGINE_ASK.into(),
                strings::STOP_ENGINE_HINT,
                strings::POWER_OFF.into(),
            ),
            Some(Dialog::ShrinkDisk) => (
                strings::get_back_ask(size_label(self.disk_space.and_then(DiskSpace::empty))),
                strings::SHRINK_WARNING,
                strings::SHRINK.into(),
            ),
            Some(Dialog::UpdateDocker) => {
                items = self
                    .docker
                    .outdated()
                    .map(|tool| line(tool.name.into(), strings::change(&tool.have, &tool.new)))
                    .collect();
                (
                    strings::UPDATE_DOCKER_ASK.into(),
                    if self.docker.needs_restart() {
                        strings::UPDATE_DOCKER_WARNING
                    } else {
                        strings::DOCKER_KEEPS_RUNNING
                    },
                    strings::UPDATE.into(),
                )
            }
            Some(Dialog::ClearBuildCache) => (
                strings::CLEAR_CACHE_ASK.into(),
                strings::CLEAR_CACHE_HINT,
                strings::CLEAR.into(),
            ),
            Some(Dialog::StopSandboxes) => {
                items = sandboxes
                    .filter(|item| item.running)
                    .map(sandbox_item)
                    .collect();
                (
                    strings::STOP_SANDBOXES_ASK.into(),
                    strings::STOP_SANDBOXES_HINT,
                    strings::STOP_ALL.into(),
                )
            }
            Some(Dialog::Delete(name)) if self.view == View::Sandboxes => {
                items = sandboxes
                    .filter(|item| item.name == *name)
                    .map(sandbox_item)
                    .collect();
                (
                    strings::DELETE_SANDBOX_ASK.into(),
                    strings::DELETE_SANDBOX_HINT,
                    strings::DELETE.into(),
                )
            }
            Some(Dialog::Delete(name)) if self.view == View::Kubernetes => {
                let app = self.apps.list().iter().find(|app| app.name == *name)?;
                detail = app
                    .folder
                    .as_ref()
                    .filter(|_| app.editable)
                    .map(|folder| strings::deletes_data(folder));
                (
                    strings::delete_ask(name),
                    strings::DELETE_APP_HINT,
                    strings::DELETE.into(),
                )
            }
            Some(Dialog::Delete(id)) if self.view == View::Containers => {
                let item = self.containers.iter().find(|c| c.id == *id)?;
                (
                    strings::delete_ask(item.label()),
                    strings::DELETE_CONTAINER_HINT,
                    strings::DELETE.into(),
                )
            }
            Some(Dialog::Delete(id)) => {
                items = (0..self.images.len().max(self.volumes.len()))
                    .filter_map(|i| self.disk_row_data(i))
                    .filter(|row| row.id == id)
                    .map(disk_item)
                    .collect();
                if images {
                    (
                        strings::DELETE_IMAGE_ASK.into(),
                        strings::DELETE_IMAGE_HINT,
                        strings::DELETE.into(),
                    )
                } else {
                    (
                        strings::DELETE_VOLUME_ASK.into(),
                        strings::DELETE_VOLUME_HINT,
                        strings::DELETE.into(),
                    )
                }
            }
            Some(Dialog::Prune) => {
                items = self.prunable().into_iter().map(disk_item).collect();
                (
                    strings::prune_ask(items.len(), images),
                    if images {
                        strings::PRUNE_IMAGES_HINT
                    } else {
                        strings::PRUNE_VOLUMES_HINT
                    },
                    strings::delete_count(items.len()),
                )
            }
            Some(Dialog::Export(volume)) => {
                detail = Some(strings::export_stops(&self.volume_users(volume)));
                (
                    strings::export_ask(volume),
                    "",
                    strings::EXPORT_STOPS.into(),
                )
            }
            Some(Dialog::StartCluster) => (
                strings::START_CLUSTER_ASK.into(),
                strings::START_CLUSTER_HINT,
                strings::START_CLUSTER.into(),
            ),
            Some(Dialog::DeleteCluster) => (
                strings::DELETE_CLUSTER_ASK.into(),
                strings::DELETE_CLUSTER_HINT,
                strings::DELETE_CLUSTER.into(),
            ),
        };
        let danger = !matches!(
            self.dialog,
            Some(
                Dialog::StopSandboxes
                    | Dialog::ShrinkDisk
                    | Dialog::UpdateDocker
                    | Dialog::StartCluster
                    | Dialog::Export(_)
            )
        );
        let text = detail.unwrap_or_else(|| text.to_owned());
        Some(self.modal(heading, 440., |sheet| {
            sheet
                .child(div().text_color(rgb(p.muted)).child(text))
                .when(!items.is_empty(), |d| {
                    d.child(
                        div()
                            .id("dialog-items")
                            .max_h(px(220.))
                            .overflow_y_scroll()
                            .rounded_md()
                            .bg(rgb(p.raise))
                            .child(column().px_3().py(px(6.)).children(items)),
                    )
                })
                .child(
                    self.foot(None, cx).child(
                        button("confirm", confirm)
                            .map(|b| if danger { b.danger() } else { b.primary() })
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
                )
        }))
    }

    /// A dialog that blocks the window. `fill` adds what goes under its title.
    fn modal(
        &self,
        heading: String,
        width: f32,
        fill: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    ) -> Div {
        let p = self.palette();
        let sheet = column()
            .id("dialog")
            .role(Role::AlertDialog)
            .aria_label(heading.clone())
            .w(px(width))
            .max_h_full()
            .gap(px(14.))
            .p(px(22.))
            .rounded(px(10.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.edge))
            .child(title(heading));
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_5()
            .bg(rgba(p.shade))
            .occlude()
            .child(fill(sheet).focus_trap("dialog-trap", &self.dialog_focus))
    }
}

impl gpui_kit::Render for State {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(px(REM));
        // Keep the keyboard inside an open dialog, and give it back on close.
        let asking = self.is_asking();
        if asking != self.dialog_focus.contains_focused(window, cx) {
            let target = match &self.form {
                Some(form) => form.first(cx),
                None if asking => self.dialog_focus.clone(),
                None => self.focus.clone(),
            };
            target.focus(window, cx);
        }
        let p = self.palette();
        let narrow = window.viewport_size().width <= px(NARROW);
        let sidebar = if narrow { RAIL } else { SIDEBAR };
        let width = self.list_width.unwrap_or(if narrow { 356. } else { 432. });
        let content = match self.view {
            View::Settings => self.settings_view(cx),
            View::Sandboxes => self.sandboxes_view(cx),
            _ if self.connection.is_err() => self.gate(cx),
            View::Containers => row()
                .flex_1()
                .min_h_0()
                .relative()
                .child(self.container_list(width, cx))
                .child(self.detail(narrow, cx))
                .child(self.splitter(width, sidebar, cx)),
            View::Kubernetes => self.kubernetes_view(width, sidebar, narrow, cx),
            View::Images | View::Volumes => self.disk(cx),
        };
        row()
            .size_full()
            .relative()
            .bg(rgb(p.shell))
            .text_color(rgb(p.text))
            .font_family(SANS)
            .text_size(px(13.))
            .line_height(relative(1.4))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" && this.is_asking() {
                    this.cancel(cx);
                } else if key.modifiers.control
                    && key.key == "k"
                    && this.connection.is_ok()
                    && this.view.needs_engine()
                    && !this.is_asking()
                {
                    this.search.update(cx, |input, cx| input.focus(window, cx));
                } else {
                    return;
                }
                cx.stop_propagation();
                window.prevent_default();
            }))
            .child(self.sidebar(narrow, cx))
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(rgb(p.panel))
                    .border_l_1()
                    .border_color(rgb(p.line))
                    .child(content)
                    // Below the content, so a notice never moves what is under the pointer.
                    .children(self.banner(cx)),
            )
            .children(self.dialog(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::size_label;
    use crate::strings::size_text;

    #[test]
    fn decimal_sizes_and_unknown_usage() {
        assert_eq!(size_text(0), "0.0 MB");
        assert_eq!(size_text(999_999), "1.0 MB");
        assert_eq!(size_text(1_500_000_000), "1.5 GB");
        assert_eq!(size_label(None), "—");
    }
}
