use std::fmt::Display;

use crate::{apps::Trouble, docker::GroupAction, state::PendingAction, transfer::Transfer};

pub const APP: &str = "Berth";
pub const UNKNOWN: &str = "—";

// Sidebar
pub const WORKLOADS: &str = "Workloads";
pub const STORAGE: &str = "Storage";
pub const CONTAINERS: &str = "Containers";
pub const SANDBOXES: &str = "Sandboxes";
pub const IMAGES: &str = "Images";
pub const VOLUMES: &str = "Volumes";
pub const SETTINGS: &str = "Settings";
pub const ENGINE_ON: &str = "Engine on";
pub const ENGINE_IS_OFF: &str = "Engine off";
pub const POWER_OFF: &str = "Stop engine";
pub const POWER_ON: &str = "Start engine";

// Lists
pub const NAME: &str = "Name";
pub const PORT: &str = "Port";
pub const CPU: &str = "CPU";
pub const RAM: &str = "RAM";
pub const USED_BY: &str = "Used by";
pub const SIZE: &str = "Size";
pub const SEARCH_CONTAINERS: &str = "Filter by name or image";
pub const SEARCH_IMAGES: &str = "Filter by tag or ID";
pub const SEARCH_VOLUMES: &str = "Filter by name";
pub const SEARCH_KEYS: &str = "Ctrl K";
pub const REFRESH: &str = "Refresh";
pub const EXPAND: &str = "Expand";
pub const COLLAPSE: &str = "Collapse";
pub const NO_PROJECT: &str = "No project";
pub const NO_CONTAINERS: &str =
    "No containers yet. Run one from Images, or use \"docker compose up\".";
pub const NO_MATCHES: &str = "Nothing matches.";
pub const NO_IMAGES: &str = "No images yet. Pull one, or build it from a terminal.";
pub const NO_VOLUMES: &str = "No volumes yet.";
pub const NOTHING: &str = "Nothing";
pub const IN_USE: &str = "In use";
pub const LOADING: &str = "Loading…";
pub const PRUNE_IMAGES: &str = "Delete untagged";
pub const PRUNE_VOLUMES: &str = "Delete unused";
pub const PULL_IMAGE: &str = "Pull image";
pub const EXPORTING: &str = "Exporting…";
pub const IMPORTING: &str = "Importing…";
pub const UNPACKING: &str = "Unpacking…";
pub const CANCELLING: &str = "Cancelling…";
pub const LOADING_IMAGE: &str = "Copying to Kubernetes…";

// Containers
pub const RUNNING: &str = "Running";
pub const TRY_AGAIN: &str = "Try again";
pub const SHELL: &str = "Shell";
pub const OPEN_SHELL: &str = "Open a shell in a new terminal";
pub const MORE: &str = "More actions";
pub const COPY_ID: &str = "Copy container ID";
pub const DELETE_CONTAINER: &str = "Delete container…";
pub const STOP_TO_DELETE: &str = "Stop it to delete it";
pub const PORT_TAKEN: &str = "The port is already in use";
pub const PORT_TAKEN_HINT: &str =
    "Close the program that is using it, or change the port in your Compose file.";
pub const LOGS: &str = "Logs";
pub const DETAILS: &str = "Details";
pub const CONTAINER: &str = "Container";
pub const IMAGE: &str = "Image";
pub const PORTS: &str = "Ports";
pub const ENVIRONMENT: &str = "Environment";
pub const MOUNTS: &str = "Mounts";
pub const NOT_PUBLISHED: &str = "Not published";
pub const NO_PORTS: &str = "No ports.";
pub const NO_ENVIRONMENT: &str = "No environment variables.";
pub const NO_MOUNTS: &str = "No volumes or folders mounted.";
pub const READ_WRITE: &str = "read and write";
pub const READ_ONLY: &str = "read only";
pub const MASKED_VALUE: &str = "••••••••";
pub const SHOW: &str = "Show";
pub const HIDE: &str = "Hide";
pub const OPEN: &str = "Open";
pub const INSPECT_FAILED: &str = "Could not read the container details";

