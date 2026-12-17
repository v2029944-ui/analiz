//! Cargo invokes this only for workspace crates. Keep registry dependencies uninstrumented.
use std::{env, io, process::Command};

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let compiler = args.next().expect("Cargo must supply the compiler");
    let mut command = Command::new(compiler);
    command.args(args);
    // Long Windows invocations use an @response file instead of inline flags.
    if env::var_os("CARGO_CRATE_NAME").is_some_and(|name| name != "build_script_build") {
        command.arg("-Cinstrument-coverage");
    }
    std::process::exit(command.status()?.code().unwrap_or(1))
}
