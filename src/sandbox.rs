//! Docker Sandboxes (`sbx`), which runs each coding agent in its own virtual machine.

use std::{
    env, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

use crate::{consts::CREATE_NO_WINDOW, strings, update::version};

pub struct Agent {
    /// What `sbx run` takes: the name of a built-in agent or the address of a kit.
    pub id: &'static str,
    pub name: &'static str,
    pub logo: &'static [u8],
}

macro_rules! logo {
    ($file:literal) => {
        include_bytes!(concat!("../assets/agents/", $file, ".svg"))
    };
}

pub static AGENTS: [Agent; 8] = [
    Agent {
        id: "claude",
        name: "Claude Code",
        logo: logo!("claude"),
    },
    Agent {
        id: "codex",
        name: "Codex",
        logo: logo!("codex"),
    },
    Agent {
        id: "copilot",
        name: "Copilot",
        logo: logo!("copilot"),
    },
    Agent {
        id: "cursor",
        name: "Cursor",
        logo: logo!("cursor"),
    },
    Agent {
        id: "devin",
        name: "Devin",
        logo: logo!("devin"),
    },
    Agent {
        id: "docker.io/sbx/grok:latest",
        name: "Grok",
        logo: logo!("grok"),
    },
    Agent {
        id: "kiro",
        name: "Kiro",
        logo: logo!("kiro"),
    },
    Agent {
        id: "opencode",
        name: "OpenCode",
        logo: logo!("opencode"),
    },
];

/// Stopping the service of 0.55.0 could delete the sandboxes the next time it started.
const MIN_VERSION: [u64; 3] = [0, 55, 2];

fn supported(output: &str) -> bool {
    output
        .split_whitespace()
        .find_map(|word| version(word.trim_start_matches('v').split('-').next()?))
        .is_some_and(|found| found >= MIN_VERSION)
}

fn run(sbx: &Path, args: &[&str]) -> io::Result<String> {
    let output = Command::new(sbx)
        .creation_flags(CREATE_NO_WINDOW)
        .args(args)
        .output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    let reason = text.lines().map(str::trim).rfind(|line| !line.is_empty());
    Err(io::Error::other(
        reason.unwrap_or(strings::COMMAND_FAILED).to_owned(),
    ))
}

/// Finds `sbx.exe` if it is recent enough. `--version` does not start its service.
pub fn find() -> Option<PathBuf> {
    // Berth may have started before it was installed, with a PATH that does not include it.
    ["LOCALAPPDATA", "ProgramFiles"]
        .into_iter()
        .filter_map(env::var_os)
        .map(|dir| Path::new(&dir).join(r"DockerSandboxes\bin\sbx.exe"))
        .filter(|exe| exe.is_absolute())
        .find(|exe| run(exe, &["--version"]).is_ok_and(|text| supported(&text)))
}

/// Stops the service and every sandbox that is running. It keeps their files.
pub fn stop(sbx: &Path) -> io::Result<()> {
    run(sbx, &["daemon", "stop"]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::supported;

    #[test]
    fn rejects_versions_that_could_delete_sandboxes() {
        for output in [
            "sbx version v0.57.0 9d19048e5ee8fb0caeefbb564ec858260a6ce6dc (build 49776327632.1)",
            "sbx version 0.55.2",
            "sbx version v0.58.0-nightly.1 1e436d4",
            "sbx version v1.0.0",
        ] {
            assert!(supported(output), "{output}");
        }
        for output in [
            "sbx version v0.55.1 1e436d4",
            "sbx version v0.9.10",
            "sbx",
            "",
        ] {
            assert!(!supported(output), "{output}");
        }
    }
}
