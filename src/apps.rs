//! The apps in the cluster. Each one is what Kubernetes calls a Deployment, with its Pods and
//! its Service.
//!
//! Berth asks kubectl for everything, so it needs no library for Kubernetes. What it runs
//! stops with Berth.

use std::{io, process::Stdio};

use async_channel::Sender;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time,
};

use crate::{
    bridge::{ENGINE, checked, home, shell, silent},
    cluster::{self, CONTEXT, kubectl_path},
    consts::INITIAL_RETRY,
    docker::{Event, next_retry},
    run::{Field, Rejected, is_port_taken, port, short_name, variables},
    strings, timestamp,
    transfer::with_tag,
};

/// The most copies that Berth offers.
pub const MAX_COPIES: u32 = 5;
/// The label with the name of the app, on everything that is part of it.
const APP: &str = "app.kubernetes.io/name";
/// The label of what Berth made, which is all that it edits.
const MAKER: &str = "app.kubernetes.io/managed-by";
const BERTH: &str = "berth";
/// The label that Kubernetes puts on the copies that are the same version of an app.
const VERSION: &str = "pod-template-hash";
const KINDS: &str = "deployments,replicasets,services,pods";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct App {
    pub name: String,
    pub image: String,
    /// Whether Berth made it, so its form can change it.
    pub editable: bool,
    /// How many the user wants.
    pub copies: u32,
    pub port: Option<u16>,
    /// What the other apps call it.
    pub service: Option<String>,
    pub variables: Vec<(String, String)>,
    /// What is still there after a restart.
    pub folder: Option<String>,
    pub pods: Vec<Pod>,
    /// Whether Kubernetes has yet to start on the last change.
    pub waiting: bool,
}

/// A copy of an app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pod {
    pub name: String,
    pub ready: bool,
    /// When it started, in nanoseconds, if it is running.
    pub since: Option<i64>,
    /// Whether it ran at least once, so there are logs.
    pub has_logs: bool,
    /// Whether a copy with the last change is about to take its place.
    pub outdated: bool,
    pub problem: Option<Problem>,
}

impl Pod {
    /// The end of its name, which is enough to tell it from the other copies.
    pub fn suffix(&self) -> &str {
        self.name.rsplit('-').next().unwrap_or(&self.name)
    }
}

/// Why a copy is not running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub trouble: Trouble,
    /// What Kubernetes calls it.
    pub reason: String,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// No registry has the image, at least for everyone.
    Missing,
    Offline,
    /// It fails each time it starts.
    Closing,
    /// It does its work and ends, each time it starts.
    Finished,
    Memory,
    NoRoom,
    Other,
}

/// What the user wrote.
#[derive(Default)]
pub struct Draft {
    pub image: String,
    pub name: String,
    pub port: String,
    pub variables: Vec<(String, String)>,
    pub folder: Option<String>,
    pub copies: u32,
}

impl App {
    pub fn new(draft: Draft) -> Result<Self, Rejected> {
        if !is_image(&draft.image) {
            return Err((Field::Image, strings::IMAGE_RULE.into()));
        }
        let name = if draft.name.is_empty() {
            app_name(&draft.image, |_| false)
        } else {
            draft.name
        };
        if !is_name(&name) {
            return Err((Field::Name, strings::APP_NAME_RULE.into()));
        }
        let port = match draft.port.as_str() {
            "" => None,
            text => {
                Some(port(text).ok_or_else(|| (Field::Ports, strings::APP_PORT_RULE.to_owned()))?)
            }
        };
        if let Some(folder) = &draft.folder
            && !(folder.starts_with('/') && folder.len() > 1)
        {
            return Err((Field::Files, strings::TARGET_RULE.into()));
        }
        Ok(Self {
            image: with_tag(&draft.image),
            editable: true,
            copies: draft.copies,
            port,
            service: port.map(|_| name.clone()),
            variables: variables(draft.variables)?,
            folder: draft.folder,
            pods: Vec::new(),
            waiting: false,
            name,
        })
    }

