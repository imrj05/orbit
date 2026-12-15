//! `orbit-supervisor` — Unix-only native owner for a durable pi RPC child.
//!
//! On Unix this is a thin CLI over [`orbit_rpc::supervisor`]. On Windows the
//! binary compiles but refuses to run: the prototype requires Unix domain
//! sockets and filesystem ownership checks, not a TCP listener.

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match args.first().and_then(|arg| arg.to_str()) {
        Some("launch") => orbit_rpc::supervisor::launch_from_args(args.into_iter().skip(1)),
        Some("bridge") => orbit_rpc::supervisor::bridge_from_args(args.into_iter().skip(1)),
        _ => orbit_rpc::supervisor::run_from_args(args),
    };
    match result {
        Ok(code) => {
            let code = if (0..=255).contains(&code) {
                code as u8
            } else {
                1
            };
            std::process::ExitCode::from(code)
        }
        Err(err) => {
            eprintln!("orbit-supervisor: {err:#}");
            std::process::ExitCode::from(2)
        }
    }
}

#[cfg(not(unix))]
fn main() {
    eprintln!(
        "orbit-supervisor: unsupported on this platform. The native supervised \
         remote-session prototype requires Unix domain sockets (macOS/Linux); \
         Windows has no supported supervisor transport in this build."
    );
    std::process::exit(1);
}
