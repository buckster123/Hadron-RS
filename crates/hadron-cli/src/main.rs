use anyhow::Result;
use hadron_core::HadronConfig;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cfg = HadronConfig::load(None)?;
    println!(
        "hadron v{} (data_dir: {})",
        env!("CARGO_PKG_VERSION"),
        cfg.data_dir.display()
    );
    Ok(())
}
