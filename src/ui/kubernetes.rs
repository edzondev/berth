//! The apps in the cluster, for people who don't know Kubernetes: how they are, their logs,
//! and what to do with them.

use std::{collections::HashMap, io};

use super::*;
use crate::{
    apps::{self, App, MAX_COPIES, Pod, Problem},
    consts::SANDBOXES_PERIOD,
    docker::Command,
    linux, timestamp,
};

/// How often Berth looks at the apps while one of them is starting.
const CHANGING_PERIOD: Duration = Duration::from_secs(2);
const COPIES: f32 = 64.;

#[derive(Default)]
pub struct Apps {
    /// Nothing until Berth reads them for the first time.
    list: Option<Vec<App>>,
    error: Option<String>,
    chosen: Option<String>,
    actions: HashMap<String, PendingAction>,
    /// The ones to open on the PC, with their port once they are.
    open: HashMap<String, Option<u16>>,
    /// The one that goes to the browser as soon as it is open.
    browsing: Option<String>,
    reading: bool,
    next_reading: Option<Task<()>>,
}

impl Apps {
    pub fn list(&self) -> &[App] {
        self.list.as_deref().unwrap_or_default()
    }

    /// Whether a name is in use, even by an app that is still going away.
    pub fn is_taken(&self, name: &str) -> bool {
        self.actions.contains_key(name) || self.find(name).is_some()
    }

    fn find(&self, name: &str) -> Option<&App> {
        self.list().iter().find(|app| app.name == name)
    }
}

impl State {
    /// The app on screen.
    pub fn app(&self) -> Option<&App> {
        let chosen = self.apps.chosen.as_deref();
        chosen
            .and_then(|name| self.apps.find(name))
            .or(self.apps.list().first())
    }

    fn choose_app(&mut self, name: String, cx: &mut Context<Self>) {
        self.apps.chosen = Some(name);
        self.follow_app();
        cx.notify();
    }

    /// Follows the logs of the app on screen. Each copy takes a program, so not of all of them
    /// if there are many.
    pub fn follow_app(&mut self) {
        if self.view == View::Kubernetes {
            let pods = self.app().into_iter().flat_map(|app| &app.pods);
            let ids = pods
                .filter(|pod| pod.has_logs)
                .take(MAX_COPIES as usize)
                .map(|pod| pod.name.clone())
                .collect();
            self.show_logs(ids);
        }
    }

    /// Reads the apps if the cluster just started, and forgets them if it stopped.
    pub fn sync_cluster(&mut self, cx: &mut Context<Self>) {
        if self.is_cluster_ready() {
            if self.apps.list.is_none() {
                self.read_apps(cx);
            }
            return;
        }
        for name in self.apps.open.keys().cloned().collect::<Vec<_>>() {
            self.close_app(&name);
        }
        self.apps = Apps {
            chosen: self.apps.chosen.take(),
            ..Default::default()
        };
        if self.view == View::Kubernetes {
            self.dialog
                .take_if(|dialog| matches!(dialog, Dialog::Delete(_)));
        }
        self.follow_app();
    }

    /// Reads the apps now, and again every few seconds while they are on screen.
    pub fn read_apps(&mut self, cx: &mut Context<Self>) {
        self.apps.next_reading = None;
        if self.view != View::Kubernetes
            || !self.window_visible
            || !self.is_cluster_ready()
            || self.apps.reading
        {
            return;
        }
        self.apps.reading = true;
        self.run_kubectl(async { Ok(()) }, |this, _| this.apps.reading = false, cx);
    }

