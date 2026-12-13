use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        input::Input,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    docker::{Command, Container, Level},
    state::{self, PendingAction, State},
};

const BAR: u32 = 0x16191f;
const PANEL: u32 = 0x12151b;
const LINE: u32 = 0x282d36;
const MUTED: u32 = 0x949eaf;
const GREEN: u32 = 0x49dbaa;
const AMBER: u32 = 0xf5b84b;
const RED: u32 = 0xfb7883;
const ACTIONS: f32 = 65.;

fn row() -> Div {
    div().flex().items_center()
}

fn column() -> Div {
    div().flex().flex_col()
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
    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let (label, color) = match self.connection {
            Ok(label) => (label, GREEN),
            Err(reason) => (reason, RED),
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
                    .gap_2()
                    .child(dot(color, true))
                    .child(div().truncate().child(label)),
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
                                .child("Ctrl K"),
                        ),
                ),
            )
            .child(
                row().flex_1().justify_end().child(
                    Button::new("refresh")
                        .ghost()
                        .icon(Icon::new(IconName::RefreshCw))
                        .tooltip("Actualizar contenedores")
                        .disabled(self.connection.is_err())
                        .on_click(cx.listener(|this, _, _, _| {
                            let _ = this.commands.try_send(Command::Refresh);
                        })),
                ),
            )
    }

    fn action(&self, item: &Container, command: Command, cx: &Context<Self>) -> Button {
        let (label, icon, color, pending) = match command {
            Command::Start(_) => ("Iniciar", IconName::Play, GREEN, PendingAction::Starting),
            Command::Restart(_) => (
                "Reiniciar",
                IconName::RotateCw,
                0xabbad0,
                PendingAction::Restarting,
            ),
            Command::Stop(_) => ("Detener", IconName::Square, RED, PendingAction::Stopping),
            _ => unreachable!(),
        };
        let id = item.id.clone();
        Button::new(SharedString::from(format!("{label}-{id}")))
            .ghost()
            .small()
            .icon(Icon::new(icon).text_color(rgb(color)))
            .tooltip(label)
            .disabled(self.pending_actions.contains_key(&id))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !this.pending_actions.contains_key(&id)
                    && this.commands.try_send(command.clone()).is_ok()
                {
                    this.pending_actions.insert(id.clone(), pending);
                    this.error = None;
                    cx.notify();
                }
            }))
    }

    fn item(&self, item: &Container, cx: &Context<Self>) -> impl IntoElement + use<> {
        let id = item.id.clone();
        let stats = self.metrics.get(&id).filter(|_| item.running);
        let cpu = stats
            .and_then(|s| s.cpu)
            .map_or_else(|| "—".into(), |n| format!("{n:.1}%"));
        let ram = stats
            .and_then(|s| s.ram)
            .map_or_else(|| "—".into(), |n| format!("{n} MB"));
        let details = match item.port {
            Some(port) => format!("{} · :{port}", item.image),
            None => item.image.clone(),
        };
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
                    .flex_1()
                    .min_w_0()
                    .gap_3()
                    .child(dot(if item.running { GREEN } else { MUTED }, item.running))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(item.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(details),
                            ),
                    ),
            )
            .child(metric(58., cpu))
            .child(metric(76., ram))
            .child(if let Some(action) = self.pending_actions.get(&item.id) {
                let label = match action {
                    PendingAction::Starting => "Iniciando...",
                    PendingAction::Stopping => "Parando...",
                    PendingAction::Restarting => "Reiniciando...",
                };
                div()
                    .id(SharedString::from(format!("pending-{}", item.id)))
                    .flex_none()
                    .ml_1()
                    .px_1()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(LINE))
                    .text_size(px(11.))
                    .opacity(0.72)
                    .child(label)
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .into_any_element()
            } else {
                row()
                    .w(px(ACTIONS))
                    .flex_none()
                    .justify_end()
                    .when_else(
                        item.running,
                        |d| {
                            d.child(self.action(item, Command::Restart(item.id.clone()), cx))
                                .child(self.action(item, Command::Stop(item.id.clone()), cx))
                        },
                        |d| d.child(self.action(item, Command::Start(item.id.clone()), cx)),
                    )
                    .into_any_element()
            })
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
                .child("Selecciona contenedores para ver logs en vivo");
        }
        let (status, color, action, icon) = if self.logs.paused {
            ("Pausado", AMBER, "Reanudar", IconName::Play)
        } else {
            ("En vivo", GREEN, "Pausar", IconName::Pause)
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
                            .child("×")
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
                            .label("Limpiar")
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
            ("Todos", None, 0xe2e7f0),
            ("Warn", Some(Level::Warn), AMBER),
            ("Error", Some(Level::Error), RED),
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
                            Level::Info => ("INFO", MUTED, 0x0e1015),
                            Level::Warn => ("WARN", AMBER, 0x241f17),
                            Level::Error => ("ERROR", RED, 0x29191f),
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

    fn sidebar(&self, cx: &Context<Self>) -> Div {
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
                            .text_color(rgb(MUTED))
                            .text_size(px(12.))
                            .child(format!("{}/{}", state::running(group), group.len())),
                    )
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
            let message = if self.connection.is_err() {
                "Esperando a Docker Engine…"
            } else if self.query.is_empty() {
                "Sin contenedores"
            } else {
                "Sin coincidencias"
            };
            list = list.child(
                div()
                    .mt_8()
                    .text_center()
                    .text_color(rgb(MUTED))
                    .child(message),
            );
        }
        column()
            .w(relative(0.34))
            .min_w(px(390.))
            .h_full()
            .flex_none()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .flex_none()
                    .h(px(76.))
                    .pl_5()
                    .pr_3()
                    .text_color(rgb(MUTED))
                    .child(
                        column()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xf2f4fa))
                                    .child("Contenedores"),
                            )
                            .child(div().text_size(px(12.)).child(self.counts())),
                    )
                    .child(metric(58., "CPU"))
                    .child(metric(76., "RAM"))
                    .child(div().w(px(ACTIONS))),
            )
            .when_some(self.error.clone(), |d, error| {
                d.child(
                    div()
                        .px_4()
                        .py_2()
                        .text_color(rgb(RED))
                        .child(error.chars().take(180).collect::<String>()),
                )
            })
            .child(list)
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
                if event.keystroke.modifiers.control && event.keystroke.key == "k" {
                    this.search.update(cx, |input, cx| input.focus(window, cx));
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .child(self.toolbar(cx))
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .child(self.sidebar(cx))
                    .child(self.log_panel(cx)),
            )
    }
}
