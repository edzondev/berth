//! Docker Sandboxes (`sbx`), which runs each coding agent in its own virtual machine.

use std::{
    env,
    ffi::OsString,
    fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    thread::sleep,
    time::Duration,
};

use serde_json::Value;
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

use crate::{
    bridge,
    consts::{AGENTS_FILE, CREATE_NO_WINDOW, SANDBOX_CPUS, SANDBOX_MEMORY, SANDBOXES_FILE},
    strings,
    update::version,
};

pub struct Agent {
    /// What `sbx run` takes: the name of a built-in agent or the address of a kit.
    pub id: &'static str,
    pub name: &'static str,
    pub logo: &'static [u8],
}

/// `sbx` rejects them for a sandbox that exists, so only `run` gives them.
const LIMITS: [&str; 4] = ["--cpus", SANDBOX_CPUS, "--memory", SANDBOX_MEMORY];

impl Agent {
    /// The arguments of `sbx` that open it on a folder, in a new sandbox.
    pub fn run(&self, folder: PathBuf) -> Vec<OsString> {
        let mut args = vec!["run".into()];
        args.extend(LIMITS.map(Into::into));
        args.extend([self.id.into(), folder.into()]);
        args
    }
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

    /// The arguments of `sbx` that open it on a folder, in a new sandbox.
    pub fn run(&self, folder: PathBuf) -> Vec<OsString> {
        self.sbx_args(folder, &LIMITS)
    }

    fn sbx_args(&self, folder: PathBuf, limits: &[&str]) -> Vec<OsString> {
        let mut args = vec![
            "run".into(),
            "--name".into(),
            sandbox_name(&self.name, &folder).into(),
        ];
        args.extend(limits.iter().map(Into::into));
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

/// A sandbox that `sbx` keeps, running or not.
#[derive(Clone, Debug, PartialEq)]
pub struct Sandbox {
    pub name: String,
    pub running: bool,
    pub folder: PathBuf,
    /// The agent, as `sbx` calls it.
    agent: String,
}

impl Sandbox {
    /// The name of its folder, which is how the user knows it.
    pub fn label(&self) -> &str {
        self.folder
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&self.name)
    }

    fn own<'a>(&self, own: &'a [OwnAgent]) -> Option<&'a OwnAgent> {
        own.iter()
            .find(|agent| sandbox_name(&agent.name, &self.folder) == self.name)
    }

    /// The name and logo of its agent.
    pub fn agent<'a>(&'a self, own: &'a [OwnAgent]) -> (&'a str, Option<&'static [u8]>) {
        if let Some(agent) = self.own(own) {
            return (&agent.name, agent.logo());
        }
        AGENTS
            .iter()
            .find(|agent| agent.id == self.agent || agent.name.eq_ignore_ascii_case(&self.agent))
            .map_or((&self.agent, None), |agent| (agent.name, Some(agent.logo)))
    }

    /// The arguments of `sbx` that open it again, as its card does.
    pub fn open(&self, own: &[OwnAgent]) -> Vec<OsString> {
        match self.own(own) {
            Some(agent) => agent.sbx_args(self.folder.clone(), &[]),
            None => vec!["run".into(), "--name".into(), (&self.name).into()],
        }
    }
}

fn parse_sandboxes(text: &str) -> io::Result<Vec<Sandbox>> {
    let items: Option<Vec<Value>> = serde_json::from_str(text)?;
    let sandbox = |item: &Value| {
        let text = |key: &str| item[key].as_str().unwrap_or_default();
        Sandbox {
            name: text("name").into(),
            running: text("status").starts_with("running"),
            folder: item["workspaces"][0].as_str().unwrap_or_default().into(),
            agent: text("agent").into(),
        }
    };
    Ok(items.unwrap_or_default().iter().map(sandbox).collect())
}

/// What Berth knows about the sandboxes.
#[derive(Default)]
pub struct Sandboxes {
    pub list: Vec<Sandbox>,
    /// The bytes that the service of `sbx` uses, or nothing if it is off.
    pub memory: Option<u64>,
    pub error: Option<String>,
}

impl Sandboxes {
    pub fn running(&self) -> impl Iterator<Item = &Sandbox> {
        self.list.iter().filter(|sandbox| sandbox.running)
    }

    /// The sandbox that an agent already has on a folder.
    pub fn of(&self, agent: &str, folder: &Path, own: &[OwnAgent]) -> Option<&Sandbox> {
        self.list
            .iter()
            .find(|sandbox| sandbox.folder == folder && sandbox.agent(own).0 == agent)
    }
}

/// Reads the sandboxes without starting the service of `sbx`, which any other question to it
/// does. While the service is off, they are the ones it had the last time.
pub fn read(sbx: &Path) -> Sandboxes {
    let file = bridge::home().map(|root| root.join(SANDBOXES_FILE));
    let saved = file
        .as_ref()
        .ok()
        .and_then(|path| fs::read_to_string(path).ok());
    let memory = service_memory();
    let answer = memory.map(|_| {
        let text = run(sbx, &["ls", "--json"])?;
        let list = parse_sandboxes(&text)?;
        if let Ok(path) = &file
            && saved.as_ref() != Some(&text)
        {
            // Only the list of a stopped service needs it, so this one is still good.
            let _ = fs::write(path, text);
        }
        io::Result::Ok(list)
    });
    let (list, error) = match answer {
        Some(Ok(list)) => (list, None),
        other => {
            let text = saved.as_deref().unwrap_or("[]");
            let mut list = parse_sandboxes(text).unwrap_or_default();
            if memory.is_none() {
                list.iter_mut().for_each(|sandbox| sandbox.running = false);
            }
            let error = other.and_then(Result::err).map(strings::sandboxes_error);
            (list, error)
        }
    };
    Sandboxes {
        list,
        memory,
        error,
    }
}

