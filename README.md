# ⚡ Rust Torrent Downloader (Turbo v2.0)

Un cliente BitTorrent de alto rendimiento escrito en **Rust**, equipado con control de **Pausa / Reanudación (Play)** en tiempo real y optimizaciones para exprimir el **máximo ancho de banda y velocidad de red**.

---

## 🚀 Nuevas Características v2.0

### 1. ⏸️ / ▶️ Pausa y Reanudación Inteligente (Play)
- **Control en tiempo real**: Mientras la descarga está activa en la consola, puedes presionar la tecla **`[ESPACIO]`** o **`[P]`** para pausar la descarga instantáneamente y volver a presionarla para reanudar.
- **Continuar donde se quedó (Persistencia)**: Si cierras el programa (`[Q]` o `[Ctrl + C]`) o se apaga tu equipo, al volver a abrir el torrent **detecta los bloques ya guardados en disco** (`fastresume` + `overwrite`) y continúa automáticamente en el porcentaje exacto donde se quedó, sin re-descargar nada.

### 2. 🏎️ Aceleración Máxima de Velocidad (Turbo Engine)
- **Límite de Peers ampliado a 256 simultáneos** (configurable con `-m` / `--max-peers` hasta 512 o más).
- **Pipelining agresivo de bloques (`--request-window 256`)**: Mantiene hasta 256 solicitudes en vuelo por peer, saturando conexiones de fibra óptica de alta velocidad.
- **Soporte Dual TCP + uTP (`Micro Transport Protocol`)**: Conexión simultánea a clientes modernos a través de datagramas UDP congestion-controlled.
- **Apertura de puertos UPnP automática**: Abre automáticamente el puerto de escucha en tu router si cuenta con UPnP activado, permitiendo que peers externos se conecten a ti.
- **Inyección de Trackers Globales de Alta Velocidad**: Agrega automáticamente trackers públicos de primer nivel (`opentrackr`, `stealth.si`, `torrent.eu.org`, `openbittorrent`) para descubrir enjambres masivos en segundos.

---

## ⌨️ Controles en Vivo

Durante la descarga en la terminal puedes presionar:

| Tecla | Acción |
|---|---|
| **`[ESPACIO]`** o **`[P]`** | **Pausar** o **Reanudar** la descarga en vivo |
| **`[Q]`** o **`[Esc]`** | Salir guardando el progreso |
| **`[Ctrl + C]`** | Interrumpir la aplicación de forma segura |

---

## 💻 Ejemplos de Uso

### 1. Modo Interactivo
```powershell
cargo run --release
```
O ejecutando el binario directamente:
```powershell
.\target\release\rust_torrent.exe
```
Pega tu enlace Magnet o la ruta al archivo `.torrent` (por ejemplo `debian_netinst.torrent`) y pulsa `Enter`.

### 2. Modo Turbo con argumentos CLI
```powershell
# Descarga normal con valores optimizados por defecto
.\target\release\rust_torrent.exe -s "debian_netinst.torrent" -o "./downloads"

# Descarga con velocidad extrema (hasta 512 peers y ventana de 512 bloques)
.\target\release\rust_torrent.exe -s "debian_netinst.torrent" -m 512 --request-window 512
```

---

## ⚙️ Opciones de Línea de Comandos

| Flag | Nombre largo | Descripción | Valor por defecto |
|---|---|---|---|
| `-s` | `--source` | Enlace magnet o ruta a archivo `.torrent` | *Modo interactivo* |
| `-o` | `--output` | Carpeta de descarga | `./downloads` |
| `-m` | `--max-peers` | Cantidad máxima de peers conectados a la vez | `256` |
| | `--request-window` | Bloques simultáneos solicitados por peer | `256` |
| `-h` | `--help` | Muestra la ayuda del programa | - |
