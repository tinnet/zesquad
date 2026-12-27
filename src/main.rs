use std::process::ExitCode;

use app::version;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    // The framework's own flags print the framework's version.
    match std::env::args().nth(1).as_deref() {
        Some("-V") => println!("zesquad {}", version::short()),
        Some("--version") => println!("zesquad {}", version::long()),
        _ => return app::configure().run(),
    }

    ExitCode::SUCCESS
}
