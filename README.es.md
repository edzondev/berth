<p align="center">
  <img src="docs/icon.png" width="128" alt="Berth" />
</p>

<h1 align="center">Berth</h1>

<p align="center">
  <strong>Usa contenedores en Windows sin Docker Desktop.</strong><br>
  Una app nativa y pequeña con su propio motor de Docker, escrita en Rust.
</p>

<p align="center">
  <a href="https://github.com/edzondev/berth/releases">Descargar para Windows</a> ·
  <a href="https://berth.coolsubdomain.workers.dev">Web</a> ·
  <a href="#compilar-desde-el-código">Compilar desde el código</a> ·
  <a href="README.md">Read in English</a>
</p>

<p align="center">
  <img src="docs/demo.gif" width="1120" alt="Berth muestra los contenedores de un proyecto Compose y sus logs. Después, en Kubernetes, una app no arranca porque su imagen está mal escrita. Berth dice por qué y, al corregirla, corre con tres copias." /><br>
  <sub>La ventana de muestra de la web, con contenedores inventados.</sub>
</p>

Sigue escribiendo `docker` y `docker compose` en cualquier terminal, y mira tus contenedores, logs, imágenes y volúmenes en una sola ventana. En reposo, Berth usa [cerca de la mitad de memoria](#rendimiento) que Docker Desktop. Es gratis y de código abierto, sin crear ninguna cuenta de Berth.

## Funciones

### Tus comandos de Docker, sin cambios

- Usa `docker` y `docker compose` desde Windows por `\\.\pipe\docker_engine`, sin abrir puertos TCP.
- Monta tus carpetas de Windows como siempre, con `-v C:\codigo:/app` o `./src:/app` en Compose.
- Construye imágenes con BuildKit, incluidos los montajes de caché y los secretos.
- Llega desde cualquier contenedor a los servidores que corren en Windows con `host.docker.internal`.
- Usa el mismo motor desde Ubuntu u otra distribución de WSL.

### Todo en una ventana

- Inicia, detén o reinicia un contenedor o un proyecto Compose entero, y elimina los contenedores que ya no usas. Abre sus puertos en el navegador, o una shell en una terminal.
- Sigue los logs de un proyecto entero o combina contenedores con Ctrl+clic. Pausa la vista, filtra por texto o nivel y copia lo que ves.
- Consulta CPU, RAM, puertos, variables de entorno y montajes de cada contenedor.
- Descarga una imagen y mira su progreso. Ejecútala con nombre, puertos, variables y una carpeta o un volumen.
- Exporta un volumen a un archivo e impórtalo como uno nuevo.
- Elige tema oscuro o claro.

### Kubernetes, sin la terminal

- Enciende un clúster pequeño en **Settings**. Hasta entonces está apagado y no usa memoria.
- Despliega una imagen con un formulario, incluidas las que acabas de construir. Elige cuántas copias corren, sigue sus logs y abre la app en el navegador.
- Cuando una app no arranca, Berth te dice por qué.

### Agentes de código en un sandbox

- Abre Claude Code, Codex, Copilot, Cursor, Devin, Grok, Kiro u OpenCode en una carpeta dentro de un [Docker Sandbox](https://docs.docker.com/ai/sandboxes/), una máquina virtual propia.
- Añade tus propios agentes, o los mismos con otro modelo.

### Un motor que no estorba

- Corre en `berth-engine`, un Alpine Linux mínimo para WSL2, aparte de tus otras distribuciones.
- Actualiza Docker desde **Settings**.
- Revisa cuánto disco ocupan las imágenes, los volúmenes y la caché de build, elimina lo que ya no usas y devuelve el espacio a Windows.
- Si Docker Desktop ya ofrece el canal de Docker, Berth usa su motor sin arrancar otro.

## Rendimiento

Windows 11, i9-14900KF, 64 GB. Mediana de 3×60 s tras reinicio limpio. RAM y CPU incluyen la VM de WSL2 (VmmemWSL); CPU = % de un núcleo.

| Herramienta    | RAM en reposo | RAM con 3 contenedores | CPU en reposo | CPU con 3 contenedores | Motor listo | Programa en disco |
| -------------- | ------------- | ---------------------- | ------------- | ---------------------- | ----------- | ----------------- |
| **Berth**      | **1481 MB**   | **1781 MB**            | **0,10 %**    | **0,36 %**             | **2,3 s**¹  | **164 MB**        |
| Docker Desktop | 2779 MB       | 3075 MB                | 1,22 %        | 1,09 %                 | 3,9 s       | 3299 MB           |
| Podman Desktop | 2057 MB       | 2248 MB                | 4,44 %        | 3,80 %                 | 8,2 s       | 632 MB            |

- RAM = memoria privada del proceso más la VM de WSL2.
- El tamaño del programa de Berth es de la versión 0.3.1: `berth.exe`, `docker`, Compose y el cliente de BuildKit. Kubernetes suma `kubectl`, 60 MB, si no lo tienes.
- Una instalación limpia de la versión 0.1.2 (programa + motor) ocupaba 410 MB. El cliente de BuildKit, incluido desde la 0.1.3, suma 67 MB.
- ¹ Incluye el clic manual en "Start engine".

## Instalación

Necesitas Windows 10/11 x64 con WSL2. Si aún no lo tienes, ejecuta `wsl --install`.

Descarga `berth.exe` desde [Releases](https://github.com/edzondev/berth/releases) y ábrelo. Es portable y no requiere instalador.

La primera vez, pulsa **Install engine**. Para volver a arrancarlo, pulsa **Start engine**.

Abre una nueva ventana de PowerShell y prueba:

```powershell
docker run --rm hello-world
```

### Compilar desde el código

Necesitas Rust estable y MSVC Build Tools.

```powershell
git clone https://github.com/edzondev/berth.git
cd berth
cargo build --release --locked
```

## Conviene saber

- Las carpetas de Windows son más lentas que los volúmenes de Docker, y los contenedores no reciben aviso cuando cambia un archivo en ellas. Para recargar tu código, usa `docker compose watch` con una sección `develop.watch` en lugar de montar la carpeta.
- Para usar `docker` desde Ubuntu u otra distribución de WSL, actívalo en **Settings**, en **Docker in Linux**. Berth pone ahí la línea de comandos de Docker y la quita al desactivarlo. Funciona con una distribución a la vez, y los contenedores solo ven sus carpetas de `/home`, a la velocidad de Linux. La distribución necesita systemd y no tener su propio Docker. Al arrancar el motor, también arranca un momento la distribución.
- Los contenedores pueden usar los discos fijos conectados al arrancar el motor. Para memorias USB y unidades de red, copia antes los archivos.
- `host.docker.internal` llega a los servidores que escuchan en todas las interfaces (`0.0.0.0`), no solo en `127.0.0.1`, y el firewall de Windows tiene que permitirlo. Necesita el modo de red predeterminado de WSL (NAT).
- El motor guarda hasta 20 GB de caché de build y los últimos 30 MB de logs de cada contenedor nuevo. Para cambiarlo, edita `/etc/docker/daemon.json` en `berth-engine`. Berth nunca reemplaza ese archivo.
- Berth actualiza Docker desde **Settings**, en **Updates**, con su motor encendido. El motor recibe los paquetes de su versión de Alpine Linux. `docker.exe`, Compose y Buildx reciben las versiones que trae tu Berth. Actualizar el motor para los contenedores; tus imágenes y volúmenes se quedan.
- **Settings** muestra el espacio que Docker ocupa en tu PC y cuánto está vacío. Recuperarlo necesita WSL 3.0 o posterior. Para actualizar WSL, ejecuta `wsl --update`.
- Kubernetes es un solo nodo de [k3s](https://k3s.io) que se enciende en **Settings**. Funciona con el motor propio de Berth y queda apagado al reiniciar el motor. En reposo añade unos 800 MB de memoria, y nada cuando está apagado. Berth añade un contexto `berth` para `kubectl` y nunca cambia el actual: usa `kubectl --context berth`. Antes copia tu configuración en `config.before-berth`. Descarga `kubectl` solo si no lo tienes. Uno muy antiguo puede no entenderse con el clúster, que es Kubernetes 1.37.
- La página **Kubernetes** aparece cuando tienes un clúster y muestra las apps (Deployments) de su namespace `default`. **Deploy** copia tus imágenes locales al clúster, y **Restart** vuelve a copiar el último build. La página puede editar las apps que desplegó ella. Las de `kubectl` se pueden abrir, reiniciar, escalar y borrar. No hay Ingress ni LoadBalancer.
- Una app se abre en tu PC solo cuando pulsas **Open**, en una dirección a la que solo llega tu PC, y hasta que se cierra Berth o el clúster. Los datos que guarda una app se borran con ella. Las contraseñas de sus variables quedan en el clúster como texto plano, así que no uses las reales.
- Para usar una imagen local desde tu propio manifiesto, pulsa **Use in Kubernetes** en **Images** y luego **Only copy it**, y otra vez después de cada build. Si su etiqueta es `latest`, añade `imagePullPolicy: Never` a tu manifiesto.
- Los sandboxes necesitan Windows 11, una cuenta de Docker y `sbx` 0.55.2 o posterior, el programa de Docker, que Berth no instala. La página **Sandboxes** muestra los comandos. No usan el motor de Berth.
- La mayoría de los agentes te piden iniciar sesión la primera vez. Copilot necesita un token de GitHub antes de abrirlo: `sbx secret set github --command 'gh auth token'`. OpenCode necesita una clave de tu proveedor de modelos: pulsa **Add API key** en la misma página. `sbx` la pide en una terminal y la guarda en Windows. Grok no viene con `sbx`, que lo descarga de Docker Hub la primera vez y puede pedirte que apruebes sus permisos.
- Tus propios agentes van en `%LOCALAPPDATA%\Berth\agents.txt`, uno por línea: un nombre, `=` y lo que va después de `sbx run`. **Add your own** abre el archivo, que explica el resto. Cada línea tiene su propio sandbox en cada carpeta. Elegir un modelo es experimental en `sbx`, y Berth no lo activa por ti.
- Un agente en un sandbox puede cambiar o borrar cualquier cosa de la carpeta que elijas, y dejar archivos que luego se ejecutan en tu PC, como hooks de Git o tareas del editor. Revisa lo que hizo. Para darle una copia de un proyecto Git, usa el ejemplo con `--clone` de `agents.txt`.
- La misma página muestra tus sandboxes y la memoria que usan. Ahí los abres, los paras o los borras. El servicio de `sbx` sigue en memoria al parar el último, hasta que pulsas **Free memory**.

## Desinstalar

- Si usas `docker` desde otra distribución de WSL, desactívalo en **Settings**.
- Si usaste Kubernetes, pulsa **Delete cluster** en **Settings**. También quita el contexto `berth` de `kubectl`.
- Ejecuta `wsl --unregister berth-engine`. **Esto borra las imágenes, los contenedores y los volúmenes del motor de Berth.**
- Quita `%LOCALAPPDATA%\Berth\bin` del `PATH` de usuario.
- Borra la carpeta `%LOCALAPPDATA%\Berth` y el archivo `berth.exe`.

## Licencia

Berth es software libre bajo la licencia MIT. Puedes usarlo, copiarlo, modificarlo y compartirlo gratis; consulta el archivo [LICENSE](LICENSE).

Berth no está afiliado ni respaldado por Docker, Inc. Docker es una marca registrada de Docker, Inc.
