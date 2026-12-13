use std::{
    io,
    pin::Pin,
    process::Stdio,
    task::{Context, Poll, ready},
    time::Duration,
};

use tokio::{
    io::{AsyncRead, ReadBuf, copy_bidirectional, join, split},
    net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions},
    process::Command,
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::timeout,
};

const PIPE: &str = r"\\.\pipe\docker_engine";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PROBE: &str = "grep -qi wsl2 /proc/sys/kernel/osrelease && command -v dockerd && (command -v socat || command -v python3)";
const START: &str = "systemctl start docker 2>/dev/null || service docker start";
const STOP: &str = "systemctl stop docker 2>/dev/null || service docker stop";

// -u and read1 keep short requests and long-lived log frames flowing immediately.
const RELAY: &str = r#"if command -v socat >/dev/null; then
    exec socat STDIO UNIX-CONNECT:/var/run/docker.sock
fi
exec python3 -u -c '
import select, socket, sys
src, dst = sys.stdin.buffer, sys.stdout.buffer
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
    sock.connect("/var/run/docker.sock")
    while True:
        ready, _, _ = select.select([src, sock], [], [])
        if src in ready:
            data = src.read1(65536)
            if not data: break
            sock.sendall(data)
        if sock in ready:
            data = sock.recv(65536)
            if not data: break
            dst.write(data)
            dst.flush()
'"#;

fn wsl() -> Command {
    let mut cmd = Command::new("wsl.exe");
    cmd.creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

fn shell(distro: &str, script: &str) -> Command {
    let mut cmd = wsl();
    cmd.args(["-d", distro, "-u", "root", "--", "sh", "-c", script])
        .stdout(Stdio::null());
    cmd
}

fn distros(bytes: &[u8]) -> Vec<String> {
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes);
    let text: String = char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    let mut names: Vec<_> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(|s| s.trim_matches(|c: char| c.is_whitespace() || c == '\0'))
        .filter(|s| !s.is_empty() && !s.contains(char::REPLACEMENT_CHARACTER))
        .map(str::to_owned)
        .collect();
    names.sort_by_key(|s| !s.eq_ignore_ascii_case("berth-engine"));
    names
}

async fn discover() -> Option<String> {
    let output = timeout(Duration::from_secs(10), wsl().args(["-l", "-q"]).output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    for name in distros(&output.stdout) {
        if matches!(timeout(Duration::from_secs(10), shell(&name, PROBE).status()).await, Ok(Ok(status)) if status.success())
        {
            return Some(name);
        }
    }
    None
}

// Neither a Windows pipe nor Tokio's ChildStdin supports half-close. End the
// whole copy on the first EOF, including when a client abandons a log stream.
struct EndOnEof<R>(R);

impl<R: AsyncRead + Unpin> AsyncRead for EndOnEof<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.remaining();
        ready!(Pin::new(&mut self.0).poll_read(cx, buf))?;
        if before != 0 && before == buf.remaining() {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        Poll::Ready(Ok(()))
    }
}

async fn relay(pipe: NamedPipeServer, distro: String) -> io::Result<()> {
    let mut child = shell(&distro, RELAY)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("stdin"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("stdout"))?;
    let (read, write) = split(pipe);
    let mut client = join(EndOnEof(read), write);
    let mut socket = join(EndOnEof(stdout), stdin);
    let _ = copy_bidirectional(&mut client, &mut socket).await;
    drop(socket);
    child.kill().await
}

fn instance(first: bool) -> io::Result<NamedPipeServer> {
    ServerOptions::new()
        .first_pipe_instance(first)
        .reject_remote_clients(true)
        .create(PIPE)
}

async fn listen(mut pipe: NamedPipeServer, distro: String, mut stop: oneshot::Receiver<()>) {
    let mut clients = JoinSet::new();
    loop {
        tokio::select! {
            _ = &mut stop => break,
            _ = clients.join_next(), if !clients.is_empty() => {},
            result = pipe.connect() => {
                if result.is_err() { break; }
                let Ok(next) = instance(false) else { break };
                clients.spawn(relay(pipe, distro.clone()));
                pipe = next;
            }
        }
    }
    drop(pipe);
    clients.shutdown().await;
}

#[derive(Default)]
pub struct Bridge {
    distro: Option<String>,
    external: bool,
    listener: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
}

impl Bridge {
    fn mark_external(&mut self) {
        if !self.external {
            eprintln!("Berth: {PIPE} externo");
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
        if self.distro.is_none() {
            // Don't boot WSL distributions when Desktop already provides the pipe.
            if ClientOptions::new().open(PIPE).is_ok() {
                self.mark_external();
                return Ok(());
            }
            self.distro = discover().await;
        }
        let Some(distro) = self.distro.clone() else {
            return Ok(());
        };
        // FILE_FLAG_FIRST_PIPE_INSTANCE makes ownership atomic, including races with Desktop.
        match instance(true) {
            Ok(pipe) => {
                self.external = false;
                let (stop, rx) = oneshot::channel();
                self.listener = Some((stop, tokio::spawn(listen(pipe, distro, rx))));
            }
            Err(e) if matches!(e.raw_os_error(), Some(5 | 231)) => {
                self.mark_external();
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    pub async fn close(&mut self) {
        if let Some((stop, task)) = self.listener.take() {
            let _ = stop.send(());
            let _ = task.await;
        }
    }

    pub async fn power(&mut self, start: bool) -> Result<(), String> {
        let name = self.distro().ok_or("Motor WSL2 no disponible")?;
        if !start {
            self.close().await;
        }
        let script = if start { START } else { STOP };
        let result = timeout(Duration::from_secs(60), shell(&name, script).status()).await;
        if !matches!(result, Ok(Ok(status)) if status.success()) {
            let action = if start { "encender" } else { "apagar" };
            return Err(format!("No se pudo {action} Docker en {name}"));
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
    fn wsl_utf16le_keeps_unicode_and_prioritizes_berth() {
        let bytes: Vec<_> = "\u{feff}Ubuntu\r\n  \r\nDebian-🦀\r\nberth-engine\r\n\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(distros(&bytes), ["berth-engine", "Ubuntu", "Debian-🦀"]);
        assert!(distros(&[0, 0, 1]).is_empty());
    }
}