    /// How many of the copies that the user wants are ready.
    pub fn ready(&self) -> u32 {
        let ready = self.pods.iter().filter(|pod| pod.ready).count();
        self.copies.min(ready as u32)
    }

    /// What is wrong with it since the last change.
    pub fn problem(&self) -> Option<&Problem> {
        let mut pods = self.pods.iter().filter(|pod| !pod.outdated);
        pods.find_map(|pod| pod.problem.as_ref())
            .filter(|_| !self.waiting)
    }

    /// Whether the last change is still on its way to the copies.
    pub fn is_updating(&self) -> bool {
        self.problem().is_none() && (self.waiting || self.pods.iter().any(|pod| pod.outdated))
    }

    /// Whether it is on its way to what the user wants.
    pub fn is_changing(&self) -> bool {
        self.problem().is_none()
            && (self.is_updating()
                || self.ready() < self.copies
                || self.pods.len() != self.copies as usize)
    }

    /// What kubectl has to open to reach it from the PC, and its port.
    pub fn target(&self) -> Option<(String, u16)> {
        let target = match &self.service {
            Some(service) => format!("service/{service}"),
            None => format!("deployment/{}", self.name),
        };
        Some((target, self.port?))
    }

    /// The labels that find everything that Berth made for it.
    fn selector(&self) -> String {
        format!("{APP}={},{MAKER}={BERTH}", self.name)
    }
}

/// Whether it can be an image. Berth writes it in a script, so nothing else gets through.
fn is_image(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/:@".contains(c))
}

