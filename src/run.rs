//! Starts containers from an image.

use std::{io, net::Ipv4Addr, time::Duration};

use bollard::{
    Docker,
    errors::Error,
    models::{ContainerCreateBody, HostConfig, Mount, MountType, PortBinding, PortMap},
    query_parameters::{CreateContainerOptions, InspectImageOptions, RemoveContainerOptions},
};
use tokio::net::TcpSocket;

use crate::strings;

/// What an image says about the containers that use it.
#[derive(Default)]
pub struct Defaults {
    pub ports: Vec<String>,
    /// Where it keeps its data.
    pub folder: Option<String>,
}

/// The part of the form that has to change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Image,
    Name,
    Ports,
    Variables,
    Files,
    /// None in particular.
    Form,
}

pub type Rejected = (Field, String);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Files {
    #[default]
    None,
    Folder,
    Volume,
}

/// What the user wrote.
#[derive(Default)]
pub struct Draft {
    pub name: String,
    /// The port on the PC and the one in the container.
    pub ports: Vec<(String, String)>,
    pub variables: Vec<(String, String)>,
    pub files: Files,
    pub source: String,
    pub target: String,
}

#[derive(Debug)]
pub struct NewContainer {
    image: String,
    name: Option<String>,
    ports: Vec<(u16, String)>,
    env: Vec<String>,
    /// Its type, where it comes from and where the container sees it.
    mount: Option<(MountType, String, String)>,
}

/// Docker's rule for the names of containers and volumes.
pub fn is_name(text: &str) -> bool {
    text.len() > 1
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text.chars().all(is_name_char)
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')
}

/// Turns a text into a name that nothing has yet. It is empty if there is nothing to use.
pub fn free_name(text: &str, taken: impl Fn(&str) -> bool) -> String {
    let base: String = text.chars().filter(|&c| is_name_char(c)).collect();
    let base = base.trim_start_matches(['_', '.', '-']);
    if !is_name(base) {
        return String::new();
    }
    let mut name = base.to_owned();
    let mut number = 2;
    while taken(&name) {
        name = format!("{base}_{number}");
        number += 1;
    }
    name
}

/// `ghcr.io/owner/app:dev` is `app`.
pub fn short_name(image: &str) -> &str {
    let last = image.rsplit('/').next().unwrap_or(image);
    last.split([':', '@']).next().unwrap_or(last)
}

/// `53/udp` stays and `80` becomes `80/tcp`, as Docker writes them.
fn container_port(text: &str) -> Option<String> {
    let (number, protocol) = text.split_once('/').unwrap_or((text, "tcp"));
    let number = port(number)?;
    ["tcp", "udp", "sctp"]
        .contains(&protocol)
        .then(|| format!("{number}/{protocol}"))
}

pub fn port(text: &str) -> Option<u16> {
    text.parse().ok().filter(|&number| number > 0)
}

fn is_blank((a, b): &(String, String)) -> bool {
    a.is_empty() && b.is_empty()
}

/// The variables that have something, if all of them can be variables.
pub fn variables(mut list: Vec<(String, String)>) -> Result<Vec<(String, String)>, Rejected> {
    list.retain(|pair| !is_blank(pair));
    if list
        .iter()
        .any(|(name, _)| name.is_empty() || name.contains(['=', ' ']))
    {
        return Err((Field::Variables, strings::VARIABLE_RULE.into()));
    }
    Ok(list)
}

impl NewContainer {
    pub fn new(image: String, draft: Draft) -> Result<Self, Rejected> {
        let name = Some(draft.name).filter(|name| !name.is_empty());
        if name.as_deref().is_some_and(|name| !is_name(name)) {
            return Err((Field::Name, strings::NAME_RULE.into()));
        }
        let ports = draft
            .ports
            .iter()
            .filter(|pair| !is_blank(pair))
            .map(|(host, inner)| Some((port(host)?, container_port(inner)?)))
            .collect::<Option<_>>()
            .ok_or_else(|| (Field::Ports, strings::PORT_RULE.to_owned()))?;
        let env = variables(draft.variables)?
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let typ = match draft.files {
            Files::None => None,
            Files::Folder if draft.source.is_empty() => {
                return Err((Field::Files, strings::FOLDER_RULE.into()));
            }
            Files::Folder => Some(MountType::BIND),
            Files::Volume if !is_name(&draft.source) => {
                return Err((Field::Files, strings::NAME_RULE.into()));
            }
            Files::Volume => Some(MountType::VOLUME),
        };
        if typ.is_some() && !(draft.target.starts_with('/') && draft.target.len() > 1) {
            return Err((Field::Files, strings::TARGET_RULE.into()));
        }
        Ok(Self {
            image,
            name,
            ports,
            env,
            mount: typ.map(|typ| (typ, draft.source, draft.target)),
        })
    }

