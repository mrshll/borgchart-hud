mod app;
mod bounded_process;
mod brg;
mod terminal;
mod ui;

use std::process::ExitCode;

fn main() -> ExitCode {
    let result = brg::require_outside()
        .map_err(str::to_owned)
        .and_then(|()| terminal::run().map_err(|error| error.to_string()));
    if let Err(error) = result {
        eprintln!("brg-hud: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
