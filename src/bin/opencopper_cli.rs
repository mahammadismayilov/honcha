use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = Vec::new();
    for raw in std::env::args_os().skip(1) {
        match raw.into_string() {
            Ok(s) => args.push(s),
            Err(_) => {
                eprintln!("error: command-line arguments must be valid UTF-8");
                return ExitCode::FAILURE;
            }
        }
    }
    match opencopper::cli::run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
