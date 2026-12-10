//! Linux login helper. It waits on the desktop's shortcut event and starts
//! the overlay process only for the duration of a request.

#[cfg(target_os = "linux")]
mod listener;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    listener::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {}
