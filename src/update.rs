use std::{
    env, fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

use ed25519_compact::{PublicKey, Signature};
use serde_json::Value;

use crate::{bridge, consts::*, strings::*, timestamp};

#[derive(Default)]
pub struct Settings {
    pub auto_update: bool,
    pub last_check: u64,
    pub light: bool,
    /// The Linux distribution that uses the engine of Berth.
    pub linux: Option<String>,
}

impl Settings {
    pub fn load() -> Self {
        bridge::home()
            .ok()
            .and_then(|root| fs::read_to_string(root.join(SETTINGS_FILE)).ok())
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("auto_update", value)) => settings.auto_update = value == "1",
                Some(("last_check", value)) => {
                    settings.last_check = value.parse().unwrap_or_default()
                }
                Some(("theme", value)) => settings.light = value == "light",
                Some(("linux", name)) if !name.is_empty() => settings.linux = Some(name.to_owned()),
                _ => {}
            }
        }
        settings
    }

    pub fn due(&self, now: u64) -> bool {
        self.auto_update && now.saturating_sub(self.last_check) > UPDATE_INTERVAL
    }

    /// How long ago Berth looked for updates, unless it never did.
    pub fn days_since_check(&self) -> Option<u64> {
        let elapsed = timestamp::now().as_secs().saturating_sub(self.last_check);
        (self.last_check > 0).then_some(elapsed / 86_400)
    }

    pub fn save(&self) -> io::Result<()> {
        let root = bridge::home()?;
        fs::create_dir_all(&root)?;
        let path = root.join(SETTINGS_FILE);
        let temp = path.with_added_extension(std::process::id().to_string());
        fs::write(
            &temp,
            format!(
                "auto_update={}\nlast_check={}\ntheme={}\nlinux={}\n",
                u8::from(self.auto_update),
                self.last_check,
                if self.light { "light" } else { "dark" },
                self.linux.as_deref().unwrap_or_default()
            ),
        )?;
        fs::rename(temp, path)
    }
}

pub fn version(s: &str) -> Option<[u64; 3]> {
    let mut parts = s.split('.');
    let mut result = [0; 3];
    for number in &mut result {
        let part = parts.next()?;
        if !part.bytes().all(|b| b.is_ascii_digit()) || (part.len() > 1 && part.starts_with('0')) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(result)
}

#[derive(Clone, Debug)]
pub struct Release {
    tag: String,
    pub confirm_minor: bool,
}

impl Release {
    pub fn tag(&self) -> &str {
        &self.tag
    }

    fn url(&self, file: &str) -> String {
        format!("{RELEASE_ROOT}/{}/{file}", self.tag)
    }
}

fn release(json: &[u8], current: &str) -> io::Result<Option<Release>> {
    let invalid = || io::Error::other(INVALID_RELEASE);
    let data: Value = serde_json::from_slice(json).map_err(|_| invalid())?;
    let tag = data["tag_name"].as_str().ok_or_else(invalid)?;
    let next = tag
        .strip_prefix('v')
        .and_then(version)
        .ok_or_else(invalid)?;
    let current = version(current).ok_or_else(invalid)?;
    if next <= current {
        return Ok(None);
    }
    let release = Release {
        tag: tag.to_owned(),
        confirm_minor: current[0] == 0 && next[..2] != current[..2],
    };
    let assets = data["assets"].as_array().ok_or_else(invalid)?;
    for file in UPDATE_FILES {
        let url = release.url(file);
        let mut matches = assets.iter().filter(|a| a["name"].as_str() == Some(file));
        let asset = matches.next().ok_or_else(invalid)?;
        if matches.next().is_some() || asset["browser_download_url"].as_str() != Some(url.as_str())
        {
            return Err(invalid());
        }
    }
    Ok(Some(release))
}

// Runs on GPUI's background executor. Disable curlrc before all other options.
fn fetch(url: &str, target: Option<fs::File>) -> io::Result<Vec<u8>> {
    let mut command = Command::new(bridge::system32().join("curl.exe"));
    command.creation_flags(CREATE_NO_WINDOW).args(CURL_ARGS);
    if let Some(file) = target {
        command.arg(BINARY_LIMIT).stdout(file);
    } else {
        command.arg(METADATA_LIMIT);
    }
    let output = command.arg("--url").arg(url).output()?;
    if !output.status.success() {
        return Err(io::Error::other(DOWNLOAD_ERROR));
    }
    Ok(output.stdout)
}

pub fn check() -> io::Result<Option<Release>> {
    release(&fetch(LATEST_RELEASE, None)?, env!("CARGO_PKG_VERSION"))
}

fn verify_manifest<'a>(
    key: &PublicKey,
    data: &'a [u8],
    sig: &[u8],
    tag: &str,
) -> io::Result<&'a str> {
    let invalid = |_| io::Error::other(BAD_SIGNATURE);
    let signature = Signature::from_slice(sig).map_err(invalid)?;
    key.verify(data, &signature).map_err(invalid)?;
    let bad = || io::Error::other(BAD_MANIFEST);
    let mut lines = std::str::from_utf8(data).map_err(|_| bad())?.lines();
    if lines.next().and_then(|s| s.strip_prefix("# berth ")) != Some(tag) {
        return Err(bad());
    }
    let hash = lines
        .next()
        .and_then(|s| s.strip_suffix("  berth.exe"))
        .ok_or_else(bad)?;
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) || lines.next().is_some() {
        return Err(bad());
    }
    Ok(hash)
}

