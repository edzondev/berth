use std::{
    collections::HashMap,
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use crate::apps;
use crate::bridge::{Bridge, PIPE, handle_owner_trusted};
use crate::cluster;
use crate::consts::{
    ENGINE_HOST, ENGINE_POOL_SIZE, ENGINE_TIMEOUT_SECS, INITIAL_RETRY, MAX_RETRY, NS_PER_MS,
    PIPE_BUSY_RETRY, STANDALONE,
};
use crate::run::{self, Defaults, NewContainer, Rejected};
use crate::strings::{self, WSL_REQUIRED};
use crate::transfer::{self, Progress, Transfer};
use crate::{strings::UNTRUSTED_PIPE, timestamp};
use async_channel::{Receiver, Sender};
use bollard::{
    API_DEFAULT_VERSION, Docker,
    errors::Error,
    models::{
        ContainerCpuStats, ContainerInspectResponse, ContainerStatsResponse, ContainerSummary,
        ContainerSummaryStateEnum, EventMessageTypeEnum,
    },
    query_parameters::{
        DataUsageOptions, EventsOptions, ListContainersOptions, ListImagesOptions,
        ListVolumesOptions, LogsOptions, PruneBuildOptions, PruneImagesOptions,
        PruneVolumesOptions, RemoveContainerOptions, RemoveImageOptions, RemoveVolumeOptions,
        StatsOptions,
    },
};
use futures_util::{StreamExt, TryFutureExt, stream};
use hyper_named_pipe::NAMED_PIPE_SCHEME;
use hyper_util::{
    client::legacy::Client,
    rt::{TokioExecutor, TokioIo, TokioTimer},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient},
    sync::oneshot,
    task::{AbortHandle, JoinSet},
    time::{self, timeout},
};
use tower_service::Service;
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY};

const POLL: Duration = Duration::from_secs(2);
// Every flush redraws the window. Ten a second still reads as live.
const LOG_FLUSH: Duration = Duration::from_millis(100);
const LOG_BATCH: usize = 1000;
// Docker sends up to 16 KB per line and the window keeps thousands of them.
const MAX_LINE: usize = 4096;
// The events that change a row in the container list.
const LISTED_EVENTS: [&str; 8] = [
    "create", "start", "stop", "die", "pause", "unpause", "rename", "destroy",
];

pub fn next_retry(delay: Duration) -> Duration {
    (delay * 2).min(MAX_RETRY)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupAction {
    Start,
    Stop,
    Restart,
}

impl GroupAction {
    pub fn targets(self, item: &Container) -> bool {
        item.running != (self == Self::Start)
    }

    pub fn command(self, id: String) -> Command {
        match self {
            Self::Start => Command::Start(id),
            Self::Stop => Command::Stop(id),
            Self::Restart => Command::Restart(id),
        }
    }
}

pub enum Command {
    InstallEngine,
    StartEngine,
    StopEngine,
    ShrinkDisk,
    /// Whether to update the engine, and whether to update the programs that talk to it.
    UpdateDocker {
        engine: bool,
        cli: bool,
    },
    StatsVisible(bool),
    Refresh,
    LoadDisk,
    RemoveImage(String),
    RemoveVolume(String),
    PruneImages,
    PruneVolumes,
    ClearBuildCache,
    Inspect(String),
    Start(String),
    Stop(String),
    Restart(String),
    Remove(String),
    Group {
        ids: Vec<String>,
        action: GroupAction,
    },
    SubscribeLogs {
        id: String,
        name: String,
        /// Whether it is a copy of an app in the cluster and not a container.
        pod: bool,
    },
    UnsubscribeLogs(String),
    /// Opens an app of the cluster on the PC.
    Forward {
        app: String,
        target: String,
        port: u16,
    },
    StopForward(String),
    Transfer(Transfer),
    CancelTransfer,
    Cluster(cluster::Job),
    /// What to fill the form with before running an image.
    ImageDefaults(String, oneshot::Sender<Defaults>),
    Run(NewContainer, oneshot::Sender<Result<String, Rejected>>),
}

pub enum Event {
    ConnectionChanged {
        status: Result<&'static str, &'static str>,
        distro: Option<String>,
        can_install: bool,
        can_refresh: bool,
        wsl_required: bool,
    },
    InstallProgress(&'static str),
    EngineFinished(Option<String>),
    DiskUpdated {
        images: Vec<ImageRow>,
        volumes: Vec<VolumeRow>,
        build_cache: u64,
    },
    DiskFreed {
        reclaimed: u64,
    },
    DiskError(String),
    Inspected(Inspection),
    InspectError(String, String),
    ContainersUpdated {
        items: Vec<Container>,
        finished: Vec<String>,
        manual: bool,
    },
    LogsBatch(Vec<RawLogLine>),
    StatsUpdated(HashMap<String, Metrics>),
    ActionError(String, String),
    TransferProgress(Progress),
    /// Whether it got to its end, or was cancelled.
    TransferEnded(Result<bool, String>),
    ClusterEnded(Result<(), String>),
    /// An app of the cluster is open on this port of the PC.
    Forwarded(String, u16),
}

impl Event {
    fn offline(reason: &'static str, distro: Option<String>) -> Self {
        Self::ConnectionChanged {
            status: Err(reason),
            distro,
            can_install: false,
            can_refresh: true,
            wsl_required: false,
        }
    }
}

#[derive(Default)]
pub struct ImageRow {
    pub id: String,
    pub tags: Vec<String>,
    pub size: u64,
    pub created: i64,
    pub in_use: bool,
    pub used_by: String,
}

impl ImageRow {
    pub fn short_id(&self) -> &str {
        let id = self.id.trim_start_matches("sha256:");
        id.get(..12).unwrap_or(id)
    }
}

#[derive(Default)]
pub struct VolumeRow {
    pub name: String,
    pub size: Option<u64>,
    pub in_use: bool,
    pub used_by: String,
}

pub struct Inspection {
    pub id: String,
    pub ports: Vec<(String, String)>,
    pub env: Vec<String>,
    pub mounts: Vec<(String, String)>,
}

fn inspection(id: String, data: ContainerInspectResponse) -> Inspection {
    let mut ports = Vec::new();
    for (private, bindings) in data
        .network_settings
        .and_then(|n| n.ports)
        .unwrap_or_default()
    {
        let bindings = bindings.unwrap_or_default();
        if bindings.is_empty() {
            ports.push((strings::NOT_PUBLISHED.into(), private));
            continue;
        }
        for binding in bindings {
            let host = match binding.host_ip.as_deref() {
                None | Some("") => "0.0.0.0".to_owned(),
                Some(ip) if ip.contains(':') => format!("[{ip}]"),
                Some(ip) => ip.to_owned(),
            };
            let public = binding.host_port.as_deref().unwrap_or(strings::UNKNOWN);
            ports.push((format!("{host}:{public}"), private.clone()));
        }
    }
    ports.sort();
    let mut env = data.config.and_then(|c| c.env).unwrap_or_default();
    env.sort();
    let mounts = data
        .mounts
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            let source = m
                .source
                .or(m.name)
                .unwrap_or_else(|| strings::UNKNOWN.into());
            let target = m.destination.unwrap_or_default();
            let mode = if m.rw == Some(true) {
                strings::READ_WRITE
            } else {
                strings::READ_ONLY
            };
            (source, strings::mount(target, mode))
        })
        .collect();
    Inspection {
        id,
        ports,
        env,
        mounts,
    }
}

#[derive(Default)]
struct References {
    images: HashMap<String, Vec<String>>,
    volumes: HashMap<String, Vec<String>>,
}