// Kubernetes
pub const DEPLOY: &str = "Deploy";
pub const COPIES: &str = "Copies";
pub const EDIT: &str = "Edit";
pub const RESTART_APP: &str = "Restart with your latest build";
pub const CLUSTER_READY: &str = "Your cluster is ready";
pub const CLUSTER_READY_HINT: &str = "Deploy an app to see how it runs in Kubernetes. If a copy closes, another one takes its place.";
pub const DEPLOY_APP: &str = "Deploy an app";
pub const CLUSTER_IS_OFF: &str = "Kubernetes is off";
pub const APPS_SAVED: &str = "Your apps are saved and use no memory.";
pub const TURN_ON: &str = "Turn on";
pub const STARTING_CLUSTER: &str = "Starting Kubernetes…";
pub const APP_NO_LOGS: &str = "No logs yet. The app hasn't started.";
pub const APPLYING: &str = "Applying your changes…";
pub const OLD_VERSION: &str = "Old version";
pub const NOT_RUNNING: &str = "Not running";
pub const NO_COPIES: &str = "Off, with no copies";
pub const COPIES_HINT: &str = "If one closes, Kubernetes starts another.";
pub const ONE_COPY_HINT: &str = "It keeps data, so only one copy can write it.";
pub const ONE_LESS: &str = "One less";
pub const ONE_MORE: &str = "One more";
pub const ADDRESSES: &str = "Addresses";
pub const ON_YOUR_PC: &str = "On your PC";
pub const OPEN_ON_PC: &str = "Open on your PC";
pub const NOT_ON_PC: &str = "Off. Only the cluster can reach it.";
pub const OPENING: &str = "Opening…";
pub const FOR_OTHER_APPS: &str = "For your other apps";
pub const NO_ADDRESSES: &str = "It has no port, so nothing can reach it.";
pub const SETUP: &str = "Setup";
pub const KEPT_FOLDER: &str = "Folder it keeps";
pub const DEPLOY_IT: &str = "Deploy it…";
pub const ONLY_COPY: &str = "Only copy it";
pub const DELETE_APP: &str = "Delete…";
pub const DELETE_APP_HINT: &str = "It stops, and its copies are gone. The image stays on your PC.";
pub const NO_APPS: &str = "Could not read your apps";

// Sandboxes
pub const SET_UP_SANDBOXES: &str = "Set up Docker Sandboxes";
pub const SANDBOXES_HINT: &str = "Run Claude Code, Codex and other agents in virtual machines, apart from your PC. You need Windows 11 and a Docker account.";
/// What to do in PowerShell before the first sandbox, in order.
pub const SANDBOX_STEPS: [(&str, &str); 3] = [
    (
        "Once, as administrator. Restart Windows if it asks you to",
        "Enable-WindowsOptionalFeature -Online -FeatureName HypervisorPlatform -All",
    ),
    ("Install or update sbx", "winget install -h Docker.sbx"),
    ("Sign in from a new window", "sbx login"),
];
pub const COPY: &str = "Copy";
pub const COPIED: &str = "Copied";
pub const CHECK_AGAIN: &str = "Check again";
pub const START_AGENT: &str = "Start an agent";
pub const AGENT_WARNING: &str = "Agents don't ask first. They can change, delete or leave files that run on your PC later, even ones Git doesn't show.";
pub const ADD_AGENT: &str = "Add your own";
pub const EDIT_AGENTS: &str = "Edit yours";
/// What `agents.txt` says until the user adds an agent.
pub const AGENTS_TEMPLATE: &str = r##"# Your own agents, one per line:
#
#   name = what goes after "sbx run"
#
# Berth adds the folder. Save this file and go back to Berth to see them.
# Put quotes around a path with spaces. If you change the agent of a line,
# change its name too, so it gets a new sandbox.
#
# Other models are experimental in sbx. Turn them on once in PowerShell:
#
#   sbx settings set platform.allowExperimentalFeatures true
#   sbx settings set feature.model true
#
# A provider needs its key: use "Add API key" in Berth.
# A kit from someone else runs its code with access to your folder.
#
# With --clone, the agent works on a copy of a Git project and your folder
# stays as it is. Get its commits with "git fetch" while the sandbox runs.
# Deleting the sandbox deletes the copy.
#
# Examples. Remove the # to use one:
#
# Claude + Kimi = --provider openrouter --model moonshotai/kimi-k3 claude
# Gemma local = --provider ollama --model gemma4 opencode
# Claude on a copy = --clone claude
# My agent = C:\kits\my-agent
"##;
pub const API_KEYS: &str = "API keys";
pub const API_KEYS_HINT: &str = "Windows keeps it. Berth never sees it.";
pub const ADD_KEY: &str = "Add API key";
pub const YOUR_SANDBOXES: &str = "Your sandboxes";
/// How to get the first sandbox.
pub const PICK_AGENT: &str = "Pick an agent";
pub const CHOOSE_FOLDER: &str = "Choose a folder";
pub const WORK_IN_TERMINAL: &str = "Work in the terminal";
pub const NO_SANDBOXES: &str = "Your sandboxes will show up here, so you can reopen them.";
pub const STOPPED: &str = "Stopped";
pub const STOP_ALL: &str = "Stop all";
pub const FREE_MEMORY: &str = "Free memory";
pub const STOP_SANDBOXES_ASK: &str = "Stop all sandboxes?";
pub const STOP_SANDBOXES_HINT: &str = "These agents will stop. Your files stay on disk.";
pub const DELETE_SANDBOX_ASK: &str = "Delete this sandbox?";
pub const DELETE_SANDBOX_HINT: &str =
    "Your folder stays as it is. Anything that is only inside the sandbox is lost.";

