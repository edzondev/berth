<p align="center">
  <img src="docs/icon.png" width="128" alt="Berth" />
</p>

<h1 align="center">Berth</h1>

<p align="center">
  <strong>Run containers on Windows without Docker Desktop.</strong><br>
  A small native app with its own Docker Engine, written in Rust.
</p>

<p align="center">
  <a href="https://github.com/edzondev/berth/releases">Download for Windows</a> ·
  <a href="https://berth.coolsubdomain.workers.dev">Website</a> ·
  <a href="#build-from-source">Build from source</a> ·
  <a href="README.es.md">Leer en español</a>
</p>

<p align="center">
  <img src="docs/demo.gif" width="1120" alt="Berth showing the containers of a Compose project and their logs. Then, in Kubernetes, an app doesn’t start because its image is misspelled. Berth says why, and after the fix it runs with three copies." /><br>
  <sub>The sample window of the website, with made-up containers.</sub>
</p>

Keep typing `docker` and `docker compose` in any terminal, and see your containers, logs, images and volumes in one window. At rest, Berth uses [about half the memory](#light-by-design) of Docker Desktop. It’s free and open source, with no Berth account to create.

## Features

### Your Docker commands, unchanged

- Use `docker` and `docker compose` from Windows through `\\.\pipe\docker_engine`, without opening TCP ports.
- Mount your Windows folders as you always have, with `-v C:\code:/app` or `./src:/app` in Compose.
- Build images with BuildKit, including cache mounts and secrets.
- Reach the servers that run on Windows from any container at `host.docker.internal`.
- Use the same engine from Ubuntu or another WSL distribution.

### Everything in one window

- Start, stop, or restart a container or a whole Compose project, and remove the containers you no longer need. Open their ports in your browser, or a shell in a terminal.
- Follow the logs of a whole project, or combine containers with Ctrl+click. Pause the view, filter by text or log level, and copy what you see.
- Check each container’s CPU and RAM usage, ports, environment variables, and mounts.
- Pull an image and see its progress. Run it with a name, ports, variables and one folder or volume.
- Export a volume to a file and import it back as a new one.
- Choose a dark or a light theme.

### Kubernetes, without a terminal

- Turn on a small cluster in **Settings**. It stays off, and uses no memory, until you do.
- Deploy an image with a form, including the ones you just built. Choose how many copies run, follow their logs, and open the app in your browser.
- When an app doesn’t start, Berth says why.

### Coding agents in a sandbox

- Open Claude Code, Codex, Copilot, Cursor, Devin, Grok, Kiro, or OpenCode on a folder inside a [Docker Sandbox](https://docs.docker.com/ai/sandboxes/), a virtual machine of its own.
- Add your own agents, or the same ones with another model.

### An engine that stays out of the way

- It runs in `berth-engine`, a minimal Alpine Linux for WSL2, apart from your other distributions.
- Update Docker from **Settings**.
- See how much disk space images, volumes and the build cache use, remove what you no longer need, and give the space back to Windows.
- If Docker Desktop already provides the Docker named pipe, Berth uses its engine without starting another one.

## Light by design

Windows 11, i9-14900KF, 64 GB. Median of three 60-second runs after a clean reboot. RAM and CPU figures include the WSL2 VM (VmmemWSL). CPU usage is a percentage of one core.

| Tool           | Idle RAM      | RAM with 3 containers  | Idle CPU      | CPU with 3 containers  | Engine ready | App size on disk  |
| -------------- | ------------- | ---------------------- | ------------- | ---------------------- | ------------ | ----------------- |
| **Berth**      | **1481 MB**   | **1781 MB**            | **0.10 %**    | **0.36 %**             | **2.3 s**¹  | **164 MB**        |
| Docker Desktop | 2779 MB       | 3075 MB                | 1.22 %        | 1.09 %                 | 3.9 s       | 3299 MB           |
| Podman Desktop | 2057 MB       | 2248 MB                | 4.44 %        | 3.80 %                 | 8.2 s       | 632 MB            |

- RAM includes the process’s private memory and the WSL2 VM.
- Berth’s app size is from version 0.3.1: `berth.exe`, `docker`, Compose and BuildKit’s client. Kubernetes adds `kubectl`, 60 MB, if you don’t have it.
- A clean installation of version 0.1.2 (app + engine) took up 410 MB. BuildKit’s client, included since 0.1.3, adds 67 MB.
- ¹ Includes the time it takes to click “Start engine” manually.

## Installation

You need Windows 10 or 11 (x64) with WSL2. If you don’t have WSL2 yet, run `wsl --install`.

Download `berth.exe` from [Releases](https://github.com/edzondev/berth/releases) and open it. It’s portable and requires no installer.

On first launch, click **Install engine**. To start the engine again, click **Start engine**.

Open a new PowerShell window and try the following command.

```powershell
docker run --rm hello-world
```

### Build from source

You’ll need stable Rust and MSVC Build Tools.

```powershell
git clone https://github.com/edzondev/berth.git
cd berth
cargo build --release --locked
```

## Good to know

- Windows folders are slower than Docker volumes, and containers get no notice when a file changes in them. To reload your code, use `docker compose watch` with a `develop.watch` section instead of mounting the folder.
- To use `docker` from Ubuntu or another WSL distribution, turn it on in **Settings**, under **Docker in Linux**. Berth puts Docker’s command line there and takes it out when you turn it off. It works with one distribution at a time, and containers only see its folders under `/home`, at Linux speed. The distribution needs systemd, and no Docker of its own. When the engine starts, so does the distribution, for a moment.
- Containers can use the fixed drives that are connected when the engine starts. For USB sticks and network drives, copy the files first.
- `host.docker.internal` reaches servers that listen on every interface (`0.0.0.0`), not only on `127.0.0.1`, and Windows Firewall has to allow them. It needs WSL’s default networking mode (NAT).
- The engine keeps up to 20 GB of build cache and the last 30 MB of logs of each new container. To change it, edit `/etc/docker/daemon.json` in `berth-engine`. Berth never replaces that file.
- Berth updates Docker from **Settings**, under **Updates**, while its engine is on. The engine gets the packages of its Alpine Linux version. `docker.exe`, Compose, and Buildx get the versions that come with your Berth. Updating the engine stops the containers, and your images and volumes stay.
- **Settings** shows the disk space that Docker takes on your PC and how much of it is empty. Getting it back needs WSL 3.0 or later. To update WSL, run `wsl --update`.
- Kubernetes is a single [k3s](https://k3s.io) node, which you turn on in **Settings**. It works with Berth’s own engine and stays off after the engine restarts. While idle it adds about 800 MB of memory, and nothing when it’s off. Berth adds a `berth` context for `kubectl` and never changes the current one: use `kubectl --context berth`. Before that, it copies your configuration to `config.before-berth`. It downloads `kubectl` only if you don’t have it. A very old one may not understand the cluster, which is Kubernetes 1.37.
- The **Kubernetes** page appears once you have a cluster, and shows the apps (Deployments) of its `default` namespace. **Deploy** copies your local images to the cluster, and **Restart** copies the latest build again. The page can edit the apps that it deployed. The ones from `kubectl` can be opened, restarted, scaled, and deleted. There is no Ingress or LoadBalancer.
- An app is open on your PC only after you choose **Open**, at an address that only your PC can reach, and until Berth or the cluster closes. The data that an app keeps is deleted with the app. Passwords in its variables are stored in the cluster as plain text, so don’t use real ones.
- To use a local image from your own manifest, choose **Use in Kubernetes** in **Images**, then **Only copy it**, and again after each build. If its tag is `latest`, add `imagePullPolicy: Never` to your manifest.
- Sandboxes need Windows 11, a Docker account, and Docker’s `sbx` 0.55.2 or later, which Berth does not install. The **Sandboxes** page lists the commands. They do not use Berth’s engine.
- Most agents ask you to sign in the first time. Copilot needs a GitHub token before you open it: `sbx secret set github --command 'gh auth token'`. OpenCode needs a key from your model provider: choose **Add API key** on the same page. `sbx` asks for it in a terminal and stores it in Windows. Grok does not ship with `sbx`, which downloads it from Docker Hub the first time and may ask you to approve its access.
- Your own agents go in `%LOCALAPPDATA%\Berth\agents.txt`, one per line: a name, `=`, and what goes after `sbx run`. **Add your own** opens the file, which explains the rest. Each line gets its own sandbox in each folder. Choosing a model is experimental in `sbx`, and Berth does not turn it on for you.
- An agent in a sandbox can change or delete anything in the folder you choose, and leave files that run on your PC later, such as Git hooks or editor tasks. Review what it did. To give it a copy of a Git project instead, use the `--clone` example in `agents.txt`.
- The same page shows your sandboxes and the memory they use. Open, stop, or delete them there. The `sbx` service stays in memory after the last one stops, until you choose **Free memory**.

## Uninstall

- If you use `docker` from another WSL distribution, turn that off in **Settings**.
- If you used Kubernetes, choose **Delete cluster** in **Settings**. It also removes the `berth` context of `kubectl`.
- Run `wsl --unregister berth-engine`. **This deletes all images, containers, and volumes stored by Berth’s engine.**
- Remove `%LOCALAPPDATA%\Berth\bin` from your user `PATH`.
- Delete the `%LOCALAPPDATA%\Berth` folder and the `berth.exe` file.

## License

See [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines.

Berth is free software under the MIT License. You can use, copy, modify, and share it free of charge. See [LICENSE](LICENSE) for details.

Berth is not affiliated with or endorsed by Docker, Inc. Docker is a registered trademark of Docker, Inc.