impl References {
    fn update(&mut self, items: &[ContainerSummary]) {
        self.images.clear();
        self.volumes.clear();
        for item in items {
            let user = container_name(item);
            if let Some(id) = &item.image_id {
                self.images
                    .entry(id.clone())
                    .or_default()
                    .push(user.clone());
            }
            for name in item.mounts.iter().flatten().filter_map(|m| m.name.as_ref()) {
                self.volumes
                    .entry(name.clone())
                    .or_default()
                    .push(user.clone());
            }
        }
    }

    fn mark(&self, images: &mut [ImageRow], volumes: &mut [VolumeRow]) {
        for image in images {
            if let Some(users) = self.images.get(&image.id) {
                image.in_use = true;
                image.used_by = users.join(", ");
            }
        }
        for volume in volumes {
            if let Some(users) = self.volumes.get(&volume.name) {
                volume.in_use = true;
                volume.used_by = users.join(", ");
            }
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Totals {
    images: u64,
    volumes: Option<u64>,
    /// Bytes that clearing the build cache would free.
    build_cache: u64,
}

struct Disk {
    images: Vec<ImageRow>,
    volumes: Vec<VolumeRow>,
    totals: Totals,
}

async fn load_disk(client: &Docker) -> Result<Disk, Error> {
    // API 1.57 returns untyped Items only with verbose=true. Older daemons
    // can omit either section, so keep the regular listings as a fallback.
    let usage = client
        .df(Some(DataUsageOptions {
            verbose: true,
            ..Default::default()
        }))
        .await
        .unwrap_or_default();
    let image_usage = usage.image_usage.unwrap_or_default();
    let volume_usage = usage.volume_usage.unwrap_or_default();
    let mut images: Vec<ImageRow> = if let Some(items) = image_usage.items {
        items
            .into_iter()
            .filter_map(|item| {
                Some(ImageRow {
                    id: item.get("Id")?.as_str()?.to_owned(),
                    tags: item
                        .get("RepoTags")
                        .and_then(|v| v.as_array())
                        .into_iter()
                        .flatten()
                        .filter_map(|tag| tag.as_str().map(str::to_owned))
                        .collect(),
                    size: item.get("Size")?.as_u64()?,
                    created: item
                        .get("Created")
                        .and_then(|v| v.as_i64())
                        .unwrap_or_default(),
                    in_use: item
                        .get("Containers")
                        .and_then(|v| v.as_u64())
                        .is_some_and(|n| n > 0),
                    ..Default::default()
                })
            })
            .collect()
    } else {
        client
            .list_images(None::<ListImagesOptions>)
            .await?
            .into_iter()
            .map(|item| ImageRow {
                id: item.id,
                tags: item.repo_tags,
                size: item.size.max(0) as u64,
                created: item.created,
                in_use: item.containers > 0,
                ..Default::default()
            })
            .collect()
    };
    for image in &mut images {
        image.tags.retain(|s| !s.is_empty() && s != "<none>:<none>");
    }
    let mut volumes: Vec<VolumeRow> = if let Some(items) = volume_usage.items {
        items
            .into_iter()
            .filter_map(|item| {
                let usage = &item["UsageData"];
                Some(VolumeRow {
                    name: item.get("Name")?.as_str()?.to_owned(),
                    size: usage.get("Size").and_then(|v| v.as_u64()),
                    in_use: usage
                        .get("RefCount")
                        .and_then(|v| v.as_u64())
                        .is_some_and(|n| n > 0),
                    ..Default::default()
                })
            })
            .collect()
    } else {
        client
            .list_volumes(None::<ListVolumesOptions>)
            .await?
            .volumes
            .unwrap_or_default()
            .into_iter()
            .map(|v| VolumeRow {
                name: v.name,
                ..Default::default()
            })
            .collect()
    };
    sort_images(&mut images);
    volumes.sort_by_key(|v| std::cmp::Reverse(v.size));
    let totals = Totals {
        images: image_usage
            .total_size
            .and_then(|n| n.try_into().ok())
            .unwrap_or_else(|| images.iter().map(|i| i.size).sum()),
        volumes: volume_usage
            .total_size
            .and_then(|n| n.try_into().ok())
            .or_else(|| volumes.iter().map(|v| v.size).sum()),
        build_cache: usage
            .build_cache_usage
            .and_then(|cache| cache.reclaimable?.try_into().ok())
            .unwrap_or_default(),
    };
    Ok(Disk {
        images,
        volumes,
        totals,
    })
}

fn sort_images(images: &mut [ImageRow]) {
    images.sort_by_key(|i| std::cmp::Reverse((i.size, i.created)));
}

enum Completed {
    Container(String, Result<(), String>),
    Disk(Disk, Option<u64>),
    Notify(Event),
}

async fn disk_action(
    client: &Docker,
    command: Command,
    before: Totals,
) -> Result<Completed, Error> {
    let pruned = match &command {
        Command::LoadDisk => None,
        Command::RemoveImage(id) => {
            let options = RemoveImageOptions {
                force: false,
                ..Default::default()
            };
            client.remove_image(id, Some(options), None).await?;
            None
        }
        Command::RemoveVolume(name) => {
            client
                .remove_volume(name, Some(RemoveVolumeOptions { force: false }))
                .await?;
            None
        }
        Command::PruneImages => {
            let options = PruneImagesOptions {
                filters: Some(HashMap::from([("dangling".into(), vec!["true".into()])])),
            };
            client.prune_images(Some(options)).await?.space_reclaimed
        }
        Command::PruneVolumes => {
            let options = PruneVolumesOptions {
                filters: Some(HashMap::from([("all".into(), vec!["true".into()])])),
            };
            client.prune_volumes(Some(options)).await?.space_reclaimed
        }
        Command::ClearBuildCache => {
            let options = PruneBuildOptions {
                all: Some(true),
                ..Default::default()
            };
            client.prune_build(Some(options)).await?;
            None
        }
        _ => unreachable!(),
    };
    // DELETE has no SpaceReclaimed field, and the build cache's includes layers that images
    // keep. Compare daemon totals to avoid counting shared image layers as freed space.
    let disk = load_disk(client).await?;
    let reclaimed = match command {
        Command::RemoveImage(_) => Some(before.images.saturating_sub(disk.totals.images)),
        Command::RemoveVolume(_) => before
            .volumes
            .zip(disk.totals.volumes)
            .map(|(old, new)| old.saturating_sub(new)),
        Command::ClearBuildCache => {
            Some(before.build_cache.saturating_sub(disk.totals.build_cache))
        }
        Command::PruneImages | Command::PruneVolumes => {
            Some(pruned.unwrap_or_default().max(0) as u64)
        }
        _ => None,
    };
    Ok(Completed::Disk(disk, reclaimed))
}

async fn resource_action(client: Docker, command: Command, before: Totals) -> Completed {
    // The engine stops clearing the cache if the request ends.
    let limit = Duration::from_secs(match command {
        Command::ClearBuildCache => 600,
        _ => 60,
    });
    let client = client.with_timeout(limit);
    let expired = strings::DOCKER_TIMEOUT;
    if let Command::Inspect(id) = command {
        return Completed::Notify(
            match timeout(limit, client.inspect_container(&id, None)).await {
                Ok(Ok(data)) => Event::Inspected(inspection(id, data)),
                Ok(Err(e)) => Event::InspectError(id, e.to_string()),
                Err(_) => Event::InspectError(id, expired.into()),
            },
        );
    }
    let error = match timeout(limit, disk_action(&client, command, before)).await {
        Ok(Ok(done)) => return done,
        Ok(Err(Error::DockerResponseServerError {
            status_code: 409, ..
        })) => strings::RESOURCE_BUSY.into(),
        Ok(Err(e)) => e.to_string(),
        Err(_) => expired.into(),
    };
    Completed::Notify(Event::DiskError(error))
}

#[derive(Default, Debug, PartialEq)]
pub struct Metrics {
    pub cpu: Option<f64>,
    pub ram: Option<u64>,
}

#[derive(Default, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub port: Option<u16>,
    pub public_port: Option<u16>,
    pub project: String,
    pub running: bool,
    pub status: String,
}

impl Container {
    /// Compose names containers `project-service-1`. The interface groups them
    /// by project already, so `service` is enough. Replicas keep their number.
    pub fn label(&self) -> &str {
        self.name
            .strip_prefix(&self.project)
            .and_then(|name| name.strip_prefix(['-', '_']))
            .map(|name| name.strip_suffix("-1").unwrap_or(name))
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.name)
    }
}

fn container_name(item: &ContainerSummary) -> String {
    item.names
        .as_ref()
        .and_then(|names| names.first())
        .map(|s| s.trim_start_matches('/').to_owned())
        .unwrap_or_else(|| item.id.iter().flat_map(|id| id.chars()).take(12).collect())
}

// Docker appends an age ("Up 2 hours") that goes stale: Berth lists containers
// on events, not on a timer. Keep only the part that stays true.
fn status(state: Option<ContainerSummaryStateEnum>, text: &str) -> String {
    match (state, text.split_once(')')) {
        (Some(ContainerSummaryStateEnum::RUNNING), _) => strings::RUNNING.into(),
        (Some(ContainerSummaryStateEnum::EXITED), Some((exit, _))) => format!("{exit})"),
        (Some(state), _) => state.to_string(),
        (None, _) => strings::UNKNOWN.into(),
    }
}

fn container(item: ContainerSummary) -> Option<Container> {
    let name = container_name(&item);
    let id = item.id?;
    let ports = item.ports.unwrap_or_default();
    let public_port = ports.iter().find_map(|p| p.public_port);
    let port = public_port.or_else(|| ports.first().map(|p| p.private_port));
    let project = item
        .labels
        .and_then(|mut labels| labels.remove("com.docker.compose.project"))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| STANDALONE.into());
    Some(Container {
        id,
        name,
        project,
        port,
        public_port,
        image: item.image.unwrap_or_default(),
        running: item.state == Some(ContainerSummaryStateEnum::RUNNING),
        status: status(item.state, item.status.as_deref().unwrap_or_default()),
    })
}

