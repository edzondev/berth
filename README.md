# Berth

Cliente de escritorio nativo para gestionar contenedores Docker y seguir sus logs en Windows. Escrito en Rust con GPUI, Berth reúne las métricas y los mensajes de varios servicios en una sola ventana.

## Inicio rápido

Necesitas [Rust estable](https://rustup.rs/) con Cargo y las herramientas de compilación de C++ para Windows (MSVC y Windows SDK). Para trabajar con contenedores, inicia Docker Desktop o un Docker Engine accesible desde Windows.

```powershell
git clone https://github.com/edzondev/berth.git
cd berth
cargo run --locked
```

Si Docker está apagado, Berth abre la ventana y vuelve a intentar la conexión cada tres segundos.

Para generar el ejecutable optimizado, usa `cargo build --release --locked`. Lo encontrarás en `target/release/berth.exe`.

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
| [docker.rs](src/docker.rs) | Conexión mediante Bollard, acciones, métricas, suscripciones y procesamiento de logs. |
| [state.rs](src/state.rs) | Estado de la interfaz, selección, filtros y buffers acotados. |
| [ui.rs](src/ui.rs) | Paneles, controles, atajos y lista virtualizada de logs. |

### Verificación local

```powershell
cargo fmt --check
cargo check --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
```