    /// The published port that Docker complains about.
    fn port_in(&self, message: &str) -> Option<u16> {
        self.ports.iter().map(|(host, _)| *host).find(|host| {
            [' ', ':']
                .iter()
                .any(|end| message.contains(&format!(":{host}{end}")))
        })
    }

    fn rejected(&self, error: Error) -> Rejected {
        let (status, message) = match error {
            Error::DockerResponseServerError {
                status_code,
                message,
            } => (status_code, message),
            other => (0, other.to_string()),
        };
        if strings::is_port_conflict(&message)
            && let Some(port) = self.port_in(&message)
        {
            return (Field::Ports, strings::port_taken(port));
        }
        match &self.name {
            Some(name) if status == 409 => (Field::Name, strings::name_taken(name)),
            _ => (Field::Form, message),
        }
    }

    /// Creates the container, starts it and returns its ID. Nothing stays behind if it fails.
    pub async fn run(self, client: Docker, local: bool) -> Result<String, Rejected> {
        // Docker does not always see the ports that Windows programs use.
        if local
            && let Some((host, _)) = self
                .ports
                .iter()
                .filter(|(_, inner)| inner.ends_with("/tcp"))
                .find(|(host, _)| is_port_taken(*host))
        {
            return Err((Field::Ports, strings::port_taken(*host)));
        }
        let client = client.with_timeout(Duration::from_secs(60));
        let options = CreateContainerOptions {
            name: self.name.clone(),
            ..Default::default()
        };
        let id = client
            .create_container(Some(options), self.body())
            .await
            .map_err(|error| self.rejected(error))?
            .id;
        if let Err(error) = client.start_container(&id, None).await {
            let options = RemoveContainerOptions {
                force: true,
                v: true,
                ..Default::default()
            };
            let _ = client.remove_container(&id, Some(options)).await;
            return Err(self.rejected(error));
        }
        Ok(id)
    }

