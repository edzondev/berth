use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};

use crate::bridge::{self, DiskSpace, ENGINE, Tool, system32};
use crate::cluster;
use crate::consts::{K3S_IMAGE, SANDBOXES_PERIOD, STANDALONE};
use crate::docker::{
    Command, Container, Event, GroupAction, ImageRow, Inspection, Level, Metrics,
    RawLogLine as LogEntry, VolumeRow,
};
use crate::sandbox::{self, OwnAgent, Sandboxes};
use crate::theme::{self, SERIES};
use crate::transfer::{Progress, Transfer};
use crate::ui::{forms::Form, kubernetes::Apps};
use crate::{linux, strings, timestamp, update};

const LIMIT: usize = 5000;
/// Height of a log line that takes a single row.
pub const LOG_ROW: f32 = 22.;
pub const PAUSE_LIMIT: usize = 1000;
pub const REFRESH_PERIOD: Duration = Duration::from_millis(480);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum View {
    #[default]
    Containers,
    Kubernetes,
    Sandboxes,
    Images,
    Volumes,
    Settings,
}

impl View {
    pub fn is_disk(self) -> bool {
        matches!(self, Self::Images | Self::Volumes)
    }

    /// Whether it shows what the engine has, with its search box.
    pub fn needs_engine(self) -> bool {
        matches!(self, Self::Containers | Self::Kubernetes) || self.is_disk()
    }
}

/// Docker's `sbx`, which Berth does not install.
#[derive(Default)]
pub enum Sbx {
    #[default]
    Checking,
    Missing,
    Ready(PathBuf),
}

impl Sbx {
    fn path(&self) -> Option<PathBuf> {
        match self {
            Self::Ready(path) => Some(path.clone()),
            Self::Checking | Self::Missing => None,
        }
    }
}

/// A question that blocks the window until it is answered.
#[derive(Debug, PartialEq, Eq)]
pub enum Dialog {
    StopEngine,
    ShrinkDisk,
    UpdateDocker,
    Delete(String),
    Prune,
    ClearBuildCache,
    StopSandboxes,
    Export(String),
    StartCluster,
    DeleteCluster,
}

#[derive(PartialEq, Eq)]
pub enum DiskJob {
    Load,
    Remove(View, String),
    Prune(View),
    ClearBuildCache,
}

/// An image or a volume on its way.
pub struct Moving {
    pub job: Transfer,
    pub progress: Progress,
    pub cancelling: bool,
}

pub fn is_secret(key: &str, value: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    crate::consts::SECRET_ENV_PARTS
        .iter()
        .any(|part| upper.contains(part))
        || has_url_credentials(value)
}

fn has_url_credentials(value: &str) -> bool {
    value.match_indices("://").any(|(index, separator)| {
        let scheme = value[..index]
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '.'))
            .next()
            .unwrap_or_default();
        let authority = value[index + separator.len()..]
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default();
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && authority
                .split_once('@')
                .is_some_and(|(userinfo, _)| userinfo.contains(':'))
    })
}

pub fn list_width(width: f32) -> f32 {
    width.clamp(340., 560.)
}

fn color_for(id: &str, selected: &HashMap<String, usize>) -> usize {
    let hash = id
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let first = hash as usize % SERIES;
    // Resolve collisions without changing the colors of existing chips.
    (0..SERIES)
        .map(|i| (first + i) % SERIES)
        .find(|color| !selected.values().any(|used| used == color))
        .unwrap_or(first)
}

pub struct Logs {
    lines: VecDeque<LogEntry>,
    pending: VecDeque<LogEntry>,
    pub paused: bool,
    pub filter: Option<Level>,
    pub query: String,
    // Absolute indices survive eviction at the front without renumbering every row.
    first: usize,
    visible: Vec<usize>,
    head: usize,
    /// Height and scroll position of every visible line.
    pub list: ListState,
}

impl Default for Logs {
    fn default() -> Self {
        let list =
            ListState::new(0, ListAlignment::Top, px(200.)).with_uniform_item_height(px(LOG_ROW));
        // Stay on the newest line until the user scrolls up.
        list.set_follow_mode(FollowMode::Tail);
        Self {
            lines: VecDeque::new(),
            pending: VecDeque::new(),
            paused: false,
            filter: None,
            query: String::new(),
            first: 0,
            visible: Vec::new(),
            head: 0,
            list,
        }
    }
}