/// Kubernetes' rule for the names of services. It already has one called kubernetes.
fn is_name(text: &str) -> bool {
    text.len() <= 50
        && text != "kubernetes"
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && !text.ends_with('-')
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Turns an image into a name that no app has yet. It is empty if there is nothing to use.
pub fn app_name(image: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = short_name(image)
        .to_ascii_lowercase()
        .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    let base = base
        .trim_start_matches(|c: char| !c.is_ascii_lowercase())
        .trim_end_matches('-');
    let mut name = base.to_owned();
    let mut number = 2;
    while !base.is_empty() && taken(&name) {
        name = format!("{base}-{number}");
        number += 1;
    }
    name
}

// What the cluster says

/// Reads what `kubectl get` prints about `KINDS`.
fn parse(text: &str) -> io::Result<Vec<App>> {
    let all: Value = serde_json::from_str(text)?;
    let items = all["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut apps: Vec<_> = items
        .iter()
        .filter(|item| item["kind"] == "Deployment")
        .map(|item| app(item, items))
        .collect();
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(apps)
}

fn app(item: &Value, items: &[Value]) -> App {
    let spec = &item["spec"];
    let template = &spec["template"];
    let container = &template["spec"]["containers"][0];
    let service = items.iter().find(|other| {
        other["kind"] == "Service"
            && selects(&other["spec"]["selector"], &template["metadata"]["labels"])
    });
    let port = match service {
        Some(service) => &service["spec"]["ports"][0]["port"],
        None => &container["ports"][0]["containerPort"],
    };
    let env = container["env"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    // The value of some variables is in another object, which the form would lose.
    let is_elsewhere = |variable: &Value| !variable["valueFrom"].is_null();
    let owned = |kind: &'static str| {
        items.iter().filter(move |other| {
            other["kind"] == kind
                && selects(
                    &spec["selector"]["matchLabels"],
                    &other["metadata"]["labels"],
                )
        })
    };
    // Each change of an app has a ReplicaSet, and the last one has the highest number.
    let version = owned("ReplicaSet")
        .max_by_key(|set| {
            let number = &set["metadata"]["annotations"]["deployment.kubernetes.io/revision"];
            number.as_str().and_then(|text| text.parse::<u64>().ok())
        })
        .map(|set| &set["metadata"]["labels"][VERSION]);
    let mut pods: Vec<_> = owned("Pod")
        // The ones that are closing, and the ones that Kubernetes gave up on.
        .filter(|item| {
            item["metadata"]["deletionTimestamp"].is_null() && item["status"]["phase"] != "Failed"
        })
        .map(|item| Pod {
            outdated: version.is_some_and(|last| item["metadata"]["labels"][VERSION] != *last),
            ..pod(item)
        })
        .collect();
    pods.sort_by(|a, b| a.name.cmp(&b.name));
    App {
        name: text(&item["metadata"]["name"]),
        image: text(&container["image"]),
        editable: item["metadata"]["labels"][MAKER] == BERTH && !env.iter().any(is_elsewhere),
        copies: spec["replicas"].as_u64().unwrap_or(1) as u32,
        port: port.as_u64().and_then(|port| port.try_into().ok()),
        service: service.map(|service| text(&service["metadata"]["name"])),
        variables: env
            .iter()
            .map(|variable| {
                let value = if is_elsewhere(variable) {
                    strings::UNKNOWN.into()
                } else {
                    text(&variable["value"])
                };
                (text(&variable["name"]), value)
            })
            .collect(),
        folder: container["volumeMounts"][0]["mountPath"]
            .as_str()
            .map(str::to_owned),
        pods,
        waiting: item["metadata"]["generation"] != item["status"]["observedGeneration"],
    }
}

fn pod(item: &Value) -> Pod {
    let status = &item["status"];
    let container = &status["containerStatuses"][0];
    let started = container["state"]["running"]["startedAt"].as_str();
    let mut conditions = status["conditions"].as_array().into_iter().flatten();
    Pod {
        name: text(&item["metadata"]["name"]),
        ready: conditions.any(|c| c["type"] == "Ready" && c["status"] == "True"),
        since: started
            .and_then(timestamp::parse_utc)
            .map(|(since, _)| since),
        has_logs: started.is_some() || container["restartCount"].as_u64() > Some(0),
        outdated: false,
        problem: problem(status),
    }
}

fn problem(status: &Value) -> Option<Problem> {
    let container = &status["containerStatuses"][0];
    let ended = &container["state"]["terminated"];
    // Between two attempts, Kubernetes may say that it waits or only how the last one ended.
    if !ended.is_null() && container["restartCount"].as_u64() > Some(0) {
        return Some(Problem {
            trouble: why_ended(ended),
            reason: text(&ended["reason"]),
            message: text(&ended["message"]),
        });
    }
    let waiting = &container["state"]["waiting"];
    if let Some(reason) = waiting["reason"].as_str() {
        let message = text(&waiting["message"]);
        let says = |parts: &[&str]| parts.iter().any(|part| message.contains(part));
        let trouble = match reason {
            "ContainerCreating" | "PodInitializing" => return None,
            "ErrImagePull" | "ImagePullBackOff" if says(&["dial tcp", "timeout"]) => {
                Trouble::Offline
            }
            // Docker Hub has a limit of downloads.
            "ErrImagePull" | "ImagePullBackOff" if says(&["toomanyrequests"]) => Trouble::Other,
            "ErrImagePull" | "ImagePullBackOff" | "ErrImageNeverPull" | "InvalidImageName" => {
                Trouble::Missing
            }
            "CrashLoopBackOff" => why_ended(&container["lastState"]["terminated"]),
            _ => Trouble::Other,
        };
        return Some(Problem {
            trouble,
            reason: reason.into(),
            message,
        });
    }
    // Other reasons go away on their own, as while the cluster starts.
    let mut conditions = status["conditions"].as_array()?.iter();
    let full = conditions.find(|condition| {
        condition["type"] == "PodScheduled"
            && condition["status"] == "False"
            && text(&condition["message"]).contains("Insufficient")
    })?;
    Some(Problem {
        trouble: Trouble::NoRoom,
        reason: text(&full["reason"]),
        message: text(&full["message"]),
    })
}

fn why_ended(ended: &Value) -> Trouble {
    if ended["reason"] == "OOMKilled" {
        Trouble::Memory
    } else if ended["exitCode"].as_i64() == Some(0) {
        Trouble::Finished
    } else {
        Trouble::Closing
    }
}

/// Whether a selector of Kubernetes finds something with these labels.
fn selects(selector: &Value, labels: &Value) -> bool {
    selector.as_object().is_some_and(|selector| {
        !selector.is_empty()
            && selector
                .iter()
                .all(|(key, value)| labels.get(key) == Some(value))
    })
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// What Kubernetes needs to run an app. Applying it again changes the app.
fn manifest(app: &App) -> Value {
    let name = &app.name;
    let labels = json!({ APP: name, MAKER: BERTH });
    let metadata = json!({ "name": name, "labels": labels });
    let selector = json!({ APP: name });
    let ports: Vec<_> = app
        .port
        .iter()
        .map(|port| json!({ "containerPort": port }))
        .collect();
    let env: Vec<_> = app
        .variables
        .iter()
        .map(|(name, value)| json!({ "name": name, "value": value }))
        .collect();
    let mut container = json!({
        "name": name,
        "image": app.image,
        // Berth copies the local ones, which no registry has.
        "imagePullPolicy": "IfNotPresent",
        "ports": ports,
        "env": env,
    });
    // Without this, an app called redis would give the others a REDIS_PORT that is a URL.
    let mut spec = json!({ "enableServiceLinks": false });
    let mut strategy = json!({ "type": "RollingUpdate" });
    let mut items = Vec::new();
    if let Some(folder) = &app.folder {
        container["volumeMounts"] = json!([{ "name": "data", "mountPath": folder }]);
        spec["volumes"] = json!([
            { "name": "data", "persistentVolumeClaim": { "claimName": name } }
        ]);
        // The old copy has to let go of the data before the new one starts.
        strategy = json!({ "type": "Recreate", "rollingUpdate": null });
        items.push(json!({
            "apiVersion": "v1",
            "kind": "PersistentVolumeClaim",
            "metadata": metadata,
            "spec": {
                "accessModes": ["ReadWriteOnce"],
                // k3s asks for a size, but it has no limit.
                "resources": { "requests": { "storage": "1Gi" } },
            },
        }));
    }
    if let Some(port) = app.port {
        items.push(json!({
            "apiVersion": "v1",
            "kind": "Service",
            "metadata": metadata,
            "spec": { "selector": selector, "ports": [{ "port": port, "targetPort": port }] },
        }));
    }
    spec["containers"] = json!([container]);
    items.push(json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": metadata,
        "spec": {
            "replicas": app.copies,
            "selector": { "matchLabels": selector },
            "strategy": strategy,
            "template": { "metadata": { "labels": labels }, "spec": spec },
        },
    }));
    json!({ "apiVersion": "v1", "kind": "List", "items": items })
}

// What Berth asks the cluster

fn kubectl(args: &[&str]) -> io::Result<Command> {
    let mut cmd = silent(kubectl_path(&home()?));
    cmd.args(["--context", CONTEXT, "--namespace", "default"])
        .args(args);
    Ok(cmd)
}

pub async fn read() -> io::Result<Vec<App>> {
    let args = ["get", KINDS, "--output=json", "--request-timeout=10s"];
    parse(&checked(&mut kubectl(&args)?).await?)
}

/// Creates an app, or changes the one with its name.
pub async fn deploy(app: App) -> io::Result<()> {
    copy_image(&app.image).await?;
    let mut child = kubectl(&["apply", "--filename=-", "--request-timeout=30s"])?
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        // If this fails, kubectl says why.
        let _ = input.write_all(manifest(&app).to_string().as_bytes()).await;
    }
    let out = child.wait_with_output().await?;
    if !out.status.success() {
        let message = String::from_utf8_lossy(&out.stderr);
        return Err(io::Error::other(message.trim().to_owned()));
    }
    if app.port.is_none() {
        // It may have had one.
        let selector = app.selector();
        checked(&mut kubectl(&[
            "delete",
            "services",
            "--selector",
            &selector,
        ])?)
        .await?;
    }
    Ok(())
}

