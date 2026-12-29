use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    ptr::null_mut,
    time::Duration,
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy, split},
    net::windows::named_pipe::{ClientOptions, NamedPipeServer, PipeMode, ServerOptions},
    process::{Child, Command},
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};

use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
        },
        GetTokenInformation, OWNER_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES,
        SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

use crate::consts::{
    ALPINE_SHA, ALPINE_URL, BUILDX_SHA, BUILDX_URL, COMPOSE_SHA, COMPOSE_URL, CREATE_NO_WINDOW,
    DOCKER_SHA, DOCKER_URL, DOCKERD, WSL_LIST_TIMEOUT, WSL_RUNNING,
};

use crate::{
    linux, requests,
    strings::{self, WSL_REQUIRED},
    update::{Settings, version},
};

pub const PIPE: &str = r"\\.\pipe\docker_engine";
pub const ENGINE: &str = "berth-engine";
const BUILDX: &str = "docker-buildx.exe";
// Without a network, the second command alone would say that everything is up to date.
const ENGINE_VERSIONS: &str = "apk update -q && apk version docker-engine containerd runc";
const ALPINE_PATH: &str =
    "export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin;";
const PROBE: &str = "grep -qi wsl2 /proc/sys/kernel/osrelease && command -v dockerd && (command -v socat || command -v python3)";
const START: &str = "systemctl start docker 2>/dev/null || service docker start";
const STOP: &str = "systemctl stop docker 2>/dev/null || service docker stop";

// A client can end its input and still wait for the answer, and wsl.exe only exits with
// its Linux process. One socat waits half a second after either end closes: it cuts the
// answer and delays every "docker run". With one process per direction, only dd decides.
// Alpine's cat would lock the output while it waits for more, so WSL could not read it.
// -u and read1 keep short requests and long-lived log frames flowing immediately.
const RELAY: &str = r#"if command -v socat >/dev/null; then
    exec 3<&0 4>&1
    exec socat UNIX-CONNECT:/var/run/docker.sock 'EXEC:sh -c \"socat -u 3 1\,shut-down 4>&- 2>/dev/null & exec dd bs=64k >&4 3<&-\",nofork'
fi
exec python3 -u -c '
import select, socket, sys
src, dst = sys.stdin.buffer, sys.stdout.buffer
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
    sock.connect("/var/run/docker.sock")
    inputs = [src, sock]
    while True:
        ready, _, _ = select.select(inputs, [], [])
        if src in ready:
            data = src.read1(65536)
            if data:
                sock.sendall(data)
            else:
                sock.shutdown(socket.SHUT_WR)
                inputs.remove(src)
        if sock in ready:
            data = sock.recv(65536)
            if not data: break
            dst.write(data)
            dst.flush()
'"#;

pub(crate) fn system32() -> &'static Path {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, sync::OnceLock};
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let mut buffer = [0u16; 260];
        // SAFETY: buffer is writable for the supplied number of UTF-16 units.
        let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        if len == 0 || len >= buffer.len() {
            return PathBuf::from(r"C:\Windows\System32");
        }
        PathBuf::from(OsString::from_wide(&buffer[..len]))
    })
}

pub(crate) fn silent(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .stdin(Stdio::null());
    cmd
}

fn docker_cli(root: &Path) -> Command {
    let mut cmd = silent(root.join("bin/docker.exe"));
    cmd.args(["--host", "npipe:////./pipe/docker_engine"]);
    cmd
}

pub(crate) fn wsl() -> Command {
    // The one in System32 only starts this one and waits, so every connection to the
    // engine would keep two processes. Older versions of WSL only have the former.
    let installed = system32()
        .ancestors()
        .last()
        .map(|drive| drive.join(r"Program Files\WSL\wsl.exe"))
        .filter(|exe| exe.is_file());
    let mut cmd = silent(installed.unwrap_or_else(|| system32().join("wsl.exe")));
    cmd.env_remove("WSL_UTF8").stderr(Stdio::null());
    cmd
}

fn wsl_script(distro: &str, script: &str) -> String {
    if distro.eq_ignore_ascii_case(ENGINE) {
        format!("{ALPINE_PATH}{script}")
    } else {
        script.to_owned()
    }
}

pub(crate) fn shell(distro: &str, script: &str) -> Command {
    let script = wsl_script(distro, script);
    let mut cmd = wsl();
    cmd.arg("-d")
        .arg(distro)
        .arg("-u")
        .arg("root")
        .arg("--exec")
        .arg("/bin/sh")
        .arg("-c")
        .arg(script)
        .stdout(Stdio::null());
    cmd
}

// wsl.exe -l -q writes UTF-16LE unless WSL_UTF8=1 (cleared in wsl()).
pub(crate) fn wsl_text(bytes: &[u8]) -> String {
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes);
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

fn distros(bytes: &[u8]) -> Vec<String> {
    let mut names: Vec<_> = wsl_text(bytes)
        .trim_start_matches('\u{feff}')
        .lines()
        .map(|s| s.trim_matches(|c: char| c.is_whitespace() || c == '\0'))
        .filter(|s| {
            !s.is_empty()
                && !s.contains(char::REPLACEMENT_CHARACTER)
                && !s
                    .to_ascii_lowercase()
                    .starts_with("docker-desktop")
                && !s.to_ascii_lowercase().starts_with("rancher-desktop")
        })
        .map(str::to_owned)
        .collect();
    names.sort_by_key(|s| !s.eq_ignore_ascii_case(ENGINE));
    names
}

fn pick(names: &[String]) -> Option<&str> {
    names
        .iter()
        .any(|s| s.eq_ignore_ascii_case(ENGINE))
        .then_some(ENGINE)
}

pub fn home() -> io::Result<PathBuf> {
    Ok(folder("LOCALAPPDATA")?.join("Berth"))
}

/// The disk of the engine, which is a file on the PC that grows and never shrinks by itself.
#[derive(Clone, Copy)]
pub struct DiskSpace {
    pub total: u64,
    /// Only known while the engine is on.
    pub used: Option<u64>,
}

impl DiskSpace {
    /// What the engine no longer uses, so the PC can have it back.
    pub fn empty(self) -> Option<u64> {
        Some(self.total.saturating_sub(self.used?))
    }
}

fn disk_size() -> io::Result<u64> {
    Ok(fs::metadata(home()?.join("wsl").join(ENGINE).join("ext4.vhdx"))?.len())
}

