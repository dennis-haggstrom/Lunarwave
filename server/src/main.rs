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
    let config = Config::from_env();
    // `palantiri-server two-step-off <name>`, typed in the container's
    // console: the way back in when phone and recovery codes are both gone.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "two-step-off") {
        println!("{}", palantiri_server::safety::turn_off_from_console(&config, args.get(1).map(String::as_str)).await?);
        return Ok(());
    }
    palantiri_server::api_admin::mark_started();
    tracing::info!(
        "Lunarwave server {} starting; movies in {:?}, data in {}",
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
    tokio::spawn(palantiri_server::small::clear_forever(state.clone()));
    tokio::spawn(palantiri_server::thumbs::run_forever(state.clone()));
    tokio::spawn(palantiri_server::formats::run_forever(state.clone()));
    palantiri_server::subfix::after_restart(&state).await;
    // Subtitles that couldn't be found are looked for again every day.
    tokio::spawn(palantiri_server::subfix::search_forever(state.clone()));
    // New films and episodes: checked and fixed before they are shown.
    tokio::spawn(palantiri_server::prepare::run_forever(state.clone()));
    // Converted files on their way into the library.
    tokio::spawn(palantiri_server::versions::run_forever(state.clone()));

    tokio::spawn(palantiri_server::updates::after_start(state.clone()));

    // Sign-ins nobody uses run out.
    let bg = state.clone();
    tokio::spawn(async move {
        loop {
            match palantiri_server::auth::drop_unused(&bg.db).await {
                Ok(0) => {}
                Ok(n) => palantiri_server::activity::log(&bg.db, "signin", format!("{n} sign-in{} not used for {} days ran out.", if n == 1 { "" } else { "s" }, palantiri_server::auth::UNUSED_DAYS)).await,
                Err(e) => tracing::warn!("old sign-ins: {e}"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(12 * 3600)).await;
        }
    });
    if let Ok(why) = std::env::var(palantiri_server::rights::WHY_ROOT) {
        if why != "PUID is 0" {
            palantiri_server::activity::log(&state.db, "health", format!("The server still runs with full rights (root): {why}.")).await;
        }
    }

    // Radarr/Sonarr webhooks: scan right after an import.
    tokio::spawn(palantiri_server::api_hooks::rescan_loop(state.clone()));

    // Built-in Radarr/Sonarr: poll download clients, import finished downloads, RSS sync.
    tokio::spawn(palantiri_server::media_arr::run_forever(state.clone()));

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
            let mut wait = 12 * 3600;
            if let Ok(Some(_)) = palantiri_server::iptv::source(&bg.db).await {
                if let Err(e) = palantiri_server::iptv::refresh(&bg).await {
                    tracing::warn!("live TV refresh: {e:#}");
                    // Not a whole half day without a guide.
                    wait = 3600;
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        }
    });

    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!("listening on http://{listen}");
    axum::serve(
        listener,
        // With who is asking, for the signed-in devices list and to slow
        // down password guessing.
        api::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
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