    /// Does `work` in the background and shows how it left the apps.
    fn run_kubectl(
        &mut self,
        work: impl Future<Output = io::Result<()>> + Send + 'static,
        done: impl FnOnce(&mut Self, io::Result<()>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let task = cx
            .background_executor()
            .spawn(async move { linux::wait(async move { Ok((work.await, apps::read().await)) }) });
        cx.spawn(async move |this, cx| {
            let answer = task.await;
            let _ = this.update(cx, |this, cx| {
                let (result, list) = answer.unwrap_or_else(|error| {
                    let same = io::Error::other(error.to_string());
                    (Err(same), Err(error))
                });
                done(this, result);
                // The cluster may have stopped in the meantime.
                if this.is_cluster_ready() {
                    this.show_apps(list, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_apps(&mut self, list: io::Result<Vec<App>>, cx: &mut Context<Self>) {
        match list {
            Ok(list) => {
                self.apps.list = Some(list);
                self.apps.error = None;
            }
            Err(error) => self.apps.error = Some(error.to_string()),
        }
        let open = self.apps.open.keys();
        let gone: Vec<_> = open
            .filter(|name| self.apps.find(name).is_none())
            .cloned()
            .collect();
        for name in gone {
            self.close_app(&name);
        }
        if self.view == View::Kubernetes
            && let Some(Dialog::Delete(name)) = &self.dialog
            && self.apps.find(name).is_none()
        {
            self.dialog = None;
        }
        self.follow_app();
        // Right after the cluster starts, it may not answer yet.
        let unsettled = self.apps.error.is_some() || self.apps.list().iter().any(App::is_changing);
        let period = if unsettled {
            CHANGING_PERIOD
        } else {
            SANDBOXES_PERIOD
        };
        self.apps.next_reading = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(period).await;
            let _ = this.update(cx, |this, cx| this.read_apps(cx));
        }));
    }

    fn run_app(
        &mut self,
        name: &str,
        action: PendingAction,
        work: impl Future<Output = io::Result<()>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.is_cluster_ready() || self.apps.actions.contains_key(name) {
            return;
        }
        let name = name.to_owned();
        self.apps.actions.insert(name.clone(), action);
        self.error = None;
        cx.notify();
        self.run_kubectl(
            work,
            move |this, result| {
                this.apps.actions.remove(&name);
                if let Err(error) = result {
                    this.error = Some(strings::detail(&name, error));
                }
            },
            cx,
        );
    }

    fn restart_app(&mut self, cx: &mut Context<Self>) {
        if let Some(app) = self.app().cloned() {
            let name = app.name.clone();
            self.run_app(&name, PendingAction::Restarting, apps::restart(app), cx);
        }
    }

    fn scale_app(&mut self, copies: u32, cx: &mut Context<Self>) {
        if let Some(name) = self.app().map(|app| app.name.clone()) {
            let work = apps::scale(name.clone(), copies);
            self.run_app(&name, PendingAction::Starting, work, cx);
        }
    }

    pub fn delete_app(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(app) = self.apps.find(name).cloned() {
            self.close_app(name);
            self.run_app(name, PendingAction::Removing, apps::delete(app), cx);
        }
    }

    /// Shows an app that Berth just deployed. If it was open on the PC, its port may be another
    /// one now.
    pub(super) fn show_deployed(&mut self, app: App, cx: &mut Context<Self>) {
        self.details = false;
        if self.apps.open.contains_key(&app.name) {
            self.close_app(&app.name);
            self.open_app(&app);
        }
        let name = app.name.clone();
        let list = self.apps.list.get_or_insert_default();
        // Until the next reading, which knows how it goes.
        match list.iter_mut().find(|old| old.name == name) {
            Some(old) => old.waiting = true,
            None => list.push(app),
        }
        self.choose_app(name, cx);
        // Not `read_apps`, because the one that may be going on started before this.
        self.run_kubectl(async { Ok(()) }, |_, _| {}, cx);
    }

    // On the PC

    fn open_app(&mut self, app: &App) {
        let Some((target, port)) = app.target() else {
            return;
        };
        let command = Command::Forward {
            app: app.name.clone(),
            target,
            port,
        };
        if self.commands.try_send(command).is_ok() {
            self.apps.open.insert(app.name.clone(), None);
        } else {
            self.error = Some(strings::ACTION_FAILED.into());
        }
    }

    fn close_app(&mut self, name: &str) {
        self.apps.browsing.take_if(|browsing| browsing == name);
        if self.apps.open.remove(name).is_some() {
            let _ = self.commands.try_send(Command::StopForward(name.into()));
        }
    }

    fn toggle_app(&mut self, cx: &mut Context<Self>) {
        if let Some(app) = self.app().cloned() {
            if self.apps.open.contains_key(&app.name) {
                self.close_app(&app.name);
            } else {
                self.open_app(&app);
            }
            cx.notify();
        }
    }

    /// Takes the app on screen to the browser, and opens it on the PC first if it is not.
    fn browse_app(&mut self, cx: &mut Context<Self>) {
        let Some(app) = self.app().cloned() else {
            return;
        };
        match self.apps.open.get(&app.name) {
            Some(Some(port)) => return cx.open_url(&strings::localhost(*port)),
            Some(None) => {}
            None => self.open_app(&app),
        }
        self.apps.browsing = Some(app.name);
        cx.notify();
    }

    pub fn finish_opening(&mut self, name: &str, port: u16, cx: &mut Context<Self>) {
        let Some(open) = self.apps.open.get_mut(name) else {
            return;
        };
        *open = Some(port);
        let browsing = self.apps.browsing.take_if(|browsing| browsing == name);
        if browsing.is_some() {
            cx.open_url(&strings::localhost(port));
        }
    }

    // How they look

    fn app_slot(&self, app: &App) -> Slot {
        if self.apps.actions.contains_key(&app.name) {
            Slot::Busy
        } else if app.problem().is_some() {
            Slot::Failed
        } else if app.copies == 0 {
            Slot::Empty
        } else if app.is_updating() || app.ready() < app.copies {
            Slot::Busy
        } else {
            Slot::Running
        }
    }

    fn app_status(&self, app: &App) -> String {
        let action = self.apps.actions.get(&app.name);
        let ready = app.ready();
        if let Some(action) = action.filter(|action| **action != PendingAction::Starting) {
            strings::doing(*action).into()
        } else if app.copies == 0 {
            strings::NO_COPIES.into()
        } else if app.is_updating() {
            strings::APPLYING.into()
        } else if app.problem().is_some() && ready == 0 {
            strings::NOT_RUNNING.into()
        } else if app.problem().is_none() && ready < app.copies {
            strings::copies_starting(ready, app.copies)
        } else {
            strings::copies_running(ready)
        }
    }

    pub(super) fn kubernetes_view(
        &self,
        width: f32,
        sidebar: f32,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Div {
        if !self.is_cluster_ready() {
            return self.cluster_off(cx);
        }
        let Some(app) = self.app() else {
            let (heading, text) = match (&self.apps.list, &self.apps.error) {
                (Some(_), _) => (strings::CLUSTER_READY, strings::CLUSTER_READY_HINT),
                (None, Some(error)) => (strings::NO_APPS, error.as_str()),
                (None, None) => (strings::LOADING, ""),
            };
            let deploy = self.deploy_button(strings::DEPLOY_APP, cx);
            return self.blank(Some(Slot::Running), heading, text, deploy);
        };
        row()
            .flex_1()
            .min_h_0()
            .relative()
            .child(self.app_list(app, width, cx))
            .child(self.app_detail(app, narrow, cx))
            .child(self.splitter(width, sidebar, cx))
    }

    fn cluster_off(&self, cx: &Context<Self>) -> Div {
        let cluster = self.cluster();
        let pending = cluster.is_some_and(|c| self.pending_actions.contains_key(&c.id));
        let busy = pending || self.cluster_job.is_some();
        let heading = match self.cluster_job {
            Some(Job::Start) if !self.is_cluster_current() => strings::CLUSTER_DOWNLOADING,
            Some(Job::Delete) => strings::doing(PendingAction::Removing),
            _ if busy => strings::STARTING_CLUSTER,
            _ => strings::CLUSTER_IS_OFF,
        };
        let text = if cluster.is_some() {
            strings::APPS_SAVED
        } else {
            strings::CLUSTER_NONE
        };
        let turn_on = button("turn-on", strings::TURN_ON)
            .icon(glyph(IconName::Power).size(px(14.)))
            .loading(busy)
            .disabled(busy || self.engine_busy || self.is_occupied())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_cluster(cx)));
        self.blank(busy.then_some(Slot::Busy), heading, text, turn_on)
    }

    /// The page while there are no apps to show.
    fn blank(&self, kind: Option<Slot>, heading: &'static str, text: &str, action: Button) -> Div {
        let p = self.palette();
        let sign = tile(p, kind.is_some(), ship_wheel().size(px(28.)))
            .size(px(56.))
            .rounded(px(14.))
            .children(kind.map(|kind| badge(p, kind)));
        let text = div()
            .max_w(px(400.))
            .text_color(rgb(p.muted))
            .child(text.to_owned());
        column()
            .flex_1()
            .min_h_0()
            .child(
                row()
                    .flex_none()
                    .h(px(56.))
                    .px_5()
                    .child(title(strings::KUBERNETES)),
            )
            .child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .px_5()
                    .pb(px(56.))
                    .text_center()
                    .child(sign)
                    .child(
                        column()
                            .items_center()
                            .gap(px(6.))
                            .child(title(heading))
                            .child(text),
                    )
                    .child(action.primary()),
            )
    }

    fn deploy_button(&self, label: &'static str, cx: &Context<Self>) -> Button {
        button("deploy", label)
            .icon(glyph(IconName::Plus).size(px(14.)))
            .primary()
            .on_click(cx.listener(|this, _, window, cx| this.open_deploy(None, window, cx)))
    }

    fn app_list(&self, chosen: &App, width: f32, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let all = self.apps.list();
        let query = self.query.as_str();
        let found = |text: &str| text.to_lowercase().contains(query);
        let rows: Vec<_> = all
            .iter()
            .filter(|app| found(&app.name) || found(&app.image))
            .map(|app| self.app_row(app, app.name == chosen.name, cx))
            .collect();
        let list = column()
            .pb_3()
            .when(rows.is_empty(), |d| {
                d.child(self.empty(strings::NO_MATCHES))
            })
            .children(rows);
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
                    .child(title(strings::KUBERNETES))
                    .child(
                        div()
                            .text_color(rgb(p.muted))
                            .child(strings::apps(all.len())),
                    )
                    .child(div().flex_1())
                    .child(self.deploy_button(strings::DEPLOY, cx)),
            )
            .child(div().flex_none().pl_4().pr_3().child(self.find_items()))
            .child(
                row()
                    .flex_none()
                    .h(px(36.))
                    .pl(px(37.))
                    .pr_4()
                    .text_size(px(12.))
                    .text_color(rgb(p.muted))
                    .child(grow().child(strings::NAME))
                    .child(cell(PORT).pl_2().child(strings::PORT))
                    .child(cell(COPIES).text_right().child(strings::COPIES)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(list.size_full().overflow_y_scrollbar()),
            )
            .children(self.apps.error.as_ref().map(|error| {
                div()
                    .flex_none()
                    .px_4()
                    .py_2()
                    .text_color(rgb(p.red))
                    .child(error.chars().take(180).collect::<String>())
            }))
    }

    fn app_row(&self, app: &App, picked: bool, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette();
        let port = self.apps.open.get(&app.name).copied().flatten();
        let port = port.map(|port| {
            let url = strings::localhost(port);
            div()
                .id("port")
                .cursor_pointer()
                .text_color(rgb(p.blue))
                .hover(|d| d.underline())
                .tooltip(tip(strings::open_url(&url)))
                .child(strings::port(port))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.open_url(&url);
                })
        });
        let name = app.name.clone();
        pressable(row().id(SharedString::from(name.clone())), p)
            .aria_label(name.clone())
            .aria_selected(picked)
            .flex_none()
            .h(px(48.))
            .pl(px(16.))
            .pr_4()
            .when(picked, |d| d.bg(rgb(p.selected)))
            .when(!picked, |d| d.hover(|d| d.bg(rgb(p.raise))))
            .on_click(cx.listener(move |this, _, _, cx| this.choose_app(name.clone(), cx)))
            .child(slot(p, self.app_slot(app), 10.))
            .child(
                grow()
                    .ml(px(11.))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(app.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(p.muted))
                            .child(app.image.clone()),
                    ),
            )
            .child(cell(PORT).pl_2().children(port))
            .child(
                cell(COPIES)
                    .text_right()
                    .child(strings::copies_of(app.ready(), app.copies)),
            )
    }

