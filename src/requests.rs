//! The engine runs in Linux. This adapts what Windows clients send it.

use std::io::{self, Write};

use httparse::{EMPTY_HEADER, Status, parse_chunk_size};
use serde_json::{Map, Value, json};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
    copy, copy_buf,
};

#[derive(Clone, Copy)]
enum Body {
    Length(u64),
    Chunked,
}

enum Request {
    Create(Body),
    Exec,
    Other(Body),
}

const HOST: &str = "host.docker.internal";

/// Copies requests until the client ends its input. Only the creation of containers changes.
/// Berth's own engine also lets them reach Windows as `host.docker.internal`.
pub async fn forward(
    client: impl AsyncRead + Unpin,
    engine: &mut (impl AsyncWrite + Unpin),
    own_engine: bool,
) -> io::Result<()> {
    let mut client = BufReader::new(client);
    loop {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            if client.read_until(b'\n', &mut head).await? == 0 {
                return engine.write_all(&head).await;
            }
        }
        match parse(&head) {
            Some(Request::Create(body)) => {
                let start = head.len();
                copy_body(&mut client, body, &mut head).await?;
                let adapted = adapt(&head[..start], &head[start..], body, own_engine);
                engine.write_all(adapted.as_ref().unwrap_or(&head)).await?;
            }
            Some(Request::Exec) => {
                // If the engine refuses it, the client must not reuse a connection that is
                // no longer read here.
                head.truncate(head.len() - 2);
                head.extend_from_slice(b"Connection: close\r\n\r\n");
                engine.write_all(&head).await?;
                break;
            }
            Some(Request::Other(body)) => {
                engine.write_all(&head).await?;
                copy_body(&mut client, body, engine).await?;
            }
            None => {
                engine.write_all(&head).await?;
                break;
            }
        }
    }
    // The empty message that ends the input can only be read once. If the engine is still
    // taking the data, copy_buf forgets that it ended and reads again.
    copy(&mut client, engine).await?;
    Ok(())
}

/// None if what follows is not HTTP: attaching to a container and BuildKit take over the
/// connection, as "docker exec" does.
fn parse(head: &[u8]) -> Option<Request> {
    let mut headers = [EMPTY_HEADER; 100];
    let mut request = httparse::Request::new(&mut headers);
    request.parse(head).ok()?;
    let path = request.path?.split('?').next()?;
    let post = request.method? == "POST";
    // Some clients do not send an Upgrade header for these two.
    if post && path.ends_with("/attach") {
        return None;
    }
    if post && path.contains("/exec/") && path.ends_with("/start") {
        return Some(Request::Exec);
    }
    let header = |name| {
        let mut headers = request.headers.iter();
        headers.find(|header| header.name.eq_ignore_ascii_case(name))
    };
    let body = if header("Upgrade").is_some() {
        return None;
    } else if header("Transfer-Encoding").is_some() {
        Body::Chunked
    } else if let Some(length) = header("Content-Length") {
        Body::Length(str::from_utf8(length.value).ok()?.parse().ok()?)
    } else {
        Body::Length(0)
    };
    Some(if post && path.ends_with("/containers/create") {
        Request::Create(body)
    } else {
        Request::Other(body)
    })
}

async fn copy_exact(
    client: &mut (impl AsyncBufRead + Unpin),
    length: u64,
    out: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    if copy_buf(&mut client.take(length), out).await? < length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

/// Copies a body as it comes, with the sizes of its chunks.
async fn copy_body(
    client: &mut (impl AsyncBufRead + Unpin),
    body: Body,
    out: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    if let Body::Length(length) = body {
        return copy_exact(client, length, out).await;
    }
    let mut line = Vec::new();
    loop {
        line.clear();
        client.read_until(b'\n', &mut line).await?;
        let Ok(Status::Complete((_, size))) = parse_chunk_size(&line) else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        out.write_all(&line).await?;
        if size == 0 {
            break;
        }
        // Each chunk ends with a line break.
        copy_exact(client, size.saturating_add(2), out).await?;
    }
    // Trailers, up to an empty line.
    while line != b"\r\n" {
        line.clear();
        if client.read_until(b'\n', &mut line).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        out.write_all(&line).await?;
    }
    Ok(())
}

fn dechunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut data = Vec::with_capacity(body.len());
    while let Status::Complete((start, size)) = parse_chunk_size(body).ok()? {
        if size == 0 {
            return Some(data);
        }
        let end = start + usize::try_from(size).ok()?;
        data.extend_from_slice(body.get(start..end)?);
        body = body.get(end + 2..)?;
    }
    None
}

