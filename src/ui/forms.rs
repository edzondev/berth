//! The dialogs that ask for something: which image to pull, how to run one, here or in the
//! cluster, and how to call a new volume.

use std::{
    fs,
    path::{Path, PathBuf},
};

use gpui_kit::component::input::InputEvent;
use tokio::sync::oneshot;

use super::*;
use crate::{
    apps::{self, MAX_COPIES},
    consts::{COMPOSE_DOCS, K3S_IMAGE, KUBECTL_DOCS},
    docker::Command,
    linux,
    run::{Defaults, Draft, Field, Files, NewContainer, Rejected, free_name, is_name, short_name},
    transfer::{Transfer, registry, with_tag},
};

type Pair = (Entity<InputState>, Entity<InputState>);

pub struct Form {
    kind: Kind,
    error: Option<Rejected>,
    /// Whether Docker has it already.
    busy: bool,
}

enum Kind {
    Pull(Entity<InputState>),
    Import {
        name: Entity<InputState>,
        path: PathBuf,
        size: u64,
    },
    Run(Box<Run>),
    App(Box<AppForm>),
}

struct AppForm {
    /// The app that it changes, or nothing if it is a new one.
    editing: Option<String>,
    image: Entity<InputState>,
    name: Entity<InputState>,
    port: Entity<InputState>,
    variables: Vec<Pair>,
    keeps: bool,
    folder: Entity<InputState>,
    copies: u32,
}

impl AppForm {
    fn draft(&self, cx: &App) -> apps::Draft {
        apps::Draft {
            image: value(&self.image, cx),
            name: value(&self.name, cx),
            port: value(&self.port, cx),
            variables: values(&self.variables, cx),
            folder: self.keeps.then(|| value(&self.folder, cx)),
            copies: self.copies(),
        }
    }

    /// Only one copy can write the data.
    fn copies(&self) -> u32 {
        if self.keeps { 1 } else { self.copies }
    }
}

struct Run {
    image: String,
    label: String,
    name: Entity<InputState>,
    ports: Vec<Pair>,
    variables: Vec<Pair>,
    files: Files,
    folder: Entity<InputState>,
    volume: Entity<InputState>,
    target: Entity<InputState>,
}

impl Run {
    fn draft(&self, cx: &App) -> Draft {
        Draft {
            name: value(&self.name, cx),
            ports: values(&self.ports, cx),
            variables: values(&self.variables, cx),
            files: self.files,
            source: value(self.source(), cx),
            target: value(&self.target, cx),
        }
    }

    fn source(&self) -> &Entity<InputState> {
        if self.files == Files::Folder {
            &self.folder
        } else {
            &self.volume
        }
    }
}

impl Form {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            error: None,
            busy: false,
        }
    }

    pub fn is_pulling(&self) -> bool {
        self.busy && matches!(self.kind, Kind::Pull(_))
    }

    /// Whether a container or an app is about to start, which cannot be cancelled.
    pub fn is_running(&self) -> bool {
        self.busy && matches!(self.kind, Kind::Run(_) | Kind::App(_))
    }

    /// Docker did not find the image.
    pub fn missing(self, message: String) -> Self {
        Self {
            error: Some((Field::Name, message)),
            ..Self::new(self.kind)
        }
    }

    /// Where to start writing.
    pub fn first(&self, cx: &App) -> FocusHandle {
        match &self.kind {
            Kind::Pull(input) => input,
            Kind::Import { name, .. } => name,
            Kind::Run(run) => &run.name,
            Kind::App(app) => &app.image,
        }
        .focus_handle(cx)
    }

    fn run(&mut self) -> Option<&mut Run> {
        self.error = None;
        match &mut self.kind {
            Kind::Run(run) => Some(run),
            _ => None,
        }
    }

    fn app(&mut self) -> Option<&mut AppForm> {
        self.error = None;
        match &mut self.kind {
            Kind::App(app) => Some(app),
            _ => None,
        }
    }

    fn variables(&mut self) -> Option<&mut Vec<Pair>> {
        self.error = None;
        match &mut self.kind {
            Kind::Run(run) => Some(&mut run.variables),
            Kind::App(app) => Some(&mut app.variables),
            Kind::Pull(_) | Kind::Import { .. } => None,
        }
    }

    fn error_at(&self, field: Field) -> Option<&str> {
        self.error
            .as_ref()
            .filter(|(at, _)| *at == field)
            .map(|(_, message)| message.as_str())
    }
}

