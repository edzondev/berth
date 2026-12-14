pub const DOCKERD: &str = "/usr/bin/dockerd --ip 127.0.0.1";

pub const SECRET_ENV_PARTS: &[&str] = &[
    "PASSWORD", "SECRET", "TOKEN", "KEY", "PASSWD", "CREDENTIAL", "AUTH", "DSN", "CONN",
];

pub const ALPINE_URL: &str = "https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/alpine-minirootfs-3.25.0-x86_64.tar.gz";
pub const ALPINE_SHA: &str = "2ca566adec81d9e0002c2a50366c3a139236bfc9b5763165fd02809613bab568";

pub const DOCKER_URL: &str = "https://download.docker.com/win/static/stable/x86_64/docker-cli_29.10.2.zip";
pub const DOCKER_SHA: &str = "2900a025f479acbfed0ccfe5ef219ada8a8ee166d204e773bafa06c2ccb4a1bf";

pub const COMPOSE_URL: &str = "https://github.com/docker/compose/releases/download/v5.8.1/docker-compose-windows-x86_64.exe";
pub const COMPOSE_SHA: &str = "7a0e8c884521adfb5dbf7c6250f89172cd7f5cb68ce284c401cc3fe1a116f988";