// Logs
pub const LOG_HINT: &str =
    "Select a project or a container to follow its logs. Ctrl+click adds more.";
pub const FILTER_LOGS: &str = "Search logs";
pub const ALL: &str = "All";
pub const WRAP_LINES: &str = "Wrap lines";
pub const PAUSE: &str = "Pause";
pub const RESUME: &str = "Resume";
pub const CLEAR: &str = "Clear";
pub const COPY_LOGS: &str = "Copy logs";
pub const NO_LOGS: &str = "No log lines yet. New ones appear here.";
pub const LOG_WARN: &str = "WARN";
pub const LOG_ERROR: &str = "ERROR";

// Engine
pub const INSTALL_ENGINE: &str = "Install the Berth engine";
pub const INSTALL_HINT: &str = "Berth runs Docker in its own small Linux system inside WSL2. It downloads about 220 MB and leaves your other distributions untouched.";
pub const INSTALL: &str = "Install engine";
pub const INSTALLING_ENGINE: &str = "Installing the engine";
pub const INSTALLING_HINT: &str = "You can keep using your PC while this finishes.";
pub const STARTING_ENGINE: &str = "Starting the engine";
pub const SAFE_ON_DISK: &str = "Your containers, images and volumes are safe on disk.";
pub const WAITING: &str = "Berth keeps trying to connect.";
pub const WSL_MISSING: &str = "Berth needs WSL2";
pub const WSL_REQUIRED: &str =
    "WSL2 is disabled. Run \"wsl --install\" as administrator and restart Windows.";
pub const STARTING: &str = "Starting…";
pub const STOPPING: &str = "Stopping…";
pub const INSTALLING: &str = "Installing…";

// Dialogs
pub const CANCEL: &str = "Cancel";
pub const DISMISS: &str = "Dismiss";
pub const DELETE: &str = "Delete";
pub const STOP_ENGINE_ASK: &str = "Stop the engine?";
pub const STOP_ENGINE_HINT: &str = "Running containers will stop. Images and volumes stay on disk.";
pub const SHRINK_WARNING: &str =
    "Running containers will stop. The engine starts again when it finishes, in a few minutes.";
pub const SHRINK: &str = "Get it back";
pub const CLEAR_CACHE_ASK: &str = "Clear the build cache?";
pub const CLEAR_CACHE_HINT: &str =
    "Images and volumes stay on disk. The next builds will take longer.";
pub const DELETE_CONTAINER_HINT: &str = "Its image and named volumes stay on disk.";
pub const DELETE_IMAGE_ASK: &str = "Delete this image?";
pub const DELETE_IMAGE_HINT: &str = "You will have to pull it or build it again.";
pub const DELETE_VOLUME_ASK: &str = "Delete this volume?";
pub const DELETE_VOLUME_HINT: &str = "Its data cannot be recovered.";
pub const PRUNE_IMAGES_HINT: &str = "No container uses them and they have no tag.";
pub const PRUNE_VOLUMES_HINT: &str =
    "No container uses them, but they may hold data. This cannot be undone.";

pub const EXPORT_STOPS: &str = "Stop and export";

// Forms
pub const PULL_ASK: &str = "Pull an image";
pub const PULL: &str = "Pull";
pub const IMAGE_EXAMPLE: &str = "postgres:18";
pub const PULL_HINT: &str =
    "From Docker Hub. For another registry, write the full address, like ghcr.io/owner/app.";