fn value(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

fn values(list: &[Pair], cx: &App) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| (value(a, cx), value(b, cx)))
        .collect()
}

fn new_input(
    text: impl Into<SharedString>,
    example: &'static str,
    window: &mut Window,
    cx: &mut Context<State>,
) -> Entity<InputState> {
    let text = text.into();
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(example)
            .default_value(text)
    });
    cx.subscribe_in(
        &input,
        window,
        |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                if let Some(form) = &mut this.form {
                    form.error = None;
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.submit(window, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        },
    )
    .detach();
    input
}

fn set_text(
    input: &Entity<InputState>,
    text: String,
    window: &mut Window,
    cx: &mut Context<State>,
) {
    input.update(cx, |input, cx| input.set_value(text, window, cx));
}

fn variable_inputs(
    name: &str,
    content: &str,
    window: &mut Window,
    cx: &mut Context<State>,
) -> Pair {
    let hidden = state::is_secret(name, content);
    let name = new_input(name.to_owned(), strings::NAME_EXAMPLE, window, cx);
    let content = new_input(content.to_owned(), strings::VALUE_EXAMPLE, window, cx);
    if hidden {
        content.update(cx, |input, cx| input.set_masked(true, window, cx));
    }
    (name, content)
}

fn port_inputs(inner: &str, window: &mut Window, cx: &mut Context<State>) -> Pair {
    let host = inner.split('/').next().unwrap_or_default().to_owned();
    (
        new_input(host, "", window, cx),
        new_input(inner.to_owned(), "", window, cx),
    )
}