#[derive(Clone)]
struct PipeConnector {
    name: Arc<str>,
}

// Hyper supplies a URI, but each client is bound to a single pipe.
impl<Uri> Service<Uri> for PipeConnector {
    type Response = TokioIo<NamedPipeClient>;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Self::Response>> + Send>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, _: Uri) -> Self::Future {
        let name = self.name.clone();
        Box::pin(async move {
            let options = ClientOptions::new();
            let pipe = loop {
                match options.open(name.as_ref()) {
                    Ok(pipe) => break pipe,
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                        time::sleep(PIPE_BUSY_RETRY).await;
                    }
                    Err(e) => return Err(e),
                }
            };
            check_owner(handle_owner_trusted(&pipe))?;
            Ok(TokioIo::new(pipe))
        })
    }
}

fn check_owner(trusted: io::Result<bool>) -> io::Result<()> {
    if trusted? {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            UNTRUSTED_PIPE,
        ))
    }
}

fn permission_denied(io: &io::Error) -> bool {
    io.kind() == io::ErrorKind::PermissionDenied && io.raw_os_error().is_none()
}

fn check_pipe_access(error: &Error) -> Result<(), &'static str> {
    let mut cause: &(dyn std::error::Error + 'static) = error;
    loop {
        if let Some(io) = cause.downcast_ref::<io::Error>() {
            if permission_denied(io) {
                return Err(UNTRUSTED_PIPE);
            }
            if io.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                return Err(strings::ENGINE_UNAVAILABLE);
            }
            return Ok(());
        }
        let Some(next) = cause.source() else {
            return Ok(());
        };
        cause = next;
    }
}

async fn validated(client: Result<Docker, Error>) -> Result<Option<Docker>, &'static str> {
    let Ok(client) = client else { return Ok(None) };
    let client = match timeout(POLL, client.clone().negotiate_version()).await {
        Ok(Ok(negotiated)) => negotiated,
        Ok(Err(e)) => {
            check_pipe_access(&e)?;
            client
        }
        Err(_) => client,
    };
    match timeout(POLL, client.ping()).await {
        Ok(Ok(_)) => Ok(Some(client)),
        Ok(Err(e)) => {
            check_pipe_access(&e)?;
            Ok(None)
        }
        Err(_) => Ok(None),
    }
}

fn engine_client(name: &str) -> Result<Docker, Error> {
    let client = Client::builder(TokioExecutor::new())
        .http1_title_case_headers(true)
        .pool_max_idle_per_host(ENGINE_POOL_SIZE)
        .pool_timer(TokioTimer::new())
        .pool_idle_timeout(crate::consts::POOL_IDLE_TIMEOUT)
        .build(PipeConnector { name: name.into() });
    let host = hex::encode(name);
    Docker::connect_with_custom_transport(
        move |req| client.request(req).map_err(Error::from),
        Some(format!("{NAMED_PIPE_SCHEME}://{host}")),
        ENGINE_TIMEOUT_SECS,
        API_DEFAULT_VERSION,
    )
}

fn pipe_name(endpoint: &str) -> Option<String> {
    endpoint
        .strip_prefix("npipe://")
        .map(|path| path.replace('/', "\\"))
}

