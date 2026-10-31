//! Cubarium host binary: geometry fixtures (`demo`), the persistent M2 world (`run`),
//! and the voxel ecosystem (`voxel`). See `crates/cubarium/README.md` for the command contract.

use std::process::ExitCode;

use clap::Parser;
use cubarium::cli::Cli;

fn main() -> ExitCode {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let cli = Cli::parse();
    match cubarium::run(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cubarium: {e:#}");
            ExitCode::FAILURE
        }
    }
}
