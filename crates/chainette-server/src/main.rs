//! The `chainette-server` service, which applies correlation rules to events over HTTP.

#![forbid(unsafe_code)]

mod arguments;
mod evaluate;
mod parameters;
mod rule_sets;
mod server;

use std::process::ExitCode;
use std::sync::Arc;

use arguments::{Action, Arguments};
use rule_sets::RuleSets;
use tokio::net::TcpListener;
use tokio::runtime::Builder;

const FAILED: u8 = 1;
const USAGE_ERROR: u8 = 2;

/// The threads that read requests and write responses. Evaluations have separate threads.
const CONNECTION_THREADS: usize = 2;

fn main() -> ExitCode {
    let arguments = match Arguments::read(std::env::args_os().skip(1)) {
        Ok(Action::Help) => {
            print!("{}", arguments::USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(Action::Version) => {
            println!("chainette-server {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Action::Serve(arguments)) => arguments,
        Err(error) => {
            eprintln!("error: {error}\n`chainette-server --help` lists the options");
            return ExitCode::from(USAGE_ERROR);
        }
    };
    match serve(arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(FAILED)
        }
    }
}

fn serve(arguments: Arguments) -> Result<(), String> {
    let rule_sets = RuleSets::load(&arguments.rule_sets, arguments.limits.max_comparisons)?;
    // One further thread reads changed files while all evaluations are active.
    let runtime = Builder::new_multi_thread()
        .worker_threads(CONNECTION_THREADS)
        .max_blocking_threads(arguments.limits.max_requests + 1)
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let result = runtime.block_on(async {
        let address = arguments.listen;
        let failed = |error: std::io::Error| format!("{address}: {error}");
        let listener = TcpListener::bind(address).await.map_err(failed)?;
        let address = listener.local_addr().map_err(failed)?;
        eprintln!("listening on http://{address}");
        let rule_sets = Arc::new(rule_sets);
        if let Some(interval) = arguments.reload {
            tokio::spawn(rule_sets::reload(Arc::clone(&rule_sets), interval));
        }
        server::serve(listener, rule_sets, arguments.limits).await;
        Ok(())
    });
    // An evaluation that exceeds the time limit does not delay the end of the process.
    runtime.shutdown_background();
    result
}