/// Measures the disk of the engine. Asking what is in use would turn the engine on, so `on`
/// says whether it already is. This blocks until WSL answers.
pub fn disk_space(on: bool) -> io::Result<DiskSpace> {
    let used = || {
        let mut df = shell(ENGINE, "df -kP /");
        df.stdout(Stdio::piped());
        let out = df.into_std().output().ok()?;
        used_space(&String::from_utf8_lossy(&out.stdout))
    };
    Ok(DiskSpace {
        total: disk_size()?,
        used: on.then(used).flatten(),
    })
}

/// The bytes in use, from the last line that `df -kP` prints.
fn used_space(df: &str) -> Option<u64> {
    let blocks: u64 = df.lines().last()?.split_whitespace().nth(2)?.parse().ok()?;
    blocks.checked_mul(1024)
}

fn folder(key: &str) -> io::Result<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other(strings::missing(key)))
}

pub(crate) async fn checked(cmd: &mut Command) -> io::Result<String> {
    let program = cmd.as_std().get_program().to_string_lossy().into_owned();
    timeout(Duration::from_secs(600), run(cmd))
        .await
        .map_err(|_| io::Error::other(strings::timed_out(program)))?
}

async fn run(cmd: &mut Command) -> io::Result<String> {
    let program = cmd.as_std().get_program().to_string_lossy().into_owned();
    let out = cmd
        .output()
        .await
        .map_err(|e| io::Error::other(strings::detail(program, e)))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let detail = stderr
            .lines()
            .chain(stdout.lines())
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or(strings::COMMAND_FAILED);
        return Err(io::Error::other(detail.replace('\0', "")));
    }
    Ok(stdout.into_owned())
}

fn install_error(step: &str, err: impl std::fmt::Display) -> String {
    let message = err.to_string();
    let first = message
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or(strings::UNKNOWN_ERROR);
    strings::install_error(step, first)
        .chars()
        .take(160)
        .collect()
}

fn curl() -> Command {
    let mut cmd = silent(system32().join("curl.exe"));
    cmd.arg("-fsSL")
        .arg("--retry")
        .arg("3")
        .arg("--proto")
        .arg("=https")
        .arg("--connect-timeout")
        .arg("20");
    cmd
}

pub(crate) fn certutil_hash(stdout: &str) -> io::Result<String> {
    let hash = stdout
        .lines()
        .nth(1)
        .unwrap_or_default()
        .replace(' ', "")
        .trim()
        .to_ascii_lowercase();
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::Error::other(
            strings::INVALID_HASH,
        ));
    }
    Ok(hash)
}

async fn file_hash(path: &Path) -> io::Result<String> {
    let output = checked(
        silent(system32().join("certutil.exe"))
            .arg("-hashfile")
            .arg(path)
            .arg("SHA256"),
    )
    .await?;
    certutil_hash(&output)
}

pub(crate) async fn download(url: &str, sha: &str, dest: &Path) -> io::Result<()> {
    if dest.is_file() && file_hash(dest).await? == sha {
        return Ok(());
    }
    let temp = dest.with_added_extension("part");
    if !temp.is_file() || file_hash(&temp).await? != sha {
        checked(curl().arg("-o").arg(&temp).arg(url)).await?;
        if file_hash(&temp).await? != sha {
            return Err(io::Error::other(strings::hash_mismatch(url)));
        }
    }
    fs::rename(temp, dest)
}