    fn app_detail(&self, app: &App, narrow: bool, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let tabs = row()
            .flex_none()
            .min_h(px(40.))
            .px_4()
            .gap_5()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(self.tab(strings::LOGS, false, cx))
            .child(self.tab(strings::DETAILS, true, cx));
        column()
            .flex_1()
            .min_w_0()
            .h_full()
            .border_l_1()
            .border_color(rgb(p.line))
            .child(self.app_header(app, cx))
            .children(app.problem().map(|problem| self.trouble(app, problem, cx)))
            .child(tabs)
            .map(|d| {
                if self.details {
                    d.child(self.app_details(app, cx))
                } else {
                    d.child(self.log_bar(narrow, cx)).child(self.log_list(cx))
                }
            })
    }

    fn app_header(&self, app: &App, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let busy = self.engine_busy || self.apps.actions.contains_key(&app.name);
        row()
            .flex_none()
            .h(px(72.))
            .px_4()
            .gap_3()
            .child(
                grow().child(title(app.name.clone()).truncate()).child(
                    row()
                        .gap_2()
                        .text_color(rgb(p.muted))
                        .child(slot(p, self.app_slot(app), 10.))
                        .child(grow().truncate().child(self.app_status(app))),
                ),
            )
            .child(
                row()
                    .flex_none()
                    .gap(px(6.))
                    .when(app.port.is_some(), |d| {
                        d.child(
                            button("open", strings::OPEN)
                                .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                .loading(self.apps.browsing.as_ref() == Some(&app.name))
                                .disabled(busy || app.ready() == 0)
                                .on_click(cx.listener(|this, _, _, cx| this.browse_app(cx))),
                        )
                    })
                    .child(
                        button("restart", strings::act(GroupAction::Restart))
                            .icon(action_icon(GroupAction::Restart).size(px(14.)))
                            .tooltip(strings::RESTART_APP)
                            .disabled(busy || app.copies == 0)
                            .on_click(cx.listener(|this, _, _, cx| this.restart_app(cx))),
                    )
                    .child(self.app_menu(app, busy, cx)),
            )
    }

