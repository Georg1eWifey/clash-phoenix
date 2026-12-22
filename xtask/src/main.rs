use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    match xtask::run_from_env().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