/// The request to create a container, as the engine expects it. None if it is not valid.
fn adapt(head: &[u8], body: &[u8], kind: Body, own_engine: bool) -> Option<Vec<u8>> {
    let mut config: Value = match kind {
        Body::Length(_) => serde_json::from_slice(body).ok()?,
        Body::Chunked => serde_json::from_slice(&dechunk(body)?).ok()?,
    };
    let host = entry(config.as_object_mut()?, "HostConfig", json!({})).as_object_mut()?;
    share_folders(host);
    if own_engine {
        name_windows(host);
    }
    let body = serde_json::to_vec(&config).ok()?;
    let mut request = Vec::with_capacity(head.len() + body.len());
    for line in head.split_inclusive(|&byte| byte == b'\n') {
        let name = line.split(|&byte| byte == b':').next()?;
        if line != b"\r\n"
            && !name.eq_ignore_ascii_case(b"Content-Length")
            && !name.eq_ignore_ascii_case(b"Transfer-Encoding")
        {
            request.extend_from_slice(line);
        }
    }
    write!(request, "Content-Length: {}\r\n\r\n", body.len()).ok()?;
    request.extend(body);
    Some(request)
}

fn share_folders(host: &mut Map<String, Value>) {
    for bind in items(host, "Binds") {
        if let Some(shared) = bind.as_str().and_then(linux_bind) {
            *bind = shared.into();
        }
    }
    for mount in items(host, "Mounts") {
        if mount["Type"] == "bind"
            && let Some(shared) = mount["Source"].as_str().and_then(linux_path)
        {
            mount["Source"] = shared.into();
        }
    }
}

fn name_windows(host: &mut Map<String, Value>) {
    // The engine rejects names for a container that uses the network of another one.
    let shares_network = host
        .get("NetworkMode")
        .and_then(Value::as_str)
        .is_some_and(|mode| mode.starts_with("container:"));
    let named = items(host, "ExtraHosts")
        .any(|name| name.as_str().is_some_and(|name| name.starts_with(HOST)));
    if shares_network || named {
        return;
    }
    if let Some(names) = entry(host, "ExtraHosts", json!([])).as_array_mut() {
        names.push(format!("{HOST}:host-gateway").into());
    }
}

/// The engine reads null as absent.
fn entry<'a>(object: &'a mut Map<String, Value>, key: &str, empty: Value) -> &'a mut Value {
    let value = object.entry(key).or_insert(Value::Null);
    if value.is_null() {
        *value = empty;
    }
    value
}

fn items<'a>(host: &'a mut Map<String, Value>, key: &str) -> impl Iterator<Item = &'a mut Value> {
    let items = host.get_mut(key).and_then(Value::as_array_mut);
    items.into_iter().flatten()
}

/// `C:\code:/app:ro` splits at every colon in the engine. Only the first one is Windows'.
fn linux_bind(bind: &str) -> Option<String> {
    let end = 2 + bind.get(2..)?.find(':')?;
    Some(linux_path(&bind[..end])? + &bind[end..])
}

/// WSL mounts `C:\` in `/mnt/c`. Volumes have at least two characters, so `c:` is a drive.
fn linux_path(path: &str) -> Option<String> {
    let [drive @ (b'a'..=b'z' | b'A'..=b'Z'), b':', b'\\' | b'/', ..] = path.as_bytes() else {
        return None;
    };
    let drive = char::from(drive.to_ascii_lowercase());
    Some(format!("/mnt/{drive}{}", path[2..].replace('\\', "/")))
}

#[cfg(test)]
mod tests {
    use std::{
        pin::Pin,
        task::{Context, Poll},
        time::Duration,
    };

