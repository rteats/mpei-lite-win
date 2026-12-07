use mpei_update_verify_proof::{recovery::Checkpoint, worker::resume};
use std::{
    path::Path,
    process::{ExitCode, exit},
};

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !(2..=3).contains(&args.len()) {
        return ExitCode::FAILURE;
    }
    let Some(seal) = args[1].to_str() else {
        return ExitCode::FAILURE;
    };
    let cut = match args.get(2).and_then(|arg| arg.to_str()) {
        Some("stage") => Some(Checkpoint::Staged),
        Some("backup") => Some(Checkpoint::BackedUp),
        Some("promote") => Some(Checkpoint::Promoted),
        None if args.len() == 2 => None,
        _ => return ExitCode::FAILURE,
    };
    match resume(Path::new(&args[0]), seal, |point| {
        if Some(point) == cut {
            exit(75);
        }
        Ok(())
    }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("synthetic recovery refused: {error:?}");
            ExitCode::FAILURE
        }
    }
}
