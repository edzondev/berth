//! Pulls images, and moves volumes to and from files. Only one at a time.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use async_channel::Sender;
use bollard::{
    Docker,
    errors::Error,
    models::{CreateImageInfo, VolumeCreateRequest},
    query_parameters::{
        CreateImageOptions, InspectContainerOptions, ListContainersOptions, RemoveVolumeOptions,
    },
};
use flate2::{Compression, write::GzEncoder};
use futures_util::StreamExt;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Child,
    sync::oneshot,
    task, time,
};

use crate::{bridge::shell, cluster, docker::Event, strings};

const CHUNK: usize = 256 * 1024;
/// How many chunks wait between the engine and the file.
const QUEUE: usize = 4;
/// Every report redraws the window.
const REPORT: Duration = Duration::from_millis(100);
const GZIP: [u8; 2] = [0x1f, 0x8b];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transfer {
    Pull(String),
    /// An image that goes to the cluster.
    Load(String),
    Export {
        volume: String,
        size: Option<u64>,
        path: PathBuf,
        /// Whether the user agreed to stop the containers that use it.
        stop: bool,
    },
    Import {
        volume: String,
        path: PathBuf,
    },
}

impl Transfer {
    /// The image or the volume it is about.
    pub fn name(&self) -> &str {
        match self {
            Self::Pull(name) | Self::Load(name) => name,
            Self::Export { volume, .. } | Self::Import { volume, .. } => volume,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub done: u64,
    /// Nothing while Docker still does not know the size of every layer.
    pub total: Option<u64>,
    /// How much of the bar is full, from 0 to 1.
    pub share: f32,
}

impl Progress {
    fn of(done: u64, total: Option<u64>) -> Self {
        let done = total.map_or(done, |total| done.min(total));
        Self {
            done,
            total,
            share: total.map_or(0., |total| done as f32 / total.max(1) as f32),
        }
    }

    pub fn is_full(&self) -> bool {
        self.total.is_some_and(|total| self.done >= total)
    }
}

struct Report {
    events: Sender<Event>,
    last: Option<Instant>,
}

impl Report {
    fn send(&mut self, progress: Progress) {
        if self.last.is_none_or(|last| last.elapsed() >= REPORT)
            && self
                .events
                .try_send(Event::TransferProgress(progress))
                .is_ok()
        {
            self.last = Some(Instant::now());
        }
    }
}

/// Runs until it ends or until `cancel` is used or dropped, and cleans up after itself.
pub async fn run(
    client: Docker,
    distro: Option<String>,
    transfer: Transfer,
    cancel: oneshot::Receiver<()>,
    events: Sender<Event>,
) {
    let mut report = Report {
        events: events.clone(),
        last: None,
    };
    let distro = distro.as_deref();
    let result = match &transfer {
        Transfer::Pull(name) => {
            let pull = pull(&client, name, |progress| report.send(progress));
            until(cancel, pull).await
        }
        Transfer::Load(name) => until(cancel, cluster::load(name)).await,
        Transfer::Export {
            volume,
            size,
            path,
            stop,
        } => {
            let stopped = if *stop {
                stop_users(&client, volume).await
            } else {
                Ok(Vec::new())
            };
            match stopped {
                Ok(stopped) => {
                    let copy = export(&client, distro, volume, *size, path, report);
                    let result = until(cancel, copy).await;
                    let started = start(&client, &stopped).await;
                    result.and_then(|done| started.map(|()| done))
                }
                Err(error) => Err(error),
            }
        }
        Transfer::Import { volume, path } => {
            import(&client, distro, volume, path, cancel, report).await
        }
    };
    let _ = events.send(Event::TransferEnded(result)).await;
}

/// Whether the work got to its end before it was cancelled.
async fn until(
    cancel: oneshot::Receiver<()>,
    work: impl Future<Output = Result<(), String>>,
) -> Result<bool, String> {
    tokio::select! {
        _ = cancel => Ok(false),
        result = work => result.map(|()| true),
    }
}

// Images

/// Without a tag, Docker would pull all of them.
pub fn with_tag(name: &str) -> String {
    let last = name.rsplit('/').next().unwrap_or(name);
    if last.contains([':', '@']) {
        name.to_owned()
    } else {
        format!("{name}:latest")
    }
}

/// The registry of an image, unless it is Docker Hub.
pub fn registry(name: &str) -> Option<&str> {
    let (host, _) = name.split_once('/')?;
    (host.contains(['.', ':']) || host == "localhost").then_some(host)
}

/// What Docker answers when an image does not exist, or needs an account.
fn is_missing(error: &Error) -> bool {
    match error {
        Error::DockerResponseServerError {
            status_code: 401 | 403 | 404,
            ..
        } => true,
        Error::DockerResponseServerError { message: text, .. }
        | Error::DockerStreamError { error: text } => [
            "not found",
            "does not exist",
            "manifest unknown",
            "authorization failed",
            "unauthorized",
            "denied",
        ]
        .iter()
        .any(|part| text.contains(part)),
        _ => false,
    }
}

/// The bytes that Docker has and expects of each layer.
#[derive(Default)]
struct Layers {
    known: HashMap<String, (u64, Option<u64>)>,
    share: f32,
}

impl Layers {
    fn update(&mut self, info: CreateImageInfo) -> Option<Progress> {
        let id = info.id?;
        match info.status?.as_str() {
            "Already exists" => {
                self.known.remove(&id);
            }
            "Pulling fs layer" | "Waiting" => {
                self.known.entry(id).or_default();
            }
            "Downloading" => {
                let detail = info.progress_detail?;
                let bytes = |n: Option<i64>| n.and_then(|n| u64::try_from(n).ok());
                let total = bytes(detail.total).filter(|&total| total > 0);
                self.known
                    .insert(id, (bytes(detail.current).unwrap_or_default(), total));
            }
            // Docker does not say the size of the smallest ones.
            "Verifying Checksum" | "Download complete" | "Extracting" | "Pull complete" => {
                let (done, total) = self.known.get_mut(&id)?;
                *done = total.unwrap_or(*done);
                *total = Some(*done);
            }
            _ => return None,
        }
        self.progress()
    }

    fn progress(&mut self) -> Option<Progress> {
        let sizes = self.known.values().filter_map(|(_, total)| *total);
        let (known, total) = sizes.fold((0_usize, 0), |(count, sum), size| (count + 1, sum + size));
        let done = self.known.values().map(|(done, _)| done).sum();
        if self.known.is_empty() {
            return None;
        }
        // The size of a layer is only known once its turn comes. Until then, this is a
        // guess from the ones that are, and the bar must not go back.
        let guess = Progress::of(done, Some(total)).share * known as f32;
        self.share = self.share.max(guess / self.known.len() as f32);
        Some(Progress {
            done,
            total: (known == self.known.len()).then_some(total),
            share: self.share,
        })
    }
}

pub async fn pull(
    client: &Docker,
    name: &str,
    mut report: impl FnMut(Progress),
) -> Result<(), String> {
    let options = CreateImageOptions {
        from_image: Some(name.to_owned()),
        ..Default::default()
    };
    let mut stream = std::pin::pin!(client.create_image(Some(options), None, None));
    let mut layers = Layers::default();
    while let Some(info) = stream.next().await {
        let info = info.map_err(|error| {
            if is_missing(&error) {
                strings::image_missing(registry(name))
            } else {
                error.to_string()
            }
        })?;
        if let Some(progress) = layers.update(info) {
            report(progress);
        }
    }
    Ok(())
}

// Volumes

/// Stops the containers that use a volume and returns them.
async fn stop_users(client: &Docker, volume: &str) -> Result<Vec<String>, String> {
    let options = ListContainersOptions {
        filters: Some(HashMap::from([("volume".into(), vec![volume.to_owned()])])),
        ..Default::default()
    };
    let users: Vec<String> = client
        .list_containers(Some(options))
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter_map(|item| item.id)
        .collect();
    // Docker deletes these when they stop, so they could not start again.
    for id in &users {
        let data = client
            .inspect_container(id, None::<InspectContainerOptions>)
            .await
            .map_err(|error| error.to_string())?;
        if data.host_config.and_then(|host| host.auto_remove) == Some(true) {
            let name = data.name.unwrap_or_default();
            return Err(strings::deleted_on_stop(name.trim_start_matches('/')));
        }
    }
    for id in &users {
        if let Err(error) = client.stop_container(id, None).await {
            start(client, &users).await?;
            return Err(error.to_string());
        }
    }
    Ok(users)
}

/// Starts containers. Docker does nothing with the ones that already run.
async fn start(client: &Docker, ids: &[String]) -> Result<(), String> {
    let mut result = Ok(());
    for id in ids {
        if let Err(error) = client.start_container(id, None).await {
            result = Err(strings::not_started_again(error));
        }
    }
    result
}

/// Where the engine keeps a volume.
async fn folder(client: &Docker, volume: &str) -> Result<String, String> {
    let volume = client
        .inspect_volume(volume)
        .await
        .map_err(|error| error.to_string())?;
    // Other drivers and options keep the data somewhere else, like a server.
    if volume.driver != "local" || !volume.options.is_empty() || volume.mountpoint.contains('\'') {
        return Err(strings::VOLUME_ELSEWHERE.into());
    }
    Ok(volume.mountpoint)
}

/// A file that disappears unless it is finished.
struct Partial(PathBuf);

impl Drop for Partial {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn tar(distro: Option<&str>, script: &str, input: Stdio, output: Stdio) -> io::Result<Child> {
    let distro = distro.ok_or_else(|| io::Error::other(strings::EXTERNAL_ENGINE))?;
    shell(distro, script)
        .stdin(input)
        .stdout(output)
        .stderr(Stdio::piped())
        .spawn()
}

/// Waits for `tar` and explains its failure with its own words.
async fn finish(mut child: Child, errors: &[u8]) -> io::Result<()> {
    if child.wait().await?.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(errors);
    let reason = text.lines().map(str::trim).find(|line| !line.is_empty());
    Err(io::Error::other(
        reason.unwrap_or(strings::COMMAND_FAILED).to_owned(),
    ))
}

fn read_errors(child: &mut Child) -> impl Future<Output = io::Result<Vec<u8>>> + use<> {
    let errors = child.stderr.take();
    async move {
        let mut text = Vec::new();
        if let Some(mut errors) = errors {
            errors.read_to_end(&mut text).await?;
        }
        Ok(text)
    }
}

/// Reads until the chunk is full, because pipes give little at a time.
async fn read_chunk(source: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let mut chunk = Vec::with_capacity(CHUNK);
    source.take(CHUNK as u64).read_to_end(&mut chunk).await?;
    Ok(chunk)
}

async fn export(
    client: &Docker,
    distro: Option<&str>,
    volume: &str,
    size: Option<u64>,
    path: &Path,
    mut report: Report,
) -> Result<(), String> {
    let folder = folder(client, volume).await?;
    let copy = async {
        let partial = Partial(path.with_added_extension("part"));
        let file = File::create(&partial.0)?;
        let script = format!("exec tar -cf - --numeric-owner -C '{folder}' .");
        let mut child = tar(distro, &script, Stdio::null(), Stdio::piped())?;
        let output = child.stdout.take();
        let errors = read_errors(&mut child);
        let (send, chunks) = async_channel::bounded::<Vec<u8>>(QUEUE);
        // Compressing in the worker would hold back the logs and the lists.
        let writer = task::spawn_blocking(move || -> io::Result<()> {
            let mut gzip = GzEncoder::new(file, Compression::fast());
            while let Ok(chunk) = chunks.recv_blocking() {
                gzip.write_all(&chunk)?;
            }
            gzip.finish()?.sync_all()
        });
        let read = async {
            let mut done = 0;
            report.send(Progress::of(done, size));
            if let Some(mut output) = output {
                loop {
                    let chunk = read_chunk(&mut output).await?;
                    done += chunk.len() as u64;
                    // The writer only leaves early when it fails, and says why below.
                    if chunk.is_empty() || send.send(chunk).await.is_err() {
                        break;
                    }
                    report.send(Progress::of(done, size));
                }
            }
            drop(send);
            writer.await.map_err(io::Error::other)?
        };
        let ((), errors) = tokio::try_join!(read, errors)?;
        finish(child, &errors).await?;
        fs::rename(&partial.0, path)
    };
    copy.await.map_err(strings::export_error)
}

async fn import(
    client: &Docker,
    distro: Option<&str>,
    volume: &str,
    path: &Path,
    cancel: oneshot::Receiver<()>,
    report: Report,
) -> Result<bool, String> {
    // Docker answers with the old volume when the name is taken.
    match client.inspect_volume(volume).await {
        Ok(_) => return Err(strings::volume_taken(volume)),
        Err(Error::DockerResponseServerError {
            status_code: 404, ..
        }) => {}
        Err(error) => return Err(error.to_string()),
    }
    client
        .create_volume(VolumeCreateRequest {
            name: Some(volume.to_owned()),
            ..Default::default()
        })
        .await
        .map_err(|error| error.to_string())?;
    let result = until(cancel, async {
        let folder = folder(client, volume).await?;
        fill(distro, &folder, path, report)
            .await
            .map_err(strings::import_error)
    })
    .await;
    if result != Ok(true) {
        // `tar` may still be writing for a moment after it is told to stop.
        for _ in 0..3 {
            let options = RemoveVolumeOptions { force: true };
            if client.remove_volume(volume, Some(options)).await.is_ok() {
                break;
            }
            time::sleep(Duration::from_millis(500)).await;
        }
    }
    result
}

/// Extracts a file into the folder of a volume.
async fn fill(
    distro: Option<&str>,
    folder: &str,
    path: &Path,
    mut report: Report,
) -> io::Result<()> {
    let size = fs::metadata(path)?.len();
    let file = File::open(path)?;
    let mut start = Vec::new();
    (&file).take(GZIP.len() as u64).read_to_end(&mut start)?;
    let gzip = if start == GZIP { "z" } else { "" };
    let script = format!("exec tar -x{gzip}f - --numeric-owner -C '{folder}'");
    let mut child = tar(distro, &script, Stdio::piped(), Stdio::null())?;
    let input = child.stdin.take();
    let errors = read_errors(&mut child);
    let (send, chunks) = async_channel::bounded::<Vec<u8>>(QUEUE);
    let reader = task::spawn_blocking(move || -> io::Result<()> {
        let mut chunk = start;
        loop {
            (&file).take(CHUNK as u64).read_to_end(&mut chunk)?;
            if chunk.is_empty() || send.send_blocking(chunk).is_err() {
                return Ok(());
            }
            chunk = Vec::with_capacity(CHUNK);
        }
    });
    let write = async {
        let mut done = 0;
        report.send(Progress::of(done, Some(size)));
        if let Some(mut input) = input {
            while let Ok(chunk) = chunks.recv().await {
                // `tar` only leaves early when it fails, and says why below.
                if input.write_all(&chunk).await.is_err() {
                    break;
                }
                done += chunk.len() as u64;
                report.send(Progress::of(done, Some(size)));
            }
            let _ = input.shutdown().await;
        }
        drop(chunks);
        reader.await.map_err(io::Error::other)?
    };
    let ((), errors) = tokio::try_join!(write, errors)?;
    finish(child, &errors).await
}

#[cfg(test)]
mod tests {
    use bollard::models::ProgressDetail;

    use super::*;

    #[test]
    fn images_without_a_tag_get_the_latest_one() {
        for (name, full) in [
            ("postgres", "postgres:latest"),
            ("postgres:18", "postgres:18"),
            ("localhost:5000/app", "localhost:5000/app:latest"),
            ("localhost:5000/app:dev", "localhost:5000/app:dev"),
            ("ghcr.io/owner/app@sha256:12", "ghcr.io/owner/app@sha256:12"),
        ] {
            assert_eq!(with_tag(name), full);
        }
    }

    #[test]
    fn names_the_registry_unless_it_is_docker_hub() {
        assert_eq!(registry("postgres:18"), None);
        assert_eq!(registry("grafana/grafana"), None);
        assert_eq!(registry("ghcr.io/owner/app"), Some("ghcr.io"));
        assert_eq!(registry("localhost:5000/app"), Some("localhost:5000"));
        assert_eq!(registry("localhost/app"), Some("localhost"));
    }

    #[test]
    fn tells_a_missing_image_from_other_errors() {
        let answer = |status_code, message: &str| Error::DockerResponseServerError {
            status_code,
            message: message.into(),
        };
        assert!(is_missing(&answer(404, "")));
        assert!(is_missing(&answer(500, "pull access denied for nope")));
        assert!(is_missing(&Error::DockerStreamError {
            error: "manifest unknown".into()
        }));
        assert!(!is_missing(&answer(500, "no space left on device")));
        assert!(!is_missing(&Error::RequestTimeoutError));
    }

    fn info(id: &str, status: &str, bytes: Option<(i64, i64)>) -> CreateImageInfo {
        CreateImageInfo {
            id: Some(id.into()),
            status: Some(status.into()),
            progress_detail: bytes.map(|(current, total)| ProgressDetail {
                current: Some(current),
                total: Some(total),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn adds_up_the_layers_of_an_image() {
        let mut layers = Layers::default();
        assert_eq!(
            layers.update(info("18", "Pulling from library/x", None)),
            None
        );
        layers.update(info("a", "Pulling fs layer", None));
        layers.update(info("b", "Pulling fs layer", None));
        layers.update(info("c", "Pulling fs layer", None));
        layers.update(info("c", "Already exists", None));
        // Half of what is known, and one layer of two is.
        let half = layers.update(info("a", "Downloading", Some((50, 100))));
        assert_eq!(
            half,
            Some(Progress {
                done: 50,
                total: None,
                share: 0.25
            })
        );
        // A big layer turns up, and the bar stays where it was.
        let more = layers.update(info("b", "Downloading", Some((0, 900))));
        assert_eq!(
            more,
            Some(Progress {
                done: 50,
                total: Some(1000),
                share: 0.25
            })
        );
        layers.update(info("a", "Download complete", None));
        let end = layers.update(info("b", "Pull complete", None));
        assert!(end.is_some_and(|end| end.is_full() && end.share == 1.));
    }

    #[test]
    fn a_volume_can_take_more_than_its_size() {
        assert!(Progress::of(12, Some(10)).is_full());
        assert_eq!(Progress::of(12, Some(10)).done, 10);
        assert!(!Progress::of(12, None).is_full());
        assert_eq!(Progress::of(0, Some(0)).share, 0.);
    }
}