    use tokio::{
        io::{BufWriter, ReadBuf, duplex},
        time::timeout,
        try_join,
    };

    use super::*;

    const CREATE: &str = "POST /containers/create HTTP/1.1\r\nContent-Length: 40\r\n\r\n\
        {\"HostConfig\":{\"Binds\":[\"C:\\\\a:/a:ro\"]}}";

    async fn forwarded(input: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        forward(input, &mut output, true).await.expect("forward");
        output
    }

    fn split(request: &[u8]) -> (String, Value) {
        let text = str::from_utf8(request).expect("text");
        let (head, body) = text.split_once("\r\n\r\n").expect("head");
        assert!(
            head.ends_with(&format!("Content-Length: {}", body.len())),
            "{head}"
        );
        (head.to_owned(), serde_json::from_str(body).expect("JSON"))
    }

    #[test]
    fn only_windows_folders_change() {
        for (bind, expected) in [
            (r"C:\code:/app", "/mnt/c/code:/app"),
            (r"C:\My code\ñ:/app:ro", "/mnt/c/My code/ñ:/app:ro"),
            ("D:/code:/app:ro,z", "/mnt/d/code:/app:ro,z"),
            (r"c:\:/disk", "/mnt/c/:/disk"),
        ] {
            assert_eq!(linux_bind(bind).as_deref(), Some(expected));
        }
        for bind in [
            "data:/var/lib/data",
            "data:/var/lib/data:ro",
            "/home/me:/app",
            "/var/run/docker.sock:/var/run/docker.sock",
            r"\\server\code:/app",
            "ñ:/app:/app",
            "C:",
            "",
        ] {
            assert_eq!(linux_bind(bind), None, "{bind}");
        }
    }

    #[tokio::test]
    async fn containers_get_folders_the_engine_can_open() {
        let body = json!({
            "Image": "alpine",
            "HostConfig": {
                "Binds": [r"C:\code:/app:ro", "data:/data"],
                "Memory": 9_007_199_254_740_993_u64,
                "Mounts": [
                    { "Type": "bind", "Source": "C:/code", "Target": "/a" },
                    { "Type": "volume", "Source": "data", "Target": "/b" },
                ],
            },
        })
        .to_string();
        let head = "POST /v1.52/containers/create?name=web HTTP/1.1\r\nHost: docker\r\n";
        let mut chunked = format!("{head}transfer-encoding: chunked\r\n\r\n");
        for chunk in [&body[..20], &body[20..]] {
            chunked += &format!("{:x}\r\n{chunk}\r\n", chunk.len());
        }
        chunked += "0\r\n\r\n";
        let plain = format!("{head}content-length: {}\r\n\r\n{body}", body.len());
        for request in [plain, chunked] {
            let output = forwarded(request.as_bytes()).await;
            let (head, config) = split(&output);
            assert!(head.starts_with("POST /v1.52/containers/create?name=web HTTP/1.1\r\n"));
            assert_eq!(head.lines().count(), 3, "{head}");
            let host = &config["HostConfig"];
            assert_eq!(host["Binds"], json!(["/mnt/c/code:/app:ro", "data:/data"]));
            assert_eq!(host["Memory"], 9_007_199_254_740_993_u64);
            assert_eq!(host["Mounts"][0]["Source"], "/mnt/c/code");
            assert_eq!(host["Mounts"][1]["Source"], "data");
            assert_eq!(
                host["ExtraHosts"],
                json!(["host.docker.internal:host-gateway"])
            );
        }
    }

    #[test]
    fn containers_can_name_windows() {
        let windows = "host.docker.internal:host-gateway";
        let taken = json!(["host.docker.internal:10.0.0.2"]);
        for (mut config, expected) in [
            (json!({}), json!([windows])),
            (json!({ "ExtraHosts": null }), json!([windows])),
            (
                json!({ "ExtraHosts": ["db:10.0.0.2"] }),
                json!(["db:10.0.0.2", windows]),
            ),
            (json!({ "ExtraHosts": taken }), taken.clone()),
            (json!({ "NetworkMode": "container:db" }), Value::Null),
        ] {
            name_windows(config.as_object_mut().expect("config"));
            assert_eq!(config["ExtraHosts"], expected);
        }
    }

