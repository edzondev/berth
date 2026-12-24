//! Docker Sandboxes (`sbx`), which runs each coding agent in its own virtual machine.

use std::{
    env,
    ffi::OsString,
    fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

use crate::{
    bridge,
    consts::{AGENTS_FILE, CREATE_NO_WINDOW},
    strings,
    update::version,
};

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

/// An agent that the user added as a line of `agents.txt`.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnAgent {
    pub name: String,
    /// What goes after `sbx run`, without the folder.
    args: Vec<String>,
}

impl OwnAgent {
    /// The logo of the agent it runs, if it is one of Berth's.
    pub fn logo(&self) -> Option<&'static [u8]> {
        AGENTS
            .iter()
            .find(|agent| self.args.iter().any(|arg| arg == agent.id))
            .map(|agent| agent.logo)
    }

    /// The arguments of `sbx` that open it on a folder.
    pub fn run(&self, folder: PathBuf) -> Vec<OsString> {
        let mut args = vec![
            "run".into(),
            "--name".into(),
            sandbox_name(&self.name, &folder).into(),
        ];
        // What follows `--` is for the agent.
        let end = self.args.iter().position(|arg| arg == "--");
        let (options, rest) = self.args.split_at(end.unwrap_or(self.args.len()));
        args.extend(options.iter().map(Into::into));
        args.push(folder.into());
        args.extend(rest.iter().map(Into::into));
        args
    }
}

/// By default `sbx` names a sandbox after its agent and folder, so Claude Code would share
/// its sandbox with a line that runs it on another model.
fn sandbox_name(agent: &str, folder: &Path) -> String {
    let dir = folder.file_name().unwrap_or_default().to_string_lossy();
    let mut name = format!("{agent} {dir}")
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_lowercase();
    name.truncate(50);
    // Tells apart folders with the same name. It is FNV-1a because the hashers of `std` may
    // change with the compiler, and Berth would lose the sandboxes.
    let hash = format!("{agent}\0{}", folder.display())
        .bytes()
        .fold(0x811c_9dc5_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        });
    format!("{}-{hash:08x}", name.trim_end_matches('-'))
        .trim_start_matches('-')
        .to_owned()
}

/// Splits at spaces, except between double quotes.
fn split(text: &str) -> Vec<String> {
    let mut quoted = false;
    text.split(|c: char| {
        quoted ^= c == '"';
        !quoted && c.is_whitespace()
    })
    .map(|arg| arg.replace('"', ""))
    .filter(|arg| !arg.is_empty())
    .collect()
}

fn parse(text: &str) -> Result<Vec<OwnAgent>, String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .enumerate()
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'))
        .map(|(ix, line)| {
            let (name, args) = line.split_once('=').unwrap_or_default();
            let (name, args) = (name.trim().to_owned(), split(args));
            if name.is_empty() || args.is_empty() {
                return Err(strings::agent_line_error(ix + 1));
            }
            Ok(OwnAgent { name, args })
        })
        .collect()
}

/// The agents in `agents.txt`, or what to tell the user if it cannot be read.
pub fn own_agents() -> Result<Vec<OwnAgent>, String> {
    match bridge::home().and_then(|root| fs::read_to_string(root.join(AGENTS_FILE))) {
        Ok(text) => parse(&text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(strings::agents_error(error)),
    }
}

/// The path of `agents.txt`, which it creates with instructions if it is missing.
pub fn agents_file() -> io::Result<PathBuf> {
    let root = bridge::home()?;
    let path = root.join(AGENTS_FILE);
    if !path.try_exists()? {
        fs::create_dir_all(root)?;
        fs::write(&path, strings::AGENTS_TEMPLATE)?;
    }
    Ok(path)
}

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
    use std::path::{Path, PathBuf};

    use super::{AGENTS, OwnAgent, parse, sandbox_name, supported};

    fn agent(line: &str) -> OwnAgent {
        parse(line).unwrap().remove(0)
    }

    #[test]
    fn reads_the_agents_of_the_user() {
        let agents = parse(
            "\u{feff}# A comment\r\n\r\n Claude + Kimi = --provider=openrouter  --model moonshotai/kimi-k3 claude\r\nMine = \"C:\\my kits\\agent\"",
        )
        .unwrap();
        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0].name, "Claude + Kimi");
        assert_eq!(
            agents[0].args,
            [
                "--provider=openrouter",
                "--model",
                "moonshotai/kimi-k3",
                "claude"
            ]
        );
        assert_eq!(agents[0].logo(), Some(AGENTS[0].logo));
        assert_eq!(agents[1].args, [r"C:\my kits\agent"]);
        assert_eq!(agents[1].logo(), None);
        assert_eq!(parse(crate::strings::AGENTS_TEMPLATE), Ok(Vec::new()));
        for line in ["claude", "= claude", "Mine =", "Mine = \"\""] {
            let error = parse(&format!("# A comment\n{line}")).unwrap_err();
            assert!(error.contains("line 2"), "{error}");
        }
    }

    #[test]
    fn puts_the_folder_before_what_is_for_the_agent() {
        let folder = PathBuf::from("app");
        let name = sandbox_name("Mine", &folder);
        assert_eq!(
            agent("Mine = --model gemma4 claude").run(folder.clone()),
            ["run", "--name", &name, "--model", "gemma4", "claude", "app"]
        );
        assert_eq!(
            agent("Mine = --clone claude").run(folder.clone()),
            ["run", "--name", &name, "--clone", "claude", "app"]
        );
        assert_eq!(
            agent("Mine = claude -- --resume").run(folder),
            ["run", "--name", &name, "claude", "app", "--", "--resume"]
        );
    }

    #[test]
    fn gives_each_agent_and_folder_a_sandbox_that_sbx_accepts() {
        let (one, two) = (Path::new("one/app"), Path::new("two/app"));
        assert!(sandbox_name("Claude + Kimi", one).starts_with("claude-kimi-app-"));
        assert_eq!(sandbox_name("Mine", one), sandbox_name("Mine", one));
        assert_ne!(sandbox_name("Mine", one), sandbox_name("Mine", two));
        assert_ne!(
            sandbox_name("Claude+Kimi", one),
            sandbox_name("Claude Kimi", one)
        );
        for name in ["通义", "-", &"long name ".repeat(9)] {
            let name = sandbox_name(name, one);
            assert!((2..=63).contains(&name.len()), "{name}");
            assert!(!name.starts_with('-') && !name.contains("--"), "{name}");
            assert!(
                name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                "{name}"
            );
        }
    }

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
