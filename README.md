# Spotifast con controles de teclado

Fork de [Spotifast](https://github.com/crmne/spotifast) (por [crmne](https://github.com/crmne)) con controles de teclado para el reproductor, probados en Windows.

Spotifast es un cliente de Spotify nativo y rápido, escrito en Rust. Este fork no cambia nada de eso: solo añade atajos de teclado para moverte por la canción y controlar el volumen sin tocar el ratón.

> **Fork, no proyecto oficial.** No está afiliado a Spotify ni al proyecto original. Si quieres el Spotifast oficial, está en [crmne/spotifast](https://github.com/crmne/spotifast).

## Qué cambió

Todo el cambio está en 4 archivos, sobre el `main` de upstream en el commit `7a1ea40` (después de Spotifast 0.18.0):

- `src/ui/keys.rs` — los atajos nuevos.
- `src/settings.rs` — el ajuste nuevo `seek_step_seconds`.
- `src/ui/settings.rs` — el control deslizante "Seek step" en Configuración > Reproducción.
- `docs/_guide/using-spotifast.md` — la guía actualizada con los atajos.

Sin dependencias nuevas. Sin cambios en la interfaz salvo el ajuste nuevo.

### Atajos nuevos

| Tecla | Qué hace |
|---|---|
| `1`–`9` | Saltar al 10%–90% de la canción |
| `0` | Saltar al inicio de la canción |
| `←` / `→` | Retroceder / avanzar por el paso configurable |
| `Shift` + `←` / `→` | Retroceder / avanzar por el mismo paso |
| `↑` / `↓` | Subir / bajar el volumen ±5, solo cuando ningún control tiene el foco |
| `Ctrl` + `↑` / `↓` | Subir / bajar el volumen ±5, siempre (en macOS, `Cmd`) |

### El paso configurable

En **Configuración > Reproducción** hay un ajuste nuevo, **"Seek step"** (paso de búsqueda): de **1 a 60 segundos**, **5 segundos por defecto**. Es lo que avanzan o retroceden `←` / `→` y `Shift` + `←` / `→`.

### Cómo se comporta con el foco

Esto está hecho así a propósito, para no robarle teclas a lo que ya las usaba:

- Con un campo de texto enfocado (por ejemplo, la búsqueda), las teclas siguen siendo para escribir: no saltan de canción ni buscan.
- Con la barra de volumen o la de búsqueda enfocadas, `←` / `→` siguen ajustando ese deslizador, como antes.
- `↑` / `↓` solo cambian el volumen cuando ningún control tiene el foco y no hay ningún menú abierto. Si hay una fila de canción, un botón o un deslizador enfocado, esos controles se quedan con las flechas, como antes.
- `Ctrl` + `↑` / `Ctrl` + `↓` (`Cmd` en macOS) cambian el volumen siempre.
- Con un diálogo abierto, los atajos de búsqueda y números no actúan.

## Versiones

### v0.3 — build completo sobre el main actual

La versión 0.3 es el build completo — **MilkDrop + audio nativo de Soloist** — del código de este fork, rebasado sobre el commit `7a1ea40` de upstream. Compilado con el workflow de este repo en GitHub Actions el 11 de diciembre de 2026.

- Release: https://github.com/BloxMan3661/spotifast-keyboard/releases/tag/v0.3
- `spotifast.exe`, 39,3 MB
- SHA-256: `e7209699edff737ba1aa5c5f7cf136a32e6bc3946c4e208bdd8e9b0e8cb55fc8`

### v0.2 — Spotifast completo con MilkDrop y controles de teclado

Build completo con MilkDrop y audio nativo de Soloist, sobre Spotifast 0.18.0 (commit `5cfb030` + parche). Probado en Windows el 11 de diciembre de 2026: los controles de teclado funcionan.

- Release: https://github.com/BloxMan3661/spotifast-teclado/releases/tag/v0.2
- `spotifast.exe`, 39,3 MB
- SHA-256: `4c0266fdbc10aed3a9adf4a25cbc87f519b88fc7c093cdc856d1eaa9b821d39a`

### v0.1 — Spotifast ligero con controles de teclado

Mismo parche, compilado **sin MilkDrop** (`--no-default-features`). Para escuchar música funciona igual; solo falta el visualizador MilkDrop.

- Release: https://github.com/BloxMan3661/spotifast-teclado/releases/tag/v0.1
- `spotifast.exe`, 37,4 MB
- SHA-256: `270f5e94aa7e7b39ef0b53ed8d3190c2415641baaec44f3f9239b78b07517bdf`

Las v0.1 y v0.2 viven en el repo privado [BloxMan3661/spotifast-teclado](https://github.com/BloxMan3661/spotifast-teclado/releases); a partir de la v0.3, los releases se publican en este fork.

## Cómo conseguirlo

### Opción 1: descargar el .exe (Windows)

Baja el `spotifast.exe` del release que quieras y ejecútalo. No necesita instalación.

Verifica el archivo con su SHA-256 antes de usarlo:

```powershell
Get-FileHash .\spotifast.exe -Algorithm SHA256
```

### Opción 2: compilarlo con GitHub Actions (sin instalar nada)

Este fork incluye el workflow `.github/workflows/build-windows.yml`:

1. Ve a la pestaña **Actions** de este repo.
2. Elige **Build Spotifast Windows (teclado)**.
3. Pulsa **Run workflow**.
4. Cuando termine (el build completo tarda unos 35 minutos), descarga el artefacto **Spotifast-Windows-teclado**, que contiene el `spotifast.exe`.

El workflow compila el build completo (MilkDrop + Soloist nativo) en `windows-latest`, con checkout v6 (el repo usa formato de objetos Git SHA-256), GLEW por vcpkg, entorno MSVC y libclang para `projectm-sys`, y verifica el `.exe` (x64, sin dependencias del runtime de MSVC, `spotifast --version` válido).

### Opción 3: compilarlo en local (Windows)

Necesitas Rust 1.98 o superior, Visual Studio 2022 con MSVC y Windows SDK, CMake, LLVM y vcpkg con `glew:x64-windows-static` (solo para el build completo).

```powershell
git clone https://github.com/BloxMan3661/spotifast-keyboard.git
cd spotifast-keyboard
cargo build --release --locked
```

El `.exe` queda en `target\release\spotifast.exe`.

Para el build ligero, sin MilkDrop:

```powershell
cargo build --release --no-default-features
```

En Linux o macOS, `cargo build --release --locked` compila igual, con sus dependencias habituales.

## Requisitos

Los mismos que Spotifast: **Spotify Premium** para reproducir en local, y una app propia en el [panel de desarrollador de Spotify](https://developer.spotify.com/dashboard) con la URI de redirección `http://127.0.0.1:8989/login` para obtener tu Client ID. La guía completa está en [Getting started](https://spotifast.rocks/getting-started/).

## Contribuir / pull request

Este fork existe para probar y distribuir el parche. Cualquier pull request al proyecto original debe seguir las reglas de [CONTRIBUTING.md](CONTRIBUTING.md) de Spotifast, en especial: un ajuste nuevo necesita la aprobación del mantenedor en un issue antes de proponerse.

## Licencia

MIT, como el proyecto original. Ver [LICENSE](LICENSE).
