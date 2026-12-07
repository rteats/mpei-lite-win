//! Harmless updater specimen: report the compiled version and await stdin EOF.
use std::io::{self, Read, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::var_os("MPEI_FIXTURE_FAIL_START").is_some() {
        return ExitCode::FAILURE;
    }
    let mut output = io::stdout().lock();
    if writeln!(output, "{}", env!("MPEI_SPECIMEN_VERSION")).is_err() || output.flush().is_err() {
        return ExitCode::FAILURE;
    }
    // The parent owns the pipe. No path, command, or arbitrary input is accepted.
    let mut one = [0];
    match io::stdin().read(&mut one) {
        Ok(0) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
