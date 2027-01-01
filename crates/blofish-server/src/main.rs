// crates/blofish-server/src/main.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Blofish's own program: configuration from the environment, then the server (lib.rs).

use anyhow::Context;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn,tower_http=warn,lofty=error,html5ever=error")))
        .init();
    let config_dir = PathBuf::from(blofish_server::env("CONFIG").unwrap_or_else(|_| "/config".into()));
    let bind = blofish_server::env("BIND").unwrap_or_else(|_| "0.0.0.0:7979".into());
    let listener = tokio::net::TcpListener::bind(&bind).await.with_context(|| format!("bind {bind}"))?;
    let options = blofish_server::Options { config_dir, given: Default::default() };
    blofish_server::run(options, listener, async {
        let ctrl_c = tokio::signal::ctrl_c();
        #[cfg(unix)]
        {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
            tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
        }
        #[cfg(not(unix))]
        ctrl_c.await.ok();
        tracing::info!("shutting down");
    })
    .await
}
