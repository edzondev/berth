pub const STANDALONE: &str = "standalone";
pub const INITIAL_RETRY: std::time::Duration = std::time::Duration::from_secs(3);
pub const MAX_RETRY: std::time::Duration = std::time::Duration::from_secs(60);
pub const WSL_RUNNING: [&str; 3] = ["-l", "--running", "-q"];
pub const WSL_LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const LATEST_RELEASE: &str = "https://api.github.com/repos/edzondev/berth/releases/latest";
pub const RELEASE_ROOT: &str = "https://github.com/edzondev/berth/releases/download";
pub const UPDATE_KEY: &str = include_str!("../assets/update-public-key.hex");
pub const UPDATE_FILES: [&str; 3] = ["checksums.txt", "checksums.txt.sig", "berth.exe"];
pub const SETTINGS_FILE: &str = "settings.txt";
pub const AGENTS_FILE: &str = "agents.txt";
/// With less empty space than this, it is not worth it to stop the engine to get it back.
pub const WORTH_SHRINKING: u64 = 1_000_000_000;
/// What `sbx ls --json` said the last time.
pub const SANDBOXES_FILE: &str = "sandboxes.json";
/// How often Berth looks at the sandboxes that are on screen.
pub const SANDBOXES_PERIOD: std::time::Duration = std::time::Duration::from_secs(10);
/// Without these flags, `sbx` gives a sandbox every CPU and 50 % of the memory.
pub const SANDBOX_CPUS: &str = "2";
pub const SANDBOX_MEMORY: &str = "4g";
pub const PREVIOUS: &str = "previous";
pub const UPDATE_INTERVAL: u64 = 24 * 60 * 60;
pub const CURL_ARGS: &[&str] = &[
    "--disable", "--fail", "--silent", "--show-error", "--location",
    "--proto", "=https", "--proto-redir", "=https", "--max-redirs", "5",
    "--connect-timeout", "15", "--max-time", "180", "--max-filesize",
];
pub const METADATA_LIMIT: &str = "1048576";
pub const BINARY_LIMIT: &str = "134217728";

pub const PIPE_BUSY_RETRY: std::time::Duration = std::time::Duration::from_millis(50);
pub const ENGINE_HOST: &str = "npipe:////./pipe/docker_engine";
// Each connection to Berth's engine keeps a wsl.exe alive. Two are enough to read
// the stats of dozens of containers, even if one of them does not answer.
pub const ENGINE_POOL_SIZE: usize = 2;
pub const POOL_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
pub const ENGINE_TIMEOUT_SECS: u64 = 120;

// By default the build cache can take 80 % of the disk, and logs have no limit. Without a
// maximum, the space reserved for the cache is its limit.
// WSL only mounts the fixed drives that it finds when it starts, and leaves the folders of
// earlier ones. For any other drive, the engine would create the folder inside its own disk, so
// /mnt itself is read-only. The drives are not.
// The second socket is for another distribution. Only root can reach it until the user turns
// that on. Docker does not start if daemon.json also has sockets.
// With WSL's default network, the way out of the virtual machine is Windows itself.
pub const DOCKERD: &str = r#"[ -s /etc/docker/daemon.json ] || {
    mkdir -p /etc/docker
    echo '{
  "log-driver": "json-file",
  "log-opts": { "max-size": "10m", "max-file": "3" },
  "builder": { "gc": { "defaultReservedSpace": "20GB" } }
}' > /etc/docker/daemon.json
}
rmdir /mnt/?
mount -o rbind /mnt /mnt && mount -o remount,ro,bind /mnt
mkdir -p /mnt/wsl/berth && chmod 700 /mnt/wsl/berth &&
    ! grep -q '"hosts"' /etc/docker/daemon.json &&
    set -- -H unix:///var/run/docker.sock -H unix:///mnt/wsl/berth/docker.sock
[ "$(wslinfo --networking-mode)" = nat ] &&
    host=$(ip route show default | awk '{ print $3; exit }')