    #[tokio::test]
    async fn finds_a_container_after_other_requests() {
        let others = "GET /_ping HTTP/1.1\r\n\r\n\
            PUT /containers/a/archive HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n\
            4;x=y\r\n\r\n\r\n\r\n0\r\nChecksum: 1\r\n\r\n\
            POST /containers/a/start HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}";
        let output = forwarded(format!("{others}{CREATE}").as_bytes()).await;
        let (before, after) = output.split_at(others.len());
        assert_eq!(before, others.as_bytes());
        assert_eq!(split(after).1["HostConfig"]["Binds"][0], "/mnt/c/a:/a:ro");
    }

    #[tokio::test]
    async fn an_exec_uses_up_its_connection() {
        for upgrade in ["", "Upgrade: tcp\r\n"] {
            let head = format!("POST /exec/1/start HTTP/1.1\r\n{upgrade}");
            let output = forwarded(format!("{head}\r\n{CREATE}").as_bytes()).await;
            let expected = format!("{head}Connection: close\r\n\r\n{CREATE}");
            assert_eq!(str::from_utf8(&output), Ok(expected.as_str()));
        }
    }

    /// The pipe of a client that waits for its answer. An empty message is only there once.
    struct Messages<'a>(&'a [&'a [u8]]);

    impl AsyncRead for Messages<'_> {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            let Some((message, rest)) = self.0.split_first() else {
                return Poll::Pending;
            };
            buf.put_slice(message);
            self.0 = rest;
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn the_input_ends_while_the_engine_still_takes_it() -> io::Result<()> {
        for path in ["/containers/a/attach", "/exec/1/start"] {
            let head = format!("POST {path} HTTP/1.1\r\n\r\n");
            let client = Messages(&[head.as_bytes(), b"data", b""]);
            // It takes one byte at a time.
            let (engine, mut received) = duplex(1);
            let mut engine = BufWriter::new(engine);
            let mut output = String::new();
            let input = async {
                forward(client, &mut engine, true).await?;
                engine.shutdown().await
            };
            let answer = received.read_to_string(&mut output);
            timeout(Duration::from_secs(5), async { try_join!(input, answer) }).await??;
            assert!(output.ends_with("\r\n\r\ndata"), "{output}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn adds_the_name_without_host_settings() {
        for body in ["{}", r#"{"HostConfig":null}"#] {
            let length = body.len();
            let request = format!(
                "POST /containers/create HTTP/1.1\r\nContent-Length: {length}\r\n\r\n{body}"
            );
            let (_, config) = split(&forwarded(request.as_bytes()).await);
            assert_eq!(
                config["HostConfig"]["ExtraHosts"][0],
                "host.docker.internal:host-gateway"
            );
        }
    }

    #[tokio::test]
    async fn the_rest_passes_untouched() {
        let create = "POST /containers/create HTTP/1.1\r\n";
        for request in [
            // Whatever follows is not a request.
            format!("POST /session HTTP/1.1\r\nUpgrade: h2c\r\n\r\n{CREATE}"),
            format!("POST /containers/a/attach?stdin=1 HTTP/1.1\r\n\r\n{CREATE}"),
            format!("{create}Content-Length: 3\r\n\r\n{{}}?"),
            format!("{create}Content-Length: 2\r\n\r\n[]"),
            format!("{create}Transfer-Encoding: chunked\r\n\r\n2\r\n{{]\r\n0\r\n\r\n"),
            "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_owned(),
            "no request at all".to_owned(),
            String::new(),
        ] {
            let output = forwarded(request.as_bytes()).await;
            assert_eq!(str::from_utf8(&output), Ok(request.as_str()));
        }
    }

    #[tokio::test]
    async fn a_body_that_ends_early_is_an_error() {
        for request in [
            "POST /images/load HTTP/1.1\r\nContent-Length: 9\r\n\r\nhalf",
            "POST /images/load HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nhalf",
            "POST /images/load HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\nx\r\n",
        ] {
            assert!(
                forward(request.as_bytes(), &mut tokio::io::sink(), true)
                    .await
                    .is_err()
            );
        }
    }
}