/// What to call the volume that comes out of a file.
fn volume_in(file: &str) -> &str {
    [".tar.gz", ".tgz", ".tar"]
        .iter()
        .find_map(|end| file.strip_suffix(*end))
        .unwrap_or(file)
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

impl State {
    pub fn open_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let image = new_input("", strings::IMAGE_EXAMPLE, window, cx);
        self.form = Some(Form::new(Kind::Pull(image)));
        cx.notify();
    }

    /// Asks for the file of a volume, and then for the name of the new one.
    pub fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(picked) = picked.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                let path = match picked {
                    Ok(paths) => paths.and_then(|mut paths| paths.pop()),
                    Err(error) => {
                        this.error = Some(error.to_string());
                        None
                    }
                };
                let ready = this.view == View::Volumes && this.connection.is_ok();
                if let Some(path) = path.filter(|_| ready) {
                    match fs::metadata(&path) {
                        Ok(data) => this.name_import(path, data.len(), window, cx),
                        Err(error) => this.error = Some(error.to_string()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn name_import(
        &mut self,
        path: PathBuf,
        size: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let taken = |name: &str| self.volumes.iter().any(|v| v.name == name);
        let name = free_name(volume_in(&file_name(&path)), taken);
        let name = new_input(name, "", window, cx);
        self.form = Some(Form::new(Kind::Import { name, path, size }));
    }

    /// Opens the form to run an image, filled with what the image says about itself.
    pub fn open_run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(image) = self.images.iter().find(|image| image.id == id) else {
            return;
        };
        let tag = image.tags.first().cloned();
        let label = tag
            .clone()
            .unwrap_or_else(|| strings::untagged(image.short_id()));
        let image = tag.clone().unwrap_or_else(|| image.id.clone());
        let (send, reply) = oneshot::channel();
        // If it cannot be sent, there is no answer and the form opens empty.
        let _ = self
            .commands
            .try_send(Command::ImageDefaults(image.clone(), send));
        cx.spawn_in(window, async move |this, cx| {
            let defaults: Defaults = reply.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                if this.view != View::Images || this.connection.is_err() || this.is_asking() {
                    return;
                }
                let base = tag.as_deref().map(short_name).unwrap_or_default();
                let taken = |name: &str| this.containers.iter().any(|c| c.name == name);
                let name = free_name(base, taken);
                let volume = if name.is_empty() {
                    String::new()
                } else {
                    format!("{name}_data")
                };
                let ports = defaults
                    .ports
                    .iter()
                    .map(|port| port_inputs(port, window, cx))
                    .collect();
                let files = if defaults.folder.is_some() {
                    Files::Volume
                } else {
                    Files::None
                };
                let target = defaults.folder.unwrap_or_default();
                let run = Run {
                    image,
                    label,
                    name: new_input(name, strings::NAME_HINT, window, cx),
                    ports,
                    variables: Vec::new(),
                    files,
                    folder: new_input("", strings::FOLDER_EXAMPLE, window, cx),
                    volume: new_input(volume, strings::NAME, window, cx),
                    target: new_input(target, strings::INNER_EXAMPLE, window, cx),
                };
                this.form = Some(Form::new(Kind::Run(Box::new(run))));
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the form to deploy an app, filled with an image if there is one.
    pub(super) fn open_deploy(
        &mut self,
        image: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_app_form(None, window, cx);
        if let Some(image) = image {
            self.choose_image(image, window, cx);
        }
    }

    /// Opens the form to change the app on screen.
    pub(super) fn open_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let app = self.app().cloned();
        if app.as_ref().is_some_and(|app| app.editable) {
            self.open_app_form(app, window, cx);
        }
    }

    fn open_app_form(
        &mut self,
        app: Option<apps::App>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // To know which images are on the PC.
        let _ = self.commands.try_send(Command::LoadDisk);
        let editing = app.as_ref().map(|app| app.name.clone());
        let app = app.unwrap_or_else(|| apps::App {
            copies: 1,
            ..Default::default()
        });
        let port = app.port.map(|port| port.to_string()).unwrap_or_default();
        let variables = app
            .variables
            .iter()
            .map(|(name, content)| variable_inputs(name, content, window, cx))
            .collect();
        let form = AppForm {
            editing,
            image: new_input(app.image, strings::IMAGE_EXAMPLE, window, cx),
            name: new_input(app.name, strings::APP_NAME_HINT, window, cx),
            port: new_input(port, "", window, cx),
            variables,
            keeps: app.folder.is_some(),
            folder: new_input(
                app.folder.unwrap_or_default(),
                strings::INNER_EXAMPLE,
                window,
                cx,
            ),
            copies: app.copies,
        };
        self.form = Some(Form::new(Kind::App(Box::new(form))));
        cx.notify();
    }

    /// Writes an image of the PC in the form of an app. If the app is new, it also writes what
    /// the image says about itself.
    fn choose_image(&mut self, image: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().and_then(Form::app) else {
            return;
        };
        set_text(&form.image, image.clone(), window, cx);
        cx.notify();
        if form.editing.is_some() {
            return;
        }
        let name = apps::app_name(&image, |name| self.apps.is_taken(name));
        set_text(&form.name, name, window, cx);
        let (send, reply) = oneshot::channel();
        // If it cannot be sent, there is no answer and the rest stays empty.
        let _ = self
            .commands
            .try_send(Command::ImageDefaults(image.clone(), send));
        cx.spawn_in(window, async move |this, cx| {
            let defaults: Defaults = reply.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                let form = this.form.as_mut().and_then(Form::app);
                // The user may have chosen another one in the meantime.
                let Some(form) = form.filter(|form| value(&form.image, cx) == image) else {
                    return;
                };
                let mut ports = defaults.ports.into_iter();
                let port = ports.find(|port| !port.contains('/')).unwrap_or_default();
                form.keeps = defaults.folder.is_some();
                set_text(&form.port, port, window, cx);
                set_text(
                    &form.folder,
                    defaults.folder.unwrap_or_default(),
                    window,
                    cx,
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn set_copies(&mut self, copies: u32, cx: &mut Context<Self>) {
        if let Some(app) = self.form.as_mut().and_then(Form::app) {
            app.copies = copies;
        }
        cx.notify();
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut folders))) = picked.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let run = this.form.as_mut().and_then(Form::run);
                if let (Some(run), Some(folder)) = (run, folders.pop()) {
                    let text = SharedString::from(folder.to_string_lossy().into_owned());
                    run.folder
                        .update(cx, |input, cx| input.set_value(text, window, cx));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|form| !form.busy) else {
            return;
        };
        match &form.kind {
            Kind::Pull(image) => {
                let image = value(image, cx);
                if image.is_empty() || self.transfer.is_some() {
                    return;
                }
                form.error = None;
                self.start_transfer(Transfer::Pull(with_tag(&image)), cx);
                let started = self.transfer.is_some();
                if let Some(form) = &mut self.form {
                    form.busy = started;
                }
            }
            Kind::Import { name, path, .. } => {
                let volume = value(name, cx);
                if !is_name(&volume) {
                    form.error = Some((Field::Name, strings::NAME_RULE.into()));
                } else if self.volumes.iter().any(|v| v.name == volume) {
                    form.error = Some((Field::Name, strings::volume_taken(&volume)));
                } else {
                    let path = path.clone();
                    self.form = None;
                    self.start_transfer(Transfer::Import { volume, path }, cx);
                }
            }
            Kind::Run(run) => match NewContainer::new(run.image.clone(), run.draft(cx)) {
                Err(rejected) => form.error = Some(rejected),
                Ok(container) => {
                    form.error = None;
                    form.busy = true;
                    self.create(container, window, cx);
                }
            },
            Kind::App(app) => match apps::App::new(app.draft(cx)) {
                Err(rejected) => form.error = Some(rejected),
                Ok(new) if app.editing.is_none() && self.apps.is_taken(&new.name) => {
                    form.error = Some((Field::Name, strings::app_taken(&new.name)));
                }
                Ok(new) => {
                    form.error = None;
                    form.busy = true;
                    self.deploy(new, window, cx);
                }
            },
        }
        cx.notify();
    }

    fn deploy(&mut self, app: apps::App, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn({
            let app = app.clone();
            async move { linux::wait(apps::deploy(app)) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    // The cluster may have stopped in the meantime.
                    Ok(()) if this.is_cluster_ready() => {
                        this.form = None;
                        this.switch_view(View::Kubernetes, window, cx);
                        this.show_deployed(app, cx);
                    }
                    Ok(()) => this.form = None,
                    Err(error) => {
                        if let Some(form) = &mut this.form {
                            form.busy = false;
                            form.error = Some((Field::Form, error.to_string()));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn create(&mut self, container: NewContainer, window: &mut Window, cx: &mut Context<Self>) {
        let (send, reply) = oneshot::channel();
        // If it cannot be sent, there is no answer and the form says so.
        let _ = self.commands.try_send(Command::Run(container, send));
        cx.spawn_in(window, async move |this, cx| {
            let failed = |_| Err((Field::Form, strings::ACTION_FAILED.into()));
            let result = reply.await.unwrap_or_else(failed);
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(id) => {
                        this.form = None;
                        this.switch_view(View::Containers, window, cx);
                        this.open_container(id, cx);
                    }
                    Err(rejected) => {
                        if let Some(form) = &mut this.form {
                            form.busy = false;
                            form.error = Some(rejected);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // How they look

    pub(super) fn form_dialog(&self, form: &Form, cx: &Context<Self>) -> Div {
        match &form.kind {
            Kind::Pull(image) => self.pull_dialog(form, image, cx),
            Kind::Import { name, path, size } => self.import_dialog(form, name, path, *size, cx),
            Kind::Run(run) => self.run_dialog(form, run, cx),
            Kind::App(app) => self.app_dialog(form, app, cx),
        }
    }

    fn pull_dialog(&self, form: &Form, image: &Entity<InputState>, cx: &Context<Self>) -> Div {
        let empty = value(image, cx).is_empty();
        self.modal(strings::PULL_ASK.into(), 440., |sheet| {
            sheet
                .child(
                    column()
                        .gap_2()
                        .child(self.field(form, image, strings::IMAGE, Field::Name))
                        .child(self.note(form, Field::Name, strings::PULL_HINT)),
                )
                .child(
                    self.foot(None, cx).child(
                        button("submit", strings::PULL)
                            .primary()
                            .loading(form.busy)
                            .disabled(empty || form.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
                )
        })
    }

    fn import_dialog(
        &self,
        form: &Form,
        name: &Entity<InputState>,
        path: &Path,
        size: u64,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.palette();
        let folder = path.parent().map(file_name).unwrap_or_default();
        let file = about(
            p,
            file_name(path),
            strings::file_in(strings::size_text(size), folder),
        );
        self.modal(strings::IMPORT_ASK.into(), 440., |sheet| {
            sheet
                .child(
                    row()
                        .gap(px(14.))
                        .child(tile(p, true, glyph(IconName::Package).size(px(20.))))
                        .child(file)
                        .child(button("change-file", strings::CHANGE).on_click(
                            cx.listener(|this, _, window, cx| this.open_import(window, cx)),
                        )),
                )
                .child(
                    column()
                        .gap_2()
                        .child(strings::NEW_VOLUME)
                        .child(self.field(form, name, strings::NEW_VOLUME, Field::Name))
                        .child(self.note(form, Field::Name, strings::IMPORT_HINT)),
                )
                .child(
                    self.foot(None, cx).child(
                        button("submit", strings::IMPORT)
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
                )
        })
    }

    fn run_dialog(&self, form: &Form, run: &Run, cx: &Context<Self>) -> Div {
        let name = self.field(form, &run.name, strings::NAME, Field::Name);
        let name = column().child(name).children(self.error(form, Field::Name));
        let content = column()
            .gap_4()
            .child(self.line(strings::NAME, name))
            .child(self.line(strings::PORTS, self.ports(form, run, cx)))
            .child(self.line(strings::VARIABLES, self.variables(form, &run.variables, cx)))
            .child(self.line(strings::FILES, self.files(form, run, cx)));
        let submit = button("submit", strings::RUN).icon(glyph(IconName::Play).size(px(14.)));
        let heading = strings::run(&run.label);
        let help = (strings::USE_COMPOSE, COMPOSE_DOCS);
        self.long_dialog(form, heading, content, help, submit, cx)
    }

    /// A dialog with as many fields as needed, which scroll if they don't fit.
    fn long_dialog(
        &self,
        form: &Form,
        heading: String,
        content: Div,
        help: (&'static str, &'static str),
        submit: Button,
        cx: &Context<Self>,
    ) -> Div {
        self.modal(heading, 560., |sheet| {
            sheet
                .gap_5()
                .child(
                    div()
                        .id("form")
                        .min_h_0()
                        .overflow_y_scroll()
                        // Room for the ring of the focused field, which scrolling would cut.
                        .mx(px(-3.))
                        .px(px(3.))
                        .py(px(3.))
                        .child(content),
                )
                .children(self.error(form, Field::Form))
                .child(
                    self.foot(Some(help), cx).child(
                        submit
                            .primary()
                            .loading(form.busy)
                            .disabled(form.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
                )
        })
    }

    /// What a field is called, and the field.
    fn line(&self, label: &'static str, content: Div) -> Div {
        row()
            .items_start()
            .gap_3()
            .child(
                cell(72.)
                    .line_height(px(34.))
                    .text_color(rgb(self.palette().muted))
                    .child(label),
            )
            .child(content.flex_1().min_w_0().gap(px(6.)))
    }

    /// What the text of a field is about, at its end.
    fn place(&self, text: &'static str) -> Div {
        div()
            .text_size(px(12.))
            .text_color(rgb(self.palette().muted))
            .child(text)
    }

    fn app_dialog(&self, form: &Form, app: &AppForm, cx: &Context<Self>) -> Div {
        let field = |input, label, field| self.field(form, input, label, field);
        let name = field(&app.name, strings::NAME, Field::Name).disabled(app.editing.is_some());
        let name = column().child(name).children(self.error(form, Field::Name));
        let port =
            field(&app.port, strings::PORT, Field::Ports).suffix(self.place(strings::APP_LISTENS));
        let port = column()
            .child(port)
            .children(self.error(form, Field::Ports));
        let max = if app.keeps { 1 } else { MAX_COPIES };
        let copies = row()
            .gap_3()
            .child(self.stepper(app.copies(), max, form.busy, Self::set_copies, cx))
            .when(app.keeps, |d| d.child(self.place(strings::ONE_WRITER)));
        let content = column()
            .gap_4()
            .child(self.line(strings::IMAGE, self.app_image(form, app, cx)))
            .child(self.line(strings::NAME, name))
            .child(self.line(strings::PORT, port))
            .child(self.line(strings::VARIABLES, self.variables(form, &app.variables, cx)))
            .child(self.line(strings::DATA, self.app_data(form, app, cx)))
            .child(self.line(strings::COPIES, copies));
        let (heading, submit) = match &app.editing {
            Some(name) => (strings::edit(name), strings::SAVE),
            None => (strings::DEPLOY_APP.into(), strings::DEPLOY),
        };
        let submit = button("submit", submit);
        let help = (strings::USE_KUBECTL, KUBECTL_DOCS);
        self.long_dialog(form, heading, content, help, submit, cx)
    }

    fn app_image(&self, form: &Form, app: &AppForm, cx: &Context<Self>) -> Div {
        let mut images: Vec<_> = self
            .images
            .iter()
            .flat_map(|image| &image.tags)
            .filter(|tag| *tag != K3S_IMAGE)
            .cloned()
            .collect();
        images.sort();
        let written = value(&app.image, cx);
        let hint: String = if written.is_empty() {
            strings::APP_IMAGE_HINT.into()
        } else if images.contains(&with_tag(&written)) {
            strings::LOCAL_IMAGE_HINT.into()
        } else {
            strings::downloads_from(registry(&written))
        };
        let state = cx.weak_entity();
        let yours = (!images.is_empty()).then(|| {
            icon_button(
                "your-images",
                strings::YOUR_IMAGES,
                IconName::ChevronsUpDown,
            )
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let menu = menu.min_w(px(240.)).max_h(px(280.)).scrollable(true);
                images.iter().fold(menu, |menu, image| {
                    let (state, image) = (state.clone(), image.clone());
                    menu.item(
                        PopupMenuItem::new(image.clone()).on_click(move |_, window, cx| {
                            let _ = state.update(cx, |this, cx| {
                                this.choose_image(image.clone(), window, cx);
                            });
                        }),
                    )
                })
            })
        });
        let image = self
            .field(form, &app.image, strings::IMAGE, Field::Image)
            .suffix(row().children(yours));
        column()
            .child(image)
            .child(self.note(form, Field::Image, hint))
    }

    fn app_data(&self, form: &Form, app: &AppForm, cx: &Context<Self>) -> Div {
        let kind = |label: &'static str, keeps: bool| {
            self.segment(
                label,
                app.keeps == keeps,
                move |this, _| {
                    if let Some(app) = this.form.as_mut().and_then(Form::app) {
                        app.keeps = keeps;
                    }
                },
                cx,
            )
        };
        let kinds = row().child(
            segments(self.palette())
                .child(kind(strings::NO_DATA, false))
                .child(kind(strings::KEEP_FOLDER, true)),
        );
        let folder = app.keeps.then(|| {
            self.field(form, &app.folder, strings::KEPT_FOLDER, Field::Files)
                .suffix(self.place(strings::IN_APP))
        });
        let hint = if app.keeps {
            strings::KEEP_HINT
        } else {
            strings::NO_DATA_HINT
        };
        column()
            .child(kinds)
            .children(folder)
            .child(self.note(form, Field::Files, hint))
    }

    fn ports(&self, form: &Form, run: &Run, cx: &Context<Self>) -> Div {
        let rows = run.ports.iter().enumerate().map(|(ix, (host, inner))| {
            let host = self
                .field(form, host, strings::HOST_PORT, Field::Ports)
                .suffix(self.place(strings::ON_PC));
            let inner = self
                .field(form, inner, strings::INNER_PORT, Field::Ports)
                .suffix(self.place(strings::IN_CONTAINER));
            let remove = icon_button(
                ("remove-port", ix),
                strings::REMOVE_PORT,
                glyph(IconName::X),
            );
            self.pair(
                host,
                self.arrow(),
                inner,
                remove.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(run) = this.form.as_mut().and_then(Form::run) {
                        run.ports.remove(ix);
                    }
                    cx.notify();
                })),
            )
        });
        column()
            .children(rows)
            .children(self.error(form, Field::Ports))
            .child(
                self.add("add-port", strings::ADD_PORT)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let pair = port_inputs("", window, cx);
                        if let Some(run) = this.form.as_mut().and_then(Form::run) {
                            run.ports.push(pair);
                        }
                        cx.notify();
                    })),
            )
    }

    fn variables(&self, form: &Form, list: &[Pair], cx: &Context<Self>) -> Div {
        let p = self.palette();
        let rows = list.iter().enumerate().map(|(ix, (name, content))| {
            let hidden = state::is_secret(&value(name, cx), &value(content, cx));
            let name = self
                .field(form, name, strings::VARIABLE_NAME, Field::Variables)
                .font_family(MONO);
            let content = self
                .field(form, content, strings::VARIABLE_VALUE, Field::Variables)
                .font_family(MONO)
                .when(hidden, |d| d.mask_toggle());
            let remove = icon_button(
                ("remove-variable", ix),
                strings::REMOVE_VARIABLE,
                glyph(IconName::X),
            );
            let equals = cell(16.).text_center().text_color(rgb(p.muted)).child("=");
            self.pair(
                name,
                equals,
                content,
                remove.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(list) = this.form.as_mut().and_then(Form::variables) {
                        list.remove(ix);
                    }
                    cx.notify();
                })),
            )
        });
        column()
            .children(rows)
            .children(self.error(form, Field::Variables))
            .child(
                self.add("add-variable", strings::ADD_VARIABLE)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let pair = variable_inputs("", "", window, cx);
                        if let Some(list) = this.form.as_mut().and_then(Form::variables) {
                            list.push(pair);
                        }
                        cx.notify();
                    })),
            )
    }

    fn files(&self, form: &Form, run: &Run, cx: &Context<Self>) -> Div {
        let p = self.palette();
        let kind = |label: &'static str, files: Files| {
            self.segment(
                label,
                run.files == files,
                move |this, _| {
                    if let Some(run) = this.form.as_mut().and_then(Form::run) {
                        run.files = files;
                    }
                },
                cx,
            )
        };
        let kinds = row().child(
            segments(p)
                .child(kind(strings::NO_FILES, Files::None))
                .child(kind(strings::FOLDER, Files::Folder))
                .child(kind(strings::VOLUME, Files::Volume)),
        );
        let (label, hint) = match run.files {
            Files::None => return column().child(kinds),
            Files::Folder => (strings::FOLDER, strings::FOLDER_HINT),
            Files::Volume => (strings::VOLUME, strings::VOLUME_HINT),
        };
        let source = self.field(form, run.source(), label, Field::Files).when(
            run.files == Files::Folder,
            |d| {
                d.suffix(
                    icon_button(
                        "choose-folder",
                        strings::CHOOSE_FOLDER,
                        IconName::FolderOpen,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx))),
                )
            },
        );
        let target = self.field(form, &run.target, strings::INNER_FOLDER, Field::Files);
        column()
            .child(kinds)
            // As wide as the other rows, which end in a button.
            .child(self.pair(source, self.arrow(), target, cell(28.)))
            .child(self.note(form, Field::Files, hint))
    }

    fn field(
        &self,
        form: &Form,
        input: &Entity<InputState>,
        label: &'static str,
        field: Field,
    ) -> Input {
        let p = self.palette();
        Input::new(input)
            .h(px(34.))
            .bg(rgb(p.raise))
            .aria_label(label)
            .when(form.error_at(field).is_some(), |d| {
                d.border_color(rgb(p.red))
            })
    }

    fn pair(
        &self,
        left: Input,
        between: impl IntoElement,
        right: Input,
        end: impl IntoElement,
    ) -> Div {
        row()
            .gap_2()
            .child(grow().child(left))
            .child(between)
            .child(grow().child(right))
            .child(end)
    }

    fn arrow(&self) -> Icon {
        Icon::new(IconName::ArrowRight)
            .size(px(16.))
            .text_color(rgb(self.palette().muted))
    }

    fn add(&self, id: &'static str, label: &'static str) -> Button {
        Button::new(id)
            .ghost()
            .label(label)
            .icon(glyph(IconName::Plus).size(px(14.)))
            .h(px(28.))
            .px_2()
            // Without this, it would be as wide as the column.
            .self_start()
    }

    fn error(&self, form: &Form, field: Field) -> Option<Div> {
        let message = form.error_at(field)?;
        let text = message.chars().take(300).collect::<String>();
        Some(div().text_color(rgb(self.palette().red)).child(text))
    }

    /// What is wrong with a field or, if nothing is, what to know about it.
    fn note(&self, form: &Form, field: Field, hint: impl Into<SharedString>) -> Div {
        self.error(form, field).unwrap_or_else(|| {
            div()
                .text_color(rgb(self.palette().muted))
                .child(hint.into())
        })
    }

    /// The end of a dialog, which still needs its main button. `help` is what can do more than
    /// the dialog, and the page about it.
    pub(super) fn foot(
        &self,
        help: Option<(&'static str, &'static str)>,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.palette();
        let help = help.map(|(label, url)| {
            row()
                .flex_1()
                .text_color(rgb(p.muted))
                .child(strings::NEED_MORE)
                .child(
                    link(p, "help", label)
                        .tooltip(tip(strings::open_url(url)))
                        .on_click(move |_, _, cx| cx.open_url(url)),
                )
        });
        row()
            .flex_none()
            .justify_end()
            .gap_2()
            .mt(px(6.))
            .children(help)
            .child(
                button("cancel", strings::CANCEL)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::volume_in;

    #[test]
    fn a_volume_is_called_like_its_file() {
        for (file, name) in [
            ("blog_mysql.tar.gz", "blog_mysql"),
            ("blog.v2.tgz", "blog.v2"),
            ("blog.tar", "blog"),
            ("backup", "backup"),
        ] {
            assert_eq!(volume_in(file), name);
        }
    }
}