pub const IMPORT_ASK: &str = "Import a volume";
pub const IMPORT: &str = "Import";
pub const CHANGE: &str = "Change";
pub const NEW_VOLUME: &str = "Name of the new volume";
pub const IMPORT_HINT: &str = "The volumes you already have don't change.";
pub const RUN: &str = "Run";
pub const NAME_HINT: &str = "Docker picks one if it's empty";
pub const HOST_PORT: &str = "Port on your PC";
pub const INNER_PORT: &str = "Port in the container";
pub const ON_PC: &str = "on your PC";
pub const IN_CONTAINER: &str = "in the container";
pub const ADD_PORT: &str = "Add port";
pub const REMOVE_PORT: &str = "Remove port";
pub const VARIABLES: &str = "Variables";
pub const VARIABLE_NAME: &str = "Variable name";
pub const VARIABLE_VALUE: &str = "Variable value";
pub const NAME_EXAMPLE: &str = "NAME";
pub const VALUE_EXAMPLE: &str = "value";
pub const ADD_VARIABLE: &str = "Add variable";
pub const REMOVE_VARIABLE: &str = "Remove variable";
pub const FILES: &str = "Files";
pub const NO_FILES: &str = "None";
pub const FOLDER: &str = "Folder";
pub const VOLUME: &str = "Volume";
pub const FOLDER_HINT: &str = "The container reads and writes in this folder.";
pub const VOLUME_HINT: &str = "Your data stays here if you delete the container.";
pub const INNER_FOLDER: &str = "Folder in the container";
pub const FOLDER_EXAMPLE: &str = r"C:\code";
pub const INNER_EXAMPLE: &str = "/data";
pub const NEED_MORE: &str = "Need more?";
pub const USE_COMPOSE: &str = "Use a Compose file";
pub const YOUR_IMAGES: &str = "Choose one of your images";
pub const APP_IMAGE_HINT: &str = "One of yours, or any from Docker Hub.";
pub const LOCAL_IMAGE_HINT: &str = "It's on your PC. Berth copies it to the cluster.";
pub const APP_NAME_HINT: &str = "The one of the image if it's empty";
pub const APP_LISTENS: &str = "where your app listens";
pub const DATA: &str = "Data";
pub const NO_DATA: &str = "Nothing to keep";
pub const KEEP_FOLDER: &str = "Keep a folder";
pub const NO_DATA_HINT: &str = "What the app writes is lost when it restarts.";
pub const KEEP_HINT: &str = "It's still there after a restart. Deleting the app deletes it.";
pub const IN_APP: &str = "in the app";
pub const ONE_WRITER: &str = "Only one can write the data.";
pub const USE_KUBECTL: &str = "Use kubectl";
pub const SAVE: &str = "Save";
pub const IMAGE_RULE: &str = "Write the name of an image, like nginx:alpine.";
pub const APP_NAME_RULE: &str =
    "Use lowercase letters, numbers and dashes, up to 50. Start with a letter.";
pub const APP_PORT_RULE: &str = "Write a port from 1 to 65535.";
pub const NAME_RULE: &str = "Use at least two letters, numbers, dots, dashes or underscores. Start with a letter or a number.";
pub const PORT_RULE: &str = "Write both ports, from 1 to 65535.";
pub const VARIABLE_RULE: &str = "Give each variable a name, without spaces.";
pub const FOLDER_RULE: &str = "Choose a folder on your PC.";
pub const TARGET_RULE: &str = "Write a folder in the container that starts with /, like /data.";
pub const VOLUME_ELSEWHERE: &str =
    "This volume keeps its data somewhere else, so Berth can't copy it.";

// Settings
pub const APPEARANCE: &str = "Appearance";
pub const DARK: &str = "Dark";
pub const LIGHT: &str = "Light";
pub const UPDATES: &str = "Updates";
pub const VERSION: &str = concat!("Berth ", env!("CARGO_PKG_VERSION"));
const NUMBER: &str = env!("CARGO_PKG_VERSION");
pub const CHECK_UPDATES: &str = "Check now";
pub const AUTO_UPDATE: &str = "Check once a day";
pub const PREVIOUS_VERSION: &str = "Something wrong with this version?";
pub const RESTORE: &str = "Go back to the previous one";
pub const CHECKING: &str = "Checking…";
pub const DOWNLOADING: &str = "Downloading…";
pub const UP_TO_DATE: &str = "Berth is up to date";
pub const MINOR_UPDATE: &str = "It may include breaking changes.";
pub const INSTALL_UPDATE: &str = "Install";
pub const DOWNLOAD: &str = "Download";
pub const RESTART_ASK: &str = "Restart Berth?";
pub const RESTART: &str = "Restart Berth";
pub const RESTART_WARNING: &str = "Restarting Berth stops the engine and its containers.";
pub const DOCKER: &str = "Docker";
pub const DOCKER_HINT: &str = "Engine, Compose and Buildx";
pub const DOCKER_WAITING: &str = "Berth checks it when the engine is on";
pub const DOCKER_UP_TO_DATE: &str = "Docker is up to date";
pub const DOCKER_READY: &str = "A Docker update is ready";
pub const DOCKER_STOPS: &str = "Updating stops the containers.";
pub const DOCKER_KEEPS_RUNNING: &str = "Your containers keep running.";
pub const UPDATE: &str = "Update";
pub const UPDATE_DOCKER_ASK: &str = "Update Docker?";
pub const UPDATE_DOCKER_WARNING: &str = "Running containers will stop. The engine starts again when it finishes, in a few minutes. Your images and volumes stay as they are.";
pub const UPDATING: &str = "Updating…";
pub const UPDATING_DOCKER: &str = "Updating Docker…";
pub const UPDATING_DOCKER_HINT: &str = "You can keep using your PC. Don't turn it off.";
pub const DOCKER_ENGINE: &str = "Engine";
pub const DOCKER_CLI: &str = "docker.exe";
pub const COMPOSE: &str = "Compose";
pub const BUILDX: &str = "Buildx";
/// The parts of Docker that people know by name.
pub const DOCKER_PARTS: [&str; 3] = [DOCKER_ENGINE, COMPOSE, BUILDX];
pub const DISK_SPACE: &str = "Disk space";
pub const DISK_HINT: &str = "Images, volumes and containers";
pub const LINUX: &str = "Docker in Linux";
pub const LINUX_HINT: &str = "Use docker from a WSL terminal, on projects under /home.";
pub const LINUX_DOWNLOAD: &str = "Downloads 113 MB";
pub const LINUX_ADDING: &str = "Adding docker…";
pub const LINUX_REMOVING: &str = "Removing docker…";
pub const LINUX_READY: &str = "docker and docker compose work in its terminal";
pub const LINUX_WAITING: &str = "docker works in its terminal while the engine is on";
pub const LINUX_OTHER: &str = "It has its own Docker, so Berth leaves it alone";
pub const LINUX_SYSTEMD: &str = "Berth needs systemd, which is off in this distribution";
pub const KUBERNETES: &str = "Kubernetes";
/// The one of `K3S_IMAGE`.
pub const KUBERNETES_VERSION: &str = "Kubernetes 1.37";
pub const KUBERNETES_HINT: &str =
    "A small cluster on your PC, to try your app before you deploy it.";