const SCRIPT: &str = r"
$ErrorActionPreference = 'Stop'
$bin = $env:BERTH_BIN.TrimEnd('\')
$path = [string][Environment]::GetEnvironmentVariable('Path','User')
foreach ($entry in $path.Split(';')) {
    if ($entry.Trim().Trim([char]34).TrimEnd('\') -ieq $bin) { exit 0 }
}
if ($path.Length -and !$path.EndsWith(';')) { $path += ';' }
[Environment]::SetEnvironmentVariable('Path', $path + $bin, 'User')
";

async fn add_to_path(bin: &Path) -> io::Result<()> {
    checked(
        silent(system32().join(r"WindowsPowerShell\v1.0\powershell.exe"))
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                SCRIPT,
            ])
            .env("BERTH_BIN", bin),
    )
    .await?;
    Ok(())
}

fn plugins() -> io::Result<PathBuf> {
    Ok(folder("USERPROFILE")?.join(r".docker\cli-plugins"))
}

/// A part of Docker, with the version it has and the one it can have.
#[derive(Debug, PartialEq, Eq)]
pub struct Tool {
    pub name: &'static str,
    pub have: String,
    pub new: String,
    /// Whether it is part of the engine, which has to start again to use the new version.
    pub engine: bool,
}

impl Tool {
    pub fn outdated(&self) -> bool {
        self.have != self.new
    }
}

/// Reads what `ENGINE_VERSIONS` prints, such as `runc-1.4.5-r0 < 1.6.1-r0`.
fn engine_tools(listing: &str) -> Vec<Tool> {
    // Alpine can fix a package and only change its revision, which is the part after "-r".
    let short = |version: &str| version.rsplit_once("-r").map_or(version, |(v, _)| v).to_owned();
    [
        ("docker-engine-", strings::DOCKER_ENGINE),
        ("containerd-", "containerd"),
        ("runc-", "runc"),
    ]
    .into_iter()
    .filter_map(|(package, name)| {
        let line = listing.lines().find_map(|line| line.strip_prefix(package))?;
        let mut words = line.split_whitespace();
        let have = words.next()?;
        let new = match (words.next()?, words.next()?) {
            ("<", new) => new,
            _ => have,
        };
        let same = have != new && short(have) == short(new);
        let text = |version: &str| if same { version.to_owned() } else { short(version) };
        Some(Tool {
            name,
            have: text(have),
            new: text(new),
            engine: true,
        })
    })
    .collect()
}

/// The first version in a text, such as a link or what a program says about itself.
fn find_version(text: &str) -> Option<[u64; 3]> {
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .find_map(|word| version(word.trim_matches('.')))
}

/// A program that Berth downloads for Windows.
struct CliFile {
    name: &'static str,
    path: PathBuf,
    /// What makes it say its version.
    ask: &'static str,
    url: &'static str,
    sha: &'static str,
}

impl CliFile {
    async fn version(&self) -> Option<[u64; 3]> {
        if !self.path.is_file() {
            return None;
        }
        find_version(&checked(silent(&self.path).arg(self.ask)).await.ok()?)
    }

    /// Its version, and the newer one of this Berth. The user may have put an even newer one.
    async fn versions(&self) -> Option<([u64; 3], [u64; 3])> {
        let have = self.version().await?;
        Some((have, find_version(self.url)?.max(have)))
    }
}

fn cli_files(root: &Path) -> io::Result<[CliFile; 3]> {
    let plugins = plugins()?;
    Ok([
        CliFile {
            name: strings::DOCKER_CLI,
            path: root.join("bin/docker.exe"),
            ask: "--version",
            url: DOCKER_URL,
            sha: DOCKER_SHA,
        },
        CliFile {
            name: strings::COMPOSE,
            path: plugins.join("docker-compose.exe"),
            ask: "version",
            url: COMPOSE_URL,
            sha: COMPOSE_SHA,
        },
        CliFile {
            name: strings::BUILDX,
            path: plugins.join(BUILDX),
            ask: "version",
            url: BUILDX_URL,
            sha: BUILDX_SHA,
        },
    ])
}

/// Looks for new versions of Docker. The engine has to be on, or this would turn it on.
pub async fn docker_tools() -> io::Result<Vec<Tool>> {
    let mut tools = engine_tools(&checked(&mut shell(ENGINE, ENGINE_VERSIONS)).await?);
    for file in cli_files(&home()?)? {
        if let Some((have, new)) = file.versions().await {
            tools.push(Tool {
                name: file.name,
                have: have.map(|n| n.to_string()).join("."),
                new: new.map(|n| n.to_string()).join("."),
                engine: false,
            });
        }
    }
    Ok(tools)
}

/// Puts a program in its place. Windows cannot replace one that is running, only rename it.
fn replace(new: &Path, path: &Path) -> io::Result<()> {
    let old = path.with_added_extension("old");
    let _ = fs::remove_file(&old);
    let replaced = path.is_file();
    if replaced {
        fs::rename(path, &old)?;
    }
    if let Err(error) = fs::rename(new, path) {
        if replaced {
            fs::rename(&old, path)?;
        }
        return Err(error);
    }
    let _ = fs::remove_file(old);
    Ok(())
}

/// Installs the programs that are missing and updates the ones that are old.
async fn install_cli(root: &Path) -> io::Result<()> {
    let bin = root.join("bin");
    let cache = root.join("cache");
    fs::create_dir_all(&bin)?;
    fs::create_dir_all(&cache)?;
    fs::create_dir_all(plugins()?)?;
    for file in cli_files(root)? {
        let current = file.versions().await.is_none_or(|(have, new)| have == new);
        if file.path.is_file() && current {
            continue;
        }
        if file.url != DOCKER_URL {
            let new = file.path.with_added_extension("new");
            download(file.url, file.sha, &new).await?;
            replace(&new, &file.path)?;
            continue;
        }
        let zip = cache.join(DOCKER_URL.rsplit_once('/').map_or(DOCKER_URL, |(_, name)| name));
        download(file.url, file.sha, &zip).await?;
        checked(
            silent(system32().join("tar.exe"))
                .arg("-xf")
                .arg(zip)
                .arg("-C")
                .arg(&cache)
                .args(["--strip-components", "1", "bin/docker.exe"]),
        )
        .await?;
        replace(&cache.join("docker.exe"), &file.path)?;
    }
    add_to_path(&bin).await
}

/// Berth 0.1.2 and earlier installed docker.exe without buildx.
async fn add_buildx() -> io::Result<()> {
    let root = home()?;
    if !root.join("bin/docker.exe").is_file() || plugins()?.join(BUILDX).is_file() {
        return Ok(());
    }
    install_cli(&root).await
}

async fn install_packages() -> io::Result<()> {
    const PACKAGES: &str = "docker docker-cli-compose socat";
    let probe = format!("apk info -e {PACKAGES}");
    if checked(&mut shell(ENGINE, &probe)).await.is_ok() {
        return Ok(());
    }
    let install = format!("apk update && apk add --no-cache {PACKAGES}");
    checked(&mut shell(ENGINE, &install)).await?;
    Ok(())
}

async fn alpine_tarball(cache: &Path) -> io::Result<PathBuf> {
    let tarball = cache.join(ALPINE_URL.rsplit_once('/').map_or(ALPINE_URL, |(_, name)| name));
    download(ALPINE_URL, ALPINE_SHA, &tarball).await?;
    Ok(tarball)
}

async fn ensure_wsl() -> io::Result<()> {
    match wsl().arg("--status").output().await {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(io::Error::other(WSL_REQUIRED)),
        Ok(out) if out.status.success() => Ok(()),
        Ok(_) => match wsl().args(["-l", "-q"]).output().await {
            // --status may fail while -l -q still works (empty distro list is OK).
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(io::Error::other(WSL_REQUIRED)),
            Ok(list) if list.status.success() => Ok(()),
            _ => Err(io::Error::other(WSL_REQUIRED)),
        },
        Err(_) => Err(io::Error::other(WSL_REQUIRED)),
    }
}

async fn install_engine(progress: impl Fn(&'static str)) -> Result<(), String> {
    let mut step = strings::ALPINE_PROGRESS;
    progress(step);
    let result: io::Result<()> = async {
        ensure_wsl().await?;
        let root = home()?;
        let cache = root.join("cache");
        fs::create_dir_all(&cache)?;
        // A registered but half-installed distro must offer Retry even after a restart.
        fs::write(cache.join("installing"), [])?;
        let list = timeout(Duration::from_secs(15), wsl().args(["-l", "-q"]).output())
            .await
            .map_err(|_| io::Error::other(strings::WSL_TIMEOUT))??;
        if !list.status.success() {
            return Err(io::Error::other(WSL_REQUIRED));
        }
        let names = distros(&list.stdout);
        if pick(&names).is_none() {
            let tarball = alpine_tarball(&cache).await?;
            step = strings::ENGINE_PROGRESS;
            progress(step);
            let dest = root.join("wsl").join(ENGINE);
            fs::create_dir_all(&dest)?;
            checked(
                silent(system32().join("wsl.exe"))
                    .args(["--import", ENGINE])
                    .arg(dest)
                    .arg(tarball)
                    .args(["--version", "2"]),
            )
            .await?;
        }
        step = strings::DOCKER_PROGRESS;
        progress(step);
        install_packages().await?;
        step = strings::CLI_PROGRESS;
        progress(step);
        install_cli(&root).await
    }
    .await;
    result.map_err(|err| install_error(step, err))
}

async fn relay(pipe: NamedPipeServer, mut command: Command, own_engine: bool) -> io::Result<()> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("stdin"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("stdout"))?;
    let (mut client, mut answer) = split(pipe);
    let input = async {
        // The engine may close before it reads everything. Its answer still has to arrive.
        let _ = requests::forward(&mut client, &mut stdin, own_engine).await;
        let _ = stdin.shutdown().await;
        // "docker exec -i" ends its input with an empty message, which may still be unread,
        // and waits for the answer. The pipe of a client that left reads as empty every time.
        for _ in 0..2 {
            while matches!(client.read(&mut [0; 1024]).await, Ok(1..)) {}
        }
    };
    tokio::select! {
        _ = input => {},
        _ = copy(&mut stdout, &mut answer) => {},
    }
    child.kill().await
}

// SAFETY: sid must point to a valid SID for the duration of the conversion.
unsafe fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: Windows returns a NUL-terminated string. Copy it before LocalFree.
    unsafe {
        if ConvertSidToStringSidW(sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut units = 0;
        while *text.add(units) != 0 {
            units += 1;
        }
        let sid = String::from_utf16(std::slice::from_raw_parts(text, units));
        if !LocalFree(text.cast()).is_null() {
            return Err(io::Error::last_os_error());
        }
        sid.map_err(io::Error::other)
    }
}

fn current_user_sid() -> io::Result<&'static str> {
    use std::sync::{Mutex, OnceLock};

    static SID: OnceLock<String> = OnceLock::new();
    static INIT: Mutex<()> = Mutex::new(());
    if let Some(sid) = SID.get() {
        return Ok(sid);
    }
    // Serialize fallible initialization without caching a failed token query.
    let _guard = INIT
        .lock()
        .map_err(|_| io::Error::other(strings::SID_ERROR))?;
    if let Some(sid) = SID.get() {
        return Ok(sid);
    }

    // TokenUser writes a pointer-aligned TOKEN_USER followed by the SID it references.
    const BYTES: usize = size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize;
    let mut buffer = [0usize; BYTES.div_ceil(size_of::<usize>())];
    let mut token = null_mut();
    let mut len = 0;
    // SAFETY: buffer stays alive through SID conversion.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let user = buffer.as_mut_ptr().cast::<TOKEN_USER>();
        let ok = GetTokenInformation(token, TokenUser, user.cast(), BYTES as u32, &mut len);
        let error = (ok == 0).then(io::Error::last_os_error);
        if CloseHandle(token) == 0 {
            return Err(io::Error::last_os_error());
        }
        if let Some(error) = error {
            return Err(error);
        }
        let sid = sid_string((*user).User.Sid)?;
        Ok(SID.get_or_init(|| sid))
    }
}

