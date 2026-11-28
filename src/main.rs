use anyhow::{Context, Result};
use clap::Parser;
use console::style;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use indicatif::{ProgressBar, ProgressStyle};
use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, ListenerMode, ListenerOptions, PeerConnectionOptions, Session,
    SessionOptions, SessionPersistenceConfig, TorrentStatsState,
};
use std::collections::HashSet;
use std::io::{self, IsTerminal, Write};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::time::sleep;
use url::Url;

#[derive(Parser, Debug)]
#[command(
    name = "rust_torrent",
    author = "Tu Nombre",
    version = "2.0",
    about = "🚀 Cliente BitTorrent de Alto Rendimiento en Rust con Pausa/Play y Turbo Velocidad"
)]
struct Cli {
    /// Enlace magnet o ruta a un archivo .torrent local
    #[arg(short, long)]
    source: Option<String>,

    /// Directorio donde se guardarán los archivos descargados
    #[arg(short, long, default_value = "./downloads")]
    output: PathBuf,

    /// Límite máximo de peers simultáneos (mayor número = más velocidad potencial)
    #[arg(short, long, default_value_t = 150)]
    max_peers: usize,

    /// Ventana máxima de bloques en paralelo por peer
    #[arg(long, default_value_t = 128)]
    request_window: usize,

    /// Límite de velocidad de subida en MB/s (0 = sin límite)
    #[arg(short = 'u', long, default_value_t = 8.0)]
    upload_limit: f64,
}

/// Acciones enviadas desde el lector de teclado
enum UserAction {
    TogglePause,
    Quit,
}

/// Guardián RAII para garantizar que el modo RAW de la terminal se desactive al salir
struct RawModeGuard(bool);

impl RawModeGuard {
    fn new() -> Self {
        if io::stdin().is_terminal() {
            let _ = enable_raw_mode();
            RawModeGuard(true)
        } else {
            RawModeGuard(false)
        }
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        if self.0 {
            let _ = disable_raw_mode();
        }
    }
}

/// Helper para formatear bytes en unidades legibles (B, KB, MB, GB, TB)
fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    const TB: u64 = GB * 1024;

    if bytes >= TB {
        format!("{:.2} TB", bytes as f64 / TB as f64)
    } else if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.2} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.2} KB", bytes as f64 / KB as f64)
    } else {
        format!("{} B", bytes)
    }
}

