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
