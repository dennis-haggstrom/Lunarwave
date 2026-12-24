use palantiri_server::{AppState, Config, api, scanner};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Which database changes this version knows; also shows that it can
    // run here at all, before an update switches to it.
    if std::env::args().nth(1).as_deref() == Some("--schema") {
        println!("{}", serde_json::to_string(&palantiri_server::schema())?);
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();
    if std::env::args().nth(1).as_deref() == Some("launch") {
        std::process::exit(palantiri_server::launcher::run().await?);
    }
    palantiri_server::api_admin::mark_started();
    let config = Config::from_env();
    tracing::info!(
        "Palantíri server {} starting; movies in {:?}, data in {}",
        env!("CARGO_PKG_VERSION"),
        config.movie_dirs,
        config.data_dir.display()
    );
    if config.tmdb_key.is_none() {
        tracing::warn!("TMDB_API_KEY is not set: films will have no posters or details");
    }
    palantiri_server::media::detect_hardware(&config).await;
    let listen = config.listen.clone();
    let state = AppState::new(config).await?;

    // Scan on start, then on the interval.
    let bg = state.clone();
    tokio::spawn(async move {
        loop {
            if let Err(e) = scanner::scan(&bg).await {
                tracing::error!("library scan failed: {e:#}");
            }
            let mins = bg.config.scan_interval_min;
            if mins == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(mins * 60)).await;
        }
    });

    // Processing (converting files, like FileFlows).
    tokio::spawn(palantiri_server::processing::run_forever(state.clone()));

    // Shows: find intros and end credits for "Skip intro" / "Next episode".
    tokio::spawn(palantiri_server::markers::run_forever(state.clone()));
    tokio::spawn(palantiri_server::backup::run_forever(state.clone()));
    tokio::spawn(palantiri_server::activity::health_forever(state.clone()));
    tokio::spawn(palantiri_server::activity::pulse_forever(state.clone()));
    tokio::spawn(palantiri_server::extras::run_forever(state.clone()));
    tokio::spawn(palantiri_server::thumbs::run_forever(state.clone()));
    palantiri_server::subfix::after_restart(&state).await;

    tokio::spawn(palantiri_server::updates::after_start(state.clone()));

    // Radarr/Sonarr webhooks: scan right after an import.
    tokio::spawn(palantiri_server::api_hooks::rescan_loop(state.clone()));

    // Requests: every 5 minutes, see whether anything asked for has arrived.
    let bg = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5 * 60)).await;
            if let Err(e) = palantiri_server::api_requests::check_requests(&bg).await {
                tracing::warn!("checking requests: {e:#}");
            }
        }
    });

    // Live TV: load channels and guide on start, then every 12 hours.
    let bg = state.clone();
    tokio::spawn(async move {
        loop {
            if let Ok(Some(_)) = palantiri_server::iptv::source(&bg.db).await {
                if let Err(e) = palantiri_server::iptv::refresh(&bg).await {
                    tracing::warn!("live TV refresh: {e:#}");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(12 * 3600)).await;
        }
    });

    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!("listening on http://{listen}");
    axum::serve(listener, api::router(state))
        .with_graceful_shutdown(shutdown())
        .await?;
    // Another version takes over: the launcher looks for this code.
    if palantiri_server::updates::swapping() {
        std::process::exit(palantiri_server::updates::SWAP);
    }
    Ok(())
}

/// Docker stops containers with SIGTERM; Ctrl+C works when run by hand.
async fn shutdown() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("signal handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
            _ = palantiri_server::updates::wait_for_swap() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutting down");
}
