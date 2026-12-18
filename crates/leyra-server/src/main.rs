//! `leyra-server`: the standalone Leyra server (configuration from the environment, see config.rs).

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    leyra_server::serve(leyra_server::Config::from_env()).await
}
