//! `patina monitor`: open a channel and hand it to the decoder (`crate::monitor`).

use patina_defs::Library;
use patina_engine::Args;
use std::process::ExitCode;

use crate::{registry, usage_error};

pub(crate) fn cmd_monitor(args: &[String]) -> ExitCode {
    let mut uri = None;
    let mut only_set = None;
    let mut opts = crate::monitor::Options { raw: false, log: None, seconds: None, count: None, quiet: false };
    let mut args = Args::new(args);
    let parsed = (|| {
        while let Some(a) = args.next() {
            match a {
                "--raw" => opts.raw = true,
                "--quiet" => opts.quiet = true,
                "--log" => opts.log = Some(args.value(a)?.into()),
                "--messages" => only_set = Some(args.value(a)?.to_string()),
                "--seconds" => opts.seconds = Some(args.number(a)?),
                "--count" => opts.count = Some(args.number(a)?),
                s if s.starts_with('-') => return Err(format!("unknown option '{s}'")),
                s if uri.is_none() => uri = Some(s.to_string()),
                s => return Err(format!("unexpected argument '{s}'")),
            }
        }
        Ok(())
    })();
    if let Err(e) = parsed {
        return usage_error(&e);
    }
    let Some(uri) = uri else {
        return usage_error("monitor needs a channel URI, e.g. slcan:COM5 or drive:jr913e");
    };

    // Decoding is a bonus: without definitions the monitor still records everything.
    let decoder = match Library::load_default() {
        Ok(lib) => {
            let sets: Vec<_> = lib.message_sets().values().filter(|s| only_set.as_deref().is_none_or(|o| s.id == o)).cloned().collect();
            if let (Some(o), true) = (&only_set, sets.is_empty()) {
                eprintln!("error: no message set '{o}'");
                return ExitCode::FAILURE;
            }
            crate::monitor::Decoder::new(sets)
        }
        Err(e) => {
            eprintln!("warning: frames will not be decoded: {e}");
            crate::monitor::Decoder::default()
        }
    };

    let mut ch = match registry().open_can(&uri) {
        Ok(ch) => ch,
        Err(e) => {
            eprintln!("error: could not open {uri}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = crate::monitor::run(ch.as_mut(), &decoder, &opts);
    let _ = ch.close();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
