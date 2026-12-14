# Berth

Cliente de escritorio nativo para gestionar contenedores Docker y seguir sus logs en Windows. Escrito en Rust con GPUI, Berth reúne las métricas y los mensajes de varios servicios en una sola ventana.

## Inicio rápido

Si ya tienes `berth.exe`, ábrelo en Windows 10 u 11 x64. Berth puede conectarse a Docker Desktop, a Docker Engine en WSL2 o instalar su propio motor.

Para compilar desde el código fuente, instala [Rust estable](https://rustup.rs/) con Cargo y las herramientas de compilación de C++ para Windows (MSVC y Windows SDK).

```powershell
git clone https://github.com/edzondev/berth.git
cd berth
cargo run --locked
```

Para generar el ejecutable optimizado, usa `cargo build --release --locked`. Lo encontrarás en `target/release/berth.exe`.

### Instalar el motor de Berth

1. Comprueba que [WSL2 esté habilitado](https://learn.microsoft.com/es-es/windows/wsl/install) con `wsl --status`. Necesitas conexión a internet para la instalación.
2. Si Berth no encuentra un motor ni una distribución compatible, pulsa **Instalar motor Berth** en el panel izquierdo. Verás el progreso bajo el botón. Si falla un paso, corrige el problema indicado y vuelve a pulsarlo.
3. Espera a que **WSL2 · berth-engine** aparezca en verde. Abre una **PowerShell nueva** para que reciba el PATH actualizado y prueba los comandos siguientes.

```powershell
docker ps
docker compose version
docker run --rm hello-world
```

Para iniciar un proyecto, ejecuta `docker compose up` en la carpeta que contiene su archivo `compose.yaml`. Los comandos usan el canal local `\\.\pipe\docker_engine` con el contexto predeterminado de Docker. Si apuntan a otro motor, revisa `docker context show`, `$env:DOCKER_CONTEXT` y `$env:DOCKER_HOST`.

Berth importa Alpine en una distribución WSL2 llamada `berth-engine` e instala Docker, Compose y socat allí. El instalador verifica las descargas con SHA-256 y reutiliza los componentes instalados en cada reintento.

| Ubicación | Contenido |
| --- | --- |
| `%LOCALAPPDATA%\Berth\wsl\berth-engine` | Disco de la distribución con las imágenes, los contenedores y los volúmenes. |
| `%LOCALAPPDATA%\Berth\cache` | Descargas y estado de la instalación. |
| `%LOCALAPPDATA%\Berth\bin` | Cliente `docker.exe`. Solo se añade al PATH del usuario. |
| `%USERPROFILE%\.docker\cli-plugins\docker-compose.exe` | Plugin de Compose para Windows. Se conserva si ya existe. |

Mantén Berth abierto mientras uses su motor. El selector superior permite encenderlo, apagarlo y **Abrir carpeta de Berth**. Al cerrar la aplicación se apagan el motor que inició Berth y su canal local. Cuando vuelvas a abrirla, pulsa **Encender motor** si aparece desconectado.

### Desinstalación manual

1. Guarda los datos que quieras conservar y cierra Berth. Comprueba con `wsl -l -v` que la distribución se llama exactamente `berth-engine`.
2. **El siguiente comando elimina definitivamente esa distribución y todos sus contenedores, imágenes y volúmenes.** Ejecútalo solo si quieres borrar sus datos.

   ```powershell
   wsl --unregister berth-engine
   ```

3. En **Variables de entorno → Variables de usuario → Path**, quita únicamente la entrada de `%LOCALAPPDATA%\Berth\bin` si la añadió Berth.
4. Elimina la carpeta `%LOCALAPPDATA%\Berth` y el ejecutable de Berth. Elimina `%USERPROFILE%\.docker\cli-plugins\docker-compose.exe` solo si lo instaló Berth y no lo necesitas para otros motores. Conserva el resto de `.docker`.

## Uso

| Acción | Cómo hacerlo |
| --- | --- |
| Buscar un servicio | Pulsa **Ctrl+K** y escribe parte del proyecto, contenedor o imagen. |
| Expandir o contraer un proyecto | Haz clic en su encabezado. El contador indica cuántos contenedores están en ejecución sobre el total. |
| Iniciar, reiniciar o detener | Usa los botones de la derecha de cada fila. |
| Ver logs combinados | Haz clic en las filas de varios contenedores. La barra de color de cada fila coincide con su etiqueta y su nombre en el visor. |
| Dejar de seguir un contenedor | Vuelve a pulsar la fila o cierra su etiqueta con **×**. Sus líneas se eliminan del visor. |
| Filtrar mensajes | Escribe parte del mensaje o del nombre en **Filtrar en logs…**. Combina la búsqueda con **Todos**, **Warn** o **Error**. Los niveles son exactos. |
| Inspeccionar una ráfaga | Pulsa **Pausar** para congelar la vista y **Reanudar** para incorporar los mensajes pendientes. |
| Empezar con el visor vacío | Pulsa **Limpiar**. Se vacían ambos buffers y las suscripciones siguen activas. |

Los proyectos se agrupan por la etiqueta `com.docker.compose.project`. Los contenedores sin esa etiqueta aparecen al final, en `standalone`.

### Métricas y logs

- Berth consulta el listado cada dos segundos y solicita CPU y RAM solo para contenedores en ejecución. La CPU puede mostrar `—` hasta disponer de dos muestras.
- Cada suscripción solicita las últimas 200 líneas del contenedor y sigue recibiendo `stdout` y `stderr`. Las líneas se ordenan cronológicamente y muestran la hora local de Windows con precisión de milisegundos.
- El nivel se infiere del mensaje. Una línea de `stderr` puede aparecer como **INFO**.
- El visor conserva las últimas **5.000 líneas** entre todos los contenedores. Durante una pausa guarda hasta **1.000 líneas nuevas**. Al alcanzar cada límite descarta las más antiguas.
- Los logs y la selección se mantienen en memoria y se pierden al cerrar Berth.

## Rendimiento

Medido el 13-12-2026 en Windows 11 Pro, i9-14900KF (32 hilos), 64 GB RAM, tras un reinicio limpio y con una sola herramienta abierta a la vez. Mediana de 3 corridas de 60 s. La RAM y el CPU incluyen la VM de WSL2 (VmmemWSL). El CPU es el % de un núcleo.

### En reposo (motor encendido, 0 contenedores)

| | RAM (working set) | RAM (privada) | CPU | Motor listo |
|---|---|---|---|---|
| **Berth** | **1500 MB** | **1481 MB** | **0,10 %** | **2,3 s**¹ |
| Docker Desktop | 2832 MB | 2779 MB | 1,22 % | 3,9 s |
| Podman Desktop | 2212 MB | 2057 MB | 4,44 % | 8,2 s |

### Con 3 contenedores corriendo

| | RAM (working set) | RAM (privada) | CPU | Motor listo |
|---|---|---|---|---|
| **Berth** | **1887 MB** | **1781 MB** | **0,36 %** | **2,3 s**¹ |
| Docker Desktop | 3135 MB | 3075 MB | 1,09 % | 3,5 s |
| Podman Desktop | 2394 MB | 2248 MB | 3,80 % | 8,3 s |

### Disco

| | Programa | Instalación limpia (programa + motor) |
|---|---|---|
| **Berth** | **64 MB** | **410 MB** |
| Docker Desktop | 3299 MB | —² |
| Podman Desktop | 632 MB | —² |

¹ El tiempo de Berth incluye el clic manual en "Encender", así que el arranque real es algo menor.

² No se midió en limpio: sus discos de datos ya tenían las imágenes de prueba (Docker Desktop 5569 MB y Podman Desktop 3271 MB en total con ellas).

La mayor parte del consumo restante es la VM de WSL2 en sí, que Berth no controla: berth.exe solo usa entre 0,03 % y 0,10 % de CPU.

## Conexión a Docker

Berth prueba los siguientes destinos en orden y valida la conexión con `ping`.

1. El destino configurado en `DOCKER_HOST`, si la variable existe.
2. El canal con nombre de Windows `\\.\pipe\docker_engine`.
3. El endpoint HTTP local `http://127.0.0.1:2375`, útil si ya tienes Docker Engine en WSL2 accesible desde Windows.

Si aparece **Docker Engine no disponible**, comprueba que el motor esté iniciado y revisa `$env:DOCKER_HOST` en PowerShell. Si usas el endpoint HTTP local, puedes verificarlo con `curl.exe http://127.0.0.1:2375/_ping`. Una respuesta `OK` indica que el motor responde.

> [!WARNING]
> El puerto 2375 usa HTTP sin cifrado. Mantén el acceso restringido al equipo local. Con Docker Desktop puedes utilizar el canal con nombre sin habilitar TCP.

## Desarrollo

El proyecto utiliza un único crate. La interfaz recibe eventos por canales asíncronos y el trabajo con Docker se ejecuta en Tokio sobre un hilo dedicado.

| Archivo | Responsabilidad |
| --- | --- |
| [main.rs](src/main.rs) | Arranque de GPUI, ventana, canales y runtime de Tokio. |
| [bridge.rs](src/bridge.rs) | Instalación del motor, control de WSL2 y puente entre el canal de Windows y el socket de Docker. |
| [build.rs](build.rs) | Integración del ícono de Windows desde `assets/berth.ico`. |
| [docker.rs](src/docker.rs) | Conexión mediante Bollard, acciones, métricas, suscripciones y procesamiento de logs. |
| [state.rs](src/state.rs) | Estado de la interfaz, selección, filtros y buffers acotados. |
| [ui.rs](src/ui.rs) | Paneles, controles, atajos y lista virtualizada de logs. |

### Verificación local

```powershell
cargo fmt --check
cargo check --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
```

La prueba de instalación está desactivada por defecto. En una máquina de pruebas con WSL2 y el canal de Docker libre, cierra Berth y ejecuta `cargo test --locked install_and_run_hello_world -- --ignored --nocapture`. La prueba instala la distribución y los clientes, modifica el PATH de usuario, ejecuta `hello-world` por el canal de Windows y apaga el motor. La instalación permanece en el equipo.