/// The programs of the service. Each virtual machine is in one of them.
const SERVICE: [&str; 3] = ["sbx.exe", "llmman.exe", "docker-docklet.exe"];

fn service_memory() -> Option<u64> {
    let mut on = false;
    let mut total = 0;
    // SAFETY: the snapshot is valid until it is closed, and `entry` has the size that it says.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let name = entry.szExeFile.split(|&unit| unit == 0).next();
            let name = String::from_utf16_lossy(name.unwrap_or_default());
            if let Some(ix) = SERVICE
                .iter()
                .position(|exe| name.eq_ignore_ascii_case(exe))
            {
                on |= ix == 0;
                total += memory_of(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    on.then_some(total)
}

/// The same number as Task Manager: without what the process shares with others.
fn memory_of(process: u32) -> u64 {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
    // SAFETY: the handle is valid until it is closed. `counters` has the size given, which
    // tells Windows that it is the longer version of the struct in the signature.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        if handle.is_null() {
            return 0;
        }
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        K32GetProcessMemoryInfo(handle, (&raw mut counters).cast(), size);
        CloseHandle(handle);
    }
    counters.PrivateWorkingSetSize as u64
}

/// Stops a sandbox and keeps it.
pub fn stop(sbx: &Path, name: &str) -> io::Result<()> {
    run(sbx, &["stop", name]).map(|_| ())
}

pub fn delete(sbx: &Path, name: &str) -> io::Result<()> {
    run(sbx, &["rm", "--force", name]).map(|_| ())
}

/// Stops the service and every sandbox that is running. It keeps their files.
pub fn stop_all(sbx: &Path) -> io::Result<()> {
    run(sbx, &["daemon", "stop"])?;
    // To read the sandboxes while the service is closing would start it again.
    for _ in 0..50 {
        if service_memory().is_none() {
            break;
        }
        sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Stops the service if it has nothing to do. A sandbox may have started since Berth looked.
pub fn free_memory(sbx: &Path) -> io::Result<()> {
    if read(sbx).running().next().is_some() {
        return Ok(());
    }
    stop_all(sbx)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{AGENTS, OwnAgent, Sandboxes, parse, parse_sandboxes, sandbox_name, supported};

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
            [
                "run", "--name", &name, "--cpus", "2", "--memory", "4g", "--model", "gemma4",
                "claude", "app"
            ]
        );
        assert_eq!(
            agent("Mine = --clone claude").run(folder.clone()),
            [
                "run", "--name", &name, "--cpus", "2", "--memory", "4g", "--clone", "claude", "app"
            ]
        );
        assert_eq!(
            agent("Mine = claude -- --resume").run(folder),
            [
                "run", "--name", &name, "--cpus", "2", "--memory", "4g", "claude", "app", "--",
                "--resume"
            ]
        );
    }

    #[test]
    fn limits_the_sandboxes_of_the_built_in_agents() {
        assert_eq!(
            AGENTS[0].run("app".into()),
            ["run", "--cpus", "2", "--memory", "4g", "claude", "app"]
        );
    }

    #[test]
    fn finds_the_sandbox_that_an_agent_has_on_a_folder() {
        let own = parse("Mine = --model gemma4 claude").unwrap();
        let name = sandbox_name("Mine", Path::new("work/shop"));
        let text = format!(
            r#"[
                {{"name": "{name}", "agent": "claude", "workspaces": ["work/shop"]}},
                {{"name": "claude-shop", "agent": "claude", "workspaces": ["work/shop"]}}
            ]"#
        );
        let all = Sandboxes {
            list: parse_sandboxes(&text).unwrap(),
            ..Default::default()
        };
        let find = |agent, folder| {
            all.of(agent, Path::new(folder), &own)
                .map(|sandbox| sandbox.name.as_str())
        };
        assert_eq!(find("Mine", "work/shop"), Some(name.as_str()));
        assert_eq!(find("Claude Code", "work/shop"), Some("claude-shop"));
        assert_eq!(find("Codex", "work/shop"), None);
        assert_eq!(find("Claude Code", "other/shop"), None);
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
    fn reads_the_list_of_sandboxes() {
        let own = parse("Claude + Kimi = --model moonshotai/kimi-k3 claude -- --resume").unwrap();
        let name = sandbox_name("Claude + Kimi", Path::new("work/shop"));
        let text = format!(
            r#"[
                {{"name": "claude-shop", "agent": "claude", "status": "running", "workspaces": ["work/shop"]}},
                {{"name": "grok-api", "agent": "grok", "status": "stopped", "workspaces": ["work/api", "work/docs"]}},
                {{"name": "{name}", "agent": "claude", "status": "running", "detached": true, "workspaces": ["work/shop"]}},
                {{"name": "shell-1", "agent": "shell"}}
            ]"#
        );
        let list = parse_sandboxes(&text).unwrap();
        let seen: Vec<_> = list
            .iter()
            .map(|item| (item.label(), item.agent(&own).0, item.running))
            .collect();
        assert_eq!(
            seen,
            [
                ("shop", "Claude Code", true),
                ("api", "Grok", false),
                ("shop", "Claude + Kimi", true),
                ("shell-1", "shell", false),
            ]
        );
        assert_eq!(list[1].agent(&own).1, Some(AGENTS[5].logo));
        assert_eq!(list[1].open(&own), ["run", "--name", "grok-api"]);
        assert_eq!(
            list[2].open(&own),
            [
                "run",
                "--name",
                &name,
                "--model",
                "moonshotai/kimi-k3",
                "claude",
                "work/shop",
                "--",
                "--resume"
            ]
        );
        assert!(parse_sandboxes("null").unwrap().is_empty());
        assert!(parse_sandboxes("No sandboxes").is_err());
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