pub const CLUSTER_NONE: &str = "Downloads up to 200 MB. Uses about 800 MB of memory while it's on.";
pub const CLUSTER_OFF: &str = "Off. Your cluster is saved and uses no memory.";
pub const CLUSTER_WAITING: &str = "Start the engine to use it";
pub const CLUSTER_DOWNLOADING: &str = "Downloading Kubernetes…";
pub const CLUSTER_PORT: &str = "Another program is using port 6443. Close it and try again.";
pub const CLUSTER_NOT_READY: &str =
    "It didn't start in time. The logs of berth-kubernetes, in Containers, may say why.";
pub const START_CLUSTER_ASK: &str = "Turn on Kubernetes?";
pub const START_CLUSTER_HINT: &str = "It downloads up to 200 MB and uses about 800 MB of memory while it's on. Turning it off gives the memory back.";
pub const START_CLUSTER: &str = "Download and turn on";
pub const TRY_CLUSTER: &str = "Try it in a terminal";
pub const CLUSTER_COMMAND: &str = "kubectl --context berth get nodes";
pub const START_OVER: &str = "Want to start over?";
pub const DELETE_CLUSTER: &str = "Delete cluster";
pub const DELETE_CLUSTER_ASK: &str = "Delete the cluster?";
pub const DELETE_CLUSTER_HINT: &str = "Everything you deployed in it is lost, with its data. Your images, containers and volumes stay.";
pub const PULL_POLICY: &str = "imagePullPolicy: Never";
pub const OPEN_FOLDER: &str = "Open folder";
pub const SPACE_UNKNOWN: &str =
    "Volume deleted. The engine does not report how much space it freed.";

pub const CONNECTING: &str = "Connecting…";
pub const WINDOWS_MISSING: &str = "Windows directory unavailable";
pub const ACTION_FAILED: &str = "Could not send the action to Docker";
pub const CLI_MISSING: &str = "Docker CLI not found";
pub const INVALID_NAME: &str = "Invalid name or ID";
pub const DOCKER_TIMEOUT: &str = "Docker did not respond in time";
pub const RESOURCE_BUSY: &str = "is in use";
pub const HOST_ENGINE: &str = "DOCKER_HOST · Docker Engine";
pub const WINDOWS_ENGINE: &str = "Docker Engine · Windows";
pub const ENGINE_OFF: &str = "Engine stopped";
pub const ENGINE_UNAVAILABLE: &str = "Docker Engine unavailable";
pub const ENGINE_TIMEOUT: &str = "Engine not responding";
pub const EXTERNAL_ENGINE: &str = "External engine";
pub const RECONNECTING: &str = "Reconnecting…";
pub const SHRINKING: &str = "Getting the space back…";
pub const WSL_OUTDATED: &str =
    "This version of WSL cannot shrink disks. Run \"wsl --update\" and try again.";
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
/// In the order they happen.
pub const INSTALL_STEPS: [&str; 5] = [
    ALPINE_PROGRESS,
    ENGINE_PROGRESS,
    DOCKER_PROGRESS,
    CLI_PROGRESS,
    START_ENGINE,
];
pub const PIPE_TIMEOUT: &str = "Docker pipe is not responding";
pub const PIPE_BUSY: &str = "Docker pipe is busy";
pub const DAEMON_TIMEOUT: &str = "dockerd did not respond within 60 seconds";
pub const STOP_TIMEOUT: &str = "dockerd did not stop within 15 seconds";
pub const WSL_ENGINE_MISSING: &str = "WSL2 engine unavailable";
pub const POWER_START: &str = "start";
pub const POWER_STOP: &str = "stop";
pub const NO_PANIC_MESSAGE: &str = "panic without a message";
pub const TOKIO_UNAVAILABLE: &str = "Tokio unavailable";