    fn body(&self) -> ContainerCreateBody {
        let mut bindings = PortMap::new();
        for (host, inner) in &self.ports {
            bindings
                .entry(inner.clone())
                .or_default()
                .get_or_insert_default()
                .push(PortBinding {
                    host_ip: None,
                    host_port: Some(host.to_string()),
                });
        }
        let mounts = self.mount.clone().map(|(typ, source, target)| {
            vec![Mount {
                typ: Some(typ),
                source: Some(source),
                target: Some(target),
                ..Default::default()
            }]
        });
        ContainerCreateBody {
            image: Some(self.image.clone()),
            env: Some(self.env.clone()),
            exposed_ports: Some(bindings.keys().cloned().collect()),
            host_config: Some(HostConfig {
                port_bindings: Some(bindings),
                mounts,
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

/// Whether a program on Windows has the port. Without listening on it, Windows does not ask
/// the user about the firewall.
pub fn is_port_taken(port: u16) -> bool {
    [Ipv4Addr::LOCALHOST, Ipv4Addr::UNSPECIFIED]
        .into_iter()
        .any(|ip| {
            let bound = TcpSocket::new_v4().and_then(|socket| socket.bind((ip, port).into()));
            bound.is_err_and(|error| {
                matches!(
                    error.kind(),
                    io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
                )
            })
        })
}

/// What to fill the form with. An image that cannot be read leaves it empty.
pub async fn defaults(client: Docker, image: String) -> Defaults {
    let config = client
        .with_timeout(Duration::from_secs(10))
        .inspect_image(&image, None::<InspectImageOptions>)
        .await
        .ok()
        .and_then(|image| image.config)
        .unwrap_or_default();
    let mut ports: Vec<String> = config
        .exposed_ports
        .unwrap_or_default()
        .into_iter()
        .map(|port| port.trim_end_matches("/tcp").to_owned())
        .collect();
    ports.sort_by_key(|text| container_port(text).and_then(|text| port(text.split('/').next()?)));
    let mut folders = config.volumes.unwrap_or_default();
    folders.sort();
    Defaults {
        ports,
        folder: folders.into_iter().next(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| ((*a).into(), (*b).into()))
            .collect()
    }

    fn field(draft: Draft) -> Option<Field> {
        NewContainer::new("x".into(), draft)
            .err()
            .map(|(field, _)| field)
    }

    #[test]
    fn suggests_names_that_are_free() {
        let taken = |name: &str| ["app", "app_2"].contains(&name);
        assert_eq!(free_name("app", taken), "app_3");
        assert_eq!(free_name("_my db.tar", taken), "mydb.tar");
        assert_eq!(free_name("ñ", taken), "");
        assert_eq!(short_name("ghcr.io/owner/app:dev"), "app");
        assert_eq!(short_name("postgres@sha256:12"), "postgres");
        assert_eq!(short_name("localhost:5000/web"), "web");
    }

    #[test]
    fn reads_the_form() {
        let draft = Draft {
            name: "db".into(),
            ports: pairs(&[("5433", "5432"), ("", ""), ("53", "53/udp")]),
            variables: pairs(&[("KEY", "a=b"), ("EMPTY", ""), ("", "")]),
            files: Files::Volume,
            source: "db_data".into(),
            target: "/data".into(),
        };
        let new = NewContainer::new("postgres:18".into(), draft).expect("a valid form");
        assert_eq!(new.ports[0], (5433, "5432/tcp".to_owned()));
        assert_eq!(new.ports[1], (53, "53/udp".to_owned()));
        assert_eq!(new.ports.len(), 2);
        assert_eq!(new.env, ["KEY=a=b", "EMPTY="]);
        let body = new.body();
        let host = body.host_config.expect("host settings");
        let bindings = host.port_bindings.expect("ports");
        let binding = bindings["5432/tcp"].as_ref().expect("bindings");
        assert_eq!(binding[0].host_port.as_deref(), Some("5433"));
        let mount = &host.mounts.expect("mounts")[0];
        assert_eq!(mount.typ, Some(MountType::VOLUME));
        assert_eq!(mount.source.as_deref(), Some("db_data"));
    }

    #[test]
    fn an_empty_form_is_enough() {
        assert_eq!(field(Draft::default()), None);
    }

    #[test]
    fn says_which_field_is_wrong() {
        let named = |name: &str| Draft {
            name: name.into(),
            ..Default::default()
        };
        assert_eq!(field(named("my db")), Some(Field::Name));
        assert_eq!(field(named("-db")), Some(Field::Name));
        for port in [("0", "80"), ("70000", "80"), ("80", ""), ("80", "80/x")] {
            let draft = Draft {
                ports: pairs(&[port]),
                ..Default::default()
            };
            assert_eq!(field(draft), Some(Field::Ports), "{port:?}");
        }
        for variable in [("", "value"), ("A B", ""), ("A=B", "")] {
            let draft = Draft {
                variables: pairs(&[variable]),
                ..Default::default()
            };
            assert_eq!(field(draft), Some(Field::Variables), "{variable:?}");
        }
        for (files, source, target) in [
            (Files::Folder, "", "/data"),
            (Files::Volume, "my data", "/data"),
            (Files::Volume, "data", "data"),
            (Files::Volume, "data", "/"),
        ] {
            let draft = Draft {
                files,
                source: source.into(),
                target: target.into(),
                ..Default::default()
            };
            assert_eq!(field(draft), Some(Field::Files), "{source} {target}");
        }
    }

    #[test]
    fn explains_what_docker_rejects() {
        let draft = Draft {
            name: "db".into(),
            ports: pairs(&[("5432", "5432")]),
            ..Default::default()
        };
        let new = NewContainer::new("postgres:18".into(), draft).expect("a valid form");
        let answer = |status_code, message: &str| Error::DockerResponseServerError {
            status_code,
            message: message.into(),
        };
        let taken = "Bind for 127.0.0.1:5432 failed: port is already allocated";
        assert_eq!(new.rejected(answer(500, taken)).0, Field::Ports);
        assert_eq!(new.rejected(answer(409, "Conflict")).0, Field::Name);
        assert_eq!(new.rejected(answer(500, "Other")).0, Field::Form);
    }

    #[tokio::test]
    async fn finds_ports_in_use() -> io::Result<()> {
        let program = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = program.local_addr()?.port();
        assert!(is_port_taken(port));
        drop(program);
        assert!(!is_port_taken(port));
        Ok(())
    }
}