/// Helper para solicitar entrada al usuario si no se pasó por argumentos CLI
fn prompt_for_source() -> Result<String> {
    print!("{}", style("👉 Ingresa el enlace Magnet o la ruta al archivo .torrent: ").cyan().bold());
    io::stdout().flush().context("Error al limpiar stdout")?;

    let mut input = String::new();
    io::stdin().read_line(&mut input).context("Error al leer entrada del usuario")?;
    let trimmed = input.trim().to_string();

    if trimmed.is_empty() {
        anyhow::bail!("No se ingresó ningún enlace o ruta.");
    }
    Ok(trimmed)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    println!("{}", style("=================================================").cyan());
    println!("{}", style("   ⚡ Rust BitTorrent Downloader - Turbo v2.0 ⚡   ").bold().green());
    println!("{}", style("=================================================").cyan());

    // Obtener la fuente (CLI o interactiva)
    let source_str = match cli.source {
        Some(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => prompt_for_source()?,
    };

    // Crear directorio de descarga si no existe
    let output_dir = &cli.output;
    if !output_dir.exists() {
        std::fs::create_dir_all(output_dir)
            .with_context(|| format!("No se pudo crear la carpeta de descargas: {:?}", output_dir))?;
    }
    let abs_output = std::fs::canonicalize(output_dir).unwrap_or_else(|_| output_dir.clone());
    println!("📂 Directorio de descarga: {}", style(abs_output.display()).yellow());
    let upload_bps = if cli.upload_limit > 0.0 {
        // librqbit's governor quota requires burst capacity >= chunk size (16 KiB); clamp to >= 64 KiB/s
        let bytes_per_sec = (cli.upload_limit * 1024.0 * 1024.0)
            .clamp(65536.0, u32::MAX as f64)
            .round() as u32;
        NonZeroU32::new(bytes_per_sec)
    } else {
        None
    };

    let upload_label = if let Some(bps) = upload_bps {
        format!("{:.1} MB/s", bps.get() as f64 / (1024.0 * 1024.0))
    } else {
        "Ilimitado".to_string()
    };

    println!(
        "⚡ Configuración: Peers = {} | Ventana = {} | Subida máx = {}",
        style(cli.max_peers).green().bold(),
        style(cli.request_window).green().bold(),
        style(upload_label).green().bold()
    );

    // Trackers públicos de alta velocidad para acelerar el enjambre
    let high_speed_trackers = [
        "udp://tracker.opentrackr.org:1337/announce",
        "udp://open.stealth.si:80/announce",
        "udp://tracker.torrent.eu.org:451/announce",
        "udp://tracker.openbittorrent.com:6969/announce",
        "udp://explodie.org:6969/announce",
    ];
    let mut tracker_urls = HashSet::new();
    for t in high_speed_trackers {
        if let Ok(u) = Url::parse(t) {
            tracker_urls.insert(u);
        }
    }

    // 1. Configuración de Sesión Optimizada para Máxima Velocidad y Persistencia
    println!("🚀 Inicializando motor BitTorrent con aceleración de red...");
    let session_opts = SessionOptions {
        fastresume: true,               // Reanudación instantánea sin re-hashear todo
        persistence: Some(SessionPersistenceConfig::Json { folder: None }), // Guarda el progreso de piezas en disco
        peer_limit: Some(cli.max_peers), // Permitir más conexiones simultáneas a peers
        ratelimits: LimitsConfig {
            upload_bps,
            download_bps: None,
        },
        trackers: tracker_urls,          // Inyección de trackers globales rápidos
        listen: Some(ListenerOptions {
            mode: ListenerMode::TcpAndUtp,   // Soporte dual TCP + uTP (micro-transport protocol)
            enable_upnp_port_forwarding: true, // Apertura automática de puertos UPnP en el router
            ..Default::default()
        }),
        ..Default::default()
    };

    let session = Session::new_with_opts(abs_output.clone(), session_opts)
        .await
        .context("Error al inicializar la sesión BitTorrent")?;

    // 2. Cargar el torrent configurado para reanudación (overwrite = true) y máxima ventana de descarga
    println!("🔍 Procesando enlace o archivo torrent...");
    let add_torrent = AddTorrent::from_cli_argument(&source_str)
        .context("Formato inválido. Debe ser un enlace magnet (magnet:?...) o la ruta a un archivo .torrent válido.")?;

    let add_opts = AddTorrentOptions {
        overwrite: true, // Crucial: Permite continuar archivos existentes sin descartar lo ya descargado
        peer_opts: Some(PeerConnectionOptions {
            max_request_window: Some(cli.request_window), // Pipelining agresivo para saturar el ancho de banda
            ..Default::default()
        }),
        ..Default::default()
    };

    let response = session
        .add_torrent(add_torrent, Some(add_opts))
        .await
        .context("Error al añadir el torrent a la sesión")?;

    let handle = response
        .into_handle()
        .context("No se pudo obtener el controlador del torrent")?;

    // Si la sesión persistente ya tenía el torrent pausado, reanudarlo automáticamente
    let init_stats = handle.stats();
    if !init_stats.finished && matches!(init_stats.state, TorrentStatsState::Paused) {
        let _ = session.unpause(&handle).await;
    }

    let info_hash = handle.info_hash();
    println!("🔑 Info Hash: {}", style(info_hash.as_string()).dim());

    println!("\n⌨️  {} | {} | {}",
        style("[ESPACIO] o [P] = Pausar / Reanudar").cyan().bold(),
        style("[Q] = Salir guardando progreso").yellow().bold(),
        style("[Ctrl + C] = Cancelar").red().bold()
    );

    // 3. Canal de comunicación para eventos de teclado
    let (action_tx, mut action_rx) = mpsc::unbounded_channel::<UserAction>();
    let running = Arc::new(AtomicBool::new(true));

    // Si la entrada es una terminal interactiva, activar modo RAW y escuchar teclas
    let is_terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    let _raw_guard = if is_terminal {
        Some(RawModeGuard::new())
    } else {
        None
    };

    if is_terminal {
        let tx = action_tx.clone();
        let r = running.clone();
        std::thread::spawn(move || {
            while r.load(Ordering::SeqCst) {
                if let Ok(true) = event::poll(Duration::from_millis(150)) {
                    if let Ok(Event::Key(key)) = event::read() {
                        if key.kind == KeyEventKind::Press {
                            match key.code {
                                KeyCode::Char(' ') | KeyCode::Char('p') | KeyCode::Char('P') => {
                                    let _ = tx.send(UserAction::TogglePause);
                                }
                                KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => {
                                    let _ = tx.send(UserAction::Quit);
                                    break;
                                }
                                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                                    let _ = tx.send(UserAction::Quit);
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        });
    }

    // Escuchador de señal Ctrl+C de Tokio (como respaldo)
    let r_sig = running.clone();
    let tx_sig = action_tx.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = tx_sig.send(UserAction::Quit);
            r_sig.store(false, Ordering::SeqCst);
        }
    });

    // 4. Configuración de barra de progreso visual
    let pb = ProgressBar::new(0);
    pb.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {bytes}/{total_bytes} ({percent}%) [ETA: {eta}]\n   {msg}")
            .expect("Plantilla de progreso inválida")
            .progress_chars("━╸─"),
    );

    println!("\n📡 Conectando con los peers más rápidos y descargando metadatos...\n");

    let mut metadata_shown = false;
    let mut total_size_set = false;
    let mut is_paused = false;
    let mut was_initializing = false;
    let mut init_done_logged = false;
    let mut last_log = Instant::now();

    // 5. Bucle principal de control y monitoreo
    while running.load(Ordering::SeqCst) {
        // A) Procesar comandos del usuario (Pausa / Play / Salir)
        while let Ok(action) = action_rx.try_recv() {
            match action {
                UserAction::TogglePause => {
                    if is_paused {
                        if let Err(e) = session.unpause(&handle).await {
                            pb.println(format!("⚠️  Error al reanudar: {}", e));
                        } else {
                            is_paused = false;
                            pb.println(format!("{}", style("▶️  ¡Descarga reanudada! Conectando a peers...").bold().green()));
                        }
                    } else {
                        if let Err(e) = session.pause(&handle).await {
                            pb.println(format!("⚠️  Error al pausar: {}", e));
                        } else {
                            is_paused = true;
                            pb.println(format!("{}", style("⏸️  Descarga pausada (Presiona ESPACIO o P para continuar)").bold().yellow()));
                        }
                    }
                }
                UserAction::Quit => {
                    running.store(false, Ordering::SeqCst);
                    break;
                }
            }
        }

        if !running.load(Ordering::SeqCst) {
            break;
        }

        let stats = handle.stats();

        // Mostrar el nombre cuando los metadatos estén listos
        if !metadata_shown {
            if let Ok(Some(name)) = handle.with_metadata(|m| m.info.name().map(|n| n.to_string())) {
                let msg = format!("📦 Contenido: {}", style(name).bold().white());
                if is_terminal {
                    pb.println(msg);
                } else {
                    println!("{}", msg);
                }
                metadata_shown = true;
            }
        }

        // Ajustar el tamaño total en la barra
        if stats.total_bytes > 0 && !total_size_set {
            pb.set_length(stats.total_bytes);
            total_size_set = true;
        }

        pb.set_position(stats.progress_bytes);

        // B) Si está pausado, mostrar estado de pausa en la barra
        if is_paused {
            pb.set_message(style("⏸️  [PAUSADO] Presiona [ESPACIO] o [P] para continuar").yellow().bold().to_string());
            sleep(Duration::from_millis(200)).await;
            continue;
        }

        // C) Si está activo, mostrar métricas en tiempo real
        if let Some(live) = &stats.live {
            if was_initializing && !init_done_logged {
                let done_msg = format!(
                    "✅ Verificación de disco completada. Avance real: {} / {}",
                    format_size(stats.progress_bytes),
                    format_size(stats.total_bytes)
                );
                if is_terminal {
                    pb.println(style(done_msg).green().bold().to_string());
                } else {
                    println!("{}", done_msg);
                }
                init_done_logged = true;
            }

            let down_mbps = live.download_speed.mbps;
            let up_mbps = live.upload_speed.mbps;
            let down_mbs = down_mbps / 8.0;
            let up_mbs = up_mbps / 8.0;
            let peers = live.snapshot.peer_stats.live;

            let eta_str = match &live.time_remaining {
                Some(eta) => format!("{}", eta),
                None => "--".to_string(),
            };

            let status_msg = format!(
                "⬇  {:.2} MB/s ({:.1} Mbps)  |  ⬆  {:.2} MB/s  |  👥 Peers: {}/{}  |  ⏳ ETA: {}",
                down_mbs, down_mbps, up_mbs, peers, cli.max_peers, eta_str
            );
            pb.set_message(status_msg);

            // Registro en consola no-interactiva cada 2 segundos
            if !is_terminal && last_log.elapsed() >= Duration::from_secs(2) {
                last_log = Instant::now();
                let pct = if stats.total_bytes > 0 {
                    (stats.progress_bytes as f64 / stats.total_bytes as f64) * 100.0
                } else {
                    0.0
                };
                println!(
                    "[{:.1}%] {} / {} | ⬇ {:.2} MB/s | Peers: {} | ETA: {}",
                    pct,
                    format_size(stats.progress_bytes),
                    format_size(stats.total_bytes),
                    down_mbs,
                    peers,
                    eta_str
                );
            }
        } else {
            match stats.state {
                TorrentStatsState::Initializing { .. } => {
                    was_initializing = true;
                    pb.set_message(format!(
                        "🔍 Verificando archivos en disco ({} / {}) — aún no descarga",
                        format_size(stats.progress_bytes),
                        format_size(stats.total_bytes)
                    ));
                }
                TorrentStatsState::Paused => {
                    pb.set_message("Pausado.");
                }
                TorrentStatsState::Error => {
                    pb.set_message(style("Error en la descarga.").red().to_string());
                    break;
                }
                _ => {
                    pb.set_message("Optimizando conexiones...");
                }
            }
        }

        // D) Verificar completitud
        if stats.finished {
            // Restaurar modo normal de consola antes de imprimir resumen final
            drop(_raw_guard);
            pb.finish_with_message("Descarga 100% completada.");
            session.stop().await;
            println!("\n{}", style("🎉 ¡Descarga finalizada con éxito! 🎉").bold().green());
            println!("💾 Archivos guardados en: {}", style(abs_output.display()).cyan().bold());
            println!("📊 Tamaño total: {}", style(format_size(stats.total_bytes)).yellow());
            return Ok(());
        }

        sleep(Duration::from_millis(250)).await;
    }

    // Salida limpia: pausar y detener la sesión para guardar fastresume en disco
    drop(_raw_guard);
    let _ = session.pause(&handle).await;
    session.stop().await;
    println!("\n{}", style("💾 Progreso guardado correctamente. Si vuelves a iniciar, continuará donde se quedó.").yellow().bold());

    Ok(())
}
