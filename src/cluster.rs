//! A small Kubernetes cluster: k3s, in one container of Berth's engine.
//!
//! Its container is like any other, so Docker says whether it is on and stops it.

use std::{
    collections::HashMap,
    env,
    error::Error,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use bollard::{
    Docker,
    errors::Error as DockerError,
    models::{ContainerCreateBody, HostConfig, PortBinding},
    query_parameters::{
        CreateContainerOptions, InspectContainerOptions, InspectImageOptions,
        RemoveContainerOptions, RemoveVolumeOptions, TagImageOptions,
    },
};
use tokio::{process::Command, time};

use crate::{
    bridge::{ENGINE, checked, download, home, shell, silent},
    consts::{K3S_DIGEST, K3S_IMAGE, KUBECTL_SHA, KUBECTL_URL},
    run::is_port_taken,
    strings,
    transfer::pull,
};

pub const NAME: &str = "berth-kubernetes";
const PORT: u16 = 6443;
const KUBECTL: &str = "kubectl.exe";
/// The cluster, its user and its context, as kubectl knows them.
pub const CONTEXT: &str = "berth";
/// What the cluster has, and who its node is. Without the second, a new container could not
/// take the place of an old one.
const VOLUMES: [(&str, &str); 2] = [
    ("berth-kubernetes-data", "/var/lib/rancher/k3s"),
    ("berth-kubernetes-node", "/etc/rancher/node"),
];
/// What kubectl needs to trust the cluster and to sign in to it.
const KEYS: [&str; 3] = ["server-ca.crt", "client-admin.crt", "client-admin.key"];

type Outcome = Result<(), Box<dyn Error + Send + Sync>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Start,
    Delete,
}

pub async fn run(client: &Docker, job: Job) -> Result<(), String> {
    let result = match job {
        Job::Start => start(client).await,
        Job::Delete => delete(client).await,
    };
    result.map_err(strings::cluster_error)
}