pub(crate) fn handle_owner_trusted(
    handle: &impl std::os::windows::io::AsRawHandle,
) -> io::Result<bool> {
    let mut owner = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: the caller retains the handle. The owner SID borrows the descriptor,
    // which we free after conversion even if the conversion fails.
    let sid = unsafe {
        let status = GetSecurityInfo(
            handle.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        );
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let sid = if owner.is_null() {
            Err(io::Error::other(strings::NO_OWNER))
        } else {
            sid_string(owner)
        };
        if !LocalFree(descriptor).is_null() {
            return Err(io::Error::last_os_error());
        }
        sid?
    };
    Ok(matches!(sid.as_str(), "S-1-5-18" | "S-1-5-32-544") || sid == current_user_sid()?)
}

fn instance(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{})\0", current_user_sid()?)
        .encode_utf16()
        .collect();
    let mut descriptor = null_mut();
    // SAFETY: sddl is NUL-terminated. Both the attributes and the descriptor
    // remain valid through CreateNamedPipeW, including on the error path.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let pipe = ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            // Docker clients can only end their input in this mode.
            .pipe_mode(PipeMode::Message)
            .create_with_security_attributes_raw(name, (&raw mut attrs).cast());
        if !LocalFree(descriptor).is_null() {
            return Err(io::Error::last_os_error());
        }
        pipe
    }
}

async fn listen(mut pipe: NamedPipeServer, distro: String, mut stop: oneshot::Receiver<()>) {
    let own_engine = distro.eq_ignore_ascii_case(ENGINE);
    let mut clients = JoinSet::new();
    loop {
        tokio::select! {
            _ = &mut stop => break,
            _ = clients.join_next(), if !clients.is_empty() => {},
            result = pipe.connect() => {
                if result.is_err() { break; }
                let Ok(next) = instance(PIPE, false) else { break };
                clients.spawn(relay(pipe, shell(&distro, RELAY), own_engine));
                pipe = next;
            }
        }
    }
    drop(pipe);
    clients.shutdown().await;
}

pub struct Bridge {
    distro: Option<String>,
    external: bool,
    context_checked: bool,
    wsl_ok: bool,
    daemon: Option<Child>,
    listener: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
}

impl Default for Bridge {
    fn default() -> Self {
        Self {
            distro: None,
            external: false,
            context_checked: false,
            wsl_ok: true,
            daemon: None,
            listener: None,
        }
    }
}

fn local_pipe(endpoint: &str) -> Option<String> {
    let name = endpoint.strip_prefix("npipe:////./pipe/")?;
    if name.is_empty() || name.contains(['/', '\\']) {
        return None;
    }
    Some(format!(r"\\.\pipe\{name}"))
}

async fn check_context() -> io::Result<()> {
    let cli = home()?.join("bin/docker.exe");
    let name = checked(silent(&cli).args(["context", "show"])).await?;
    let name = name.trim();
    if name == "default" {
        return Ok(());
    }
    let endpoint = checked(silent(&cli).args([
        "context",
        "inspect",
        name,
        "--format",
        "{{.Endpoints.docker.Host}}",
    ]))
    .await?;
    if let Some(path) = local_pipe(endpoint.trim())
        && let Err(error) = ClientOptions::new().open(path)
    {
        // Busy or inaccessible pipes may still belong to a running engine.
        if error.kind() != io::ErrorKind::NotFound {
            return Err(error);
        }
        checked(silent(&cli).args(["context", "use", "default"])).await?;
    }
    Ok(())
}

fn pipe_exists() -> bool {
    match ClientOptions::new().open(PIPE) {
        Ok(_) => true,
        Err(e) => matches!(e.raw_os_error(), Some(5 | 231)),
    }
}

