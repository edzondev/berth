# Roadmap

What comes next, in order. Each version ships on its own, and the order can change.

Every feature follows one rule: **what you don't use costs nothing**. No threads, timers or processes stay behind when a feature is off.

## 0.3.0 · Everyday work without a terminal

### Keep Docker up to date

Berth installs Docker once and never updates it, so an old installation gets no security patches.

- Update Docker Engine, Compose and Buildx from Settings.
- Say what stops before it happens. Containers, images and volumes stay.

### Images, volumes and logs

- Pull an image and see its progress.
- Run an image with a name, ports, variables and one folder or volume. Anything more complex belongs in a Compose file.
- Export a volume to a file, and import it back.
- Copy logs.

Not included: build history (`docker buildx history ls` shows it) and browsing the files of a volume.

### Kubernetes

- One switch in Settings starts a small cluster: a single `k3s` container.
- `kubectl` is downloaded the first time you turn it on, if you don't have it.
- A `berth` context is added. Your current context never changes.
- Use a local image in the cluster.
- Delete the cluster and everything in it.

Not included: Ingress, LoadBalancer, Helm, a web dashboard and more than one node.

**Condition:** turned on, Berth uses less memory than Docker Desktop without Kubernetes. Turned off, it gives everything back.

The first condition was a limit of 500 MB, and the cluster doesn't meet it. Measured on Windows, it adds 795 MB while idle, and 3 MB two minutes after it's turned off. We changed the limit because Berth with the cluster would use about 2276 MB (1481 + 795, a sum and not a measurement), and Docker Desktop without Kubernetes uses 2779 MB.

## 0.3.1 · Kubernetes without a terminal

- See your apps, their copies and their logs. When one doesn't run, Berth says why.
- Deploy an image with a form: its port, variables, copies and one folder to keep.
- Edit, restart, scale and delete an app.
- Open an app in the browser. It takes one hidden `kubectl` for each open app, and none if you don't open any.

Not included: writing YAML, other namespaces and anything that isn't a Deployment. `kubectl` does that.

## 0.4.0 · Easy to install, easy to trust

- Install with `winget`.
- Sign the `.exe` and the `.msi`, so that Windows recognizes who made them. Still to decide: a certificate may cost money.

No new features in this version.

## Out of scope

Docker Hub login and stored credentials, Swarm, extensions, telemetry, remote engines, Podman, MCP and a virtual machine of our own.
