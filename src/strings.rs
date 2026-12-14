use std::fmt::Display;

pub const APP: &str = "Berth";
pub const UNKNOWN: &str = "—";
pub const SEPARATOR: &str = "·";
pub const CLOSE: &str = "×";
pub const SEARCH_KEYS: &str = "Ctrl K";
pub const POWER_OFF: &str = "Stop engine";
pub const POWER_ON: &str = "Start engine";
pub const OPEN_FOLDER: &str = "Open Berth folder";
pub const REFRESH_CONTAINERS: &str = "Refresh containers";
pub const REFRESH_IMAGES: &str = "Refresh images";
pub const REFRESH_VOLUMES: &str = "Refresh volumes";
pub const START: &str = "Start";
pub const RESTART_CONTAINER: &str = "Restart";
pub const STOP: &str = "Stop";
pub const START_STACK: &str = "Start stack";
pub const RESTART_STACK: &str = "Restart stack";
pub const STOP_STACK: &str = "Stop stack";
pub const PRUNE: &str = "Prune";
pub const DELETE: &str = "Delete";
pub const CONFIRM_DELETE: &str = "Confirm deletion";
pub const PRUNE_IMAGES: &str = "Only unused, untagged images";
pub const PRUNE_VOLUMES: &str = "All unused volumes, including named volumes";
pub const PRUNE_UNUSED: &str = "Prune unused";
pub const REMOVE: &str = "Remove";
pub const INSPECT: &str = "Inspect";
pub const INSPECTING: &str = "Inspecting…";
pub const PORTS: &str = "Ports";
pub const ENVIRONMENT: &str = "Environment";
pub const MOUNTS: &str = "Mounts";
pub const STARTING: &str = "Starting…";
pub const STOPPING: &str = "Stopping…";
pub const RESTARTING: &str = "Restarting…";
pub const REMOVING: &str = "Removing…";
pub const OPEN_SHELL: &str = "Open shell";
pub const LOG_HINT: &str = "Select containers to view live logs";
pub const PAUSED: &str = "Paused";
pub const RESUME: &str = "Resume";
pub const LIVE: &str = "Live";
pub const PAUSE: &str = "Pause";
pub const ALL: &str = "All";
pub const WARN: &str = "Warn";
pub const ERROR: &str = "Error";
pub const LOG_INFO: &str = "INFO";
pub const LOG_WARN: &str = "WARN";
pub const LOG_ERROR: &str = "ERROR";
pub const STANDALONE: &str = "standalone";
pub const NO_ENGINE: &str = "No Docker engine";
pub const DISCONNECTED: &str = "Engine disconnected";
pub const WAITING: &str = "Waiting for Docker Engine…";
pub const NO_CONTAINERS: &str = "No containers";
pub const NO_MATCHES: &str = "No matches";
pub const INSTALL_ENGINE: &str = "Install Berth engine";
pub const INSTALL_HINT: &str = "~60 MB · Leaves other WSL distributions untouched";
pub const CONTAINERS: &str = "Containers";
pub const IMAGES: &str = "Images";
pub const VOLUMES: &str = "Volumes";
pub const CPU: &str = "CPU";
pub const RAM: &str = "RAM";
pub const IMAGE: &str = "image";
pub const IMAGE_PLURAL: &str = "images";
pub const VOLUME: &str = "volume";
pub const VOLUME_PLURAL: &str = "volumes";
pub const IN_USE: &str = "in use";
pub const LOADING: &str = "Loading…";
pub const NO_IMAGES: &str = "No images";
pub const NO_VOLUMES: &str = "No volumes";
pub const CLEAR: &str = "Clear";
pub const SEARCH_CONTAINERS: &str = "Search containers or projects...";
pub const SEARCH_IMAGES: &str = "Search images by tag or ID...";
pub const SEARCH_VOLUMES: &str = "Search volumes...";
pub const FILTER_LOGS: &str = "Filter logs...";
pub const CONNECTING: &str = "Connecting…";
pub const WINDOWS_MISSING: &str = "Windows directory unavailable";
pub const ACTION_FAILED: &str = "Could not send the action to Docker";
pub const INSPECT_FAILED: &str = "Could not inspect the container";
pub const SPACE_UNKNOWN: &str = "Volume removed · Reclaimed space unknown";
pub const CLI_MISSING: &str = "Docker CLI not found";
pub const INVALID_NAME: &str = "Invalid name or ID";
pub const DOCKER_TIMEOUT: &str = "Docker did not respond within 60 seconds";
pub const RESOURCE_BUSY: &str = "is in use";
pub const HOST_ENGINE: &str = "DOCKER_HOST · Docker Engine";
pub const WINDOWS_ENGINE: &str = "Docker Engine · Windows";
pub const ENGINE_OFF: &str = "Engine stopped";
pub const ENGINE_UNAVAILABLE: &str = "Docker Engine unavailable";
pub const ENGINE_TIMEOUT: &str = "Engine not responding";
pub const EXTERNAL_ENGINE: &str = "External engine";
pub const RECONNECTING: &str = "Reconnecting…";
pub const CONNECTED: &str = "The engine is already connected";
pub const COMMAND_FAILED: &str = "Command failed";
pub const UNKNOWN_ERROR: &str = "Unknown error";
pub const INVALID_HASH: &str = "Invalid SHA-256 in certutil output";
pub const ALPINE_PROGRESS: &str = "Downloading Alpine…";
pub const WSL_TIMEOUT: &str = "WSL is not responding";
pub const ENGINE_PROGRESS: &str = "Creating berth-engine…";
pub const DOCKER_PROGRESS: &str = "Installing Docker…";
pub const CLI_PROGRESS: &str = "Installing docker.exe…";
pub const SID_ERROR: &str = "SID lock poisoned";
pub const NO_OWNER: &str = "Missing pipe owner";
pub const ENGINE_EXISTS: &str = "A Docker engine is already available";
pub const START_ENGINE: &str = "Starting engine…";
pub const PIPE_TIMEOUT: &str = "Docker pipe is not responding";
pub const PIPE_BUSY: &str = "Docker pipe is busy";
pub const DAEMON_TIMEOUT: &str = "dockerd did not respond within 60 seconds";
pub const STOP_TIMEOUT: &str = "dockerd did not stop within 15 seconds";
pub const WSL_ENGINE_MISSING: &str = "WSL2 engine unavailable";
pub const POWER_START: &str = "start";
pub const POWER_STOP: &str = "stop";
pub const NO_PANIC_MESSAGE: &str = "panic without a message";
pub const TOKIO_UNAVAILABLE: &str = "Tokio unavailable";
pub const WSL_REQUIRED: &str =
    "WSL2 is disabled. Run `wsl --install` as administrator and restart Windows.";