async fn socket_ready() -> bool {
    let probe = shell(
        ENGINE,
        "docker -H unix:///var/run/docker.sock version --format '{{.Server.Version}}'",
    )
    .status();
    matches!(timeout(Duration::from_secs(3), probe).await, Ok(Ok(status)) if status.success())
}

impl Bridge {
    pub fn wsl_available(&self) -> bool {
        self.wsl_ok
    }

    pub fn touch_external(&mut self) {
        if self.distro.is_none() && pipe_exists() {
            self.mark_external();
        }
    }

    pub async fn discover(&mut self) -> io::Result<()> {
        self.wsl_ok = true;
        let output = match timeout(WSL_LIST_TIMEOUT, wsl().args(["-l", "-q"]).output()).await
        {
            Ok(Ok(out)) => out,
            Ok(Err(e)) if e.kind() == io::ErrorKind::NotFound => {
                self.wsl_ok = false;
                self.distro = None;
                return Ok(());
            }
            _ => return Ok(()),
        };
        if !output.status.success() {
            return Ok(());
        }
        let names = distros(&output.stdout);
        if let Some(name) = pick(&names) {
            self.distro = Some(name.to_owned());
            self.external = false;
            return Ok(());
        }
        for name in names {
            if matches!(
                timeout(Duration::from_secs(10), shell(&name, PROBE).status()).await,
                Ok(Ok(status)) if status.success()
            ) {
                self.distro = Some(name);
                self.external = false;
                return Ok(());
            }
        }
        self.distro = None;
        Ok(())
    }

    pub async fn engine_stopped(&self) -> bool {
        if !self.distro
            .as_ref()
            .is_some_and(|d| d.eq_ignore_ascii_case(ENGINE))
            || pipe_exists()
        {
            return false;
        }
        // A socket probe would start a stopped distribution. Only enter a known running one.
        let running = matches!(
            timeout(WSL_LIST_TIMEOUT, wsl().args(WSL_RUNNING).output()).await,
            Ok(Ok(out)) if out.status.success() && pick(&distros(&out.stdout)).is_some()
        );
        !running || !socket_ready().await
    }

    pub fn can_install(&self) -> bool {
        self.wsl_ok && !self.external && self.distro.is_none()
    }