fn check_hash(path: &Path, expected: &str) -> io::Result<()> {
    let out = Command::new(bridge::system32().join("certutil.exe"))
        .creation_flags(CREATE_NO_WINDOW)
        .arg("-hashfile")
        .arg(path)
        .arg("SHA256")
        .output()?;
    if !out.status.success()
        || !bridge::certutil_hash(&String::from_utf8_lossy(&out.stdout))?
            .eq_ignore_ascii_case(expected)
    {
        return Err(io::Error::other(BAD_CHECKSUM));
    }
    Ok(())
}

pub struct Download {
    pub tag: String,
    path: PathBuf,
    hash: String,
}

impl Drop for Download {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn download(release: &Release) -> io::Result<Download> {
    let [manifest, signature, binary] = UPDATE_FILES;
    let data = fetch(&release.url(manifest), None)?;
    let sig = fetch(&release.url(signature), None)?;
    let bytes = hex::decode(UPDATE_KEY).map_err(|_| io::Error::other(BAD_SIGNATURE))?;
    let key = PublicKey::from_slice(&bytes).map_err(|_| io::Error::other(BAD_SIGNATURE))?;
    let hash = verify_manifest(&key, &data, &sig, &release.tag)?;
    let path =
        env::current_exe()?.with_added_extension(format!("{}.part", timestamp::now().as_nanos()));
    let file = fs::File::create_new(&path)?;
    let download = Download {
        tag: release.tag.clone(),
        path,
        hash: hash.to_owned(),
    };
    fetch(&release.url(binary), Some(file))?;
    check_hash(&download.path, hash)?;
    Ok(download)
}

pub fn has_previous() -> bool {
    env::current_exe().is_ok_and(|path| path.with_added_extension(PREVIOUS).is_file())
}

struct Installed {
    exe: PathBuf,
    previous: PathBuf,
    saved: PathBuf,
    rollback: bool,
}

impl Installed {
    fn replace(exe: PathBuf, update: Option<&Path>) -> io::Result<Self> {
        let previous = exe.with_added_extension(PREVIOUS);
        let saved = previous.with_added_extension(format!("{}.bak", timestamp::now().as_nanos()));
        let had_previous = previous.try_exists()?;
        if had_previous {
            if !previous.symlink_metadata()?.is_file() {
                return Err(io::Error::other(NO_PREVIOUS));
            }
            fs::rename(&previous, &saved)?;
        } else if update.is_none() {
            return Err(io::Error::other(NO_PREVIOUS));
        }
        if let Err(e) = fs::rename(&exe, &previous) {
            if had_previous {
                fs::rename(&saved, &previous)?;
            }
            return Err(e);
        }
        if let Err(e) = fs::rename(update.unwrap_or(&saved), &exe) {
            fs::rename(&previous, &exe)?;
            if had_previous {
                fs::rename(&saved, &previous)?;
            }
            return Err(e);
        }
        Ok(Self {
            exe,
            previous,
            saved,
            rollback: update.is_none(),
        })
    }

