use std::process::ExitCode;

fn main() -> ExitCode {
    match reco_gui_lib::cli::run(std::env::args_os().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("reco-cli: {error}");
            ExitCode::FAILURE
        }
    }
}
