#![forbid(unsafe_code)]

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    animus_daemon::run_daemon_cli_args(std::env::args_os()).await
}