pub fn act(action: GroupAction) -> &'static str {
    match action {
        GroupAction::Start => "Start",
        GroupAction::Stop => "Stop",
        GroupAction::Restart => "Restart",
    }
}

pub fn act_on(action: GroupAction, name: &str) -> String {
    format!("{} {name}", act(action))
}

pub fn doing(action: PendingAction) -> &'static str {
    match action {
        PendingAction::Starting => STARTING,
        PendingAction::Stopping => STOPPING,
        PendingAction::Restarting => "Restarting…",
        PendingAction::Removing => "Deleting…",
    }
}

pub fn did_not(action: PendingAction) -> &'static str {
    match action {
        PendingAction::Starting => "Did not start",
        PendingAction::Stopping => "Did not stop",
        PendingAction::Restarting => "Did not restart",
        PendingAction::Removing => "Was not deleted",
    }
}

pub fn detail(name: impl Display, what: impl Display) -> String {
    format!("{name}: {what}")
}

/// Docker's two wordings for a published port that something else holds.
pub fn is_port_conflict(message: &str) -> bool {
    ["port is already allocated", "address already in use"]
        .iter()
        .any(|text| message.contains(text))
}

pub fn status(status: &str, image: &str) -> String {
    format!("{status}, {image}")
}

pub fn running(count: usize) -> String {
    format!("{count} running")
}

pub fn running_of(running: usize, total: usize) -> String {
    format!("{running} of {total} running")
}

pub fn apps(count: usize) -> String {
    count_of(count, "app")
}

/// How many copies of an app are ready.
pub fn copies_of(ready: u32, copies: u32) -> String {
    format!("{ready} of {copies}")
}

pub fn copies_running(copies: u32) -> String {
    if copies == 1 {
        RUNNING.into()
    } else {
        format!("{copies} copies running")
    }
}

pub fn copies_starting(ready: u32, copies: u32) -> String {
    let noun = if copies == 1 { "copy" } else { "copies" };
    format!("Starting, {} {noun} ready", copies_of(ready, copies))
}

pub fn always(copies: u32) -> String {
    match copies {
        0 => NO_COPIES.into(),
        1 => "Always 1 copy".into(),
        _ => format!("Always {copies} copies"),
    }
}

