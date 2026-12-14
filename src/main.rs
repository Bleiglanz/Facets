use anyhow::{Context, Result, bail};
use facets::{Config, db, migrate, server};
use std::io::{IsTerminal, Read};

const USAGE: &str = "usage: facets <serve | migrate | set-password <username>>";

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str);
    init_logging();
    match cmd {
        Some("serve") => serve().await,
        Some("migrate") => {
            let url =
                std::env::var("MIGRATE_DATABASE_URL").context("MIGRATE_DATABASE_URL is not set")?;
            let applied = migrate::run(&url).await?;
            if applied.is_empty() {
                println!("database is up to date");
            } else {
                println!("applied: {}", applied.join(", "));
            }
            Ok(())
        }
        Some("set-password") => {
            let Some(user) = args.get(1) else {
                bail!(USAGE)
            };
            set_password(user).await
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
}

fn init_logging() {
    use tracing_subscriber::EnvFilter;
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn"));
    let json = std::env::var("LOG_FORMAT").is_ok_and(|v| v == "json");
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr);
    if json {
        builder.json().init();
    } else {
        builder.init();
    }
}

async fn serve() -> Result<()> {
    let cfg = Config::from_env()?;
    if cfg.migrate_url_set {
        // The server works as the application role only (security review, D12).
        tracing::warn!(
            "MIGRATE_DATABASE_URL is set but `facets serve` does not use it: remove the \
             owner's connection from the environment of the running server and apply \
             migrations with `facets migrate`"
        );
    }
    let pool = db::connect(&cfg.database_url, cfg.db_max_connections).await?;
    let pending = migrate::pending(&pool).await?;
    if !pending.is_empty() {
        bail!(
            "migrations are pending ({}): run `facets migrate`",
            pending.join(", ")
        );
    }
    let listener = tokio::net::TcpListener::bind(cfg.bind_addr)
        .await
        .with_context(|| format!("cannot bind {}", cfg.bind_addr))?;
    tracing::info!(addr = %cfg.bind_addr, public_url = %cfg.public_url, "facets is listening");
    let state = server::AppState::new(pool, cfg);
    state.start_background().await?;
    let shutdown = state.shutdown.clone();
    tokio::spawn(async move {
        wait_for_signal().await;
        tracing::info!("shutting down");
        shutdown.trigger();
    });
    server::run(state.clone(), listener).await?;
    server::finish(&state).await;
    Ok(())
}

async fn wait_for_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("install SIGTERM handler");
        tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    {
        let _ = ctrl_c.await;
    }
}

async fn set_password(username: &str) -> Result<()> {
    let password = if std::io::stdin().is_terminal() {
        let p = rpassword::prompt_password(format!("New password for {username}: "))?;
        let again = rpassword::prompt_password("Repeat: ")?;
        if p != again {
            bail!("the passwords do not match");
        }
        p
    } else {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s)?;
        s.trim_end_matches(['\r', '\n']).to_string()
    };
    if password.chars().count() < 10 {
        bail!("the password must have at least 10 characters");
    }
    let url = std::env::var("DATABASE_URL").context("DATABASE_URL is not set")?;
    let pool = db::connect(&url, 1).await?;
    let hash = facets::auth::password::hash_async(password).await?;
    facets::auth::set_password_as_master(&pool, username, &hash).await?;
    println!("password set for {username}");
    Ok(())
}
