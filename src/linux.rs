//! Docker in another Linux distribution, such as Ubuntu, with the engine of Berth.
//!
//! Every distribution sees `/mnt/wsl`, so that is where the engine leaves its socket and gets
//! the `/home` of the other one. Nothing there lasts, so this happens again with each start.

use std::{fs, io, time::Duration};

use tokio::{runtime::Builder, time::timeout};

use crate::{
    bridge::{ENGINE, checked, download, home, shell, wsl, wsl_text},
    consts::{
        LINUX_BUILDX_SHA, LINUX_BUILDX_URL, LINUX_COMPOSE_SHA, LINUX_COMPOSE_URL, LINUX_DOCKER_SHA,
        LINUX_DOCKER_URL,
    },
    strings,
};

// The PATH of a distribution also has the programs of Windows.
const PROBE: &str = r#"PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/snap/bin
for tool in docker dockerd; do
    path=$(command -v $tool) || continue
    [ "$(readlink -f "$path")" = /opt/berth/docker ] || { echo other; exit; }
    echo ready; exit
done
[ -d /run/systemd/system ] || echo no-systemd"#;

// Clients look for the engine in /run, which is empty each time a distribution starts. The
// link to docker goes last, because it says that everything else is there.
const LINK: &str = "set -e
mkdir -p /usr/local/bin /usr/local/lib/docker/cli-plugins /etc/tmpfiles.d
ln -sf /opt/berth/docker-compose /opt/berth/docker-buildx /usr/local/lib/docker/cli-plugins/
echo 'L+ /run/docker.sock - - - - /mnt/wsl/berth/docker.sock' > /etc/tmpfiles.d/berth.conf
ln -sf /mnt/wsl/berth/docker.sock /run/docker.sock
ln -sf /opt/berth/docker /usr/local/bin/docker";