async fn start(client: &Docker) -> Outcome {
    let root = home()?;
    let options = None::<InspectContainerOptions>;
    let found = match client.inspect_container(NAME, options).await {
        Ok(found) => Some(found),
        Err(error) if is_missing(&error) => None,
        Err(error) => return Err(error.into()),
    };
    let running = found
        .as_ref()
        .and_then(|found| found.state.as_ref()?.running);
    if running != Some(true) {
        check_port().await?;
    }
    let image = found
        .as_ref()
        .and_then(|found| found.config.as_ref()?.image.as_deref());
    // Another version of Berth made it with another one.
    let outdated = image.is_some_and(|image| image != K3S_IMAGE);
    tokio::try_join!(fetch_image(client), fetch_kubectl(&root))?;
    if outdated {
        client.stop_container(NAME, None).await?;
        client.remove_container(NAME, None).await?;
    }
    if outdated || found.is_none() {
        let options = CreateContainerOptions {
            name: Some(NAME.into()),
            ..Default::default()
        };
        client.create_container(Some(options), body()).await?;
    }
    if let Err(error) = client.start_container(NAME, None).await {
        return Err(if strings::is_port_conflict(&error.to_string()) {
            strings::CLUSTER_PORT.into()
        } else {
            error.into()
        });
    }
    let ready = format!(
        "for _ in $(seq 180); do
            docker exec {NAME} kubectl get nodes --no-headers 2>/dev/null | grep -q ' Ready ' && exit
            [ \"$(docker ps -q -f name={NAME})\" ] || exit 1
            sleep 1
        done
        exit 1"
    );
    if checked(&mut shell(ENGINE, &ready)).await.is_err() {
        let _ = client.stop_container(NAME, None).await;
        return Err(strings::CLUSTER_NOT_READY.into());
    }
    add_context(&root).await
}

/// WSL can take a moment to let go of the port after the cluster stops.
async fn check_port() -> Outcome {
    for _ in 0..3 {
        if !is_port_taken(PORT) {
            return Ok(());
        }
        time::sleep(Duration::from_secs(1)).await;
    }
    Err(strings::CLUSTER_PORT.into())
}

/// Downloads the exact image that Berth was tested with, and gives it a name to read.
async fn fetch_image(client: &Docker) -> Outcome {
    let (repo, tag) = K3S_IMAGE.split_once(':').unwrap_or((K3S_IMAGE, "latest"));
    let pinned = format!("{repo}@{K3S_DIGEST}");
    let options = None::<InspectImageOptions>;
    if client.inspect_image(&pinned, options).await.is_err() {
        pull(client, &pinned, |_| {}).await?;
    }
    let name = TagImageOptions {
        repo: Some(repo.into()),
        tag: Some(tag.into()),
    };
    client.tag_image(&pinned, Some(name)).await?;
    Ok(())
}

/// It has no restart policy, so that it stays off until the user turns it on.
fn body() -> ContainerCreateBody {
    let port = format!("{PORT}/tcp");
    let binding = PortBinding {
        host_ip: Some("127.0.0.1".into()),
        host_port: Some(PORT.to_string()),
    };
    let volumes = VOLUMES.map(|(volume, folder)| format!("{volume}:{folder}"));
    let empty = ["/run", "/var/run"].map(|folder| (folder.into(), String::new()));
    let args = [
        "server",
        "--disable=traefik,servicelb,metrics-server",
        "--disable-helm-controller",
    ];
    ContainerCreateBody {
        image: Some(K3S_IMAGE.into()),
        // The node has the name of its container, which would change with a new one.
        hostname: Some(CONTEXT.into()),
        cmd: Some(args.map(String::from).into()),
        exposed_ports: Some(vec![port.clone()]),
        stop_timeout: Some(30),
        host_config: Some(HostConfig {
            privileged: Some(true),
            binds: Some(volumes.into()),
            tmpfs: Some(HashMap::from(empty)),
            port_bindings: Some(HashMap::from([(port, Some(vec![binding]))])),
            ..Default::default()
        }),
        ..Default::default()
    }
}

async fn delete(client: &Docker) -> Outcome {
    let options = RemoveContainerOptions {
        force: true,
        ..Default::default()
    };
    ignore_missing(client.remove_container(NAME, Some(options)).await)?;
    for (volume, _) in VOLUMES {
        let options = None::<RemoveVolumeOptions>;
        ignore_missing(client.remove_volume(volume, options).await)?;
    }
    // The user may have already deleted any of these.
    let kubectl = kubectl_path(&home()?);
    for command in ["delete-context", "delete-cluster", "delete-user"] {
        let _ = checked(config(&kubectl, command).arg(CONTEXT)).await;
    }
    Ok(())
}

fn is_missing(error: &DockerError) -> bool {
    matches!(
        error,
        DockerError::DockerResponseServerError {
            status_code: 404,
            ..
        }
    )
}

fn ignore_missing(result: Result<(), DockerError>) -> Outcome {
    match result {
        Err(error) if !is_missing(&error) => Err(error.into()),
        _ => Ok(()),
    }
}

/// Copies an image from Docker to the cluster, which keeps its own.
pub async fn load(image: &str) -> Result<(), String> {
    let script = format!(
        "set -o pipefail
        docker save '{image}' | docker exec -i {NAME} ctr -n k8s.io images import -"
    );
    checked(&mut shell(ENGINE, &script))
        .await
        .map(drop)
        .map_err(|error| strings::load_error(image, error))
}

// kubectl

/// The one that the user has, or where Berth keeps its own.
pub fn kubectl_path(root: &Path) -> PathBuf {
    let bin = root.join("bin");
    let path = env::var_os("PATH").unwrap_or_default();
    find_kubectl(&path, &bin).unwrap_or_else(|| bin.join(KUBECTL))
}

/// Looks for a kubectl that is not in `bin`, the folder of Berth.
fn find_kubectl(path: &OsStr, bin: &Path) -> Option<PathBuf> {
    env::split_paths(path)
        .filter(|folder| folder.is_absolute() && folder != bin)
        .map(|folder| folder.join(KUBECTL))
        .find(|file| file.is_file())
}

/// Downloads kubectl for the users who don't have it.
async fn fetch_kubectl(root: &Path) -> Outcome {
    let bin = root.join("bin");
    let kubectl = kubectl_path(root);
    if kubectl.starts_with(&bin) {
        fs::create_dir_all(&bin)?;
        download(KUBECTL_URL, KUBECTL_SHA, &kubectl).await?;
    }
    Ok(())
}

fn config(kubectl: &Path, command: &str) -> Command {
    let mut cmd = silent(kubectl);
    cmd.args(["config", command]);
    cmd
}

/// Adds the cluster to the ones that kubectl knows. The current one stays the same.
async fn add_context(root: &Path) -> Outcome {
    let folder = root.join("cluster");
    let result = write_context(&kubectl_path(root), &folder).await;
    // One of the files is the key to the cluster.
    let _ = fs::remove_dir_all(&folder);
    result
}

async fn write_context(kubectl: &Path, folder: &Path) -> Outcome {
    fs::create_dir_all(folder)?;
    let [ca, cert, key] = KEYS.map(|name| folder.join(name));
    for (name, file) in KEYS.into_iter().zip([&ca, &cert, &key]) {
        let read = format!("docker exec {NAME} cat /var/lib/rancher/k3s/server/tls/{name}");
        fs::write(file, checked(&mut shell(ENGINE, &read)).await?)?;
    }
    let known = checked(config(kubectl, "get-contexts").arg(CONTEXT)).await;
    if known.is_err()
        && let Some(file) = config_file()
    {
        fs::copy(&file, file.with_added_extension("before-berth"))?;
    }
    checked(
        config(kubectl, "set-cluster")
            .args([CONTEXT, "--embed-certs=true"])
            .arg(format!("--server=https://127.0.0.1:{PORT}"))
            .arg("--certificate-authority")
            .arg(&ca),
    )
    .await?;
    checked(
        config(kubectl, "set-credentials")
            .args([CONTEXT, "--embed-certs=true", "--client-certificate"])
            .arg(&cert)
            .arg("--client-key")
            .arg(&key),
    )
    .await?;
    checked(
        config(kubectl, "set-context")
            .arg(CONTEXT)
            .arg(format!("--cluster={CONTEXT}"))
            .arg(format!("--user={CONTEXT}")),
    )
    .await?;
    Ok(())
}

/// The file that kubectl changes, if there is one, in the order that it looks for it.
fn config_file() -> Option<PathBuf> {
    let files: Vec<_> = match env::var_os("KUBECONFIG").filter(|list| !list.is_empty()) {
        Some(list) => env::split_paths(&list).collect(),
        None => ["HOME", "USERPROFILE"]
            .into_iter()
            .filter_map(env::var_os)
            .map(|home| PathBuf::from(home).join(r".kube\config"))
            .collect(),
    };
    files.into_iter().find(|file| file.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_pc_reaches_the_cluster_and_turns_it_on() {
        let host = body().host_config.expect("a host config");
        let ports = host.port_bindings.expect("ports");
        assert_eq!(ports.len(), 1);
        let bindings = ports["6443/tcp"].as_ref().expect("bindings");
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].host_ip.as_deref(), Some("127.0.0.1"));
        assert_eq!(host.restart_policy, None);
    }

    #[test]
    fn a_new_container_keeps_the_cluster() {
        let body = body();
        assert_eq!(body.hostname.as_deref(), Some("berth"));
        let host = body.host_config.expect("a host config");
        assert_eq!(
            host.binds.expect("volumes"),
            [
                "berth-kubernetes-data:/var/lib/rancher/k3s",
                "berth-kubernetes-node:/etc/rancher/node",
            ]
        );
    }

    #[test]
    fn settings_show_the_version_that_runs() {
        let shown = strings::KUBERNETES_VERSION.replace("Kubernetes ", ":v");
        assert!(K3S_IMAGE.contains(&format!("{shown}.")));
    }

    #[test]
    fn uses_the_kubectl_of_the_user() -> std::io::Result<()> {
        let root = env::temp_dir().join(format!("berth-kubectl-{}", std::process::id()));
        let [bin, tools] = ["bin", "tools"].map(|name| root.join(name));
        for folder in [&bin, &tools] {
            fs::create_dir_all(folder)?;
        }
        let path = env::join_paths([&bin, &tools]).expect("a valid PATH");
        fs::write(bin.join(KUBECTL), "")?;
        assert_eq!(find_kubectl(&path, &bin), None);
        fs::write(tools.join(KUBECTL), "")?;
        assert_eq!(find_kubectl(&path, &bin), Some(tools.join(KUBECTL)));
        fs::remove_dir_all(root)
    }

    #[test]
    fn only_a_missing_container_is_ignored() {
        let answer = |status_code| DockerError::DockerResponseServerError {
            status_code,
            message: String::new(),
        };
        assert!(ignore_missing(Err(answer(404))).is_ok());
        assert!(ignore_missing(Err(answer(409))).is_err());
    }
}