/// How long a copy has been running.
pub fn up(seconds: u64) -> String {
    let (count, noun) = match seconds {
        ..60 => return "Up less than a minute".into(),
        60..3_600 => (seconds / 60, "minute"),
        3_600..86_400 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("Up {}", count_of(count as usize, noun))
}

/// What stops an app, and what to do about it.
pub fn trouble(trouble: Trouble, image: &str) -> (String, &'static str) {
    match trouble {
        Trouble::Missing => (
            format!("Can't find {image}"),
            "It isn't on your PC, and no registry has a public image with that name. Check the spelling.",
        ),
        Trouble::Offline => (
            format!("Can't download {image}"),
            "The cluster can't reach the internet. It keeps trying.",
        ),
        Trouble::Closing => (
            "It keeps closing".into(),
            "It fails soon after it starts, and Kubernetes tries again. Its logs say why.",
        ),
        Trouble::Finished => (
            "It ends right after it starts".into(),
            "Kubernetes is for apps that stay on, like a website. This one has nothing left to do and closes.",
        ),
        Trouble::Memory => (
            "It runs out of memory".into(),
            "Kubernetes closes it each time. Free some memory on your PC, or make the app use less.",
        ),
        Trouble::NoRoom => (
            "There is no room for another copy".into(),
            "The cluster needs more memory or CPU. Try with fewer copies, or delete an app.",
        ),
        Trouble::Other => ("Kubernetes can't start it".into(), ""),
    }
}

pub fn edit(name: impl Display) -> String {
    format!("Edit {name}")
}

pub fn downloads_from(registry: Option<&str>) -> String {
    let registry = registry.unwrap_or("Docker Hub");
    format!("The cluster downloads it from {registry}.")
}

pub fn app_taken(name: &str) -> String {
    format!("There is already an app called {name}.")
}

pub fn deletes_data(folder: &str) -> String {
    format!("It stops, and the data it keeps in {folder} is lost. The image stays on your PC.")
}

/// The address of an app on the PC, or the one that other apps use.
pub fn address(host: &str, port: u16) -> String {
    format!("{host}:{port}")
}

pub fn containers(count: usize) -> String {
    count_of(count, "container")
}

fn count_of(count: usize, noun: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{s}")
}

pub fn start_stopped(count: usize) -> String {
    format!("Start {count} stopped")
}

pub fn toggle_logs(name: &str, shown: bool) -> String {
    format!("{} {name} logs", if shown { HIDE } else { SHOW })
}

pub fn warnings(count: usize) -> String {
    format!("Warnings {count}")
}

pub fn errors(count: usize) -> String {
    format!("Errors {count}")
}

pub fn paused(waiting: usize, limit: usize) -> String {
    let more = if waiting >= limit { "+" } else { "" };
    format!("Paused. New lines waiting: {waiting}{more}")
}

pub fn reveal(action: &str, key: &str) -> String {
    format!("{action} {key}")
}

pub fn delete(name: impl Display) -> String {
    format!("Delete {name}")
}

pub fn run(name: impl Display) -> String {
    format!("Run {name}")
}

pub fn export(name: impl Display) -> String {
    format!("Export {name}")
}

pub fn export_ask(name: &str) -> String {
    format!("Export {name}?")
}

pub fn export_stops(users: &[&str]) -> String {
    let (verb, them) = if users.len() == 1 {
        ("is", "it")
    } else {
        ("are", "them")
    };
    format!(
        "{} {verb} using it. Berth stops {them} to make a clean copy, and starts {them} again when it finishes.",
        users.join(", ")
    )
}

/// What to say when an image or a volume arrives.
pub fn moved(job: &Transfer) -> String {
    match job {
        Transfer::Export { volume, path, .. } => {
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            format!("{volume} is in {file}")
        }
        Transfer::Pull(name) | Transfer::Import { volume: name, .. } => format!("{name} is ready"),
        Transfer::Load(name) => {
            format!("{name} is ready in Kubernetes. Use that name in your manifest.")
        }
    }
}

pub fn size_of(done: u64, total: Option<u64>) -> String {
    match total {
        None => size_text(done),
        Some(total) if total >= 1_000_000_000 => {
            let gb = |bytes| bytes as f64 / 1_000_000_000.;
            format!("{:.1} of {:.1} GB", gb(done), gb(total))
        }
        Some(total) => format!("{} of {} MB", done / 1_000_000, total / 1_000_000),
    }
}

/// `registry` is none for Docker Hub.
pub fn image_missing(registry: Option<&str>) -> String {
    let registry = registry.unwrap_or("Docker Hub");
    format!(
        "{registry} has no public image with that name. Check the spelling. If it's private, pull it from a terminal."
    )
}

pub fn port_taken(port: u16) -> String {
    format!("Another program is using port {port}. Pick a different one.")
}

pub fn name_taken(name: &str) -> String {
    format!("There is already a container called {name}.")
}

pub fn volume_taken(name: &str) -> String {
    format!("There is already a volume called {name}.")
}

pub fn deleted_on_stop(name: &str) -> String {
    format!("Docker deletes {name} when it stops, so Berth can't stop it to make a copy.")
}

pub fn not_started_again(error: impl Display) -> String {
    format!("Could not start the container again · {error}")
}

pub fn export_error(error: impl Display) -> String {
    format!("Could not export the volume · {error}")
}

pub fn import_error(error: impl Display) -> String {
    format!("Could not import the volume · {error}")
}

pub fn load_error(name: &str, error: impl Display) -> String {
    format!("Could not copy {name} to Kubernetes · {error}")
}

/// Kubernetes looks for the latest version of an image on the internet unless it is told not to.
pub fn loaded_latest(name: &str) -> String {
    format!(
        "{name} is ready in Kubernetes. Add this to your manifest, or it downloads the image again:"
    )
}

pub fn use_in_kubernetes(name: impl Display) -> String {
    format!("Use {name} in Kubernetes")
}

pub fn cluster_error(error: impl Display) -> String {
    format!("Kubernetes: {error}")
}

pub fn file_in(size: impl Display, folder: impl Display) -> String {
    format!("{size}, in {folder}")
}

pub fn copied(lines: usize) -> String {
    format!("Copied {}", count_of(lines, "line"))
}

pub fn delete_ask(name: &str) -> String {
    format!("Delete {name}?")
}

pub fn delete_count(count: usize) -> String {
    format!("Delete {count}")
}

pub fn prune_ask(count: usize, images: bool) -> String {
    let noun = if images {
        "untagged image"
    } else {
        "unused volume"
    };
    delete_ask(&count_of(count, noun))
}

pub fn disk_total(size: impl Display, count: usize, images: bool) -> String {
    let noun = if images { "image" } else { "volume" };
    format!("{size} in {}", count_of(count, noun))
}

pub fn used(size: impl Display) -> String {
    format!("{size} in use")
}

pub fn unused(size: impl Display) -> String {
    format!("{size} unused")
}

pub fn clear_cache(size: impl Display) -> String {
    format!("Clear build cache ({size})")
}

pub fn untagged(id: &str) -> String {
    format!("<none> {id}")
}

pub fn freed(size: impl Display) -> String {
    format!("Freed {size}")
}

pub fn one_at_a_time(other: &str) -> String {
    format!("One at a time. Turning it on turns {other} off.")
}

pub fn use_docker_in(name: &str) -> String {
    format!("Use docker in {name}")
}

pub fn linux_error(name: &str, error: impl Display) -> String {
    format!("Docker in {name}: {error}")
}

pub fn docker_uses(size: impl Display) -> String {
    format!("Docker uses {size} on your PC")
}

pub fn empty(size: impl Display) -> String {
    format!("{size} empty")
}

/// The engine keeps a little of what is empty, so this is only close.
pub fn get_back(size: impl Display) -> String {
    format!("Get back about {size}")
}

pub fn get_back_ask(size: impl Display) -> String {
    format!("{}?", get_back(size))
}

pub fn given_back(size: impl Display) -> String {
    format!("Windows has {size} back")
}

/// The version that is running, and how many days ago Berth looked for a newer one.
pub fn checked(days: Option<u64>) -> String {
    match days {
        None => format!("Version {NUMBER}"),
        Some(0) => format!("Version {NUMBER}, checked today"),
        Some(days) => {
            let days = count_of(days as usize, "day");
            format!("Version {NUMBER}, checked {days} ago")
        }
    }
}

pub fn update_available(tag: &str) -> String {
    format!("Berth {} is available", tag.trim_start_matches('v'))
}

pub fn update_ready(tag: &str) -> String {
    format!("Berth {} is ready", tag.trim_start_matches('v'))
}

pub fn before_installing() -> String {
    format!("You have {NUMBER}. Installing restarts Berth and stops the containers.")
}

pub fn docker_ready(version: &str) -> String {
    format!("Docker {version} is ready")
}

pub fn you_have(version: &str, effect: &str) -> String {
    format!("You have {version}. {effect}")
}

pub fn change(old: &str, new: &str) -> String {
    format!("{old} → {new}")
}

pub fn docker_update_failed(detail: impl Display) -> String {
    format!("Could not update Docker · {detail}")
}

pub fn localhost(port: u16) -> String {
    format!("http://localhost:{port}")
}

pub fn mount(target: impl Display, mode: impl Display) -> String {
    format!("{target} ({mode})")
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

pub fn open_folder_error(error: impl Display) -> String {
    format!("Could not open the Berth folder · {error}")
}

pub fn agents_error(error: impl Display) -> String {
    format!("Could not open agents.txt · {error}")
}

pub fn agent_line_error(line: usize) -> String {
    format!("agents.txt, line {line}: write it as name = agent")
}

pub fn terminal_error(error: impl Display) -> String {
    format!("Could not open the terminal · {error}")
}

pub fn open_here(agent: &str) -> String {
    format!("Open {agent} here")
}

pub fn stop_sandboxes_error(error: impl Display) -> String {
    format!("Could not stop the sandboxes · {error}")
}

pub fn sandboxes_error(error: impl Display) -> String {
    format!("Could not read the sandboxes · {error}")
}

pub fn sandbox_state(agent: &str, state: &str) -> String {
    format!("{agent} · {state}")
}

pub fn using_memory(size: impl Display) -> String {
    format!("Using {size} of memory")
}

pub fn still_using_memory(size: impl Display) -> String {
    format!("Still using {size} of memory")
}

pub fn disk_error(name: impl Display, message: impl Display) -> String {
    format!("{name} {message}")
}

pub fn terminal_title(name: impl Display) -> String {
    format!("Berth · {name}")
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

pub fn shrink_failed(detail: impl Display) -> String {
    format!("WSL could not shrink the disk · {detail}")
}

pub fn power_failed(action: impl Display, name: impl Display) -> String {
    format!("Could not {action} Docker in {name}")
}

pub fn size_text(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1_000_000_000.)
    } else {
        format!("{:.1} MB", bytes as f64 / 1_000_000.)
    }
}

pub fn cpu_percent(n: f64) -> String {
    format!("{n:.1}%")
}

pub fn install_error(step: &str, first: &str) -> String {
    format!("{}: {first}", step.trim_end_matches('…'))
}

pub const INVALID_RELEASE: &str = "Invalid Berth release or download URL";
pub const BAD_SIGNATURE: &str = "Update signature verification failed";
pub const BAD_MANIFEST: &str = "The signed manifest does not match this release";
pub const BAD_CHECKSUM: &str = "The update checksum does not match";
pub const DOWNLOAD_ERROR: &str = "Could not download the update from GitHub";
pub const NO_PREVIOUS: &str = "No previous version is available";
pub const RESTART_ERROR: &str = "Could not restart Berth";

pub const UNTRUSTED_PIPE: &str = "Untrusted docker_engine pipe owner";
