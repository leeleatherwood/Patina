//! `patina`, built with the vendor crates that ship with Patina.

use std::process::ExitCode;

fn main() -> ExitCode {
    patina_cli::run(&[&patina_nissan::Nissan])
}
