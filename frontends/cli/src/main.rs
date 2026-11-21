#![recursion_limit = "256"]

#[tokio::main]
async fn main() -> std::process::ExitCode {
    match kanto_cli::run(
        std::env::args().skip(1),
        std::io::stdin(),
        std::io::stdout(),
    )
    .await
    {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            if let Some(parse) = error.downcast_ref::<clap::Error>() {
                let _ = parse.print();
                return if parse.exit_code() == 0 {
                    std::process::ExitCode::SUCCESS
                } else {
                    std::process::ExitCode::FAILURE
                };
            }
            if let Some(failure) = error.downcast_ref::<kanto_client::local::DaemonStartFailure>() {
                eprintln!("{failure}");
                return std::process::ExitCode::FAILURE;
            }
            eprintln!("{}", kanto_cli::app::failure_message(&error));
            std::process::ExitCode::FAILURE
        }
    }
}