impl Logs {
    pub fn len(&self) -> usize {
        self.visible.len() - self.head
    }
    pub fn at(&self, index: usize) -> Option<&LogEntry> {
        self.lines
            .get(self.visible.get(self.head + index)? - self.first)
    }
    pub fn has_lines(&self) -> bool {
        !self.lines.is_empty()
    }
    /// The lines on screen, as text.
    fn text(&self, names: bool) -> String {
        let mut text = String::new();
        for line in (0..self.len()).filter_map(|i| self.at(i)) {
            text.push_str(&line.time);
            text.push(' ');
            if names {
                text.push_str(&line.name);
                text.push(' ');
            }
            text.push_str(&line.message);
            text.push('\n');
        }
        text
    }
    pub fn count(&self, level: Level) -> usize {
        self.lines.iter().filter(|l| l.level == level).count()
    }
    pub fn waiting(&self) -> usize {
        self.pending.len()
    }
    fn matches(&self, line: &LogEntry) -> bool {
        self.filter.is_none_or(|f| f == line.level)
            && (self.query.is_empty()
                || line.message.to_lowercase().contains(&self.query)
                || line.name.to_lowercase().contains(&self.query))
    }
    pub fn refilter(&mut self) {
        self.first = 0;
        self.head = 0;
        self.visible = self
            .lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| self.matches(l).then_some(i))
            .collect();
        self.list.reset(self.len());
        self.list.set_follow_mode(FollowMode::Tail);
    }
    fn append(&mut self, batch: impl IntoIterator<Item = LogEntry>) {
        for line in batch {
            self.push(line);
        }
    }
    fn push(&mut self, line: LogEntry) {
        if self.paused {
            if self.pending.len() == PAUSE_LIMIT {
                self.pending.pop_front();
            }
            self.pending.push_back(line);
            return;
        }
        if self.lines.len() == LIMIT {
            if self.lines[0].timestamp_ms > line.timestamp_ms {
                return;
            }
            self.lines.pop_front();
            if self.visible.get(self.head) == Some(&self.first) {
                self.head += 1;
                self.list.splice(0..1, 0);
                // Compact only after a full buffer of evictions, keeping append amortized O(1).
                if self.head == LIMIT {
                    self.visible.drain(..self.head);
                    self.head = 0;
                }
            }
            self.first += 1;
        }
        // Several containers interleave, so a line can be a little late. Place it
        // from the end: sorting and filtering the whole buffer again costs far more.
        let late = |l: &&LogEntry| l.timestamp_ms > line.timestamp_ms;
        let at = self.lines.len() - self.lines.iter().rev().take_while(late).count();
        let index = self.first + at;
        let shown = self.visible[self.head..].partition_point(|&i| i < index) + self.head;
        for i in &mut self.visible[shown..] {
            *i += 1;
        }
        if self.matches(&line) {
            self.visible.insert(shown, index);
            let row = shown - self.head;
            self.list.splice(row..row, 1);
        }
        self.lines.insert(at, line);
    }
    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        if !self.paused {
            let pending = std::mem::take(&mut self.pending);
            self.append(pending);
            self.list.set_follow_mode(FollowMode::Tail);
        }
    }
    fn remove(&mut self, id: &str) {
        self.lines.retain(|line| line.id.as_ref() != id);
        self.pending.retain(|line| line.id.as_ref() != id);
        self.refilter();
    }
    pub fn clear(&mut self) {
        self.lines.clear();
        self.pending.clear();
        self.visible.clear();
        self.head = 0;
        self.first = 0;
        self.list.reset(0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingAction {
    Starting,
    Stopping,
    Restarting,
    Removing,
}

impl From<GroupAction> for PendingAction {
    fn from(action: GroupAction) -> Self {
        match action {
            GroupAction::Start => Self::Starting,
            GroupAction::Stop => Self::Stopping,
            GroupAction::Restart => Self::Restarting,
        }
    }
}

fn retain_dialog(dialog: &mut Option<Dialog>, items: &[Container]) {
    if let Some(Dialog::Delete(id)) = dialog
        && !items.iter().any(|c| c.id == *id && !c.running)
    {
        *dialog = None;
    }
}

/// Whether a failed action still left the container short of what was asked.
fn still_failed(action: PendingAction, item: &Container) -> bool {
    match action {
        PendingAction::Starting => !item.running,
        PendingAction::Stopping => item.running,
        PendingAction::Restarting | PendingAction::Removing => true,
    }
}

fn targets<'a>(
    items: impl IntoIterator<Item = &'a Container>,
    action: GroupAction,
    pending: &HashMap<String, PendingAction>,
) -> Vec<String> {
    items
        .into_iter()
        .filter(|c| action.targets(c) && !pending.contains_key(&c.id))
        .map(|c| c.id.clone())
        .collect()
}

pub enum UpdateState {
    /// Berth has not looked for updates since it started.
    Idle,
    UpToDate,
    Checking,
    Minor(update::Release),
    Downloading,
    Ready(update::Download),
    Confirm(Option<update::Download>),
    Installing,
    Message(String),
}

/// What Berth knows about the versions of Docker.
pub enum DockerState {
    /// Berth has not looked at them since it started.
    Idle,
    /// Berth looks at them as soon as the engine is on.
    Due,
    Checking,
    Tools(Vec<Tool>),
    Message(String),
}

impl DockerState {
    /// The parts of Docker that can be updated.
    pub fn outdated(&self) -> impl Iterator<Item = &Tool> {
        let tools = match self {
            Self::Tools(tools) => tools.as_slice(),
            _ => &[],
        };
        tools.iter().filter(|tool| tool.outdated())
    }

    pub fn is_outdated(&self) -> bool {
        self.outdated().next().is_some()
    }

    /// Whether updating Docker stops the containers.
    pub fn needs_restart(&self) -> bool {
        self.outdated().any(|tool| tool.engine)
    }
}

pub struct State {
    pub settings: update::Settings,
    pub updater: UpdateState,
    pub docker: DockerState,
    pub has_previous: bool,
    pub view: View,
    pub window_visible: bool,
    pub images: Vec<ImageRow>,
    pub volumes: Vec<VolumeRow>,
    /// Bytes that clearing the build cache would free.
    pub build_cache: u64,
    pub disk_indices: Vec<usize>,
    /// Bytes in use and bytes no container uses, unless the engine cannot tell.
    pub disk_usage: Option<(u64, u64)>,
    pub disk_job: Option<DiskJob>,
    pub transfer: Option<Moving>,
    pub cluster_job: Option<cluster::Job>,
    /// Whether there is a cluster, on or off. The engine only says so while it is on.
    pub has_cluster: bool,
    pub apps: Apps,
    /// The project and the containers to go back to after looking at the apps, which use the
    /// same logs.
    parked: (Option<String>, HashSet<String>),
    /// The image that just got to the cluster and needs a change in the user's manifest, until
    /// they close its notice.
    pub loaded: Option<String>,
    pub form: Option<Form>,
    /// The container to show as soon as it is in the list.
    opening: Option<String>,
    /// What the disk of Berth's engine takes, for Settings.
    pub disk_space: Option<DiskSpace>,
    measuring_disk: Option<Task<()>>,
    /// The Linux distributions that can use the engine, for Settings.
    pub distributions: Vec<String>,
    /// The ones that turned out not to be able to, and why.
    pub refused: HashMap<String, &'static str>,
    /// The one that Berth is changing, and whether it will use the engine.
    pub changing_linux: Option<(String, bool)>,
    pub notice: Option<(String, Instant)>,
    pub inspecting: Option<String>,
    pub inspection: Option<Inspection>,
    pub revealed: HashSet<usize>,
    /// Set once the user drags the divider. Until then it follows the window.
    pub list_width: Option<f32>,
    pub refreshing: Option<Instant>,
    pub engine_busy: bool,
    pub can_install: bool,
    pub can_refresh: bool,
    pub wsl_required: bool,
    pub install_progress: Option<&'static str>,
    pub distro: Option<String>,
    pub connection: Result<&'static str, &'static str>,
    pub containers: Vec<Container>,
    pub metrics: HashMap<String, Metrics>,
    pub collapsed: HashSet<String>,
    pub pending_actions: HashMap<String, PendingAction>,
    pub failures: HashMap<String, (PendingAction, String)>,
    pub dialog: Option<Dialog>,
    pub sbx: Sbx,
    /// The agents in `agents.txt`, or why they cannot be shown.
    pub own_agents: Result<Vec<OwnAgent>, String>,
    /// Nothing until Berth reads them for the first time.
    pub sandboxes: Option<Sandboxes>,
    pub sandbox_actions: HashMap<String, PendingAction>,
    pub stopping_sandboxes: bool,
    reading_sandboxes: bool,
    next_reading: Option<Task<()>>,
    /// Set while a whole project is selected, so containers added to it join in.
    pub project: Option<String>,
    /// Containers whose logs are open, with their color in the theme's series.
    pub selected: HashMap<String, usize>,
    pub details: bool,
    pub logs: Logs,
    pub log_input: Entity<InputState>,
    pub wrap_logs: bool,
    /// How many lines were just copied, and what forgets it.
    pub copied: Option<(usize, Task<()>)>,
    pub search: Entity<InputState>,
    pub query: String,
    pub error: Option<String>,
    pub focus: FocusHandle,
    pub dialog_focus: FocusHandle,
    pub commands: Sender<Command>,
}

impl State {
    pub fn new(
        commands: Sender<Command>,
        events: Receiver<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.observe_window_visibility(window, |this, visibility, _, cx| {
            this.window_visible = visibility.is_visible();
            this.update_stats_visibility();
            this.read_sandboxes(cx);
            this.read_apps(cx);
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.load_agents(cx);
                this.read_sandboxes(cx);
            }
        })
        .detach();
        focus.focus(window, cx);
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(strings::SEARCH_CONTAINERS));
        cx.subscribe(&search, |this, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = input.read(cx).value().trim().to_lowercase();
                this.filter_disk();
                cx.notify();
            }
        })
        .detach();
        let log_input = cx.new(|cx| InputState::new(window, cx).placeholder(strings::FILTER_LOGS));
        cx.subscribe(&log_input, |this, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.logs.query = input.read(cx).value().trim().to_lowercase();
                this.logs.refilter();
                cx.notify();
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update(cx, |state, cx| {
                        let mut redraw = state.apply(event, cx);
                        // Coalesce bursts so a busy stream cannot starve input and paint.
                        for _ in 0..15 {
                            let Ok(next) = events.try_recv() else { break };
                            redraw |= state.apply(next, cx);
                        }
                        if redraw {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                if !events.is_empty() {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(8))
                        .await;
                }
            }
        })
        .detach();
        let settings = update::Settings::load();
        theme::apply(settings.light, cx);
        let mut state = Self {
            settings,
            updater: UpdateState::Idle,
            docker: DockerState::Idle,
            has_previous: update::has_previous(),
            view: View::default(),
            window_visible: window.is_visible(),
            images: Vec::new(),
            volumes: Vec::new(),
            build_cache: 0,
            disk_indices: Vec::new(),
            disk_usage: None,
            disk_job: None,
            transfer: None,
            form: None,
            opening: None,
            disk_space: None,
            measuring_disk: None,
            distributions: Vec::new(),
            refused: HashMap::new(),
            changing_linux: None,
            cluster_job: None,
            has_cluster: false,
            apps: Apps::default(),
            parked: Default::default(),
            loaded: None,
            notice: None,
            inspecting: None,
            inspection: None,
            revealed: HashSet::new(),
            list_width: None,
            refreshing: None,
            engine_busy: false,
            can_install: false,
            can_refresh: false,
            wsl_required: false,
            install_progress: None,
            distro: None,
            commands,
            search,
            focus,
            dialog_focus: cx.focus_handle(),
            connection: Err(strings::CONNECTING),
            containers: Vec::new(),
            metrics: HashMap::new(),
            collapsed: HashSet::new(),
            pending_actions: HashMap::new(),
            failures: HashMap::new(),
            dialog: None,
            sbx: Sbx::default(),
            own_agents: Ok(Vec::new()),
            sandboxes: None,
            sandbox_actions: HashMap::new(),
            stopping_sandboxes: false,
            reading_sandboxes: false,
            next_reading: None,
            project: None,
            selected: HashMap::new(),
            details: false,
            logs: Logs::default(),
            log_input,
            wrap_logs: false,
            copied: None,
            query: String::new(),
            error: None,
        };
        if state.settings.due(timestamp::now().as_secs()) {
            state.check_updates(cx);
        }
        state
    }

    pub fn toggle_updates(&mut self, cx: &mut Context<Self>) {
        self.settings.auto_update = !self.settings.auto_update;
        if let Err(error) = self.settings.save() {
            self.settings.auto_update = !self.settings.auto_update;
            self.error = Some(error.to_string());
        }
        cx.notify();
    }

    pub fn set_light(&mut self, light: bool, cx: &mut Context<Self>) {
        self.settings.light = light;
        self.save_settings();
        theme::apply(light, cx);
        cx.notify();
    }

    /// Nothing to do with updates is under way or waits for an answer.
    pub fn can_check_updates(&self) -> bool {
        matches!(
            self.updater,
            UpdateState::Idle | UpdateState::UpToDate | UpdateState::Message(_)
        )
    }

    pub fn check_updates(&mut self, cx: &mut Context<Self>) {
        if !self.can_check_updates() {
            return;
        }
        self.settings.last_check = timestamp::now().as_secs();
        self.save_settings();
        self.updater = UpdateState::Checking;
        let task = cx.background_executor().spawn(async { update::check() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Some(release)) if release.confirm_minor => {
                        this.updater = UpdateState::Minor(release);
                    }
                    Ok(Some(release)) => this.download_update(release, cx),
                    Ok(None) => this.updater = UpdateState::UpToDate,
                    Err(error) => this.updater = UpdateState::Message(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        if !matches!(self.docker, DockerState::Checking) {
            self.docker = DockerState::Due;
            self.check_docker(cx);
        }
        cx.notify();
    }

    /// Looks for new versions of Docker if it is time to and the engine is on.
    fn check_docker(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.docker, DockerState::Due)
            || !self.own_engine()
            || self.connection.is_err()
        {
            return;
        }
        self.docker = DockerState::Checking;
        let task = cx
            .background_executor()
            .spawn(async { linux::wait(bridge::docker_tools()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.docker = match result {
                    Ok(tools) => DockerState::Tools(tools),
                    Err(error) => DockerState::Message(error.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn update_docker(&mut self, cx: &mut Context<Self>) {
        let command = Command::UpdateDocker {
            engine: self.docker.needs_restart(),
            cli: self.docker.outdated().any(|tool| !tool.engine),
        };
        // Whatever happens, the versions on screen are the ones that Berth finds afterwards.
        self.docker = DockerState::Due;
        self.run_engine(command, cx);
    }

    fn download_update(&mut self, release: update::Release, cx: &mut Context<Self>) {
        self.updater = UpdateState::Downloading;
        let task = cx
            .background_executor()
            .spawn(async move { update::download(&release) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.updater = match result {
                    Ok(file) => UpdateState::Ready(file),
                    Err(error) => UpdateState::Message(error.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub fn confirm_update(&mut self, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.updater, UpdateState::Idle) {
            UpdateState::Minor(release) => self.download_update(release, cx),
            UpdateState::Ready(file) => self.updater = UpdateState::Confirm(Some(file)),
            UpdateState::Confirm(file) => {
                self.updater = UpdateState::Installing;
                let task = cx
                    .background_executor()
                    .spawn(async move { update::install(file) });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| match result {
                        Ok(()) => cx.quit(),
                        Err(error) => {
                            this.updater = UpdateState::Message(error.to_string());
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            other => self.updater = other,
        }
        cx.notify();
    }

    pub fn install_engine(&mut self, cx: &mut Context<Self>) {
        if self.can_install
            && !self.engine_busy
            && self.commands.try_send(Command::InstallEngine).is_ok()
        {
            self.engine_busy = true;
            self.error = None;
            cx.notify();
        }
    }

    pub fn open_folder(&mut self, cx: &mut Context<Self>) {
        self.launch(|| explore(bridge::home()?), strings::open_folder_error, cx);
    }

    pub fn set_engine_power(&mut self, start: bool, cx: &mut Context<Self>) {
        if start == self.connection.is_ok() {
            return;
        }
        let command = if start {
            Command::StartEngine
        } else {
            Command::StopEngine
        };
        self.run_engine(command, cx);
    }

    fn run_engine(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.engine_busy || self.distro.is_none() || self.is_occupied() {
            return;
        }
        if self.commands.try_send(command).is_ok() {
            self.engine_busy = true;
            self.error = None;
            cx.notify();
        }
    }

    // Live logs can redraw the sidebar many times per second. Only rebuild
    // disk indexes on a new snapshot, a tab change or a search edit.
    fn filter_disk(&mut self) {
        self.disk_indices.clear();
        let query = self.query.as_str();
        let usage = |rows: Vec<(Option<u64>, bool)>| {
            rows.into_iter()
                .try_fold((0, 0), |(used, free), (size, in_use)| {
                    let size = size?;
                    Some(if in_use {
                        (used + size, free)
                    } else {
                        (used, free + size)
                    })
                })
        };
        self.disk_usage = match self.view {
            View::Containers | View::Kubernetes | View::Sandboxes | View::Settings => None,
            View::Images => {
                for (i, image) in self.images.iter().enumerate() {
                    if query.is_empty()
                        || image.short_id().contains(query)
                        || image.id.starts_with(query)
                        || image
                            .tags
                            .iter()
                            .any(|tag| tag.to_lowercase().contains(query))
                    {
                        self.disk_indices.push(i);
                    }
                }
                usage(
                    self.images
                        .iter()
                        .map(|i| (Some(i.size), i.in_use))
                        .collect(),
                )
            }
            View::Volumes => {
                for (i, volume) in self.volumes.iter().enumerate() {
                    if query.is_empty() || volume.name.to_lowercase().contains(query) {
                        self.disk_indices.push(i);
                    }
                }
                usage(self.volumes.iter().map(|v| (v.size, v.in_use)).collect())
            }
        };
    }

    fn update_stats_visibility(&self) {
        if self.connection.is_ok() {
            let _ = self.commands.try_send(Command::StatsVisible(
                self.window_visible && self.view == View::Containers,
            ));
        }
    }

    pub fn switch_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        if self.view == view {
            return;
        }
        self.swap_logs(view, cx);
        self.view = view;
        self.update_stats_visibility();
        self.query.clear();
        self.filter_disk();
        self.dialog = None;
        self.form = None;
        self.refreshing = None;
        let hint = match view {
            View::Images => strings::SEARCH_IMAGES,
            View::Volumes => strings::SEARCH_VOLUMES,
            View::Containers | View::Kubernetes | View::Sandboxes | View::Settings => {
                strings::SEARCH_CONTAINERS
            }
        };
        self.search.update(cx, |input, cx| {
            input.set_placeholder(hint, window, cx);
            input.set_value("", window, cx);
        });
        if view.is_disk() {
            self.refresh(cx);
        }
        self.load_agents(cx);
        if view == View::Sandboxes && !matches!(self.sbx, Sbx::Ready(_)) {
            self.find_sandboxes(cx);
        }
        self.read_sandboxes(cx);
        self.follow_app();
        self.read_apps(cx);
        self.measure_disk(cx);
        self.refused.clear();
        self.list_distributions(cx);
        cx.notify();
    }

    /// Containers and apps take turns with the logs.
    fn swap_logs(&mut self, view: View, cx: &mut Context<Self>) {
        if view == View::Kubernetes {
            let ids = self.selected.keys().cloned().collect();
            self.parked = (self.project.take(), ids);
            self.show_logs(HashSet::new());
        } else if self.view == View::Kubernetes {
            self.show_logs(HashSet::new());
            self.view = view;
            match std::mem::take(&mut self.parked) {
                (Some(project), _) => self.select_project(&project, cx),
                (None, ids) => self.show_logs(ids),
            }
        }
        self.sync_inspection();
    }

    pub fn own_engine(&self) -> bool {
        self.distro
            .as_ref()
            .is_some_and(|distro| distro.eq_ignore_ascii_case(ENGINE))
    }

    /// Whether the engine has work that turning it off would cut.
    pub fn is_occupied(&self) -> bool {
        self.transfer.is_some() || self.cluster_job.is_some()
    }

    /// The container of the cluster, which only Berth's engine has.
    pub fn cluster(&self) -> Option<&Container> {
        self.containers
            .iter()
            .find(|c| c.name == cluster::NAME && self.own_engine())
    }

    pub fn is_cluster_ready(&self) -> bool {
        self.cluster_job.is_none() && self.cluster().is_some_and(|c| c.running)
    }

    pub fn toggle_cluster(&mut self, cx: &mut Context<Self>) {
        let running = self.cluster().filter(|c| c.running);
        if let Some(id) = running.map(|c| c.id.clone()) {
            self.run_one(&id, PendingAction::Stopping, cx);
        } else if self.is_cluster_current() {
            self.run_cluster(cluster::Job::Start, cx);
        } else {
            self.ask(Dialog::StartCluster, cx);
        }
    }

    /// Whether the cluster has the version of this Berth, so there is nothing to download.
    pub fn is_cluster_current(&self) -> bool {
        self.cluster().is_some_and(|c| c.image == K3S_IMAGE)
    }

    fn run_cluster(&mut self, job: cluster::Job, cx: &mut Context<Self>) {
        if self.engine_busy || self.is_occupied() || self.connection.is_err() {
            return;
        }
        self.error = None;
        if self.commands.try_send(Command::Cluster(job)).is_ok() {
            self.cluster_job = Some(job);
        } else {
            self.error = Some(strings::ACTION_FAILED.into());
        }
        cx.notify();
    }

    /// Measures the disk of the engine while it is on screen.
    fn measure_disk(&mut self, cx: &mut Context<Self>) {
        if self.view != View::Settings || !self.own_engine() {
            return;
        }
        let on = self.connection.is_ok();
        let task = cx
            .background_executor()
            .spawn(async move { bridge::disk_space(on) });
        self.measuring_disk = Some(cx.spawn(async move |this, cx| {
            let space = task.await.ok();
            let _ = this.update(cx, |this, cx| {
                this.disk_space = space;
                cx.notify();
            });
        }));
    }

    fn list_distributions(&mut self, cx: &mut Context<Self>) {
        if self.view != View::Settings || !self.own_engine() {
            return;
        }
        let task = cx
            .background_executor()
            .spawn(async { linux::wait(linux::list()) });
        cx.spawn(async move |this, cx| {
            let Ok(names) = task.await else { return };
            let _ = this.update(cx, |this, cx| {
                // The user can delete a distribution at any time.
                if this.changing_linux.is_none()
                    && this
                        .settings
                        .linux
                        .take_if(|name| !names.contains(name))
                        .is_some()
                {
                    this.save_settings();
                }
                this.distributions = names;
                cx.notify();
            });
        })
        .detach();
    }

    /// Lets a Linux distribution use the engine, or stops it if it already does.
    pub fn toggle_linux(&mut self, name: String, cx: &mut Context<Self>) {
        if self.changing_linux.is_some() {
            return;
        }
        let old = self.settings.linux.clone();
        let new = (old.as_ref() != Some(&name)).then(|| name.clone());
        self.changing_linux = Some((name.clone(), new.is_some()));
        self.error = None;
        let on = self.connection.is_ok();
        let task = cx.background_executor().spawn({
            let new = new.clone();
            async move { linux::wait(linux::change(old.as_deref(), new.as_deref(), on)) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(None) => {
                        this.settings.linux = new;
                        this.save_settings();
                        this.share_linux(cx);
                    }
                    Ok(Some(reason)) => {
                        this.refused.insert(name, reason);
                        this.changing_linux = None;
                    }
                    Err(error) => {
                        this.error = Some(strings::linux_error(&name, error));
                        this.changing_linux = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Connects the distribution that uses the engine to it, which is needed after each start.
    fn share_linux(&mut self, cx: &mut Context<Self>) {
        self.changing_linux = None;
        let on = self.own_engine() && self.connection.is_ok();
        let Some(name) = self.settings.linux.clone().filter(|_| on) else {
            return;
        };
        self.changing_linux = Some((name.clone(), true));
        let task = cx.background_executor().spawn({
            let name = name.clone();
            async move { linux::wait(linux::share(&name)) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.changing_linux = None;
                if let Err(error) = result
                    && this.connection.is_ok()
                {
                    this.error = Some(strings::linux_error(&name, error));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_settings(&mut self) {
        if let Err(error) = self.settings.save() {
            self.error = Some(error.to_string());
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.can_refresh || self.engine_busy || !self.view.needs_engine() {
            return;
        }
        let disk = self.view.is_disk();
        if self.connection.is_err() {
            let _ = self.commands.try_send(Command::Refresh);
            return;
        }
        if self.refreshing.is_none()
            && !(disk && self.disk_job.is_some())
            && self
                .commands
                .try_send(if disk {
                    Command::LoadDisk
                } else {
                    Command::Refresh
                })
                .is_ok()
        {
            if disk {
                self.disk_job = Some(DiskJob::Load);
                self.error = None;
            }
            self.refreshing = Some(Instant::now());
            cx.notify();
        }
    }

    pub fn ask(&mut self, dialog: Dialog, cx: &mut Context<Self>) {
        self.dialog = Some(dialog);
        cx.notify();
    }

    pub fn is_asking(&self) -> bool {
        self.dialog.is_some()
            || self.form.is_some()
            || matches!(self.updater, UpdateState::Confirm(_))
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            if form.is_running() {
                return;
            }
            if form.is_pulling() {
                self.cancel_transfer(cx);
            }
            self.form = None;
        }
        self.dialog = None;
        self.updater = match std::mem::replace(&mut self.updater, UpdateState::Idle) {
            UpdateState::Confirm(Some(file)) => UpdateState::Ready(file),
            UpdateState::Confirm(None) => UpdateState::Idle,
            other => other,
        };
        cx.notify();
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        match self.dialog.take() {
            Some(Dialog::StopEngine) => self.set_engine_power(false, cx),
            Some(Dialog::ShrinkDisk) => self.run_engine(Command::ShrinkDisk, cx),
            Some(Dialog::UpdateDocker) => self.update_docker(cx),
            Some(Dialog::Delete(id)) if self.view == View::Containers => {
                self.run_one(&id, PendingAction::Removing, cx);
            }
            Some(Dialog::Delete(name)) if self.view == View::Sandboxes => {
                self.run_sandbox(name, PendingAction::Removing, cx);
            }
            Some(Dialog::Delete(name)) if self.view == View::Kubernetes => {
                self.delete_app(&name, cx);
            }
            Some(Dialog::Delete(id)) => self.clean_disk(Some(id), cx),
            Some(Dialog::Prune) => self.clean_disk(None, cx),
            Some(Dialog::ClearBuildCache) => {
                self.run_disk(Command::ClearBuildCache, DiskJob::ClearBuildCache, cx);
            }
            Some(Dialog::StopSandboxes) => self.stop_sandboxes(sandbox::stop_all, cx),
            Some(Dialog::Export(volume)) => self.choose_file(volume, true, cx),
            Some(Dialog::StartCluster) => self.run_cluster(cluster::Job::Start, cx),
            Some(Dialog::DeleteCluster) => self.run_cluster(cluster::Job::Delete, cx),
            None => self.confirm_update(cx),
        }
        cx.notify();
    }

    fn clean_disk(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let (command, job) = match (self.view, id) {
            (View::Images, None) => (Command::PruneImages, DiskJob::Prune(self.view)),
            (View::Volumes, None) => (Command::PruneVolumes, DiskJob::Prune(self.view)),
            (View::Images, Some(id)) if self.images.iter().any(|i| i.id == id && !i.in_use) => (
                Command::RemoveImage(id.clone()),
                DiskJob::Remove(self.view, id),
            ),
            (View::Volumes, Some(id)) if self.volumes.iter().any(|v| v.name == id && !v.in_use) => {
                (
                    Command::RemoveVolume(id.clone()),
                    DiskJob::Remove(self.view, id),
                )
            }
            _ => return,
        };
        self.run_disk(command, job, cx);
    }

    fn run_disk(&mut self, command: Command, job: DiskJob, cx: &mut Context<Self>) {
        if self.engine_busy || self.disk_job.is_some() {
            return;
        }
        self.notice = None;
        self.error = None;
        if self.commands.try_send(command).is_ok() {
            self.disk_job = Some(job);
        } else {
            self.error = Some(strings::ACTION_FAILED.into());
        }
        cx.notify();
    }

    pub fn start_transfer(&mut self, job: Transfer, cx: &mut Context<Self>) {
        if self.engine_busy || self.transfer.is_some() {
            return;
        }
        self.loaded = None;
        self.notice = None;
        self.error = None;
        if self
            .commands
            .try_send(Command::Transfer(job.clone()))
            .is_ok()
        {
            self.transfer = Some(Moving {
                job,
                progress: Progress::default(),
                cancelling: false,
            });
        } else {
            self.error = Some(strings::ACTION_FAILED.into());
        }
        cx.notify();
    }

    pub fn cancel_transfer(&mut self, cx: &mut Context<Self>) {
        if let Some(moving) = &mut self.transfer {
            moving.cancelling = true;
            let _ = self.commands.try_send(Command::CancelTransfer);
            cx.notify();
        }
    }

    /// The running containers that use a volume.
    pub fn volume_users(&self, volume: &str) -> Vec<&str> {
        let volume = self.volumes.iter().find(|v| v.name == volume);
        let names = volume.map_or("", |v| v.used_by.as_str());
        self.containers
            .iter()
            .filter(|c| c.running && names.split(", ").any(|name| name == c.name))
            .map(Container::label)
            .collect()
    }

    pub fn export(&mut self, volume: String, cx: &mut Context<Self>) {
        if self.volume_users(&volume).is_empty() {
            self.choose_file(volume, false, cx);
        } else {
            self.ask(Dialog::Export(volume), cx);
        }
    }

    /// Asks where to save a volume and exports it there.
    fn choose_file(&mut self, volume: String, stop: bool, cx: &mut Context<Self>) {
        let size = self
            .volumes
            .iter()
            .find(|v| v.name == volume)
            .and_then(|v| v.size);
        let name = format!("{volume}.tar.gz");
        let picked = cx.prompt_for_new_path(&downloads(), Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(picked) = picked.await else { return };
            let _ = this.update(cx, |this, cx| match picked {
                Ok(Some(path)) => {
                    let job = Transfer::Export {
                        volume,
                        size,
                        path,
                        stop,
                    };
                    this.start_transfer(job, cx);
                }
                Ok(None) => {}
                Err(error) => {
                    this.error = Some(error.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn finish_transfer(&mut self, result: Result<bool, String>, cx: &mut Context<Self>) {
        let Some(moving) = self.transfer.take() else {
            return;
        };
        let form = self.form.take_if(|form| form.is_pulling());
        match (result, form) {
            (Err(message), Some(form)) => self.form = Some(form.missing(message)),
            (Err(message), None) => self.error = Some(message),
            (Ok(true), _) => match moving.job {
                Transfer::Load(image) if image.ends_with(":latest") => self.loaded = Some(image),
                job => self.show_notice(strings::moved(&job), cx),
            },
            (Ok(false), _) => {}
        }
        if self.view.is_disk() && matches!(self.disk_job, None | Some(DiskJob::Load)) {
            self.disk_job = Some(DiskJob::Load);
            let _ = self.commands.try_send(Command::LoadDisk);
        }
    }

    /// Shows the logs of a container that was just created.
    pub fn open_container(&mut self, id: String, cx: &mut Context<Self>) {
        self.details = false;
        if self.containers.iter().any(|c| c.id == id) {
            self.select(&id, false, cx);
        } else {
            self.opening = Some(id);
        }
    }

    pub fn copy_logs(&mut self, cx: &mut Context<Self>) {
        let text = self.logs.text(!self.is_one_source());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let forget = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        });
        self.copied = Some((self.logs.len(), forget));
        cx.notify();
    }

    fn close_inspection(&mut self) {
        self.inspecting = None;
        self.inspection = None;
        self.revealed.clear();
    }

    pub fn show_details(&mut self, details: bool, cx: &mut Context<Self>) {
        self.details = details;
        self.sync_inspection();
        cx.notify();
    }

    /// Inspects the container on screen, and only while its details are open.
    fn sync_inspection(&mut self) {
        let target = self.single().filter(|_| self.details).map(|c| c.id.clone());
        if target == self.inspecting {
            return;
        }
        self.close_inspection();
        if let Some(id) = target {
            if self.commands.try_send(Command::Inspect(id.clone())).is_ok() {
                self.inspecting = Some(id);
            } else {
                self.error = Some(strings::INSPECT_FAILED.into());
            }
        }
    }

    fn show_freed(&mut self, bytes: Option<u64>, cx: &mut Context<Self>) {
        let message = match bytes {
            Some(bytes) => strings::freed(strings::size_text(bytes)),
            None => strings::SPACE_UNKNOWN.into(),
        };
        self.show_notice(message, cx);
    }

    pub fn show_notice(&mut self, message: String, cx: &mut Context<Self>) {
        let start = Instant::now();
        self.notice = Some((message, start));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |state, cx| {
                if state.notice.as_ref().is_some_and(|(_, t)| *t == start) {
                    state.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn finish_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(start) = self.refreshing else { return };
        let remaining = REFRESH_PERIOD.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            self.refreshing = None;
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(remaining).await;
            let _ = this.update(cx, |state, cx| {
                if state.refreshing == Some(start) {
                    state.refreshing = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn run_project(&mut self, project: &str, action: GroupAction, cx: &mut Context<Self>) {
        // Search only changes the rows shown, never the scope of a project action.
        let items = self.containers.iter().filter(|c| c.project == project);
        self.run_all(targets(items, action, &self.pending_actions), action, cx);
    }

    pub fn run_chosen(&mut self, action: GroupAction, cx: &mut Context<Self>) {
        let ids = targets(self.chosen(), action, &self.pending_actions);
        self.run_all(ids, action, cx);
    }

    fn run_all(&mut self, ids: Vec<String>, action: GroupAction, cx: &mut Context<Self>) {
        if self.engine_busy || ids.is_empty() {
            return;
        }
        let command = Command::Group {
            ids: ids.clone(),
            action,
        };
        self.dispatch(command, ids, action.into(), cx);
    }

    pub fn run_one(&mut self, id: &str, pending: PendingAction, cx: &mut Context<Self>) {
        if self.engine_busy || self.pending_actions.contains_key(id) {
            return;
        }
        let Some(item) = self.containers.iter().find(|c| c.id == id) else {
            return;
        };
        let command = match pending {
            PendingAction::Starting if !item.running => Command::Start(id.into()),
            PendingAction::Stopping if item.running => Command::Stop(id.into()),
            PendingAction::Restarting if item.running => Command::Restart(id.into()),
            PendingAction::Removing if !item.running => Command::Remove(id.into()),
            _ => return,
        };
        self.dispatch(command, [id.into()], pending, cx);
    }

    fn dispatch(
        &mut self,
        command: Command,
        ids: impl IntoIterator<Item = String>,
        pending: PendingAction,
        cx: &mut Context<Self>,
    ) {
        if self.commands.try_send(command).is_ok() {
            for id in ids {
                self.failures.remove(&id);
                self.pending_actions.insert(id, pending);
            }
            self.error = None;
        } else {
            self.error = Some(strings::ACTION_FAILED.into());
        }
        cx.notify();
    }

    pub fn open_shell(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.engine_busy || self.pending_actions.contains_key(id) {
            return;
        }
        let Some(item) = self.containers.iter().find(|c| c.id == id && c.running) else {
            return;
        };
        let (id, name, distro) = (item.id.clone(), item.name.clone(), self.distro.clone());
        self.launch(
            move || launch_shell(&id, &name, distro.as_deref()),
            strings::terminal_error,
            cx,
        );
    }

    fn launch(
        &mut self,
        program: impl FnOnce() -> io::Result<()> + Send + 'static,
        failed: fn(io::Error) -> String,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        cx.notify();
        let launch = cx.background_executor().spawn(async move { program() });
        cx.spawn(async move |this, cx| {
            if let Err(error) = launch.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(failed(error));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn find_sandboxes(&mut self, cx: &mut Context<Self>) {
        self.sbx = Sbx::Checking;
        cx.notify();
        let task = cx.background_executor().spawn(async { sandbox::find() });
        cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |this, cx| {
                this.sbx = found.map_or(Sbx::Missing, Sbx::Ready);
                this.read_sandboxes(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads `agents.txt` again, which the user edits in another window.
    fn load_agents(&mut self, cx: &mut Context<Self>) {
        if self.view != View::Sandboxes {
            return;
        }
        let agents = sandbox::own_agents();
        if agents != self.own_agents {
            self.own_agents = agents;
            cx.notify();
        }
    }

    pub fn edit_agents(&mut self, cx: &mut Context<Self>) {
        self.launch(
            || explore(sandbox::agents_file()?),
            strings::agents_error,
            cx,
        );
    }

    /// Asks for a folder and opens an agent in the sandbox it has there, or in a new one.
    /// `args` gives what `sbx` needs to open it on that folder.
    pub fn open_agent(
        &mut self,
        name: SharedString,
        args: impl FnOnce(PathBuf) -> Vec<OsString> + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.stopping_sandboxes {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(strings::open_here(&name).into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(picked) = picked.await else { return };
            let _ = this.update(cx, |this, cx| match picked {
                Ok(folders) => {
                    if let Some(folder) = folders.and_then(|mut folders| folders.pop()) {
                        let own = this.own_agents.as_deref().unwrap_or_default();
                        let sandboxes = this.sandboxes.as_ref();
                        let args = match sandboxes.and_then(|all| all.of(&name, &folder, own)) {
                            Some(sandbox) => sandbox.open(own),
                            None => args(folder),
                        };
                        this.open_sbx(&name, args, cx);
                    }
                }
                Err(error) => {
                    this.error = Some(error.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Opens `sbx` in a terminal.
    pub fn open_sbx(&mut self, name: &str, args: Vec<OsString>, cx: &mut Context<Self>) {
        let Some(sbx) = self.sbx.path() else { return };
        let mut command = vec![sbx.into_os_string()];
        command.extend(args);
        let title = strings::terminal_title(name);
        self.launch(
            move || open_terminal(&title, &command),
            strings::terminal_error,
            cx,
        );
    }

    pub fn open_sandbox(&mut self, name: &str, cx: &mut Context<Self>) {
        let list = self.sandboxes.as_ref().map(|sandboxes| &sandboxes.list);
        let Some(sandbox) = list.and_then(|list| list.iter().find(|item| item.name == name)) else {
            return;
        };
        let args = sandbox.open(self.own_agents.as_deref().unwrap_or_default());
        let label = sandbox.label().to_owned();
        self.open_sbx(&label, args, cx);
    }

    /// Reads the sandboxes now, and again every few seconds while they are on screen.
    fn read_sandboxes(&mut self, cx: &mut Context<Self>) {
        self.next_reading = None;
        let Some(sbx) = self.sbx.path() else { return };
        if self.view != View::Sandboxes
            || !self.window_visible
            || self.reading_sandboxes
            || self.stopping_sandboxes
        {
            return;
        }
        self.reading_sandboxes = true;
        self.run_sbx(
            sbx,
            |_| Ok(()),
            |this, _| this.reading_sandboxes = false,
            cx,
        );
    }

    /// Stops or deletes a sandbox.
    pub fn run_sandbox(&mut self, name: String, action: PendingAction, cx: &mut Context<Self>) {
        let Some(sbx) = self.sbx.path() else { return };
        if self.stopping_sandboxes || self.sandbox_actions.contains_key(&name) {
            return;
        }
        self.sandbox_actions.insert(name.clone(), action);
        self.error = None;
        cx.notify();
        let target = name.clone();
        self.run_sbx(
            sbx,
            move |sbx| {
                if action == PendingAction::Removing {
                    sandbox::delete(sbx, &target)
                } else {
                    sandbox::stop(sbx, &target)
                }
            },
            move |this, result| {
                this.sandbox_actions.remove(&name);
                if let Err(error) = result {
                    this.error = Some(strings::detail(&name, error));
                }
            },
            cx,
        );
    }

    /// Stops the service that is still in memory after the last sandbox.
    pub fn free_memory(&mut self, cx: &mut Context<Self>) {
        self.stop_sandboxes(sandbox::free_memory, cx);
    }

    fn stop_sandboxes(&mut self, stop: fn(&Path) -> io::Result<()>, cx: &mut Context<Self>) {
        let Some(sbx) = self.sbx.path() else { return };
        if self.stopping_sandboxes {
            return;
        }
        self.stopping_sandboxes = true;
        self.error = None;
        cx.notify();
        self.run_sbx(
            sbx,
            stop,
            |this, result| {
                this.stopping_sandboxes = false;
                if let Err(error) = result {
                    this.error = Some(strings::stop_sandboxes_error(error));
                }
            },
            cx,
        );
    }

    /// Does `work` with `sbx` in the background and shows how it left the sandboxes.
    fn run_sbx(
        &mut self,
        sbx: PathBuf,
        work: impl FnOnce(&Path) -> io::Result<()> + Send + 'static,
        done: impl FnOnce(&mut Self, io::Result<()>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let task = cx
            .background_executor()
            .spawn(async move { (work(&sbx), sandbox::read(&sbx)) });
        cx.spawn(async move |this, cx| {
            let (result, sandboxes) = task.await;
            let _ = this.update(cx, |this, cx| {
                done(this, result);
                this.sandboxes = Some(sandboxes);
                this.next_reading = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SANDBOXES_PERIOD).await;
                    let _ = this.update(cx, |this, cx| this.read_sandboxes(cx));
                }));
                cx.notify();
            });
        })
        .detach();
    }

    /// The only container selected, if it was not picked as part of a project.
    pub fn single(&self) -> Option<&Container> {
        let id = self.selected.keys().next()?;
        self.is_one_source()
            .then(|| self.containers.iter().find(|c| c.id == *id))?
    }

    /// Whether all the logs are of the same container or copy, so its name is not needed.
    pub fn is_one_source(&self) -> bool {
        self.project.is_none() && self.selected.len() == 1
    }

    /// What the detail pane is about: a whole project, or the picked containers.
    pub fn chosen(&self) -> impl Iterator<Item = &Container> {
        self.containers.iter().filter(|c| match &self.project {
            Some(project) => c.project == *project,
            None => self.selected.contains_key(&c.id),
        })
    }

    pub fn select(&mut self, id: &str, add: bool, cx: &mut Context<Self>) {
        self.project = None;
        if add {
            self.toggle_logs(id);
        } else {
            self.show_logs(HashSet::from([id.into()]));
        }
        self.sync_inspection();
        cx.notify();
    }

    pub fn select_project(&mut self, project: &str, cx: &mut Context<Self>) {
        self.project = Some(project.into());
        self.show_logs(self.chosen().map(|c| c.id.clone()).collect());
        self.sync_inspection();
        cx.notify();
    }

    pub fn show_logs(&mut self, ids: HashSet<String>) {
        let current: HashSet<String> = self.selected.keys().cloned().collect();
        for id in current.symmetric_difference(&ids) {
            self.toggle_logs(id);
        }
    }

    pub fn toggle_logs(&mut self, id: &str) {
        if self.selected.remove(id).is_some() {
            let _ = self.commands.try_send(Command::UnsubscribeLogs(id.into()));
            self.logs.remove(id);
            if self.selected.is_empty() {
                self.logs.paused = false;
            }
        } else if let Some(name) = self.source_name(id) {
            self.selected
                .insert(id.into(), color_for(id, &self.selected));
            let _ = self.commands.try_send(Command::SubscribeLogs {
                id: id.into(),
                name,
                pod: self.view == View::Kubernetes,
            });
        }
    }

    /// What to call a container or a copy of an app next to its logs, if it is still there.
    fn source_name(&self, id: &str) -> Option<String> {
        if self.view == View::Kubernetes {
            let mut pods = self.app()?.pods.iter();
            return pods
                .find(|pod| pod.name == id)
                .map(|pod| pod.suffix().into());
        }
        let mut containers = self.containers.iter();
        containers.find(|c| c.id == id).map(|c| c.label().into())
    }

    fn accept_logs(&mut self, batch: Vec<LogEntry>) {
        self.logs.append(
            batch
                .into_iter()
                .filter(|line| self.selected.contains_key(line.id.as_ref())),
        );
    }
    fn apply(&mut self, event: Event, cx: &mut Context<Self>) -> bool {
        match event {
            Event::LogsBatch(batch) => {
                self.accept_logs(batch);
            }
            Event::InstallProgress(step) => self.install_progress = Some(step),
            Event::EngineFinished(error) => {
                self.install_progress = None;
                self.engine_busy = false;
                if self.view.is_disk() && self.connection.is_ok() {
                    self.refresh(cx);
                }
                self.error = error;
            }
            Event::ConnectionChanged {
                status,
                distro,
                can_install,
                can_refresh,
                wsl_required,
            } => {
                self.can_install = can_install;
                self.can_refresh = can_refresh;
                self.wsl_required = wsl_required;
                self.distro = distro;
                if self.connection.is_ok() && status.is_err() {
                    self.error = None;
                }
                let started = self.connection.is_err() && status.is_ok();
                self.connection = status;
                if started && self.changing_linux.is_none() {
                    self.share_linux(cx);
                }
                self.update_stats_visibility();
                if status.is_err() {
                    self.close_inspection();
                    self.images.clear();
                    self.volumes.clear();
                    self.build_cache = 0;
                    self.filter_disk();
                    self.disk_job = None;
                    self.notice = None;
                    self.refreshing = None;
                    self.containers.clear();
                    self.metrics.clear();
                    self.pending_actions.clear();
                    self.failures.clear();
                    self.dialog = None;
                    self.form = None;
                    self.transfer = None;
                    self.cluster_job = None;
                    self.loaded = None;
                    self.opening = None;
                    self.sync_cluster(cx);
                } else if self.view.is_disk() {
                    self.refresh(cx);
                }
                self.measure_disk(cx);
                self.check_docker(cx);
                if self.distributions.is_empty() {
                    self.list_distributions(cx);
                }
            }
            Event::ContainersUpdated {
                mut items,
                finished,
                manual,
            } => {
                let mut redraw = manual && self.view == View::Containers;
                if redraw {
                    self.finish_refresh(cx);
                }
                for id in finished {
                    redraw |= self.pending_actions.remove(&id).is_some();
                }
                sort(&mut items);
                // After reconnect an empty snapshot can still clear old log selections.
                if items == self.containers && (!items.is_empty() || self.selected.is_empty()) {
                    return redraw;
                }
                if self.view == View::Containers {
                    retain_dialog(&mut self.dialog, &items);
                }
                let ids: HashSet<_> = items.iter().map(|c| &c.id).collect();
                let has_logs = self.view != View::Kubernetes;
                let removed: Vec<_> = self
                    .selected
                    .keys()
                    .filter(|id| has_logs && !ids.contains(id))
                    .cloned()
                    .collect();
                for id in removed {
                    self.toggle_logs(&id);
                }
                if has_logs && self.containers.is_empty() && !self.selected.is_empty() {
                    self.logs.clear();
                    for c in &items {
                        if self.selected.contains_key(&c.id) {
                            let _ = self.commands.try_send(Command::SubscribeLogs {
                                id: c.id.clone(),
                                name: c.label().into(),
                                pod: false,
                            });
                        }
                    }
                }
                self.metrics.retain(|id, _| ids.contains(id));
                self.failures.retain(|id, (action, _)| {
                    items
                        .iter()
                        .any(|c| c.id == *id && still_failed(*action, c))
                });
                // `docker compose up` replaces containers. Follow the new ones too.
                let joined: Vec<_> = items
                    .iter()
                    .filter(|c| self.project.as_ref() == Some(&c.project))
                    .filter(|c| !self.containers.iter().any(|old| old.id == c.id))
                    .filter(|c| !self.selected.contains_key(&c.id))
                    .map(|c| c.id.clone())
                    .collect();
                self.containers = items;
                self.has_cluster = self.cluster().is_some();
                self.sync_cluster(cx);
                for id in joined {
                    self.toggle_logs(&id);
                }
                let listed = |id: &mut String| self.containers.iter().any(|c| c.id == *id);
                if let Some(id) = self.opening.take_if(listed) {
                    self.select(&id, false, cx);
                }
                self.sync_inspection();
                // Ports exist only while the container runs.
                if let Some(id) = &self.inspecting {
                    let _ = self.commands.try_send(Command::Inspect(id.clone()));
                }
            }
            Event::DiskUpdated {
                images,
                volumes,
                build_cache,
            } => {
                if let Some(DiskJob::Remove(View::Volumes, name)) = &self.disk_job
                    && self
                        .volumes
                        .iter()
                        .chain(&volumes)
                        .any(|v| v.size.is_none())
                {
                    // A daemon without detailed df data cannot quantify a DELETE.
                    let size = self
                        .volumes
                        .iter()
                        .find(|v| v.name == *name)
                        .and_then(|v| v.size);
                    self.show_freed(size, cx);
                }
                self.disk_job = None;
                self.images = images;
                self.volumes = volumes;
                self.build_cache = build_cache;
                self.filter_disk();
                if self.view.is_disk() {
                    self.dialog.take_if(|d| *d != Dialog::StopEngine);
                    self.finish_refresh(cx);
                }
            }
            Event::DiskFreed { reclaimed } if self.connection.is_err() => {
                let size = strings::size_text(reclaimed);
                self.show_notice(strings::given_back(size), cx);
            }
            Event::DiskFreed { reclaimed } => self.show_freed(Some(reclaimed), cx),
            Event::DiskError(message) => {
                self.error = Some(match self.disk_job.take() {
                    Some(DiskJob::Remove(view, id)) => {
                        let name = if view == View::Images {
                            self.images
                                .iter()
                                .find(|i| i.id == id)
                                .map(|i| i.tags.first().map_or(i.short_id(), String::as_str))
                                .unwrap_or(&id)
                        } else {
                            &id
                        };
                        strings::disk_error(name, message)
                    }
                    _ => message,
                });
                if self.view.is_disk() {
                    self.finish_refresh(cx);
                }
            }
            Event::Inspected(data) => {
                if self.inspecting.as_ref() == Some(&data.id) {
                    self.inspection = Some(data);
                }
            }
            Event::InspectError(id, message) => {
                if self.inspecting.as_ref() == Some(&id) {
                    self.close_inspection();
                    self.error = Some(message);
                }
            }
            Event::StatsUpdated(metrics) => {
                if self.metrics == metrics {
                    return false;
                }
                self.metrics = metrics;
                return self.window_visible && self.view == View::Containers;
            }
            Event::TransferProgress(progress) => {
                let Some(moving) = &mut self.transfer else {
                    return false;
                };
                moving.progress = progress;
                // Docker found the image, so there is nothing left to correct.
                self.form.take_if(|form| form.is_pulling());
                return self.window_visible && self.view.is_disk();
            }
            Event::TransferEnded(result) => self.finish_transfer(result, cx),
            Event::ClusterEnded(result) => {
                // The engine may have stopped in the meantime.
                if self.cluster_job.take().is_some()
                    && let Err(message) = result
                {
                    self.error = Some(message);
                }
                self.sync_cluster(cx);
            }
            Event::Forwarded(app, port) => self.finish_opening(&app, port, cx),
            Event::ActionError(id, message) => {
                if let Some(action) = self.pending_actions.remove(&id) {
                    self.failures.insert(id, (action, message));
                }
            }
        }
        true
    }

    pub fn groups(&self) -> impl Iterator<Item = &[Container]> {
        self.containers.chunk_by(|a, b| a.project == b.project)
    }
}

const SHELL: &str = "command -v bash >/dev/null && exec bash || exec sh";

fn shell_args(id: &str, distro: Option<&str>) -> io::Result<Vec<OsString>> {
    let mut args = Vec::new();
    if let Some(distro) = distro {
        args.push(system32().join("wsl.exe").into_os_string());
        args.extend(["-d", distro, "--", "docker"].map(OsString::from));
    } else {
        let cli = bridge::home()
            .ok()
            .map(|dir| dir.join("bin/docker.exe"))
            .filter(|path| path.is_file())
            .or_else(|| {
                std::env::var_os("ProgramFiles")
                    .map(PathBuf::from)
                    .filter(|dir| dir.is_absolute())
                    .map(|dir| dir.join(r"Docker\Docker\resources\bin\docker.exe"))
                    .filter(|path| path.is_file())
            })
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, strings::CLI_MISSING))?;
        args.push(cli.into_os_string());
    }
    args.extend(["exec", "-it", id, "sh", "-c", SHELL].map(OsString::from));
    Ok(args)
}

/// Opens a folder, or a file in the program that Windows uses for it.
/// Where Windows keeps what the user downloads, or nowhere if it is not there.
fn downloads() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(|home| PathBuf::from(home).join("Downloads"))
        .filter(|folder| folder.is_dir())
        .unwrap_or_default()
}

fn explore(path: PathBuf) -> io::Result<()> {
    let windows = system32()
        .parent()
        .ok_or_else(|| io::Error::other(strings::WINDOWS_MISSING))?;
    std::process::Command::new(windows.join("explorer.exe"))
        .arg(path)
        .spawn()
        .map(|_| ())
}

/// Windows Terminal splits its command line at semicolons, even inside an argument.
fn terminal_arg(arg: &OsStr) -> String {
    arg.to_string_lossy().replace(';', r"\;")
}

fn open_terminal(title: &str, command: &[OsString]) -> io::Result<()> {
    let terminal = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .ok_or(io::Error::from(io::ErrorKind::NotFound))?
        .join(r"Microsoft\WindowsApps\wt.exe");
    std::process::Command::new(terminal)
        .args(["new-tab", "--title", title])
        .args(command.iter().map(|arg| terminal_arg(arg)))
        .spawn()
        .map(|_| ())
}

fn launch_shell(id: &str, name: &str, distro: Option<&str>) -> io::Result<()> {
    use std::{os::windows::process::CommandExt, process::Command};

    // The fallback passes through cmd.exe. Keep engine-supplied values free of
    // shell metacharacters and Windows Terminal's command separator.
    if !id.bytes().all(|b| b.is_ascii_hexdigit())
        || id.is_empty()
        || [name, distro.unwrap_or_default()].iter().any(|s| {
            s.chars()
                .any(|c| !c.is_alphanumeric() && !" ._-".contains(c))
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            strings::INVALID_NAME,
        ));
    }
    let title = strings::terminal_title(name);
    let args = shell_args(id, distro)?;
    match open_terminal(&title, &args) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Command::new(system32().join("cmd.exe"))
                .current_dir(system32())
                .creation_flags(0x0800_0000)
                .args(["/D", "/C", "start", &title])
                .args(&args)
                .spawn()
                .map(|_| ())
        }
        result => result,
    }
}

fn sort(items: &mut [Container]) {
    items.sort_by(|a, b| {
        (a.project == STANDALONE, &a.project, &a.name).cmp(&(
            b.project == STANDALONE,
            &b.project,
            &b.name,
        ))
    });
}

pub fn running<'a>(items: impl IntoIterator<Item = &'a Container>) -> usize {
    items.into_iter().filter(|c| c.running).count()
}

pub fn matches(c: &Container, query: &str) -> bool {
    query.is_empty()
        || c.id.starts_with(query)
        || [&c.project, &c.name, &c.image]
            .iter()
            .any(|s| s.to_lowercase().contains(query))
}

pub fn toggle(set: &mut HashSet<String>, key: &str) {
    if !set.remove(key) {
        set.insert(key.into());
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Container, Dialog, GroupAction, HashMap, Level, LogEntry, Logs, PendingAction, SHELL,
        color_for, matches, retain_dialog, running, shell_args, sort, still_failed, targets,
        terminal_arg,
    };

    #[test]
    fn hides_sensitive_keys_and_url_credentials() {
        for name in [
            "db_PassWord",
            "secret_id",
            "ApiToken",
            "PRIVATE_KEY",
            "mysql_passwd",
            "CREDENTIALS",
            "Auth_Header",
            "db_dsn",
            "ConnString",
        ] {
            assert!(super::is_secret(name, "abc=xyz"), "{name}");
        }
        for value in [
            "postgres://user:p%40ss@db:5432/app",
            "redis://:password@localhost",
            "jdbc:custom+tcp://user:a=b:c@host",
            "https://example.org/ https://user:pass@host",
        ] {
            assert!(super::is_secret("URL", value), "{value}");
        }
        for (key, value) in [
            ("MESSAGE", "key or token"),
            ("PORT", "3000"),
            ("PWD", "/app"),
            ("OLDPWD", "/home"),
            ("PATH", "/bin:/usr/bin"),
            ("URL", "ssh://git@host:22"),
            ("URL", "https://localhost:8080/x@y"),
            ("URL", "https://host?mail=x:y@host"),
        ] {
            assert!(!super::is_secret(key, value), "{key}={value}");
        }
    }

    #[test]
    fn delete_dialog_closes_when_the_container_starts_or_goes_away() {
        let mut items = [Container {
            id: "api".into(),
            ..Default::default()
        }];
        let delete = || Some(Dialog::Delete("api".into()));
        let mut dialog = delete();
        retain_dialog(&mut dialog, &items);
        assert_eq!(dialog, delete());
        retain_dialog(&mut dialog, &[]);
        assert!(dialog.is_none());
        dialog = delete();
        items[0].running = true;
        retain_dialog(&mut dialog, &items);
        assert!(dialog.is_none());
        dialog = Some(Dialog::StopEngine);
        retain_dialog(&mut dialog, &[]);
        assert_eq!(dialog, Some(Dialog::StopEngine));
    }

    #[test]
    fn failures_clear_once_the_container_gets_there() {
        for (action, running, expected) in [
            (PendingAction::Starting, false, true),
            (PendingAction::Starting, true, false),
            (PendingAction::Stopping, true, true),
            (PendingAction::Stopping, false, false),
            (PendingAction::Restarting, true, true),
            (PendingAction::Removing, false, true),
        ] {
            let item = Container {
                running,
                ..Default::default()
            };
            assert_eq!(still_failed(action, &item), expected);
        }
    }

    #[test]
    fn project_actions_skip_pending_and_already_done() {
        let items = [("web", true), ("api", true), ("job", false)].map(|(id, running)| Container {
            id: id.into(),
            running,
            ..Default::default()
        });
        let mut pending = HashMap::from([("api".into(), PendingAction::Restarting)]);
        assert_eq!(targets(&items, GroupAction::Start, &pending), ["job"]);
        for action in [GroupAction::Stop, GroupAction::Restart] {
            assert_eq!(targets(&items, action, &pending), ["web"]);
        }
        pending.insert("web".into(), PendingAction::Stopping);
        assert!(targets(&items, GroupAction::Stop, &pending).is_empty());
    }

    #[test]
    fn folders_with_semicolons_stay_in_one_terminal_argument() {
        assert_eq!(terminal_arg(r"C:\R&D (1)\a b".as_ref()), r"C:\R&D (1)\a b");
        assert_eq!(terminal_arg(r"D:\a;calc.exe".as_ref()), r"D:\a\;calc.exe");
    }

    #[test]
    fn shell_uses_docker_inside_managed_distro_and_keeps_script_together() {
        let docker = ["docker", "exec", "-it", "abc", "sh", "-c", SHELL];
        let expected = [
            ("LOCALAPPDATA", r"Berth\bin\docker.exe"),
            ("ProgramFiles", r"Docker\Docker\resources\bin\docker.exe"),
        ]
        .into_iter()
        .filter_map(|(key, path)| {
            std::env::var_os(key).map(|dir| std::path::Path::new(&dir).join(path))
        })
        .find(|path| path.is_absolute() && path.is_file());
        let result = shell_args("abc", None);
        match expected {
            Some(cli) => {
                let local = result.unwrap();
                assert_eq!(std::path::Path::new(&local[0]), cli);
                assert_eq!(local[1..], docker[1..]);
            }
            None => {
                let error = result.unwrap_err();
                assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
                assert_eq!(error.to_string(), "Docker CLI not found");
            }
        }
        let wsl = shell_args("abc", Some("Ubuntu Test")).unwrap();
        assert_eq!(wsl[0], super::system32().join("wsl.exe").as_os_str());
        assert_eq!(&wsl[1..4], ["-d", "Ubuntu Test", "--"]);
        assert_eq!(&wsl[4..], docker);
    }

    #[test]
    fn list_width_clamps_at_both_edges() {
        for (input, expected) in [(-1., 340.), (430.5, 430.5), (900., 560.)] {
            assert_eq!(super::list_width(input), expected);
        }
    }

    fn line(name: &str, level: Level, message: &str) -> LogEntry {
        LogEntry {
            id: name.into(),
            name: name.into(),
            level,
            time: String::new(),
            timestamp_ms: 0,
            timestamp_ns: None,
            message: message.into(),
        }
    }

    #[test]
    fn copies_only_the_lines_on_screen() {
        let mut logs = Logs::default();
        logs.append([
            line("api", Level::Info, "ready"),
            line("db", Level::Error, "failed"),
        ]);
        assert_eq!(logs.text(true), " api ready\n db failed\n");
        logs.filter = Some(Level::Error);
        logs.refilter();
        assert_eq!(logs.text(false), " failed\n");
    }

    #[test]
    fn late_batches_sort_before_eviction_and_resume() {
        let mut logs = Logs::default();
        let entry = |n| {
            let mut l = line("api", Level::Info, "ok");
            l.timestamp_ms = n;
            l
        };
        logs.append((1..=5000).map(entry));
        logs.append([entry(0), entry(5002), entry(5001)]);
        assert_eq!(logs.at(0).expect("first").timestamp_ms, 3);
        assert_eq!(logs.at(4999).expect("last").timestamp_ms, 5002);
        logs.toggle_pause();
        logs.append([entry(6), entry(5)]);
        logs.toggle_pause();
        assert_eq!(logs.at(1).expect("tie").timestamp_ms, 5);
        logs.append((5003..=16000).map(entry));
        assert_eq!(logs.at(0).expect("compacted").timestamp_ms, 11001);
    }

    #[test]
    fn live_and_paused_buffers_keep_newest_lines() {
        let mut logs = Logs::default();
        for i in 0..5100 {
            logs.push(line("a", Level::Info, &i.to_string()));
        }
        assert_eq!(logs.len(), 5000);
        assert_eq!(&*logs.at(0).expect("oldest").message, "100");
        logs.toggle_pause();
        for i in 5100..6200 {
            logs.push(line("b", Level::Warn, &i.to_string()));
        }
        assert_eq!(logs.pending.len(), 1000);
        assert_eq!(&*logs.at(4999).expect("frozen").message, "5099");
        assert_eq!(logs.waiting(), 1000);
        logs.toggle_pause();
        assert_eq!(logs.waiting(), 0);
        assert_eq!(logs.len(), 5000);
        assert_eq!(&*logs.at(4000).expect("resumed").message, "5200");
        assert_eq!(&*logs.at(4999).expect("latest").message, "6199");
    }

    #[test]
    fn late_lines_keep_the_filtered_rows_in_step() {
        let mut logs = Logs {
            filter: Some(Level::Warn),
            ..Default::default()
        };
        for i in 0..12_000i64 {
            let level = if i % 3 == 0 { Level::Warn } else { Level::Info };
            logs.push(LogEntry {
                timestamp_ms: i - i * 7 % 40,
                ..line("API", level, "")
            });
        }
        let rows: Vec<_> = (0..logs.len())
            .map(|i| logs.at(i).expect("row") as *const _)
            .collect();
        let expected: Vec<_> = logs
            .lines
            .iter()
            .filter(|l| l.level == Level::Warn)
            .map(|l| l as *const _)
            .collect();
        assert_eq!(rows, expected);
        assert_eq!(logs.list.item_count(), logs.len());
        assert_eq!(logs.lines.len(), 5000);
        assert!(logs.lines.iter().is_sorted_by_key(|l| l.timestamp_ms));
    }

    #[test]
    fn exact_filters_removal_and_clear_while_paused() {
        let mut logs = Logs::default();
        logs.push(line("API", Level::Warn, "Slow"));
        logs.push(line("API", Level::Error, "Timeout ERROR"));
        logs.push(line("worker", Level::Info, "Ready"));
        logs.query = "api".into();
        logs.filter = Some(Level::Warn);
        logs.refilter();
        assert_eq!(logs.len(), 1);
        assert_eq!(&*logs.at(0).expect("warn").message, "Slow");
        logs.filter = Some(Level::Error);
        logs.query = "timeout".into();
        logs.refilter();
        assert_eq!(logs.len(), 1);
        logs.toggle_pause();
        logs.push(line("API", Level::Error, "timeout"));
        logs.remove("API");
        assert_eq!(logs.len(), 0);
        assert_eq!(logs.lines.len(), 1);
        assert!(logs.pending.is_empty());
        logs.push(line("worker", Level::Error, "timeout"));
        logs.clear();
        logs.toggle_pause();
        assert!(logs.lines.is_empty());
        logs.push(line("worker", Level::Error, "TIMEOUT"));
        assert_eq!(logs.len(), 1);
        assert_eq!(logs.list.item_count(), 1);
    }

    #[test]
    fn palette_avoids_collisions_until_exhausted() {
        let mut selected = HashMap::new();
        for id in ["a", "g", "m", "s", "y", "z"] {
            let color = color_for(id, &selected);
            assert!(!selected.values().any(|v| *v == color));
            selected.insert(id.to_owned(), color);
        }
    }

    #[test]
    fn groups_and_search() {
        let mut items = ["standalone", "zeta", "alpha", "zeta"].map(|project| Container {
            project: project.into(),
            ..Default::default()
        });
        items[1].running = true;
        items[1].name = "Backend".into();
        items[1].image = "MyImage:1".into();
        sort(&mut items);
        assert_eq!(
            items.each_ref().map(|c| c.project.as_str()),
            ["alpha", "zeta", "zeta", "standalone"]
        );
        assert_eq!(running(&items[1..3]), 1);
        for query in ["zeta", "back", "image:1"] {
            assert!(matches(&items[2], query));
        }
        assert!(!matches(&items[2], "unknown"));
    }
}
