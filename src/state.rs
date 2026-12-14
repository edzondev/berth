use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};

use crate::bridge::system32;
use crate::consts::STANDALONE;
use crate::docker::{
    Command, Container, Event, GroupAction, ImageRow, Inspection, Level, Metrics,
    RawLogLine as LogEntry, VolumeRow,
};
use crate::{strings, timestamp, update};

const COLORS: [u32; 6] = [0x70aaff, 0xf5b84b, 0x54d6a0, 0xb096ff, 0xf58bb9, 0x53dbea];
const LIMIT: usize = 5000;
const PAUSE_LIMIT: usize = 1000;
pub const DEFAULT_SIDEBAR_WIDTH: f32 = 460.;
pub const REFRESH_PERIOD: Duration = Duration::from_millis(480);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum View {
    #[default]
    Containers,
    Images,
    Volumes,
}

impl View {
    fn refresh(self) -> Command {
        match self {
            Self::Containers => Command::Refresh,
            Self::Images | Self::Volumes => Command::LoadDisk,
        }
    }
}

#[derive(PartialEq, Eq)]
pub enum DiskJob {
    Load,
    Remove(View, String),
    Prune(View),
}

pub fn masked_env(line: &str) -> Option<String> {
    let (key, value) = line.split_once('=')?;
    let upper = key.to_ascii_uppercase();
    let sensitive = crate::consts::SECRET_ENV_PARTS
        .iter()
        .any(|part| upper.contains(part));
    (sensitive || has_url_credentials(value)).then(|| strings::masked_env(key))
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

pub fn sidebar_width(width: f32) -> f32 {
    width.clamp(250., 560.)
}

fn color_for(id: &str, selected: &HashMap<String, u32>) -> u32 {
    let hash = id
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let first = hash as usize % COLORS.len();
    // Resolve collisions without changing the colors of existing chips.
    (0..COLORS.len())
        .map(|i| COLORS[(first + i) % COLORS.len()])
        .find(|color| !selected.values().any(|used| used == color))
        .unwrap_or(COLORS[first])
}

#[derive(Default)]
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
}

