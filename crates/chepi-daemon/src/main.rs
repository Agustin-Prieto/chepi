//! The chepi daemon binary: config from the environment, the store, the
//! production wiring (keychain keys with a 0600-file fallback, provider
//! models, local computers), and the server. No credential is ever
//! printed — startup logs carry paths and addresses only.

use std::process::ExitCode;
use std::sync::Arc;

use chepi_daemon::config::DaemonConfig;
use chepi_daemon::state::DaemonState;
use chepi_store::{Store, StoreConfig};

fn main() -> ExitCode {
    let config = match DaemonConfig::from_env() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("chepi-daemon: {error}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("chepi-daemon: could not start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(serve(config))
}

async fn serve(config: DaemonConfig) -> ExitCode {
    let store = match Store::open(StoreConfig {
        db_path: config.db_path.clone(),
        state_dir: config.state_dir.clone(),
    }) {
        Ok(store) => Arc::new(store),
        Err(error) => {
            eprintln!("chepi-daemon: could not open the store: {error}");
            return ExitCode::FAILURE;
        }
    };
    let state = Arc::new(DaemonState::production(
        Arc::clone(&store),
        config.token.clone(),
    ));
    // Works left Running by a previous daemon have no loop behind them;
    // failing them here keeps their bots chattable after a restart.
    if let Err(error) = chepi_daemon::sweep::sweep_stale_running_works(&state) {
        eprintln!("chepi-daemon: startup sweep failed: {}", error.message);
    }
    let app = chepi_daemon::router(Arc::clone(&state), &config.ui_dist);

    // The routine scheduler (design §5 "a routine fires"): a fixed
    // 15-second cadence over the store. `tick` is synchronous and the
    // spawned task owns its own `Arc` — nothing is held across the await
    // but the interval itself. In tests the tick is called directly.
    const SCHEDULER_TICK_SECS: u64 = 15;
    let scheduler_state = Arc::clone(&state);
    tokio::spawn(async move {
        let mut interval =
            tokio::time::interval(std::time::Duration::from_secs(SCHEDULER_TICK_SECS));
        loop {
            interval.tick().await;
            if let Err(error) = chepi_daemon::scheduler::tick(&scheduler_state) {
                eprintln!("chepi-daemon: scheduler tick failed: {}", error.message);
            }
        }
    });

    let listener = match tokio::net::TcpListener::bind(&config.addr).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("chepi-daemon: could not bind {}: {error}", config.addr);
            return ExitCode::FAILURE;
        }
    };
    let local = listener
        .local_addr()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| config.addr.clone());
    eprintln!(
        "chepi-daemon: serving the API and the shell on http://{local} (state: {}, ui: {})",
        state.store.config().state_dir.display(),
        config.ui_dist.display(),
    );
    if let Err(error) = axum::serve(listener, app).await {
        eprintln!("chepi-daemon: server error: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
