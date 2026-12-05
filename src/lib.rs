#![warn(clippy::all, clippy::cargo, clippy::nursery, clippy::pedantic, clippy::perf)]
#![deny(warnings)]

pub mod analysis;
pub mod cli;
pub mod config;
pub mod config_discovery;
pub mod display;
pub mod init;
pub mod langs;
pub mod swar;

/// Run the command line arguments the process was started with.
pub fn run() -> std::process::ExitCode {
	cli::run(std::env::args_os())
}