exec /usr/bin/dockerd --ip 127.0.0.1 ${host:+--host-gateway-ip "$host"} "$@""#;

// FILETIME counts 100 ns intervals since 1601-01-01 UTC.
pub const UNIX_EPOCH_TICKS: i128 = 116_444_736_000_000_000;
pub const NS_PER_TICK: i128 = 100;
pub const NS_PER_MS: i64 = 1_000_000;
pub const TICKS_PER_MINUTE: i128 = 600_000_000;
pub const UTC_PATTERN: &[u8] = b"0000-00-00T00:00:00";

pub const SECRET_ENV_PARTS: &[&str] = &[
    "PASSWORD", "SECRET", "TOKEN", "KEY", "PASSWD", "CREDENTIAL", "AUTH", "DSN", "CONN",
];

pub const ALPINE_URL: &str = "https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/alpine-minirootfs-3.25.0-x86_64.tar.gz";
pub const ALPINE_SHA: &str = "2ca566adec81d9e0002c2a50366c3a139236bfc9b5763165fd02809613bab568";

pub const DOCKER_URL: &str = "https://download.docker.com/win/static/stable/x86_64/docker-cli_29.10.2.zip";
pub const DOCKER_SHA: &str = "2900a025f479acbfed0ccfe5ef219ada8a8ee166d204e773bafa06c2ccb4a1bf";

pub const COMPOSE_URL: &str = "https://github.com/docker/compose/releases/download/v5.8.1/docker-compose-windows-x86_64.exe";
pub const COMPOSE_SHA: &str = "7a0e8c884521adfb5dbf7c6250f89172cd7f5cb68ce284c401cc3fe1a116f988";

// Docker's checksums.txt leaves out the Windows build. Without its signature, this file
// matches the SHA-256 in its provenance.json.
pub const BUILDX_URL: &str = "https://github.com/docker/buildx/releases/download/v0.39.1/buildx-v0.39.1.windows-amd64.exe";
pub const BUILDX_SHA: &str = "4a665d2c71f6f87a42313cb8847b8e834e2dfb1626a1b57fcdbaacf41a6c8387";

// The same versions, for the Linux distribution that uses the engine.
pub const LINUX_DOCKER_URL: &str = "https://download.docker.com/linux/static/stable/x86_64/docker-cli_29.10.2.tgz";
pub const LINUX_DOCKER_SHA: &str = "dad5400a24569ff4c5e2c37365016d1e77923fbcd28889af17016c5789c529f4";
pub const LINUX_COMPOSE_URL: &str = "https://github.com/docker/compose/releases/download/v5.8.1/docker-compose-linux-x86_64";
pub const LINUX_COMPOSE_SHA: &str = "cf2713394ca63900da5d00e0be12045634cea93a504e1ab2f2ae24eed7f2d359";
pub const LINUX_BUILDX_URL: &str = "https://github.com/docker/buildx/releases/download/v0.39.1/buildx-v0.39.1.linux-amd64";
pub const LINUX_BUILDX_SHA: &str = "903090816da68f8bc1a2ff5346dd163a5adacfce4548d003c75df42cd47a9bf4";

/// Kubernetes in a container. The digest is the one that Berth was tested with.
pub const K3S_IMAGE: &str = "rancher/k3s:v1.37.4-k3s1";
pub const K3S_DIGEST: &str = "sha256:fdee30361cdd856a419307bf058cc6e78b9e1b0ba5ff885daee203e79e787ada";
pub const KUBECTL_DOCS: &str = "https://kubernetes.io/docs/reference/kubectl/";
pub const COMPOSE_DOCS: &str = "https://docs.docker.com/compose/";
pub const KUBECTL_URL: &str = "https://dl.k8s.io/release/v1.38.0/bin/windows/amd64/kubectl.exe";
pub const KUBECTL_SHA: &str = "c3e0e4e867cb37aa0e84cb40d7a371701381d9d456798d5fa723dc3b440fbd63";