    pub async fn install(&mut self, progress: impl Fn(&'static str)) -> Result<(), String> {
        if !self.can_install() || pipe_exists() {
            return Err(strings::ENGINE_EXISTS.into());
        }
        install_engine(&progress).await?;
        progress(strings::START_ENGINE);
        self.distro = Some(ENGINE.to_owned());
        let result = async {
            self.power(true).await?;
            let root = home().map_err(|e| e.to_string())?;
            timeout(
                Duration::from_secs(15),
                checked(docker_cli(&root).args(["version", "--format", "{{.Server.Version}}"])),
            )
            .await
            .map_err(|_| strings::PIPE_TIMEOUT)?
            .map_err(|e| e.to_string())?;
            fs::remove_file(root.join("cache/installing")).map_err(|e| e.to_string())
        }
        .await;
        if let Err(error) = result {
            self.close().await;
            self.distro = None;
            return Err(install_error(strings::START_ENGINE, error));
        }
        Ok(())
    }

    fn mark_external(&mut self) {
        if !self.external {
            eprintln!("Berth: external {PIPE}");
        }
        self.external = true;
    }

    pub fn distro(&self) -> Option<String> {
        if self.external {
            None
        } else {
            self.distro.clone()
        }
    }

    pub async fn ensure(&mut self) -> io::Result<()> {
        if self
            .listener
            .as_ref()
            .is_some_and(|(_, task)| !task.is_finished())
        {
            return Ok(());
        }
        self.touch_external();
        let Some(distro) = self.distro.clone() else {
            return Ok(());
        };
        // FILE_FLAG_FIRST_PIPE_INSTANCE makes ownership atomic, including races with Desktop.
        match instance(PIPE, true) {
            Ok(pipe) => {
                self.external = false;
                let (stop, rx) = oneshot::channel();
                self.listener = Some((stop, tokio::spawn(listen(pipe, distro, rx))));
                if !self.context_checked {
                    self.context_checked = true;
                    tokio::spawn(async {
                        match timeout(Duration::from_secs(5), check_context()).await {
                            Ok(Ok(())) => {}
                            Ok(Err(e)) => eprintln!("Berth: docker context: {e}"),
                            Err(_) => eprintln!("Berth: docker context timed out"),
                        }
                        if let Err(error) = add_buildx().await {
                            eprintln!("Berth: buildx: {error}");
                        }
                    });
                }
            }
            Err(e) if matches!(e.raw_os_error(), Some(5 | 231)) => {
                self.mark_external();
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    async fn stop_listener(&mut self) {
        if let Some((stop, task)) = self.listener.take() {
            let _ = stop.send(());
            let _ = task.await;
        }
    }

    async fn start_daemon(&mut self) -> Result<(), String> {
        self.ensure().await.map_err(|e| e.to_string())?;
        if self.external {
            return Err(strings::PIPE_BUSY.into());
        }
        if socket_ready().await {
            return Ok(());
        }
        // Containers that start with the engine may use the folders of a distribution. If this
        // fails, they are missing, and the interface says why once the engine is on.
        if let Some(name) = Settings::load().linux {
            let share = shell(&name, linux::SHARE_HOME).status();
            let _ = timeout(Duration::from_secs(30), share).await;
        }
        let child = shell(ENGINE, &format!("{}{DOCKERD}", linux::TAKE_HOME))
            .spawn()
            .map_err(|e| e.to_string())?;
        self.daemon = Some(child);
        let result = timeout(Duration::from_secs(60), async {
            loop {
                if let Some(child) = &mut self.daemon
                    && let Some(status) = child.try_wait().map_err(|e| e.to_string())?
                {
                    return Err(strings::daemon_exit(status));
                }
                if socket_ready().await {
                    return Ok(());
                }
                sleep(Duration::from_millis(300)).await;
            }
        })
        .await
        .unwrap_or_else(|_| Err(strings::DAEMON_TIMEOUT.into()));
        if result.is_err() {
            self.close().await;
        }
        result
    }

    async fn stop_daemon(&mut self) -> Result<(), String> {
        // Killing wsl.exe alone can leave the Linux process running. Ask dockerd
        // to terminate first, then reap the Windows child even on timeout.
        let stopped = timeout(Duration::from_secs(15), async {
            let _ = shell(ENGINE, r#"pid=$(cat /var/run/docker.pid) && [ "$(cat /proc/$pid/comm)" = dockerd ] && kill -TERM "$pid""#)
                .status().await;
            if let Some(child) = &mut self.daemon {
                let _ = child.wait().await;
            }
            while socket_ready().await {
                sleep(Duration::from_millis(250)).await;
            }
        }).await;
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill().await;
        }
        if stopped.is_err() {
            return Err(strings::STOP_TIMEOUT.into());
        }
        let _ = silent(system32().join("wsl.exe"))
            .arg("--terminate")
            .arg(ENGINE)
            .status()
            .await;
        Ok(())
    }

    pub async fn close(&mut self) {
        self.stop_listener().await;
        if self.daemon.is_some()
            && let Err(error) = self.stop_daemon().await
        {
            eprintln!("Berth: {error}");
        }
    }

    /// Gives Windows the space that the engine no longer uses, and returns how much.
    pub async fn shrink_disk(&mut self) -> Result<u64, String> {
        // Without a distribution this does nothing. Versions that cannot do it name the
        // option they do not know, in any language.
        if let Err(error) = checked(wsl().args(["--manage", "--compact"])).await
            && error.to_string().contains("--")
        {
            return Err(strings::WSL_OUTDATED.into());
        }
        let before = disk_size().unwrap_or_default();
        self.power(false).await?;
        // WSL cannot cancel this and keeps the engine locked until it ends, so do not limit it.
        let result = run(wsl().args(["--manage", ENGINE, "--compact"])).await;
        self.power(true).await?;
        result.map_err(strings::shrink_failed)?;
        Ok(before.saturating_sub(disk_size().unwrap_or(before)))
    }

    /// Updates the engine, the programs for Windows, or both. Containers only stop at the end,
    /// so they keep running if a download fails.
    pub async fn update_docker(&mut self, engine: bool, cli: bool) -> Result<(), String> {
        let update = async {
            if cli {
                // Berth looks at the versions in Windows, so those change last.
                if let Some(name) = Settings::load().linux {
                    linux::install(&name).await?;
                }
                install_cli(&home()?).await?;
            }
            if engine {
                checked(&mut shell(ENGINE, "apk upgrade --no-cache")).await?;
            }
            io::Result::Ok(())
        };
        update.await.map_err(strings::docker_update_failed)?;
        if engine {
            self.power(false).await?;
            self.power(true).await?;
        }
        Ok(())
    }

    pub async fn power(&mut self, start: bool) -> Result<(), String> {
        let name = self.distro().ok_or(strings::WSL_ENGINE_MISSING)?;
        if !start {
            self.stop_listener().await;
        }
        if name.eq_ignore_ascii_case(ENGINE) {
            return if start {
                self.start_daemon().await
            } else {
                self.stop_daemon().await
            };
        }
        let script = if start { START } else { STOP };
        let result = timeout(Duration::from_secs(60), shell(&name, script).status()).await;
        if !matches!(result, Ok(Ok(status)) if status.success()) {
            let action = if start { strings::POWER_START } else { strings::POWER_STOP };
            return Err(strings::power_failed(action, name));
        }
        if start {
            self.ensure().await.map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_how_much_of_the_disk_is_in_use() {
        let df = "Filesystem           1024-blocks    Used Available Capacity Mounted on\n\
                  /dev/sdd             1055762868 7714844 994343952   1% /\n";
        assert_eq!(used_space(df), Some(7_900_000_256));
        assert_eq!(used_space(""), None);
        assert_eq!(used_space("The distribution was not found."), None);
        let space = |used| DiskSpace { total: 12, used };
        assert_eq!(space(Some(8)).empty(), Some(4));
        assert_eq!(space(Some(13)).empty(), Some(0));
        assert_eq!(space(None).empty(), None);
    }

    #[test]
    fn reads_the_versions_of_the_engine() {
        let tool = |name, have: &str, new: &str| Tool {
            name,
            have: have.into(),
            new: new.into(),
            engine: true,
        };
        let listing = "Installed:                                Available:\n\
                       containerd-2.4.4-r0                     < 2.4.4-r1 \n\
                       docker-engine-29.4.0-r2                 < 29.10.2-r0 \n\
                       runc-1.6.1-r0                           = 1.6.1-r0 \n";
        let tools = engine_tools(listing);
        assert_eq!(
            tools,
            [
                tool(strings::DOCKER_ENGINE, "29.4.0", "29.10.2"),
                tool("containerd", "2.4.4-r0", "2.4.4-r1"),
                tool("runc", "1.6.1", "1.6.1"),
            ]
        );
        assert_eq!(tools.iter().filter(|tool| tool.outdated()).count(), 2);
        assert!(engine_tools("").is_empty());
    }

    #[test]
    fn finds_the_version_of_each_program() {
        for (text, expected) in [
            ("Docker version 29.10.2, build 1a2b3c4", [29, 10, 2]),
            ("Docker Compose version v5.8.1", [5, 8, 1]),
            ("github.com/docker/buildx v0.39.1 334b63fe2bb0f0e8", [0, 39, 1]),
        ] {
            assert_eq!(find_version(text), Some(expected));
        }
        for url in [DOCKER_URL, COMPOSE_URL, BUILDX_URL] {
            assert!(find_version(url).is_some(), "{url}");
        }
        assert_eq!(find_version("x86_64"), None);
    }

    #[test]
    fn replaces_a_program_that_is_there_or_not() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("berth-replace-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let (new, path) = (dir.join("a.exe.new"), dir.join("a.exe"));
        for text in ["first", "second"] {
            fs::write(&new, text)?;
            replace(&new, &path)?;
            assert_eq!(fs::read_to_string(&path)?, text);
        }
        assert!(replace(&new, &path).is_err());
        assert_eq!(fs::read_to_string(&path)?, "second");
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        fs::remove_dir_all(dir)
    }

    #[tokio::test]
    async fn trusts_current_users_pipe() -> io::Result<()> {
        let name = format!(r"\\.\pipe\berth-owner-test-{}", std::process::id());
        let _pipe = instance(&name, true)?;
        let client = ClientOptions::new().open(&name)?;
        assert!(handle_owner_trusted(&client)?);
        Ok(())
    }

    /// Runs `command` behind a pipe and returns what its client gets.
    async fn relayed(
        name: &str,
        command: Command,
        client: impl FnOnce(fs::File) -> io::Result<String> + Send + 'static,
    ) -> io::Result<String> {
        let name = format!(r"\\.\pipe\berth-{name}-{}", std::process::id());
        let pipe = instance(&name, true)?;
        let client = tokio::task::spawn_blocking(move || {
            client(fs::OpenOptions::new().read(true).write(true).open(name)?)
        });
        pipe.connect().await?;
        timeout(Duration::from_secs(20), relay(pipe, command, true)).await??;
        client.await?
    }

    #[tokio::test]
    async fn answers_after_the_client_ends_its_input() -> io::Result<()> {
        use std::io::{Read, Write};

        // sort.exe only answers once its input ends.
        let sort = silent(system32().join("sort.exe"));
        let answer = relayed("input-test", sort, |mut pipe| {
            pipe.write_all(b"POST /containers/a/attach HTTP/1.1\r\n\r\n")?;
            pipe.write_all(b"b\r\na\r\n")?;
            // Docker clients end their input with an empty message, right after the data.
            assert_eq!(pipe.write(&[])?, 0);
            let mut answer = String::new();
            pipe.read_to_string(&mut answer)?;
            Ok(answer)
        })
        .await?;
        assert_eq!(
            answer,
            "\r\na\r\nb\r\nPOST /containers/a/attach HTTP/1.1\r\n"
        );
        Ok(())
    }

    #[tokio::test]
    async fn stops_when_the_client_leaves() -> io::Result<()> {
        // waitfor.exe ignores its input and says nothing for a minute.
        let mut command = silent(system32().join("waitfor.exe"));
        command.args(["/t", "60", "BerthRelayTest"]);
        relayed("client-test", command, |pipe| {
            drop(pipe);
            Ok(String::new())
        })
        .await?;
        Ok(())
    }

    #[tokio::test]
    async fn pipe_dacl_only_allows_system_and_current_user() -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Security::{
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo,
                SE_KERNEL_OBJECT,
            },
            DACL_SECURITY_INFORMATION,
        };

        let name = format!(r"\\.\pipe\berth-test-{}", std::process::id());
        let pipe = instance(&name, true)?;
        let _second = instance(&name, false)?;
        let mut descriptor = null_mut();
        let mut text = null_mut();
        let mut len = 0;
        // SAFETY: pipe owns the handle throughout the query. Copy the SDDL
        // before freeing both allocations returned by Windows.
        let sddl = unsafe {
            let status = GetSecurityInfo(
                pipe.as_raw_handle(),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                &mut len,
            );
            if ok == 0 {
                let error = io::Error::last_os_error();
                LocalFree(descriptor);
                return Err(error);
            }
            let sddl = String::from_utf16(std::slice::from_raw_parts(text, len as usize));
            let free_error = (!LocalFree(descriptor).is_null()).then(io::Error::last_os_error);
            if !LocalFree(text.cast()).is_null() {
                return Err(io::Error::last_os_error());
            }
            if let Some(error) = free_error {
                return Err(error);
            }
            sddl.map_err(io::Error::other)?
        };
        let sddl = sddl.trim_end_matches('\0');
        println!("SDDL: {sddl}");
        let sid = current_user_sid()?;
        // Windows reports GA as FA and GRGW as 0x12019f for named pipes.
        // Windows prints the built-in local Administrator (RID 500) as the SDDL alias LA.
        let user = if sid.starts_with("S-1-5-21-") && sid.ends_with("-500") { "LA" } else { sid };
        assert_eq!(sddl, format!("D:P(A;;FA;;;SY)(A;;0x12019f;;;{user})"));
        Ok(())
    }

    #[test]
    fn downloads_are_pinned() {
        for (url, sha) in [
            (ALPINE_URL, ALPINE_SHA),
            (DOCKER_URL, DOCKER_SHA),
            (COMPOSE_URL, COMPOSE_SHA),
            (BUILDX_URL, BUILDX_SHA),
        ] {
            assert!(!url.contains("latest"));
            assert_eq!(sha.len(), 64);
            assert!(sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        }
    }

    #[test]
    fn certutil_parses_localized_output() {
        let hash = "81cff13ba0fd72496e347400d2757b659014fdcc9e9efefaaef54549915968db";
        let output = format!(
            "SHA256 hash of assets/berth.ico:\r\n{hash}\r\nCertUtil: -hashfile command completed successfully.\r\n"
        );
        assert_eq!(certutil_hash(&output).expect("SHA256"), hash);
        assert_eq!(
            certutil_hash(&output.to_uppercase().replace("81CF", "81 CF ")).expect("spaces"),
            hash
        );
        assert!(certutil_hash("SHA256\n123").is_err());
    }

    #[test]
    fn short_install_errors() {
        assert_eq!(
            install_error(
                "Downloading Alpine…",
                "\r\n  Download failed\n + FullyQualifiedErrorId"
            ),
            "Downloading Alpine: Download failed"
        );
        assert_eq!(install_error("Step", "🦀".repeat(200)).chars().count(), 160);
    }

    #[tokio::test]
    async fn user_path_adds_once_and_preserves_other_entries() {
        // Exercise the same comparison without accessing the user's registry.
        let script = SCRIPT
            .split_once("[Environment]::SetEnvironmentVariable")
            .expect("setter")
            .0
            .replace(
                "[Environment]::GetEnvironmentVariable('Path','User')",
                "$env:TEST_PATH",
            )
            + "[Console]::Write($path + $bin)";
        let bin = r"C:\Users\Alex Иванов\Berth\bin";
        let run = |path: &str| {
            let mut cmd = silent(system32().join(r"WindowsPowerShell\v1.0\powershell.exe"));
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .env("TEST_PATH", path)
            .env("BERTH_BIN", bin);
            cmd
        };
        let duplicate = r"D:\Tools;C:\USERS\ALEX ИВАНОВ\berth\BIN\;C:\Program Files";
        assert!(
            checked(&mut run(duplicate))
                .await
                .expect("duplicate")
                .is_empty()
        );
        let long = r"C:\Program Files\Tools;".repeat(80);
        let output = checked(&mut run(&long)).await.expect("append");
        assert!(output.starts_with(&long) && output.ends_with(r"\Berth\bin"));
    }

    #[tokio::test]
    #[ignore = "Downloads and verifies Alpine without importing a distribution"]
    async fn verify_alpine_download() -> io::Result<()> {
        let dir = PathBuf::from("target").join(format!("Alpine test {}", std::process::id()));
        fs::create_dir(&dir)?;
        let tarball = alpine_tarball(&dir).await?;
        eprintln!(
            "Creating berth-engine… verified up to import of {}",
            tarball.display()
        );
        fs::rename(&tarball, tarball.with_added_extension("part"))?;
        assert_eq!(alpine_tarball(&dir).await?, tarball);
        fs::remove_file(tarball)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn windows_icon_directory_has_required_sizes_and_valid_offsets() {
        let ico = include_bytes!("../assets/berth.ico");
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        let end = 6 + 16 * count;
        let mut sizes = Vec::new();
        for entry in ico[6..end].as_chunks::<16>().0 {
            assert_eq!(entry[0], entry[1]);
            let len = u32::from_le_bytes(entry[8..12].try_into().expect("length")) as usize;
            let offset = u32::from_le_bytes(entry[12..16].try_into().expect("offset")) as usize;
            assert!(len > 0 && offset >= end && offset + len <= ico.len());
            sizes.push(if entry[0] == 0 {
                256
            } else {
                u16::from(entry[0])
            });
        }
        assert!([16, 24, 32, 48, 64, 256].iter().all(|n| sizes.contains(n)));
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "Installs berth-engine and CLIs, changes user PATH and downloads hello-world"]
    async fn install_and_run_hello_world() -> Result<(), String> {
        let mut bridge = Bridge::default();
        bridge.install(|step| eprintln!("{step}")).await?;
        let result = async {
            let root = home()?;
            checked(docker_cli(&root).args(["run", "--rm", "hello-world"])).await?;
            checked(docker_cli(&root).args(["buildx", "version"])).await?;
            checked(docker_cli(&root).args(["compose", "version"])).await
        }
        .await;
        bridge.power(false).await?;
        assert!(!socket_ready().await);
        result.map(|_| ()).map_err(|err| err.to_string())
    }

    #[test]
    fn alpine_path_replaces_path_without_inheriting() {
        assert!(!ALPINE_PATH.contains("$PATH"));
        assert!(ALPINE_PATH.starts_with("export PATH="));
    }

    #[test]
    fn engine_scripts_prefix_alpine_path() {
        for script in [
            "apk info -e docker",
            DOCKERD,
            PROBE,
            RELAY,
            "docker -H unix:///var/run/docker.sock version",
        ] {
            let wrapped = wsl_script(ENGINE, script);
            assert!(
                wrapped.starts_with(ALPINE_PATH),
                "script should start with ALPINE_PATH: {script}"
            );
        }
        assert_eq!(wsl_script("Ubuntu", START), START);
    }

    #[test]
    fn shell_uses_wsl_exec_bin_sh() {
        let cmd = shell("Ubuntu", "true");
        let args: Vec<String> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "-d",
                "Ubuntu",
                "-u",
                "root",
                "--exec",
                "/bin/sh",
                "-c",
                "true"
            ]
        );
        let engine = shell(ENGINE, "apk info");
        let engine_args: Vec<String> = engine
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(engine_args[..7], ["-d", ENGINE, "-u", "root", "--exec", "/bin/sh", "-c"]);
        assert_eq!(engine_args[7], format!("{ALPINE_PATH}apk info"));
    }

    #[test]
    fn wsl_utf16le_keeps_unicode_and_prioritizes_berth() {
        let bytes: Vec<_> = "\u{feff}Ubuntu\r\n  \r\nDebian-🦀\r\nberth-engine\r\n\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(distros(&bytes), ["berth-engine", "Ubuntu", "Debian-🦀"]);
        assert!(distros(&[0, 0, 1]).is_empty());
    }

    #[test]
    fn distros_skip_desktop_helpers() {
        let bytes: Vec<_> =
            "Ubuntu\r\ndocker-desktop\r\ndocker-desktop-data\r\nberth-engine\r\n"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
        assert_eq!(distros(&bytes), ["berth-engine", "Ubuntu"]);
    }

    #[test]
    fn distros_utf8_is_not_utf16le() {
        // distros() only understands UTF-16LE from wsl.exe; wsl() clears WSL_UTF8.
        // UTF-8 bytes mis-decoded here must not yield real distro names.
        let names = distros(b"Ubuntu\nberth-engine\n");
        assert!(
            !names.iter().any(|n| n == "Ubuntu" || n.eq_ignore_ascii_case(ENGINE)),
            "utf-8 mistaken for utf-16le: {names:?}"
        );
    }

    #[test]
    fn wsl_clears_wsl_utf8_env() {
        let body = include_str!("bridge.rs");
        let wsl = body.split("fn wsl()").nth(1).expect("wsl").split("\nfn ").next().expect("wsl body");
        assert!(wsl.contains(r#"env_remove("WSL_UTF8")"#));
    }

    #[test]
    fn pick_selects_engine_without_probes() {
        let names = ["Ubuntu".into(), "BERTH-ENGINE".into(), "Debian".into()];
        assert_eq!(pick(&names), Some(ENGINE));
        assert_eq!(pick(&names[..1]), None);
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn context_only_checks_local_named_pipes() {
        assert_eq!(
            local_pipe("npipe:////./pipe/dockerDesktopLinuxEngine").as_deref(),
            Some(r"\\.\pipe\dockerDesktopLinuxEngine")
        );
        assert_eq!(local_pipe("npipe:////server/pipe/docker_engine"), None);
        assert_eq!(local_pipe("tcp://localhost:2375"), None);
        assert_eq!(local_pipe("npipe:////./pipe/"), None);
    }

    #[test]
    fn discover_does_not_skip_on_install_marker() {
        let body = include_str!("bridge.rs");
        let discover = body
            .split("pub async fn discover")
            .nth(1)
            .expect("discover");
        let discover = discover
            .split("\n    pub async fn")
            .next()
            .expect("discover body");
        assert!(!discover.contains("installing"));
    }

    #[test]
    fn ensure_does_not_probe_wsl_distros() {
        let body = include_str!("bridge.rs");
        let ensure = body
            .split("pub async fn ensure")
            .nth(1)
            .expect("ensure");
        let ensure = ensure
            .split("\n    pub async fn")
            .next()
            .expect("ensure body");
        assert!(!ensure.contains("discover("));
        assert!(!ensure.contains("-l"));
    }
}