const UNLINK: &str = r#"cd /usr/local/lib/docker/cli-plugins
for link in /usr/local/bin/docker docker-compose docker-buildx /run/docker.sock; do
    case "$(readlink $link)" in /opt/berth/*|/mnt/wsl/berth/*) rm $link ;; esac
done
rm -rf /opt/berth /etc/tmpfiles.d/berth.conf"#;

/// Leaves the folders of a distribution where the engine can see them.
pub const SHARE_HOME: &str = "set -e
mountpoint -q /mnt/wsl
mkdir -p /mnt/wsl/berth/home
mountpoint -q /mnt/wsl/berth/home || mount -o bind /home /mnt/wsl/berth/home";

/// Runs in the engine, which keeps those folders in its own `/home`. They only stay in the
/// shared one for a moment, because every distribution can see it.
pub const TAKE_HOME: &str = "if mountpoint -q /mnt/wsl/berth/home; then
    mountpoint -q /home || mount -o bind /mnt/wsl/berth/home /home
    while umount -l /mnt/wsl/berth/home 2>/dev/null; do :; done
    rmdir /mnt/wsl/berth/home
fi
";

// The engine leaves its socket in a folder that only root can open until now.
const OPEN: &str = "mountpoint -q /home || exit
chown $uid:0 /mnt/wsl/berth/docker.sock && chmod 755 /mnt/wsl/berth";
const CLOSE: &str = "umount -l /home; chmod 700 /mnt/wsl/berth";

/// Waits for `work` in this thread.
pub fn wait<T>(work: impl Future<Output = io::Result<T>>) -> io::Result<T> {
    Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(work)
}

/// The distributions that can use the engine. Asking for them does not start any.
pub async fn list() -> io::Result<Vec<String>> {
    let out = timeout(Duration::from_secs(10), wsl().args(["-l", "-v"]).output())
        .await
        .map_err(|_| io::Error::other(strings::WSL_TIMEOUT))??;
    if !out.status.success() {
        return Err(io::Error::other(strings::COMMAND_FAILED));
    }
    Ok(parse(&wsl_text(&out.stdout)))
}

/// Reads `wsl -l -v`, whose heading and states depend on the language of Windows.
fn parse(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().filter(|word| *word != "*");
            let name = words.next()?;
            let lower = name.to_ascii_lowercase();
            let other = lower != ENGINE
                && !lower.starts_with("docker-desktop")
                && !lower.starts_with("rancher-desktop");
            (other && words.next_back() == Some("2")).then(|| name.to_owned())
        })
        .collect()
}

/// Changes which distribution uses the engine, or returns why the new one cannot. `on` says
/// whether the engine is on.
pub async fn change(
    old: Option<&str>,
    new: Option<&str>,
    on: bool,
) -> io::Result<Option<&'static str>> {
    if let Some(new) = new {
        match add(new).await {
            Ok(None) => {}
            Err(error) => {
                let _ = remove(new).await;
                return Err(error);
            }
            refused => return refused,
        }
    }
    if let Some(old) = old {
        if on {
            let _ = shell(ENGINE, CLOSE).status().await;
        }
        remove(old).await?;
    }
    Ok(None)
}

/// Puts Docker's command line in a distribution, or returns why it cannot be there.
async fn add(name: &str) -> io::Result<Option<&'static str>> {
    match checked(&mut shell(name, PROBE)).await?.trim() {
        "other" => return Ok(Some(strings::LINUX_OTHER)),
        "no-systemd" => return Ok(Some(strings::LINUX_SYSTEMD)),
        "ready" => return Ok(None),
        _ => {}
    }
    install(name).await?;
    Ok(None)
}

/// Downloads Docker's command line into a distribution, over what Berth left there before.
pub async fn install(name: &str) -> io::Result<()> {
    let cache = home()?.join("cache");
    fs::create_dir_all(&cache)?;
    for (url, sha, unpack, program) in [
        (
            LINUX_DOCKER_URL,
            LINUX_DOCKER_SHA,
            "tar -xzOf - bin/docker",
            "docker",
        ),
        (
            LINUX_COMPOSE_URL,
            LINUX_COMPOSE_SHA,
            "cat",
            "docker-compose",
        ),
        (LINUX_BUILDX_URL, LINUX_BUILDX_SHA, "cat", "docker-buildx"),
    ] {
        let file = cache.join(url.rsplit_once('/').map_or(url, |(_, name)| name));
        download(url, sha, &file).await?;
        // The file arrives through the input, because a distribution may not see the drives of
        // Windows. A program that is running can be replaced, but not written to.
        let put = format!(
            "set -e; mkdir -p /opt/berth; cd /opt/berth
{unpack} > new; chmod 755 new; mv new {program}"
        );
        checked(shell(name, &put).stdin(fs::File::open(&file)?)).await?;
        fs::remove_file(file)?;
    }
    checked(&mut shell(name, LINK)).await?;
    Ok(())
}

/// Takes out what `add` put in a distribution.
async fn remove(name: &str) -> io::Result<()> {
    checked(&mut shell(name, UNLINK)).await?;
    Ok(())
}

/// Connects a distribution to the engine, which has to be on.
pub async fn share(name: &str) -> io::Result<()> {
    checked(&mut shell(name, SHARE_HOME)).await?;
    let uid = checked(wsl().args(["-d", name, "--exec", "id", "-u"])).await?;
    let uid: u32 = uid.trim().parse().map_err(io::Error::other)?;
    checked(&mut shell(ENGINE, &format!("{TAKE_HOME}uid={uid}; {OPEN}"))).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_distributions_that_can_use_the_engine() {
        let list = "  NOMBRE            ESTADO          VERSIÓN\r\n\
                    * Ubuntu            En ejecución    2\r\n  \
                      berth-engine      Running         2\r\n  \
                      docker-desktop    Stopped         2\r\n  \
                      Old               Stopped         1\r\n  \
                      Debian            Detenido        2\r\n\r\n";
        assert_eq!(parse(list), ["Ubuntu", "Debian"]);
        assert!(parse("").is_empty());
    }
}