pub const READ_WRITE: &str = "rw";
pub const READ_ONLY: &str = "ro";

pub fn wsl_label(distro: impl Display) -> String {
    format!("WSL2 · {distro}")
}

pub fn detail(label: impl Display, status: impl Display) -> String {
    format!("{label} · {status}")
}

pub fn port(port: impl Display) -> String {
    format!(":{port}")
}

pub fn open_url(url: impl Display) -> String {
    format!("Open {url}")
}

pub fn ram(n: impl Display) -> String {
    format!("{n} MB")
}

pub fn telemetry(details: impl Display, cpu: impl Display, ram: impl Display) -> String {
    format!("{details} · CPU {cpu} · RAM {ram}")
}

pub fn disk_count(count: impl Display, kind: impl Display, size: impl Display) -> String {
    format!("{count} {kind} · {size}")
}

pub fn open_folder_error(error: impl Display) -> String {
    format!("Could not open the Berth folder · {error}")
}

pub fn terminal_error(error: impl Display) -> String {
    format!("Could not open the terminal · {error}")
}

pub fn disk_error(name: impl Display, message: impl Display) -> String {
    format!("{name} {message}")
}

pub fn terminal_title(name: impl Display) -> String {
    format!("Berth · {name}")
}

pub fn port_binding(host: impl Display, public: impl Display, private: impl Display) -> String {
    format!("{host}:{public} → {private}")
}

pub fn mount(source: impl Display, target: impl Display, mode: impl Display) -> String {
    format!("{source} → {target} ({mode})")
}

pub fn log_error(err: impl Display) -> String {
    format!("Error reading logs: {err}")
}

pub fn missing(key: impl Display) -> String {
    format!("{key} is unavailable")
}

pub fn timed_out(program: impl Display) -> String {
    format!("{program} timed out")
}

pub fn hash_mismatch(url: impl Display) -> String {
    format!("SHA-256 mismatch · {url}")
}

pub fn daemon_exit(status: impl Display) -> String {
    format!("dockerd exited during startup ({status})")
}

pub fn power_failed(action: impl Display, name: impl Display) -> String {
    format!("Could not {action} Docker in {name}")
}

pub fn decimal_size(n: f64, unit: &str) -> String {
    format!("{n:.1} {unit}")
}

pub const GB: &str = "GB";
pub const MB: &str = "MB";

pub fn cpu_percent(n: f64) -> String {
    format!("{n:.1}%")
}

pub fn image_port(image: &str, port: u16) -> String {
    format!("{image} · :{port}")
}

pub fn running_count(running: usize, total: usize) -> String {
    format!("{running}/{total}")
}

pub fn untagged(id: &str) -> String {
    format!("<none> · {id}")
}

pub fn freed(mb: f64) -> String {
    format!("Reclaimed {mb:.1} MB")
}

pub fn container_counts(active: usize, stopped: usize) -> String {
    format!("{active} running · {stopped} stopped")
}

pub fn install_error(step: &str, first: &str) -> String {
    format!("{}: {first}", step.trim_end_matches('…'))
}

pub fn masked_env(key: &str) -> String {
    format!("{key}={MASKED_VALUE}")
}

pub const UPDATES: &str = "Updates";
pub const CHECK_UPDATES: &str = "Check for updates";
pub const AUTO_UPDATE: &str = "Check automatically (once a day)";
pub const RESTORE: &str = "Restore previous version";
pub const CHECKING: &str = "Checking";
pub const DOWNLOADING: &str = "Downloading";
pub const INSTALLING: &str = "Installing";
pub const UP_TO_DATE: &str = "Berth is up to date";
pub const READY: &str = "Update ready";
pub const INSTALL: &str = "Install update";
pub const DOWNLOAD: &str = "Download";
pub const RESTART: &str = "Restart Berth";
pub const RESTART_WARNING: &str = "Restarting Berth will stop the engine and its containers.";
pub const CANCEL: &str = "Cancel";
pub const DISMISS: &str = "Dismiss";

pub fn minor_update(tag: &str) -> String {
    format!("Berth {tag} may include breaking changes. Download this version?")
}

pub const INVALID_RELEASE: &str = "Invalid Berth release or download URL";
pub const BAD_SIGNATURE: &str = "Update signature verification failed";
pub const BAD_MANIFEST: &str = "The signed manifest does not match this release";
pub const BAD_CHECKSUM: &str = "The update checksum does not match";
pub const DOWNLOAD_ERROR: &str = "Could not download the update from GitHub";
pub const NO_PREVIOUS: &str = "No previous version is available";
pub const RESTART_ERROR: &str = "Could not restart Berth";

pub const UNTRUSTED_PIPE: &str = "Untrusted docker_engine pipe owner";
pub const MASKED_VALUE: &str = "••••••";