/// Starts new copies with the latest build of the image.
pub async fn restart(app: App) -> io::Result<()> {
    copy_image(&app.image).await?;
    let deployment = format!("deployment/{}", app.name);
    checked(&mut kubectl(&["rollout", "restart", &deployment])?).await?;
    Ok(())
}

pub async fn scale(name: String, copies: u32) -> io::Result<()> {
    let deployment = format!("deployment/{name}");
    let copies = format!("--replicas={copies}");
    checked(&mut kubectl(&["scale", &deployment, &copies])?).await?;
    Ok(())
}

pub async fn delete(app: App) -> io::Result<()> {
    let mut cmd = kubectl(&["delete", "--ignore-not-found"])?;
    if app.editable {
        cmd.arg("deployments,services,persistentvolumeclaims")
            .args(["--selector", &app.selector()]);
    } else {
        cmd.arg(format!("deployment/{}", app.name))
            .args(app.service.map(|service| format!("service/{service}")));
    }
    checked(&mut cmd).await?;
    Ok(())
}

/// Copies an image to the cluster if Docker has it. If not, the cluster downloads it.
async fn copy_image(image: &str) -> io::Result<()> {
    if !is_image(image) {
        return Ok(());
    }
    let find = format!("docker image inspect '{image}'");
    if checked(&mut shell(ENGINE, &find)).await.is_ok() {
        cluster::load(image).await.map_err(io::Error::other)?;
    }
    Ok(())
}

