use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    nodeye_server::run_self_hosted().await
}