async fn connect(
    bridge: &Bridge,
) -> Result<Option<(Docker, &'static str, Option<String>)>, &'static str> {
    let host = std::env::var("DOCKER_HOST").ok().filter(|h| !h.is_empty());
    let managed = host.as_deref() == Some(ENGINE_HOST);
    if let Some(endpoint) = host.as_deref().filter(|_| !managed) {
        let client = match pipe_name(endpoint) {
            Some(name) => validated(engine_client(&name)).await?,
            None => validated(Docker::connect_with_host(endpoint))
                .await
                .ok()
                .flatten(),
        };
        if let Some(client) = client {
            return Ok(Some((client, strings::HOST_ENGINE, None)));
        }
    }
    let pipe = if bridge.distro().is_some() || host.is_some() {
        engine_client(PIPE)
    } else {
        bollard::context::resolve_host(ENGINE_HOST).and_then(|endpoint| {
            let name = pipe_name(&endpoint);
            engine_client(name.as_deref().unwrap_or(PIPE))
        })
    };
    if let Some(client) = validated(pipe).await? {
        let label = if managed {
            strings::HOST_ENGINE
        } else {
            strings::WINDOWS_ENGINE
        };
        return Ok(Some((client, label, bridge.distro())));
    }
    Ok(None)
}

pub async fn run(commands: Receiver<Command>, events: Sender<Event>) {
    let task = tokio::spawn(async move {
        let mut bridge = Bridge::default();
        tokio::select! {
            _ = events.closed() => {},
            _ = worker(&mut bridge, &commands, &events) => {},
        }
        bridge.close().await;
    });
    if let Err(error) = task.await {
        crate::log_failure(format_args!("Docker worker: {error}"));
    }
}

async fn worker(bridge: &mut Bridge, commands: &Receiver<Command>, events: &Sender<Event>) {
    if let Err(error) = bridge.discover().await {
        eprintln!("Berth: {error}");
    }
    let mut powered_off = bridge.engine_stopped().await;
    let mut retry = INITIAL_RETRY;
    let mut power_result = None;
    loop {
        // After a deliberate stop, probing docker.sock could reactivate systemd's socket.
        let connected = if powered_off {
            Ok(None)
        } else {
            bridge.touch_external();
            if bridge.distro().is_some()
                && let Err(error) = bridge.ensure().await
            {
                eprintln!("Berth: {error}");
            }
            connect(bridge).await
        };
        let unavailable = !powered_off && matches!(connected, Ok(None));
        let wsl_required = unavailable && !bridge.wsl_available();
        let (status, distro) = match &connected {
            Err(error) => (Err(*error), bridge.distro()),
            Ok(Some((_, label, distro))) => (Ok(*label), distro.clone()),
            Ok(None) if powered_off => (Err(strings::ENGINE_OFF), bridge.distro()),
            Ok(None) if wsl_required => (Err(WSL_REQUIRED), bridge.distro()),
            Ok(None) => (Err(strings::ENGINE_UNAVAILABLE), bridge.distro()),
        };
        let event = Event::ConnectionChanged {
            status,
            distro,
            can_install: unavailable && bridge.can_install(),
            can_refresh: !powered_off,
            wsl_required,
        };
        if events.send(event).await.is_err() {
            return;
        }
        if let Some(event) = power_result.take() {
            let _ = events.send(event).await;
        }
        let mut command = None;
        if let Ok(Some((client, _, distro))) = connected {
            retry = INITIAL_RETRY;
            command = session(client, distro.as_deref(), commands, events).await;
            if command.is_none() {
                let _ = events
                    .send(Event::offline(strings::ENGINE_TIMEOUT, distro))
                    .await;
            } else if distro.is_none() {
                power_result = Some(Event::EngineFinished(Some(strings::EXTERNAL_ENGINE.into())));
                continue;
            }
        }
        // Accept power commands even while waiting for a disconnected daemon.
        let command = if let Some(command) = command {
            command
        } else {
            tokio::select! {
                _ = time::sleep(retry), if !powered_off => {
                    retry = next_retry(retry);
                    continue;
                }
                result = commands.recv() => match result {
                    Ok(command @ (Command::StartEngine | Command::StopEngine | Command::ShrinkDisk | Command::UpdateDocker { .. } | Command::InstallEngine)) => command,
                    Ok(Command::Refresh) => {
                        retry = INITIAL_RETRY;
                        if let Err(error) = bridge.discover().await {
                            eprintln!("Berth: {error}");
                        }
                        continue;
                    }
                    Ok(_) => continue,
                    Err(_) => return,
                }
            }
        };
        if matches!(command, Command::InstallEngine) {
            let result = bridge
                .install(|step| {
                    let _ = events.try_send(Event::InstallProgress(step));
                })
                .await;
            if result.is_ok() {
                powered_off = false;
                if let Err(error) = bridge.discover().await {
                    eprintln!("Berth: {error}");
                }
            }
            power_result = Some(Event::EngineFinished(result.err()));
            continue;
        }
        if matches!(command, Command::StartEngine)
            && let Err(error) = bridge.discover().await
        {
            eprintln!("Berth: {error}");
        }
        if matches!(command, Command::ShrinkDisk) {
            let _ = events
                .send(Event::offline(strings::SHRINKING, bridge.distro()))
                .await;
            let result = bridge.shrink_disk().await;
            if let Ok(reclaimed) = result {
                let _ = events.send(Event::DiskFreed { reclaimed }).await;
            }
            powered_off = false;
            power_result = Some(Event::EngineFinished(result.err()));
            continue;
        }
        if let Command::UpdateDocker { engine, cli } = command {
            let _ = events
                .send(Event::offline(strings::UPDATING_DOCKER, bridge.distro()))
                .await;
            let result = bridge.update_docker(engine, cli).await;
            powered_off = false;
            power_result = Some(Event::EngineFinished(result.err()));
            continue;
        }
        let start = matches!(command, Command::StartEngine);
        let result = bridge.power(start).await;
        powered_off = !start && result.is_ok();
        if !start && result.is_err() {
            // Reset subscriptions before the new session even if dockerd refused to stop.
            let _ = events
                .send(Event::offline(strings::RECONNECTING, bridge.distro()))
                .await;
        }
        power_result = Some(Event::EngineFinished(result.err()));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

#[derive(Debug)]
pub struct RawLogLine {
    pub id: Arc<str>,
    pub name: Arc<str>,
    pub time: String,
    pub timestamp_ms: i64,
    pub timestamp_ns: Option<i64>,
    pub level: Level,
    pub message: Arc<str>,
}

fn strip_ansi(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.next_if_eq(&'[').is_some() {
            for code in chars.by_ref() {
                if ('@'..='~').contains(&code) {
                    break;
                }
            }
        } else {
            clean.push(c);
        }
    }
    clean
}

fn level(message: &str) -> Level {
    // Docker services commonly send ordinary diagnostics to stderr as well.
    let mut level = Level::Info;
    for token in message.split(|c: char| !c.is_ascii_alphanumeric()) {
        if token.is_empty() {
            continue;
        }
        if [
            "error",
            "fatal",
            "panic",
            "exception",
            "econnreset",
            "econnrefused",
        ]
        .iter()
        .any(|s| token.eq_ignore_ascii_case(s))
        {
            return Level::Error;
        }
        if ["warn", "warning", "timeout", "slow"]
            .iter()
            .any(|s| token.eq_ignore_ascii_case(s))
        {
            level = Level::Warn;
        }
    }
    level
}

fn parse_line(id: &Arc<str>, name: &Arc<str>, text: &str) -> RawLogLine {
    let (timestamp_ns, time, body) = text
        .split_once(' ')
        .and_then(|(stamp, body)| {
            let (ns, utc) = timestamp::parse_utc(stamp)?;
            let local = timestamp::local_time(&utc).unwrap_or(utc);
            Some((Some(ns), timestamp::clock(&local), body))
        })
        .unwrap_or((None, String::new(), text));
    let mut message = strip_ansi(body);
    let level = level(&message);
    if message.len() > MAX_LINE {
        message.truncate(message.floor_char_boundary(MAX_LINE));
        message.push('…');
    }
    RawLogLine {
        id: id.clone(),
        name: name.clone(),
        time,
        timestamp_ms: timestamp_ns.map_or_else(
            || timestamp::now().as_millis() as i64,
            |ns| ns.div_euclid(NS_PER_MS),
        ),
        timestamp_ns,
        level,
        message: message.into(),
    }
}

async fn follow(
    client: Docker,
    id: Arc<str>,
    name: Arc<str>,
    sender: Sender<RawLogLine>,
    resume: Option<i64>,
) {
    let options = LogsOptions {
        follow: true,
        stdout: true,
        stderr: true,
        timestamps: true,
        tail: if resume.is_some() { "50" } else { "200" }.into(),
        ..Default::default()
    };
    let mut stream = client.logs(&id, Some(options));
    while let Some(frame) = stream.next().await {
        let text = match frame {
            Ok(output) => output.to_string(),
            Err(err) => {
                let _ = sender
                    .send(parse_line(&id, &name, &strings::log_error(err)))
                    .await;
                break;
            }
        };
        for line in text.lines() {
            let entry = parse_line(&id, &name, line);
            if let (Some(last), Some(current)) = (resume, entry.timestamp_ns)
                && current <= last
            {
                continue;
            }
            if sender.send(entry).await.is_err() {
                return;
            }
        }
    }
}

/// Follows the logs of a copy of an app. kubectl stops each time the copy does.
async fn follow_pod(id: Arc<str>, name: Arc<str>, sender: Sender<RawLogLine>) {
    let mut resume = None;
    let mut retry = INITIAL_RETRY;
    loop {
        let tail = if resume.is_some() { "50" } else { "200" };
        let mut last = resume;
        if let Ok(mut child) = apps::logs(&id, tail).and_then(|mut cmd| cmd.spawn())
            && let Some(out) = child.stdout.take()
        {
            let mut lines = BufReader::new(out).split(b'\n');
            while let Ok(Some(line)) = lines.next_segment().await {
                let line = String::from_utf8_lossy(&line);
                let entry = parse_line(&id, &name, line.trim_end_matches('\r'));
                if resume.is_some() && entry.timestamp_ns <= resume {
                    continue;
                }
                last = last.max(entry.timestamp_ns);
                retry = INITIAL_RETRY;
                if sender.send(entry).await.is_err() {
                    return;
                }
            }
        }
        resume = last;
        time::sleep(retry).await;
        retry = next_retry(retry);
    }
}

/// What goes on until it is cancelled, by the ID of what it is about.
#[derive(Default)]
struct Streams(HashMap<String, AbortHandle>);

impl Streams {
    fn start(&mut self, id: String, task: impl Future<Output = ()> + Send + 'static) {
        self.cancel(&id);
        self.0.insert(id, tokio::spawn(task).abort_handle());
    }

    fn subscribe(
        &mut self,
        client: &Docker,
        id: String,
        name: String,
        tx: &Sender<RawLogLine>,
        resume: Option<i64>,
    ) {
        let task = follow(
            client.clone(),
            Arc::from(id.as_str()),
            Arc::from(name),
            tx.clone(),
            resume,
        );
        self.start(id, task);
    }

    fn cancel(&mut self, id: &str) {
        if let Some(task) = self.0.remove(id) {
            task.abort()
        }
    }
}

impl Drop for Streams {
    fn drop(&mut self) {
        for (_, task) in self.0.drain() {
            task.abort()
        }
    }
}

async fn session(
    client: Docker,
    distro: Option<&str>,
    commands: &Receiver<Command>,
    events: &Sender<Event>,
) -> Option<Command> {
    // Replay changes between the initial snapshot and subscription, including
    // on reconnect. A closed or failed stream returns to the worker's retry.
    let since = timestamp::now();
    let mut changes = client.events(Some(EventsOptions {
        since: Some(format!("{}.{:09}", since.as_secs(), since.subsec_nanos())),
        filters: Some(HashMap::from([
            ("type".into(), vec!["container".into()]),
            // Health checks alone send three events per run. Keep them in the daemon.
            ("event".into(), LISTED_EVENTS.map(Into::into).to_vec()),
        ])),
        ..Default::default()
    }));
    let mut stats_visible = false;
    let mut running = Vec::<String>::new();
    let mut next_sample = time::Instant::now();
    let mut flush = time::interval(LOG_FLUSH);
    flush.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let (tx, lines) = async_channel::bounded::<RawLogLine>(500);
    let mut streams = Streams::default();
    let mut forwards = Streams::default();
    let mut latest = HashMap::<Arc<str>, i64>::new();
    let mut stopped = std::collections::HashSet::<String>::new();
    let mut batch = Vec::new();
    let mut actions = JoinSet::new();
    let mut references = References::default();
    let mut totals = Totals::default();
    let mut listed = false;
    let mut disk_requested = false;
    let mut samples = JoinSet::new();
    let mut listings = JoinSet::new();
    let mut previous = HashMap::new();
    let mut refresh = true;
    let mut relist_at = None;
    let mut manual_refresh = false;
    let mut finished = Vec::new();
    // Dropping it cancels the transfer, which then cleans up on its own.
    let mut cancel_transfer = None;
    loop {
        if disk_requested && listed {
            disk_requested = false;
            actions.spawn(resource_action(client.clone(), Command::LoadDisk, totals));
        }
        if (refresh || manual_refresh) && listings.is_empty() {
            refresh = false;
            relist_at = None;
            // An earlier listing may still be in flight when the user clicks Refresh.
            let manual = std::mem::take(&mut manual_refresh);
            let done = std::mem::take(&mut finished);
            let docker = client.clone();
            listings.spawn(async move {
                let options = ListContainersOptions {
                    all: true,
                    ..Default::default()
                };
                let items = timeout(
                    Duration::from_secs(5),
                    docker.list_containers(Some(options)),
                )
                .await
                .ok()?
                .ok()?;
                Some((items, done, manual))
            });
        }
        let mut flush_now = false;
        tokio::select! {
            change = changes.next() => {
                let change = match change? {
                    Ok(change) => change,
                    Err(error) => {
                        eprintln!("Berth: Docker events: {error}");
                        return None;
                    }
                };
                if change.typ == Some(EventMessageTypeEnum::CONTAINER)
                    && change.action.is_some_and(|action| LISTED_EVENTS.contains(&action.as_str()))
                    && relist_at.is_none()
                {
                    relist_at = Some(time::Instant::now() + Duration::from_millis(150));
                }
            }
            _ = time::sleep_until(relist_at.unwrap_or_else(time::Instant::now)), if relist_at.is_some() && listings.is_empty() => {
                refresh = true;
            }
            _ = time::sleep_until(next_sample), if stats_visible && !running.is_empty() && samples.is_empty() => {
                next_sample = time::Instant::now() + POLL;
                samples.spawn(sample(client.clone(), running.clone(), std::mem::take(&mut previous)));
            }
            command = commands.recv() => match command {
                Err(_) => return None,
                Ok(command @ (Command::StartEngine | Command::StopEngine | Command::ShrinkDisk | Command::UpdateDocker { .. })) => return Some(command),
                Ok(Command::InstallEngine) => {
                    let _ = events.send(Event::EngineFinished(Some(strings::CONNECTED.into()))).await;
                }
                Ok(Command::Refresh) => manual_refresh = true,
                Ok(Command::StatsVisible(visible)) => {
                    stats_visible = visible;
                    if !visible {
                        samples.shutdown().await;
                        previous.clear();
                    }
                }
                Ok(Command::LoadDisk) => disk_requested = true,
                Ok(cmd @ (Command::RemoveImage(_) | Command::RemoveVolume(_) | Command::PruneImages | Command::PruneVolumes | Command::ClearBuildCache | Command::Inspect(_))) => {
                    actions.spawn(resource_action(client.clone(), cmd, totals));
                }
                Ok(Command::SubscribeLogs { id, name, pod: false }) => streams.subscribe(&client, id, name, &tx, None),
                Ok(Command::SubscribeLogs { id, name, pod: true }) => {
                    let task = follow_pod(Arc::from(id.as_str()), Arc::from(name), tx.clone());
                    streams.start(id, task);
                }
                Ok(Command::Forward { app, target, port }) => {
                    forwards.start(app.clone(), apps::forward(app, target, port, events.clone()));
                }
                Ok(Command::StopForward(app)) => forwards.cancel(&app),
                Ok(Command::UnsubscribeLogs(id)) => {
                    streams.cancel(&id);
                    latest.remove(id.as_str());
                    stopped.remove(&id);
                    batch.retain(|line: &RawLogLine| line.id.as_ref() != id);
                }
                Ok(Command::Group { ids, action }) => {
                    for id in ids {
                        actions.spawn(act(client.clone(), action.command(id)));
                    }
                }
                Ok(Command::Transfer(job)) => {
                    let (cancel, cancelled) = oneshot::channel();
                    cancel_transfer = Some(cancel);
                    let distro = distro.map(str::to_owned);
                    tokio::spawn(transfer::run(client.clone(), distro, job, cancelled, events.clone()));
                }
                Ok(Command::CancelTransfer) => drop(cancel_transfer.take()),
                Ok(Command::Cluster(job)) => {
                    let (client, events) = (client.clone(), events.clone());
                    tokio::spawn(async move {
                        let result = cluster::run(&client, job).await;
                        let _ = events.send(Event::ClusterEnded(result)).await;
                    });
                }
                Ok(Command::ImageDefaults(image, reply)) => {
                    let defaults = run::defaults(client.clone(), image);
                    tokio::spawn(async move { reply.send(defaults.await) });
                }
                Ok(Command::Run(container, reply)) => {
                    let created = container.run(client.clone(), distro.is_some());
                    tokio::spawn(async move { reply.send(created.await) });
                }
                Ok(command) => { actions.spawn(act(client.clone(), command)); }
            },
            Ok(line) = lines.recv() => {
                if streams.0.contains_key(line.id.as_ref()) {
                    if batch.is_empty() { flush.reset(); }
                    if let Some(ns) = line.timestamp_ns {
                        let last = latest.entry(line.id.clone()).or_insert(ns);
                        *last = (*last).max(ns);
                    }
                    batch.push(line);
                    flush_now = batch.len() == LOG_BATCH;
                }
            }
            _ = flush.tick(), if !batch.is_empty() => flush_now = true,
            result = actions.join_next(), if !actions.is_empty() => {
                let Some(Ok(result)) = result else { return None };
                match result {
                    Completed::Container(id, result) => {
                        if let Err(error) = result {
                            let _ = events.send(Event::ActionError(id, error)).await;
                        } else {
                            finished.push(id);
                        }
                        refresh = true;
                    }
                    Completed::Disk(mut disk, reclaimed) => {
                        totals = disk.totals;
                        references.mark(&mut disk.images, &mut disk.volumes);
                        let _ = events.send(Event::DiskUpdated { images: disk.images, volumes: disk.volumes, build_cache: totals.build_cache }).await;
                        if let Some(reclaimed) = reclaimed {
                            let _ = events.send(Event::DiskFreed { reclaimed }).await;
                        }
                    }
                    Completed::Notify(event) => { let _ = events.send(event).await; }
                }
            }
            result = samples.join_next(), if !samples.is_empty() => {
                if let Some(Ok((metrics, counters))) = result {
                    previous = counters;
                    let _ = events.send(Event::StatsUpdated(metrics)).await;
                }
            }
            result = listings.join_next(), if !listings.is_empty() => {
                let Some(Ok(Some((items, done, manual)))) = result else { return None };
                listed = true;
                references.update(&items);
                let items: Vec<_> = items.into_iter().filter_map(container).collect();
                // A stopped container closes its stream. Follow new output on restart.
                for item in &items {
                    let Some(handle) = streams.0.get(&item.id) else {continue};
                    if !item.running {
                        stopped.insert(item.id.clone());
                    } else if stopped.remove(&item.id) || done.contains(&item.id) || handle.is_finished() {
                        let cursor = latest.get(item.id.as_str()).copied().unwrap_or(i64::MIN);
                        streams.subscribe(&client, item.id.clone(), item.name.clone(), &tx, Some(cursor));
                    }
                }
                running = items.iter().filter(|c| c.running).map(|c| c.id.clone()).collect();
                if running.is_empty() {
                    samples.shutdown().await;
                    previous.clear();
                }
                if events.send(Event::ContainersUpdated { items, finished: done, manual }).await.is_err() { return None }
            }
        }
        if flush_now {
            let logs = std::mem::take(&mut batch);
            if events.send(Event::LogsBatch(logs)).await.is_err() {
                return None;
            }
        }
    }
}

async fn act(client: Docker, command: Command) -> Completed {
    let client = client.with_timeout(Duration::from_secs(60));
    let (id, result) = match command {
        Command::Start(id) => (
            id.clone(),
            client.start_container(&id, None).await.map(|_| ()),
        ),
        Command::Stop(id) => (
            id.clone(),
            client.stop_container(&id, None).await.map(|_| ()),
        ),
        Command::Restart(id) => (id.clone(), client.restart_container(&id, None).await),
        Command::Remove(id) => {
            let options = RemoveContainerOptions {
                force: false,
                v: false,
                ..Default::default()
            };
            let result = client.remove_container(&id, Some(options)).await;
            (id, result)
        }
        _ => unreachable!(),
    };
    Completed::Container(id, result.map_err(|e| e.to_string()))
}

// One-shot responses often omit precpu_stats. Keep the previous counters per ID.
type Counters = (u64, u64);

fn counters(cpu: &ContainerCpuStats) -> Option<Counters> {
    Some((cpu.cpu_usage.as_ref()?.total_usage?, cpu.system_cpu_usage?))
}

fn cpu_percent(cpu: &ContainerCpuStats, previous: Counters) -> Option<f64> {
    let (total, system) = counters(cpu)?;
    let cores = cpu
        .online_cpus
        .filter(|&n| n > 0)
        .or_else(|| Some(cpu.cpu_usage.as_ref()?.percpu_usage.as_ref()?.len() as u32))?;
    let elapsed = system.checked_sub(previous.1)?;
    if elapsed == 0 || cores == 0 {
        return None;
    }
    Some(total.checked_sub(previous.0)? as f64 / elapsed as f64 * cores as f64 * 100.)
}

fn memory_mb(stats: &ContainerStatsResponse) -> Option<u64> {
    let mem = stats.memory_stats.as_ref()?;
    let cache = mem
        .stats
        .as_ref()
        .and_then(|s| {
            s.get("cache")
                .or_else(|| s.get("total_inactive_file"))
                .or_else(|| s.get("inactive_file"))
        })
        .copied()
        .unwrap_or_default();
    Some(mem.usage?.saturating_sub(cache) / 1_048_576)
}

async fn sample(
    client: Docker,
    ids: Vec<String>,
    previous: HashMap<String, Counters>,
) -> (HashMap<String, Metrics>, HashMap<String, Counters>) {
    let mut results = stream::iter(ids)
        .map(|id| {
            let client = client.clone();
            async move {
                let options = StatsOptions {
                    stream: false,
                    one_shot: true,
                };
                let result = timeout(POLL, client.stats(&id, Some(options)).next()).await;
                (id, result)
            }
        })
        .buffer_unordered(ENGINE_POOL_SIZE);
    let mut metrics = HashMap::new();
    let mut next = HashMap::new();
    while let Some((id, response)) = results.next().await {
        let Ok(Some(Ok(stats))) = response else {
            continue;
        };
        let cpu = stats.cpu_stats.as_ref().and_then(|cpu| {
            next.insert(id.clone(), counters(cpu)?);
            let prev = previous
                .get(&id)
                .copied()
                .or_else(|| counters(stats.precpu_stats.as_ref()?).filter(|p| p.1 > 0))?;
            cpu_percent(cpu, prev)
        });
        metrics.insert(
            id,
            Metrics {
                cpu,
                ram: memory_mb(&stats),
            },
        );
    }
    (metrics, next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bollard::models::{ContainerCpuUsage, ContainerMemoryStats, PortSummary};

    #[tokio::test]
    async fn connector_accepts_own_pipe() -> io::Result<()> {
        use tokio::net::windows::named_pipe::ServerOptions;
        let name = format!(r"\\.\pipe\berth-connector-{}", std::process::id());
        let server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&name)?;
        let mut connector = PipeConnector { name: name.into() };
        let client = timeout(POLL, connector.call(())).await??;
        server.connect().await?;
        assert!(handle_owner_trusted(client.inner())?);
        Ok(())
    }

    #[test]
    fn normalizes_pipe_endpoints() {
        assert_eq!(pipe_name(ENGINE_HOST).as_deref(), Some(PIPE));
        assert_eq!(
            pipe_name("npipe:////./pipe/dockerDesktopLinuxEngine").as_deref(),
            Some(r"\\.\pipe\dockerDesktopLinuxEngine")
        );
        assert!(pipe_name("tcp://localhost:2375").is_none());
    }

    #[test]
    fn only_an_untrusted_owner_produces_the_connector_denial() {
        let error = check_owner(Ok(false)).unwrap_err();
        assert!(permission_denied(&error));
        assert_eq!(error.to_string(), UNTRUSTED_PIPE);
        let system = io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32);
        assert!(!permission_denied(&check_owner(Err(system)).unwrap_err()));
    }

    #[tokio::test]
    async fn denied_pipe_does_not_fall_back() -> io::Result<()> {
        use tokio::net::windows::named_pipe::ServerOptions;
        let name = format!(r"\\.\pipe\berth-denied-{}", std::process::id());
        let _server = ServerOptions::new()
            .first_pipe_instance(true)
            .access_inbound(false)
            .create(&name)?;
        assert!(matches!(
            validated(engine_client(&name)).await,
            Err(strings::ENGINE_UNAVAILABLE)
        ));
        Ok(())
    }

    #[test]
    fn stopped_containers_protect_images_and_named_volumes() {
        let mut refs = References::default();
        refs.update(&[ContainerSummary {
            names: Some(vec!["/api".into()]),
            state: Some(ContainerSummaryStateEnum::EXITED),
            image_id: Some("sha256:abc".into()),
            mounts: Some(vec![bollard::models::MountPoint {
                name: Some("data".into()),
                ..Default::default()
            }]),
            ..Default::default()
        }]);
        let mut images = [
            ImageRow {
                id: "sha256:abc".into(),
                ..Default::default()
            },
            ImageRow::default(),
        ];
        let mut volumes = [VolumeRow {
            name: "data".into(),
            ..Default::default()
        }];
        refs.mark(&mut images, &mut volumes);
        assert!(images[0].in_use && volumes[0].in_use);
        assert_eq!([&images[0].used_by, &volumes[0].used_by], ["api", "api"]);
        assert!(!images[1].in_use);
    }

    #[test]
    fn label_drops_the_project_and_the_first_replica() {
        for (project, name, expected) in [
            ("shop", "shop-web-1", "web"),
            ("shop", "shop-web-2", "web-2"),
            ("shop", "shop-web-11", "web-11"),
            ("shop", "shop-web-1-1", "web-1"),
            ("shop", "postgres", "postgres"),
            ("shop", "shopping", "shopping"),
            (STANDALONE, "mailpit-1", "mailpit-1"),
        ] {
            let item = Container {
                name: name.into(),
                project: project.into(),
                ..Default::default()
            };
            assert_eq!(item.label(), expected);
        }
    }

    #[test]
    fn status_keeps_the_exit_code_and_drops_the_age() {
        use ContainerSummaryStateEnum::{EXITED, PAUSED, RUNNING};
        for (state, text, expected) in [
            (RUNNING, "Up 2 hours (healthy)", "Running"),
            (EXITED, "Exited (137) 3 minutes ago", "Exited (137)"),
            (PAUSED, "Up 2 hours (Paused)", "paused"),
        ] {
            assert_eq!(status(Some(state), text), expected);
        }
    }

    #[test]
    fn largest_images_first() {
        let mut images = [123, 500, 0, 234].map(|size| ImageRow {
            size,
            ..Default::default()
        });
        sort_images(&mut images);
        assert_eq!(images.map(|i| i.size), [500, 234, 123, 0]);
    }

    #[test]
    fn reconnect_delay_doubles_until_one_minute() {
        let mut delay = INITIAL_RETRY;
        for seconds in [3, 6, 12, 24, 48, 60, 60] {
            assert_eq!(delay, Duration::from_secs(seconds));
            delay = next_retry(delay);
        }
    }

    #[test]
    fn disconnected_retry_poll_does_not_probe_wsl() {
        let worker = include_str!("docker.rs");
        let worker = worker.split("async fn worker").nth(1).expect("worker");
        let retry = worker
            .split("time::sleep(retry)")
            .nth(1)
            .expect("retry arm");
        let retry = retry.split("continue;").next().expect("retry branch");
        assert!(!retry.contains("discover("));
        assert!(!retry.contains("wsl.exe"));
        assert!(!retry.contains("ensure("));
    }

    async fn mock_session() -> (
        Sender<Command>,
        Receiver<Event>,
        tokio::net::TcpStream,
        Receiver<&'static str>,
    ) {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0").await.expect("mock socket");
        let host = format!("http://{}", server.local_addr().expect("mock address"));
        let client = Docker::connect_with_http(&host, 5, API_DEFAULT_VERSION).expect("client");
        let (requests, calls) = async_channel::unbounded();
        let (subscriptions, streams) = async_channel::unbounded();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = server.accept().await {
                let mut buffer = [0; 2048];
                let n = socket.read(&mut buffer).await.expect("request");
                let request = String::from_utf8_lossy(&buffer[..n]);
                if request.contains("/events") {
                    socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n").await.unwrap();
                    subscriptions.send(socket).await.unwrap();
                    continue;
                }
                let body = if request.contains("/system/df") {
                    requests.send("df").await.unwrap();
                    assert!(request.contains("verbose=true"));
                    r#"{"ImageUsage":{"Items":[{"Id":"sha256:1","Size":23}]},"VolumeUsage":{"Items":[{"Name":"db","UsageData":{"Size":42,"RefCount":1}},{"Name":"temp","UsageData":{"Size":-1}}]},"BuildCacheUsage":{"TotalSize":9,"Reclaimable":7}}"#
                } else {
                    assert!(request.contains("/containers/json"));
                    requests.send("list").await.unwrap();
                    "[]"
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket
                    .write_all(response.as_bytes())
                    .await
                    .expect("response");
            }
        });
        let (tx, commands) = async_channel::unbounded();
        let (events, rx) = async_channel::unbounded();
        tokio::spawn(async move { session(client, None, &commands, &events).await });
        let changes = timeout(POLL, streams.recv()).await.unwrap().unwrap();
        assert_eq!(timeout(POLL, calls.recv()).await.unwrap().unwrap(), "list");
        assert!(matches!(
            timeout(POLL, rx.recv()).await,
            Ok(Ok(Event::ContainersUpdated { manual: false, .. }))
        ));
        (tx, rx, changes, calls)
    }

    #[tokio::test]
    async fn idle_session_lists_only_once() {
        let (_tx, _rx, _changes, calls) = mock_session().await;
        assert!(
            timeout(POLL + Duration::from_millis(300), calls.recv())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn container_start_relists_once() {
        use tokio::io::AsyncWriteExt;
        let (_tx, _rx, mut changes, calls) = mock_session().await;
        changes
            .write_all(b"{\"Type\":\"container\",\"Action\":\"exec_start\"}\n")
            .await
            .unwrap();
        assert!(
            timeout(Duration::from_millis(300), calls.recv())
                .await
                .is_err()
        );
        changes
            .write_all(b"{\"Type\":\"container\",\"Action\":\"start\"}\n")
            .await
            .unwrap();
        assert_eq!(timeout(POLL, calls.recv()).await.unwrap().unwrap(), "list");
        assert!(
            timeout(Duration::from_millis(300), calls.recv())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn container_polls_and_refresh_do_not_request_df() {
        let (tx, rx, _changes, calls) = mock_session().await;
        timeout(Duration::from_secs(6), async {
            tx.send(Command::Refresh).await.expect("refresh");
            assert!(matches!(
                rx.recv().await,
                Ok(Event::ContainersUpdated { manual: true, .. })
            ));
            assert_eq!(calls.recv().await.unwrap(), "list");
            assert!(calls.is_empty());
            tx.send(Command::LoadDisk).await.expect("load");
            while let Ok(event) = rx.recv().await {
                if let Event::DiskUpdated {
                    images,
                    volumes,
                    build_cache,
                } = event
                {
                    assert_eq!(calls.recv().await.unwrap(), "df");
                    assert!(calls.is_empty());
                    assert_eq!(images[0].size, 23);
                    assert_eq!(volumes[0].size, Some(42));
                    assert!(volumes[0].in_use);
                    assert_eq!(volumes[1].size, None);
                    assert_eq!(build_cache, 7);
                    return;
                }
            }
            panic!("missing disk update");
        })
        .await
        .expect("mock Docker timed out");
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "Requires WSL2 with Docker, a running container emitting logs and a free pipe"]
    async fn wsl_pipe_live_logs() {
        let mut bridge = Bridge::default();
        bridge.ensure().await.expect("listen");
        let distro = bridge.distro().expect("expected a Berth-owned pipe");
        let mut other = Bridge::default();
        other.ensure().await.expect("external pipe");
        assert!(other.distro().is_none());
        other.close().await;
        let client = validated(engine_client(PIPE))
            .await
            .expect("trusted owner")
            .expect("ping through named pipe");
        let items = client.list_containers(None).await.expect("list");
        eprintln!("{distro}: {} running", items.len());
        let mut logs = stream::select_all(items.into_iter().filter_map(container).map(|item| {
            client.logs(
                &item.id,
                Some(LogsOptions {
                    stdout: true,
                    stderr: true,
                    follow: true,
                    tail: "0".into(),
                    ..Default::default()
                }),
            )
        }));
        let frame = timeout(Duration::from_secs(15), logs.next())
            .await
            .expect("fresh output")
            .expect("running container")
            .expect("log frame");
        assert!(!frame.into_bytes().is_empty());
        client.ping().await.expect("ping while streaming");
        bridge.close().await;
        assert!(client.ping().await.is_err());
    }

    #[test]
    fn parses_docker_timestamp_and_ansi() {
        let line = parse_line(
            &"123".into(),
            &"web".into(),
            "2026-12-13T01:02:03.004567890Z \x1b[1;31mWARN\x1b[0m: connection ECONNREFUSED",
        );
        assert_eq!(line.timestamp_ms, 1_797_123_723_004);
        assert_eq!(line.timestamp_ns, Some(1_797_123_723_004_567_890));
        let local = timestamp::local_time(&windows_sys::Win32::Foundation::SYSTEMTIME {
            wYear: 2026,
            wMonth: 12,
            wDay: 13,
            wHour: 1,
            wMinute: 2,
            wSecond: 3,
            wMilliseconds: 4,
            ..Default::default()
        })
        .expect("Windows local time");
        eprintln!(
            "Log: ms={} ns={:?} time={}",
            line.timestamp_ms, line.timestamp_ns, line.time
        );
        assert_eq!(
            line.time,
            format!("{:02}:{:02}:03.004", local.wHour, local.wMinute)
        );
        assert_eq!(&*line.message, "WARN: connection ECONNREFUSED");
        assert_eq!(line.level, Level::Error);
        let long = parse_line(
            &"123".into(),
            &"web".into(),
            &format!("{} error", "ñ".repeat(MAX_LINE)),
        );
        assert_eq!(long.message.len(), MAX_LINE + '…'.len_utf8());
        assert_eq!(long.level, Level::Error);
        let plain = parse_line(&"123".into(), &"web".into(), "🚢 without timestamp");
        assert_eq!(&*plain.message, "🚢 without timestamp");
        assert!(plain.time.is_empty());
        assert_eq!(plain.timestamp_ns, None);
    }

    #[test]
    fn severity_matches_whole_tokens() {
        for token in [
            "[ERROR]",
            "Fatal:",
            "panic!",
            "exception",
            "ECONNRESET",
            "ECONNREFUSED",
        ] {
            assert_eq!(level(token), Level::Error);
        }
        for token in ["Warn", "WARNING:", "timeout", "[Slow]"] {
            assert_eq!(level(token), Level::Warn);
        }
        assert_eq!(level("notice: started 3 workers, errors=0"), Level::Info);
    }

    #[tokio::test]
    async fn cancelling_one_stream_preserves_the_other_until_disconnect() {
        let a = tokio::spawn(std::future::pending::<()>());
        let b = tokio::spawn(std::future::pending::<()>());
        let mut streams = Streams::default();
        streams.0.insert("a".into(), a.abort_handle());
        streams.0.insert("b".into(), b.abort_handle());
        streams.cancel("a");
        assert!(!streams.0.contains_key("a"));
        assert!(a.await.is_err_and(|e| e.is_cancelled()));
        assert!(!b.is_finished());
        drop(streams);
        assert!(b.await.is_err_and(|e| e.is_cancelled()));
    }

    #[test]
    fn prefer_published_port_and_strip_name_prefix() {
        let summary = ContainerSummary {
            id: Some("123".into()),
            names: Some(vec!["/api".into()]),
            ports: Some(vec![
                PortSummary {
                    private_port: 80,
                    ..Default::default()
                },
                PortSummary {
                    private_port: 443,
                    public_port: Some(8443),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };
        let item = container(summary).expect("valid summary");
        assert_eq!(item.name, "api");
        assert_eq!(item.port, Some(8443));
        assert_eq!(item.public_port, Some(8443));
        assert_eq!(item.project, "standalone");
    }

    #[test]
    fn private_port_is_display_only() {
        let item = container(ContainerSummary {
            id: Some("123".into()),
            ports: Some(vec![PortSummary {
                private_port: 8080,
                ..Default::default()
            }]),
            ..Default::default()
        })
        .expect("valid summary");
        assert_eq!(item.port, Some(8080));
        assert_eq!(item.public_port, None);
    }

    #[test]
    fn cpu_requires_valid_deltas() {
        let cpu = ContainerCpuStats {
            cpu_usage: Some(ContainerCpuUsage {
                total_usage: Some(102),
                ..Default::default()
            }),
            system_cpu_usage: Some(2000),
            online_cpus: Some(8),
            ..Default::default()
        };
        assert_eq!(cpu_percent(&cpu, (100, 1000)), Some(1.6));
        assert_eq!(cpu_percent(&cpu, (100, 2000)), None);
        assert_eq!(cpu_percent(&cpu, (103, 1000)), None);
        assert_eq!(cpu_percent(&ContainerCpuStats::default(), (0, 0)), None);
    }

    #[test]
    fn memory_excludes_cache() {
        let stats = ContainerStatsResponse {
            memory_stats: Some(ContainerMemoryStats {
                usage: Some(150 << 20),
                stats: Some(HashMap::from([("cache".into(), 8 << 20)])),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(memory_mb(&stats), Some(142));
        assert_eq!(memory_mb(&ContainerStatsResponse::default()), None);
    }
}