    fn undo(&self) -> io::Result<()> {
        if self.rollback {
            fs::rename(&self.exe, &self.saved)?;
        }
        fs::rename(&self.previous, &self.exe)?;
        if self.saved.try_exists()? {
            fs::rename(&self.saved, &self.previous)?;
        }
        Ok(())
    }
}

static RESTART: OnceLock<Installed> = OnceLock::new();

pub fn install(update: Option<Download>) -> io::Result<()> {
    if let Some(file) = &update {
        // The user may have left the confirmation open for a long time.
        check_hash(&file.path, &file.hash)?;
    }
    let installed = Installed::replace(
        env::current_exe()?,
        update.as_ref().map(|d| d.path.as_path()),
    )?;
    if let Err(duplicate) = RESTART.set(installed) {
        duplicate.undo()?;
        return Err(io::Error::other(RESTART_ERROR));
    }
    Ok(())
}

// Called only after the Docker worker has closed its listener and joined.
pub(crate) fn restart_if_requested() -> io::Result<()> {
    if let Some(installed) = RESTART.get() {
        if let Err(e) = Command::new(&installed.exe).spawn() {
            installed.undo()?;
            return Err(e);
        }
        if !installed.rollback {
            let _ = fs::remove_file(&installed.saved);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_compact::{KeyPair, Seed};

    #[test]
    fn signed_manifest_binds_tag_and_checksum() {
        let keys = KeyPair::from_seed(Seed::from([7; 32]));
        let hash = "ab".repeat(32);
        let data = format!("# berth v0.1.2\n{hash}  berth.exe\n");
        let sig = keys.sk.sign(data.as_bytes(), None);
        let verify = |data: &str, sig: &[u8], tag: &str| {
            verify_manifest(&keys.pk, data.as_bytes(), sig, tag).map(str::to_owned)
        };
        assert_eq!(verify(&data, sig.as_ref(), "v0.1.2").unwrap(), hash);
        let mut broken = sig.as_ref().to_vec();
        broken[0] ^= 1;
        assert_eq!(
            verify(&data, &broken, "v0.1.2").unwrap_err().to_string(),
            BAD_SIGNATURE
        );
        assert_eq!(
            verify(&data.replace("ab", "cd"), sig.as_ref(), "v0.1.2")
                .unwrap_err()
                .to_string(),
            BAD_SIGNATURE
        );
        assert_eq!(
            verify(&data, sig.as_ref(), "v0.1.3")
                .unwrap_err()
                .to_string(),
            BAD_MANIFEST
        );
        assert!(PublicKey::from_slice(&hex::decode(UPDATE_KEY).unwrap()).is_ok());
    }

    #[test]
    fn only_newer_releases_with_exact_asset_urls() {
        let json = format!(
            r#"{{"tag_name":"v0.2.0","assets":[{}]}}"#,
            UPDATE_FILES
                .map(|file| format!(
                    r#"{{"name":"{file}","browser_download_url":"{RELEASE_ROOT}/v0.2.0/{file}"}}"#
                ))
                .join(",")
        );
        let check = |data: &str, current| release(data.as_bytes(), current);
        assert!(check(&json, "0.1.10").unwrap().unwrap().confirm_minor);
        assert!(check(&json, "0.2.0").unwrap().is_none());
        assert!(check(&json, "0.10.0").unwrap().is_none());
        for bad in [
            json.replace("github.com/", "github.com.invalid/"),
            json.replace("/v0.2.0/", "/v0.1.9/"),
            json.replace("/berth.exe", "/../berth.exe"),
            json.replace("v0.2.0", "v0.2.0-beta"),
        ] {
            assert!(check(&bad, "0.1.1").is_err());
        }
    }

    #[test]
    fn automatic_check_is_opt_in_and_strictly_after_one_day() {
        assert!(!Settings::default().due(u64::MAX));
        let s = Settings::parse("auto_update=1\nlast_check=50\n");
        assert!(!s.due(49));
        assert!(!s.due(50 + UPDATE_INTERVAL));
        assert!(s.due(51 + UPDATE_INTERVAL));
    }

    #[test]
    fn dark_theme_unless_light_was_chosen() {
        assert!(!Settings::parse("auto_update=1\n").light);
        assert!(!Settings::parse("theme=dark\n").light);
        assert!(Settings::parse("theme=light\n").light);
        assert_eq!(Settings::parse("linux=\n").linux, None);
        assert_eq!(
            Settings::parse("linux=Ubuntu\n").linux.as_deref(),
            Some("Ubuntu")
        );
    }

    #[test]
    fn failed_install_and_rollback_preserve_both_versions() -> io::Result<()> {
        let dir = env::temp_dir().join(format!("berth-test-{}", timestamp::now().as_nanos()));
        fs::create_dir(&dir)?;
        let exe = dir.join("berth.exe");
        let previous = exe.with_added_extension(PREVIOUS);
        let new = dir.join("new");
        fs::write(&exe, b"current")?;
        fs::write(&previous, b"older")?;
        assert!(Installed::replace(exe.clone(), Some(&new)).is_err());
        assert_eq!(fs::read(&exe)?, b"current");
        assert_eq!(fs::read(&previous)?, b"older");
        fs::write(&new, b"abc")?;
        check_hash(
            &new,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        )?;
        assert!(check_hash(&new, &"0".repeat(64)).is_err());
        let installed = Installed::replace(exe.clone(), Some(&new))?;
        assert_eq!(fs::read(&exe)?, b"abc");
        assert_eq!(fs::read(&previous)?, b"current");
        installed.undo()?;
        assert_eq!(fs::read(&exe)?, b"current");
        assert_eq!(fs::read(&previous)?, b"older");
        let restored = Installed::replace(exe.clone(), None)?;
        assert_eq!(fs::read(&exe)?, b"older");
        assert_eq!(fs::read(&previous)?, b"current");
        restored.undo()?;
        assert_eq!(fs::read(&exe)?, b"current");
        assert_eq!(fs::read(&previous)?, b"older");
        fs::remove_file(exe)?;
        fs::remove_file(previous)?;
        fs::remove_dir(dir)
    }
}
