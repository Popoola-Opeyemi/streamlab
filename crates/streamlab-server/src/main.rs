use std::{future::IntoFuture, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use streamlab_core::StreamingEngine;
use streamlab_server::{AppState, ServerConfig};
use streamlab_streaming::Engine;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = ServerConfig::from_env()?;
    config.prepare().await?;
    let listener = tokio::net::TcpListener::bind(std::net::SocketAddr::new(
        config.http_host,
        config.http_port,
    ))
    .await
    .with_context(|| {
        format!(
            "bind HTTP server to {}",
            std::net::SocketAddr::new(config.http_host, config.http_port)
        )
    })?;
    let http_addr = listener.local_addr()?;
    let engine = Arc::new(
        Engine::launch(config.engine.clone())
            .await
            .context("launch streaming engine")?,
    );
    let server = match AppState::new(config, engine.clone()).await {
        Ok(server) => server,
        Err(error) => {
            if let Err(shutdown_error) = engine.shutdown().await {
                tracing::error!(%shutdown_error, "could not shut down streaming engine after startup failure");
            }
            return Err(error);
        }
    };

    let signal_server = server.clone();
    let draining = tokio_util::sync::CancellationToken::new();
    let signal_draining = draining.clone();
    let signal = async move {
        shutdown_signal().await;
        signal_server.begin_shutdown();
        signal_draining.cancel();
    };
    tracing::info!(%http_addr, "StreamLab HTTP server listening");
    let http = axum::serve(listener, server.router())
        .with_graceful_shutdown(signal)
        .into_future();
    tokio::pin!(http);
    let http_result = tokio::select! {
        result = &mut http => result.context("HTTP server failed"),
        _ = draining.cancelled() => {
            match tokio::time::timeout(Duration::from_secs(15), http).await {
                Ok(result) => result.context("HTTP server failed during shutdown"),
                Err(_) => {
                    tracing::warn!("timed out draining HTTP connections");
                    Ok(())
                }
            }
        }
    };
    server.begin_shutdown();
    let shutdown = server
        .finish_shutdown()
        .await
        .context("shut down streaming engine");
    http_result.and(shutdown)
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = terminate.recv() => {}
                    result = tokio::signal::ctrl_c() => {
                        if let Err(error) = result {
                            tracing::error!(%error, "could not listen for Ctrl-C");
                            terminate.recv().await;
                        }
                    }
                }
                return;
            }
            Err(error) => tracing::warn!(%error, "could not listen for SIGTERM"),
        }
    }
    if let Err(error) = tokio::signal::ctrl_c().await {
        tracing::error!(%error, "could not listen for Ctrl-C");
    }
}