    fn app_menu(&self, app: &App, busy: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let state = cx.weak_entity();
        let (name, editable) = (app.name.clone(), app.editable);
        Button::new("more-app")
            .secondary()
            .size(px(32.))
            .px_0()
            .icon(Icon::new(IconName::Ellipsis).size(px(16.)))
            .accessibility_label(strings::MORE)
            .tooltip(strings::MORE)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let delete = PopupMenuItem::new(strings::DELETE_APP)
                    .icon(glyph(IconName::Trash))
                    .danger()
                    .disabled(busy)
                    .on_click({
                        let (name, state) = (name.clone(), state.clone());
                        move |_, _, cx| {
                            let _ = state.update(cx, |this, cx| {
                                this.ask(Dialog::Delete(name.clone()), cx);
                            });
                        }
                    });
                let edit = PopupMenuItem::new(strings::EDIT)
                    .icon(glyph(IconName::Pencil))
                    .disabled(busy)
                    .on_click({
                        let state = state.clone();
                        move |_, window, cx| {
                            let _ = state.update(cx, |this, cx| this.open_edit(window, cx));
                        }
                    });
                let menu = menu.min_w(px(160.));
                let menu = if editable { menu.item(edit) } else { menu };
                menu.item(delete)
            })
    }

    /// What to do with an image, in the list of images.
    pub(super) fn image_menu(&self, image: String, cx: &Context<Self>) -> impl IntoElement + use<> {
        let state = cx.weak_entity();
        let busy = self.engine_busy || self.transfer.is_some();
        let label = SharedString::from(strings::use_in_kubernetes(&image));
        icon_button(label.clone(), label, ship_wheel()).dropdown_menu_with_anchor(
            Anchor::TopRight,
            move |menu, _, _| {
                let deploy = PopupMenuItem::new(strings::DEPLOY_IT)
                    .icon(ship_wheel())
                    .disabled(busy)
                    .on_click({
                        let (image, state) = (image.clone(), state.clone());
                        move |_, window, cx| {
                            let image = Some(image.clone());
                            let _ =
                                state.update(cx, |this, cx| this.open_deploy(image, window, cx));
                        }
                    });
                let copy = PopupMenuItem::new(strings::ONLY_COPY)
                    .icon(IconName::Copy)
                    .disabled(busy)
                    .on_click({
                        let (image, state) = (image.clone(), state.clone());
                        move |_, _, cx| {
                            let job = Transfer::Load(image.clone());
                            let _ = state.update(cx, |this, cx| this.start_transfer(job, cx));
                        }
                    });
                menu.min_w(px(160.)).item(deploy).item(copy)
            },
        )
    }

    fn trouble(&self, app: &App, problem: &Problem, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let (heading, hint) = strings::trouble(problem.trouble, &app.image);
        let text = if hint.is_empty() {
            let message = strings::detail(&problem.reason, &problem.message);
            message.chars().take(300).collect()
        } else {
            hint.to_owned()
        };
        row()
            .flex_none()
            .gap(px(14.))
            .mx_4()
            .mb_3()
            .pl_4()
            .pr_3()
            .py_3()
            .rounded(px(10.))
            .bg(rgb(p.red_bg))
            .child(
                grow()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.red))
                            .child(heading),
                    )
                    .child(text),
            )
            .when(app.editable, |d| {
                d.child(
                    button("edit", strings::EDIT)
                        .icon(glyph(IconName::Pencil).size(px(14.)))
                        .on_click(cx.listener(|this, _, window, cx| this.open_edit(window, cx))),
                )
            })
    }

    fn app_details(&self, app: &App, cx: &Context<Self>) -> Div {
        let content = column()
            .gap(px(24.))
            .px_4()
            .pt(px(20.))
            .pb_6()
            .child(section(strings::COPIES).child(self.app_copies(app, cx)))
            .child(section(strings::ADDRESSES).child(self.app_addresses(app, cx)))
            .child(section(strings::SETUP).child(self.app_setup(app)));
        div()
            .flex_1()
            .min_h_0()
            .child(content.size_full().overflow_y_scrollbar())
    }

    fn app_copies(&self, app: &App, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let keeps = app.folder.is_some() && app.editable;
        let hint = if keeps {
            strings::ONE_COPY_HINT
        } else {
            strings::COPIES_HINT
        };
        let max = if keeps { 1 } else { MAX_COPIES };
        let busy = self.engine_busy || self.apps.actions.contains_key(&app.name);
        let copies = self.stepper(app.copies, max, busy, Self::scale_app, cx);
        panel(p)
            .child(
                panel_row(p, true)
                    .py(px(10.))
                    .child(about(p, strings::always(app.copies), hint))
                    .child(copies),
            )
            .children(app.pods.iter().map(|pod| self.pod_row(pod)))
    }

    fn pod_row(&self, pod: &Pod) -> Div {
        let p = self.palette();
        let (kind, note) = if pod.outdated {
            (Slot::Empty, strings::OLD_VERSION.into())
        } else if let Some(problem) = &pod.problem {
            (Slot::Failed, problem.reason.clone())
        } else if let Some(since) = pod.since.filter(|_| pod.ready) {
            let now = timestamp::now().as_nanos() as i64;
            let seconds = (now - since).max(0) as u64 / 1_000_000_000;
            (Slot::Running, strings::up(seconds))
        } else {
            (Slot::Busy, strings::STARTING.into())
        };
        panel_row(p, false)
            .child(slot(p, kind, 10.))
            .child(
                grow()
                    .truncate()
                    .font_family(MONO)
                    .text_size(px(12.))
                    .child(pod.name.clone()),
            )
            .child(div().flex_none().text_color(rgb(p.muted)).child(note))
    }

    fn app_addresses(&self, app: &App, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let Some(port) = app.port else {
            let text = div().text_color(rgb(p.muted)).child(strings::NO_ADDRESSES);
            return panel(p).child(panel_row(p, true).child(text));
        };
        let open = self.apps.open.get(&app.name).copied();
        let address = open
            .flatten()
            .map(|port| strings::address("localhost", port));
        let note = match (&address, open) {
            (Some(address), _) => address.as_str(),
            (None, Some(_)) => strings::OPENING,
            (None, None) => strings::NOT_ON_PC,
        };
        let pc = panel_row(p, true)
            .py(px(10.))
            .child(about(p, strings::ON_YOUR_PC, note.to_owned()))
            .children(address.map(|address| self.copy_button(address, cx)))
            .child(
                Switch::new("on-pc")
                    .checked(open.is_some())
                    .disabled(self.engine_busy)
                    .accessibility_label(strings::OPEN_ON_PC)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_app(cx))),
            );
        let inner = app.service.as_ref().map(|service| {
            let address = strings::address(service, port);
            panel_row(p, false)
                .py(px(10.))
                .child(about(p, strings::FOR_OTHER_APPS, address.clone()))
                .child(self.copy_button(address, cx))
        });
        panel(p).child(pc).children(inner)
    }

    fn app_setup(&self, app: &App) -> Div {
        let p = self.palette();
        let image = [(strings::IMAGE, app.image.as_str())];
        let variables = app.variables.iter().map(|(name, value)| {
            let hidden = state::is_secret(name, value);
            let value = if hidden {
                strings::MASKED_VALUE
            } else {
                value.as_str()
            };
            (name.as_str(), value)
        });
        let folder = app
            .folder
            .iter()
            .map(|folder| (strings::KEPT_FOLDER, folder.as_str()));
        let rows = image.into_iter().chain(variables).chain(folder);
        panel(p).children(rows.enumerate().map(|(ix, (key, value))| {
            panel_row(p, ix == 0)
                .child(
                    cell(150.)
                        .truncate()
                        .text_color(rgb(p.muted))
                        .child(key.to_owned()),
                )
                .child(
                    grow()
                        .truncate()
                        .font_family(MONO)
                        .text_size(px(12.))
                        .child(value.to_owned()),
                )
        }))
    }

    /// Changes a number of copies, from one to `max`.
    pub(super) fn stepper(
        &self,
        copies: u32,
        max: u32,
        disabled: bool,
        set: fn(&mut Self, u32, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> Div {
        let step = |label: &'static str, icon: IconName, to: Option<u32>| {
            icon_button(label, label, icon)
                .disabled(disabled || to.is_none())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(to) = to {
                        set(this, to, cx);
                    }
                }))
        };
        let less = (copies > 1).then(|| copies - 1);
        let more = (copies < max).then(|| copies + 1);
        row()
            .flex_none()
            .p(px(1.))
            .rounded_md()
            .border_1()
            .border_color(rgb(self.palette().edge))
            .child(step(strings::ONE_LESS, IconName::Minus, less))
            .child(cell(24.).text_center().child(copies.to_string()))
            .child(step(strings::ONE_MORE, IconName::Plus, more))
    }
}

/// A line of a panel. Only the first one has nothing over it.
fn panel_row(p: &Palette, first: bool) -> Div {
    row()
        .min_h(px(40.))
        .gap(px(12.))
        .pl(px(14.))
        .pr(px(12.))
        .when(!first, |d| d.border_t_1().border_color(rgb(p.line)))
}