impl Logs {
    pub fn len(&self) -> usize {
        self.visible.len() - self.head
    }
    pub fn at(&self, index: usize) -> Option<&LogEntry> {
        self.lines
            .get(self.visible.get(self.head + index)? - self.first)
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
    }
    fn append(&mut self, batch: impl IntoIterator<Item = LogEntry>) {
        let mut dirty = false;
        for line in batch {
            if !self.paused
                && (dirty
                    || self
                        .lines
                        .back()
                        .is_some_and(|last| last.timestamp_ms > line.timestamp_ms))
            {
                dirty = true;
                self.lines.push_back(line);
            } else {
                self.push(line);
            }
        }
        if dirty {
            self.lines.make_contiguous().sort_by_key(|l| l.timestamp_ms);
            self.lines.drain(..self.lines.len().saturating_sub(LIMIT));
            self.refilter();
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
            self.lines.pop_front();
            if self.visible.get(self.head) == Some(&self.first) {
                self.head += 1;
                // Compact only after a full buffer of evictions, keeping append amortized O(1).
                if self.head == LIMIT {
                    self.visible.drain(..self.head);
                    self.head = 0;
                }
            }
            self.first += 1;
        }
        if self.matches(&line) {
            self.visible.push(self.first + self.lines.len());
        }
        self.lines.push_back(line);
    }
    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        if !self.paused {
            let pending = std::mem::take(&mut self.pending);
            self.append(pending);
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

fn retain_confirmation(confirm: &mut Option<String>, items: &[Container]) {
    if let Some(id) = confirm.as_deref()
        && !items.iter().any(|c| c.id == id && !c.running)
    {
        *confirm = None;
    }
}

fn group_targets(
    items: &[Container],
    project: &str,
    action: GroupAction,
    pending: &HashMap<String, PendingAction>,
) -> Vec<String> {
    items
        .iter()
        .filter(|c| c.project == project && action.targets(c) && !pending.contains_key(&c.id))
        .map(|c| c.id.clone())
        .collect()
}

pub enum UpdateState {
    Idle,
    Checking,
    Minor(update::Release),
    Downloading,
    Ready(update::Download),
    Confirm(Option<update::Download>),
    Installing,
    Message(String),
}

pub struct State {
    pub settings: update::Settings,
    pub updater: UpdateState,
    pub view: View,
    window_visible: bool,
    pub images: Vec<ImageRow>,
    pub volumes: Vec<VolumeRow>,
    pub disk_indices: Vec<usize>,
    pub disk_size: Option<u64>,
    pub disk_job: Option<DiskJob>,
    pub notice: Option<(String, Instant)>,
    pub inspecting: Option<String>,
    pub inspection: Option<Inspection>,
    pub revealed: HashSet<usize>,
    pub sidebar_width: f32,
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
    pub confirm_delete: Option<String>,
    pub selected: HashMap<String, u32>,
    pub logs: Logs,
    pub log_input: Entity<InputState>,
    pub scroll: UniformListScrollHandle,
    pub search: Entity<InputState>,
    pub query: String,
    pub error: Option<String>,
    pub focus: FocusHandle,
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
        cx.observe_window_visibility(window, |this, visibility, _, _| {
            this.window_visible = visibility.is_visible();
            this.update_stats_visibility();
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
                this.scroll.scroll_to_bottom();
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
        let mut state = Self {
            settings: update::Settings::load(),
            updater: UpdateState::Idle,
            view: View::default(),
            window_visible: window.is_visible(),
            images: Vec::new(),
            volumes: Vec::new(),
            disk_indices: Vec::new(),
            disk_size: None,
            disk_job: None,
            notice: None,
            inspecting: None,
            inspection: None,
            revealed: HashSet::new(),
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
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
            connection: Err(strings::CONNECTING),
            containers: Vec::new(),
            metrics: HashMap::new(),
            collapsed: HashSet::new(),
            pending_actions: HashMap::new(),
            confirm_delete: None,
            selected: HashMap::new(),
            logs: Logs::default(),
            log_input,
            scroll: UniformListScrollHandle::new(),
            query: String::new(),
            error: None,
        };
        if state.settings.due(timestamp::now().as_secs()) {
            state.check_updates(true, cx);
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

    pub fn check_updates(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if !matches!(self.updater, UpdateState::Idle | UpdateState::Message(_)) {
            return;
        }
        self.settings.last_check = timestamp::now().as_secs();
        if let Err(error) = self.settings.save() {
            self.error = Some(error.to_string());
        }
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
                    Ok(None) if automatic => this.updater = UpdateState::Idle,
                    Ok(None) => this.updater = UpdateState::Message(strings::UP_TO_DATE.into()),
                    Err(error) => this.updater = UpdateState::Message(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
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
        let task = cx.background_executor().spawn(async {
            let windows = system32()
                .parent()
                .ok_or_else(|| std::io::Error::other(strings::WINDOWS_MISSING))?;
            std::process::Command::new(windows.join("explorer.exe"))
                .arg(crate::bridge::home()?)
                .spawn()
                .map(|_| ())
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(strings::open_folder_error(error));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn set_engine_power(&mut self, start: bool, cx: &mut Context<Self>) {
        if self.engine_busy || self.distro.is_none() || start == self.connection.is_ok() {
            return;
        }
        let command = if start {
            Command::StartEngine
        } else {
            Command::StopEngine
        };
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
        self.disk_size = match self.view {
            View::Containers => None,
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
                Some(self.images.iter().map(|i| i.size).sum())
            }
            View::Volumes => {
                for (i, volume) in self.volumes.iter().enumerate() {
                    if query.is_empty() || volume.name.to_lowercase().contains(query) {
                        self.disk_indices.push(i);
                    }
                }
                self.volumes.iter().map(|v| v.size).sum()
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
        self.view = view;
        self.update_stats_visibility();
        self.filter_disk();
        self.confirm_delete = None;
        self.close_inspection();
        self.refreshing = None;
        let hint = match view {
            View::Containers => strings::SEARCH_CONTAINERS,
            View::Images => strings::SEARCH_IMAGES,
            View::Volumes => strings::SEARCH_VOLUMES,
        };
        self.search
            .update(cx, |input, cx| input.set_placeholder(hint, window, cx));
        if view != View::Containers {
            self.refresh(cx);
        }
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.can_refresh || self.engine_busy {
            return;
        }
        if self.connection.is_err() {
            let _ = self.commands.try_send(Command::Refresh);
            return;
        }
        if self.refreshing.is_none()
            && (self.view == View::Containers || self.disk_job.is_none())
            && self.commands.try_send(self.view.refresh()).is_ok()
        {
            if self.view != View::Containers {
                self.disk_job = Some(DiskJob::Load);
                self.error = None;
            }
            self.refreshing = Some(Instant::now());
            cx.notify();
        }
    }

    pub fn confirm_removal(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.engine_busy || self.confirm_delete.as_deref() != Some(id) {
            return;
        }
        if self.view == View::Containers {
            self.run_one(id, PendingAction::Removing, cx);
            return;
        }
        if self.disk_job.is_some() {
            return;
        }
        // Docker IDs and volume names are nonempty. The empty key is the header confirmation.
        let command = match self.view {
            View::Images if id.is_empty() => Command::PruneImages,
            View::Volumes if id.is_empty() => Command::PruneVolumes,
            View::Images if self.images.iter().any(|i| i.id == id && !i.in_use) => {
                Command::RemoveImage(id.into())
            }
            View::Volumes if self.volumes.iter().any(|v| v.name == id && !v.in_use) => {
                Command::RemoveVolume(id.into())
            }
            _ => return,
        };
        self.confirm_delete = None;
        self.notice = None;
        self.error = None;
        if self.commands.try_send(command).is_ok() {
            self.disk_job = Some(if id.is_empty() {
                DiskJob::Prune(self.view)
            } else {
                DiskJob::Remove(self.view, id.into())
            });
        } else {
            self.error = Some(strings::ACTION_FAILED.into());
        }
        cx.notify();
    }

    fn close_inspection(&mut self) {
        self.inspecting = None;
        self.inspection = None;
        self.revealed.clear();
    }

    pub fn inspect(&mut self, id: &str, open: bool, cx: &mut Context<Self>) {
        if !open && self.inspecting.as_deref() != Some(id) {
            return;
        }
        self.close_inspection();
        if open {
            self.confirm_delete = None;
            if self.commands.try_send(Command::Inspect(id.into())).is_ok() {
                self.inspecting = Some(id.into());
            } else {
                self.error = Some(strings::INSPECT_FAILED.into());
            }
        }
        cx.notify();
    }

    fn show_freed(&mut self, bytes: Option<u64>, cx: &mut Context<Self>) {
        let message = match bytes {
            Some(bytes) => strings::freed(bytes as f64 / 1_000_000.),
            None => strings::SPACE_UNKNOWN.into(),
        };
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

    pub fn run_group(&mut self, project: &str, action: GroupAction, cx: &mut Context<Self>) {
        if self.engine_busy || project == STANDALONE {
            return;
        }
        // Search only changes the rows shown, never the scope of a stack action.
        let ids = group_targets(&self.containers, project, action, &self.pending_actions);
        if ids.is_empty() {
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
            PendingAction::Removing
                if !item.running && self.confirm_delete.as_deref() == Some(id) =>
            {
                Command::Remove(id.into())
            }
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
                if self.confirm_delete.as_ref() == Some(&id) {
                    self.confirm_delete = None;
                }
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
        self.error = None;
        cx.notify();
        let launch = cx
            .background_executor()
            .spawn(async move { launch_shell(&id, &name, distro.as_deref()) });
        cx.spawn(async move |this, cx| {
            if let Err(error) = launch.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(strings::terminal_error(error));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toggle_logs(&mut self, id: &str) {
        if self.selected.remove(id).is_some() {
            let _ = self.commands.try_send(Command::UnsubscribeLogs(id.into()));
            self.logs.remove(id);
            if self.selected.is_empty() {
                self.logs.paused = false;
            }
        } else if let Some(item) = self.containers.iter().find(|c| c.id == id) {
            self.selected
                .insert(id.into(), color_for(id, &self.selected));
            let _ = self.commands.try_send(Command::SubscribeLogs {
                id: id.into(),
                name: item.name.clone(),
            });
        }
    }

    fn accept_logs(&mut self, batch: Vec<LogEntry>) {
        let follow = self.scroll.is_scrolled_to_end().unwrap_or(true);
        self.logs.append(
            batch
                .into_iter()
                .filter(|line| self.selected.contains_key(line.id.as_ref())),
        );
        if follow && !self.logs.paused && self.logs.len() > 0 {
            self.scroll.scroll_to_bottom();
        }
    }
    fn apply(&mut self, event: Event, cx: &mut Context<Self>) -> bool {
        match event {
            Event::LogsBatch(batch) => {
                self.accept_logs(batch);
                return !self.logs.paused;
            }
            Event::InstallProgress(step) => self.install_progress = Some(step),
            Event::EngineFinished(error) => {
                self.install_progress = None;
                self.engine_busy = false;
                self.error = error;
                if self.view != View::Containers && self.connection.is_ok() {
                    self.refresh(cx);
                }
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
                self.connection = status;
                self.update_stats_visibility();
                if status.is_err() {
                    self.close_inspection();
                    self.images.clear();
                    self.volumes.clear();
                    self.filter_disk();
                    self.disk_job = None;
                    self.notice = None;
                    self.refreshing = None;
                    self.containers.clear();
                    self.metrics.clear();
                    self.pending_actions.clear();
                    self.confirm_delete = None;
                } else if self.view != View::Containers {
                    self.refresh(cx);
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
                    retain_confirmation(&mut self.confirm_delete, &items);
                }
                let ids: HashSet<_> = items.iter().map(|c| &c.id).collect();
                if self.inspecting.as_ref().is_some_and(|id| !ids.contains(id)) {
                    self.close_inspection();
                }
                let removed: Vec<_> = self
                    .selected
                    .keys()
                    .filter(|id| !ids.contains(id))
                    .cloned()
                    .collect();
                for id in removed {
                    self.toggle_logs(&id);
                }
                if self.containers.is_empty() && !self.selected.is_empty() {
                    self.logs.clear();
                    for c in &items {
                        if self.selected.contains_key(&c.id) {
                            let _ = self.commands.try_send(Command::SubscribeLogs {
                                id: c.id.clone(),
                                name: c.name.clone(),
                            });
                        }
                    }
                }
                self.metrics.retain(|id, _| ids.contains(id));
                self.containers = items;
            }
            Event::DiskUpdated { images, volumes } => {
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
                self.filter_disk();
                if self.view != View::Containers {
                    self.confirm_delete = None;
                    self.finish_refresh(cx);
                }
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
                if self.view != View::Containers {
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
            Event::ActionError(id, message) => {
                self.pending_actions.remove(&id);
                let name = self
                    .containers
                    .iter()
                    .find(|c| c.id == id)
                    .map_or(&id, |c| &c.name);
                self.error = Some(strings::detail(name, message));
            }
        }
        true
    }

    pub fn groups(&self) -> impl Iterator<Item = &[Container]> {
        self.containers.chunk_by(|a, b| a.project == b.project)
    }

    pub fn counts(&self) -> String {
        let active = running(&self.containers);
        strings::container_counts(active, self.containers.len() - active)
    }
}

const SHELL: &str = "command -v bash >/dev/null && exec bash || exec sh";

fn shell_args(id: &str, distro: Option<&str>) -> std::io::Result<Vec<std::ffi::OsString>> {
    let mut args = Vec::new();
    if let Some(distro) = distro {
        args.push(system32().join("wsl.exe").into_os_string());
        args.extend(["-d", distro, "--", "docker"].map(std::ffi::OsString::from));
    } else {
        let cli = crate::bridge::home()
            .ok()
            .map(|dir| dir.join("bin/docker.exe"))
            .filter(|path| path.is_file())
            .or_else(|| {
                std::env::var_os("ProgramFiles")
                    .map(std::path::PathBuf::from)
                    .filter(|dir| dir.is_absolute())
                    .map(|dir| dir.join(r"Docker\Docker\resources\bin\docker.exe"))
                    .filter(|path| path.is_file())
            })
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, strings::CLI_MISSING)
            })?;
        args.push(cli.into_os_string());
    }
    args.extend(["exec", "-it", id, "sh", "-c", SHELL].map(std::ffi::OsString::from));
    Ok(args)
}

fn launch_shell(id: &str, name: &str, distro: Option<&str>) -> std::io::Result<()> {
    use std::{io, os::windows::process::CommandExt, process::Command};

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
    let terminal = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .ok_or(io::Error::from(io::ErrorKind::NotFound))
        .and_then(|dir| {
            Command::new(dir.join(r"Microsoft\WindowsApps\wt.exe"))
                .args(["new-tab", "--title", &title])
                .args(&args)
                .spawn()
        });
    match terminal {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Command::new(system32().join("cmd.exe"))
                .current_dir(system32())
                .creation_flags(0x0800_0000)
                .args(["/D", "/C", "start", &title])
                .args(&args)
                .spawn()
                .map(|_| ())
        }
        result => result.map(|_| ()),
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

pub fn running(items: &[Container]) -> usize {
    items.iter().filter(|c| c.running).count()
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
        Container, GroupAction, HashMap, Level, LogEntry, Logs, PendingAction, SHELL, color_for,
        group_targets, matches, retain_confirmation, running, shell_args, sort,
    };

    #[test]
    fn masks_sensitive_keys_and_url_credentials() {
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
            assert_eq!(
                super::masked_env(&format!("{name}=abc=xyz")),
                Some(format!("{name}=••••••"))
            );
        }
        for value in [
            "postgres://user:p%40ss@db:5432/app",
            "redis://:password@localhost",
            "jdbc:custom+tcp://user:a=b:c@host",
            "https://example.org/ https://user:pass@host",
        ] {
            assert_eq!(
                super::masked_env(&format!("URL={value}")),
                Some("URL=••••••".into())
            );
        }
        for line in [
            "MESSAGE=key or token",
            "PORT=3000",
            "PWD=/app",
            "OLDPWD=/home",
            "PATH=/bin:/usr/bin",
            "URL=ssh://git@host:22",
            "URL=https://localhost:8080/x@y",
            "URL=https://host?mail=x:y@host",
        ] {
            assert_eq!(super::masked_env(line), None, "{line}");
        }
    }

    #[test]
    fn containers_updated_clears_confirmation_on_removal_or_start() {
        let mut items = [Container {
            id: "api".into(),
            ..Default::default()
        }];
        let mut confirm = Some("api".into());
        retain_confirmation(&mut confirm, &items);
        assert_eq!(confirm.as_deref(), Some("api"));
        retain_confirmation(&mut confirm, &[]);
        assert!(confirm.is_none());
        confirm = Some("api".into());
        items[0].running = true;
        retain_confirmation(&mut confirm, &items);
        assert!(confirm.is_none());
    }

    #[test]
    fn stack_actions_skip_pending_and_other_projects() {
        let items = [
            ("web", "app", true),
            ("api", "app", true),
            ("job", "app", false),
            ("db", "other", true),
            ("test", "other", false),
        ]
        .map(|(id, project, running)| Container {
            id: id.into(),
            project: project.into(),
            running,
            ..Default::default()
        });
        let mut pending = HashMap::from([("api".into(), PendingAction::Restarting)]);
        assert_eq!(
            group_targets(&items, "app", GroupAction::Start, &pending),
            ["job"]
        );
        for action in [GroupAction::Stop, GroupAction::Restart] {
            assert_eq!(group_targets(&items, "app", action, &pending), ["web"]);
        }
        pending.insert("web".into(), PendingAction::Stopping);
        assert!(group_targets(&items, "app", GroupAction::Stop, &pending).is_empty());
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
    fn sidebar_width_clamps_at_both_edges() {
        for (input, expected) in [
            (-1., 250.),
            (250., 250.),
            (349.5, 349.5),
            (350., 350.),
            (430., 430.),
            (900., 560.),
        ] {
            assert_eq!(super::sidebar_width(input), expected);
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
        assert_eq!(logs.at(0).expect("oldest").message, "100");
        logs.toggle_pause();
        for i in 5100..6200 {
            logs.push(line("b", Level::Warn, &i.to_string()));
        }
        assert_eq!(logs.pending.len(), 1000);
        assert_eq!(logs.at(4999).expect("frozen").message, "5099");
        logs.toggle_pause();
        assert_eq!(logs.len(), 5000);
        assert_eq!(logs.at(4000).expect("resumed").message, "5200");
        assert_eq!(logs.at(4999).expect("latest").message, "6199");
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
        assert_eq!(logs.at(0).expect("warn").message, "Slow");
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