/// Prints the logs of a copy, and the new ones as they come.
pub fn logs(pod: &str, tail: &str) -> io::Result<Command> {
    let mut cmd = kubectl(&["logs", "--follow", "--timestamps", "--tail", tail, pod])?;
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    Ok(cmd)
}

/// Opens an app on the PC until this is cancelled. kubectl stops when the copy that it uses
/// does, so this looks for another one.
pub async fn forward(name: String, target: String, port: u16, events: Sender<Event>) {
    let Some(host) = (port..=u16::MAX).find(|port| !is_port_taken(*port)) else {
        return;
    };
    let ports = format!("{host}:{port}");
    let args: [&str; 4] = ["port-forward", "--address=127.0.0.1", &target, &ports];
    let mut retry = INITIAL_RETRY;
    loop {
        let child = kubectl(&args).and_then(|mut cmd| {
            cmd.stdout(Stdio::piped()).stderr(Stdio::null());
            cmd.spawn()
        });
        if let Ok(mut child) = child
            && let Some(out) = child.stdout.take()
        {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.starts_with("Forwarding from") {
                    retry = INITIAL_RETRY;
                    let _ = events.send(Event::Forwarded(name.clone(), host)).await;
                }
            }
        }
        time::sleep(retry).await;
        retry = next_retry(retry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(image: &str) -> Draft {
        Draft {
            image: image.into(),
            port: "3000".into(),
            copies: 2,
            ..Default::default()
        }
    }

    fn field(draft: Draft) -> Option<Field> {
        App::new(draft).err().map(|(field, _)| field)
    }

    /// The same list, with a pod for each status.
    fn with_pods(mut list: Value, statuses: &[Value]) -> String {
        let deployment = list["items"].as_array_mut().expect("items");
        let labels = deployment.last().expect("a deployment")["metadata"]["labels"].clone();
        for (ix, status) in statuses.iter().enumerate() {
            deployment.push(json!({
                "kind": "Pod",
                "metadata": { "name": format!("web-7d4b9c-x{ix}"), "labels": labels },
                "status": status,
            }));
        }
        list.to_string()
    }

    fn trouble(status: Value) -> Option<Trouble> {
        problem(&status).map(|problem| problem.trouble)
    }

    fn waiting(reason: &str, message: &str) -> Value {
        json!({ "containerStatuses": [
            { "state": { "waiting": { "reason": reason, "message": message } } }
        ] })
    }

    #[test]
    fn reads_the_same_app_that_it_deploys() {
        let web = App::new(Draft {
            variables: vec![("API_URL".into(), "http://api:4000".into())],
            ..draft("ghcr.io/owner/Web_App:dev")
        })
        .expect("a valid form");
        assert_eq!(web.name, "web-app");
        let db = App::new(Draft {
            name: "db".into(),
            port: String::new(),
            folder: Some("/data".into()),
            copies: 1,
            ..draft("postgres")
        })
        .expect("a valid form");
        assert_eq!(db.image, "postgres:latest");
        assert_eq!(db.target(), None);
        for app in [web, db] {
            let text = manifest(&app).to_string();
            assert_eq!(parse(&text).expect("a list"), [app]);
        }
    }

    #[test]
    fn counts_the_copies_that_are_ready() {
        let app = App::new(draft("web:dev")).expect("a valid form");
        let running = json!({
            "phase": "Running",
            "conditions": [{ "type": "Ready", "status": "True" }],
            "containerStatuses": [
                { "state": { "running": { "startedAt": "2026-12-29T10:42:08Z" } } }
            ],
        });
        let starting = waiting("ContainerCreating", "");
        let evicted = json!({ "phase": "Failed" });
        let list = with_pods(manifest(&app), &[running, starting, evicted]);
        let app = &parse(&list).expect("a list")[0];
        assert_eq!((app.ready(), app.copies, app.pods.len()), (1, 2, 2));
        assert!(app.is_changing());
        assert_eq!(app.problem(), None);
        assert_eq!(app.pods[0].suffix(), "x0");
        assert!(app.pods[0].has_logs && !app.pods[1].has_logs);
        assert_eq!(app.target(), Some(("service/web".into(), 3000)));
    }

    #[test]
    fn forgets_the_problem_that_a_change_fixes() {
        let web = App::new(draft("web:dev")).expect("a valid form");
        let version = |kind: &str, name: &str, hash: &str, revision: &str, status: Value| {
            json!({
                "kind": kind,
                "metadata": {
                    "name": name,
                    "labels": { APP: "web", VERSION: hash },
                    "annotations": { "deployment.kubernetes.io/revision": revision },
                },
                "status": status,
            })
        };
        let read = |observed: u32, extra: &[Value]| {
            let mut list = manifest(&web);
            let items = list["items"].as_array_mut().expect("items");
            let deployment = items.last_mut().expect("a deployment");
            deployment["metadata"]["generation"] = json!(2);
            deployment["status"]["observedGeneration"] = json!(observed);
            items.extend_from_slice(extra);
            parse(&list.to_string()).expect("a list").remove(0)
        };
        let broken = waiting("ImagePullBackOff", "not found");
        let old = [
            version("ReplicaSet", "web-a", "a", "9", json!({})),
            version("Pod", "web-a-1", "a", "", broken.clone()),
        ];
        assert!(read(2, &old).problem().is_some());
        // Kubernetes has not seen the change.
        let app = read(1, &old);
        assert!(app.problem().is_none() && app.is_updating());
        // It has, and the old copy is still there.
        let mut both = old.to_vec();
        both.push(version("ReplicaSet", "web-b", "b", "10", json!({})));
        let app = read(2, &both);
        assert!(app.problem().is_none() && app.is_updating() && app.is_changing());
        // The change is wrong too.
        both.push(version("Pod", "web-b-1", "b", "", broken));
        let app = read(2, &both);
        assert!(app.problem().is_some() && !app.is_updating());
    }

    #[test]
    fn finds_the_service_of_an_app_from_kubectl() {
        let list = json!({ "items": [
            { "kind": "Service", "metadata": { "name": "kubernetes" }, "spec": {} },
            { "kind": "Service", "metadata": { "name": "shop" },
              "spec": { "selector": { "app": "web" }, "ports": [{ "port": 80 }] } },
            { "kind": "Deployment", "metadata": { "name": "web" }, "spec": {
                "replicas": 0,
                "selector": { "matchLabels": { "app": "web" } },
                "template": {
                    "metadata": { "labels": { "app": "web" } },
                    "spec": { "containers": [
                        { "image": "nginx", "env": [{ "name": "KEY", "valueFrom": {} }] }
                    ] },
                },
            } },
        ] });
        let app = &parse(&list.to_string()).expect("a list")[0];
        assert!(!app.editable && !app.is_changing());
        assert_eq!(app.target(), Some(("service/shop".into(), 80)));
        assert_eq!(app.variables, [("KEY".into(), strings::UNKNOWN.into())]);
    }

    #[test]
    fn knows_why_a_copy_does_not_run() {
        let missing = "failed to resolve reference: pull access denied";
        let offline = "failed to do request: dial tcp: lookup registry-1.docker.io";
        for (status, expected) in [
            (waiting("ErrImagePull", missing), Trouble::Missing),
            (waiting("ImagePullBackOff", missing), Trouble::Missing),
            (waiting("ErrImagePull", offline), Trouble::Offline),
            (waiting("ErrImagePull", "toomanyrequests"), Trouble::Other),
            (waiting("CrashLoopBackOff", "back-off"), Trouble::Closing),
            (waiting("CreateContainerError", ""), Trouble::Other),
        ] {
            assert_eq!(trouble(status), Some(expected));
        }
        let mut killed = waiting("CrashLoopBackOff", "");
        killed["containerStatuses"][0]["lastState"] =
            json!({ "terminated": { "reason": "OOMKilled" } });
        assert_eq!(trouble(killed), Some(Trouble::Memory));
        let mut finished = waiting("CrashLoopBackOff", "");
        finished["containerStatuses"][0]["lastState"] =
            json!({ "terminated": { "reason": "Completed", "exitCode": 0 } });
        assert_eq!(trouble(finished), Some(Trouble::Finished));
        let ended = |restarts: u32, code: i32| {
            json!({ "containerStatuses": [{
                "restartCount": restarts,
                "state": { "terminated": { "reason": "Any", "exitCode": code } },
            }] })
        };
        assert_eq!(trouble(ended(1, 0)), Some(Trouble::Finished));
        assert_eq!(trouble(ended(1, 1)), Some(Trouble::Closing));
        // It may only need another try.
        assert_eq!(trouble(ended(0, 1)), None);
        let pending = |message: &str| {
            json!({ "conditions": [{
                "type": "PodScheduled", "status": "False",
                "reason": "Unschedulable", "message": message,
            }] })
        };
        let full = pending("0/1 nodes are available: 1 Insufficient memory.");
        assert_eq!(trouble(full), Some(Trouble::NoRoom));
        assert_eq!(trouble(pending("1 node(s) had untolerated taint")), None);
    }

    #[test]
    fn says_which_field_is_wrong() {
        assert_eq!(field(draft("web")), None);
        for image in ["", "web'; rm", "-web", "my app"] {
            assert_eq!(field(draft(image)), Some(Field::Image), "{image}");
        }
        for name in ["Web", "2web", "web-", "my_web", "kubernetes"] {
            let draft = Draft {
                name: name.into(),
                ..draft("web")
            };
            assert_eq!(field(draft), Some(Field::Name), "{name}");
        }
        let port = Draft {
            port: "80/tcp".into(),
            ..draft("web")
        };
        assert_eq!(field(port), Some(Field::Ports));
        let folder = Draft {
            folder: Some("data".into()),
            ..draft("web")
        };
        assert_eq!(field(folder), Some(Field::Files));
    }

    #[test]
    fn names_an_app_after_its_image() {
        for (image, name) in [
            ("nginx:alpine", "nginx"),
            ("ghcr.io/owner/My_App:dev", "my-app"),
            ("2048", ""),
            ("7zip.web", "zip-web"),
        ] {
            assert_eq!(app_name(image, |_| false), name);
        }
        assert_eq!(app_name("nginx", |name| name == "nginx"), "nginx-2");
    }
}
