//! `patina-bench`, built with the vendor crates that ship with Patina.

use std::process::ExitCode;

fn main() -> ExitCode {
    patina_bench::run(&[&patina_nissan::Nissan])
}
