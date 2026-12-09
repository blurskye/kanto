//! Linux package entry point. It must not link the desktop or video libraries.
#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    let program = match std::env::current_exe() {
        Ok(launcher) => launcher.with_file_name("kanto-desktop-native-bin"),
        Err(error) => {
            eprintln!("kanto: could not locate the desktop launcher: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let error = kanto_platform::newer_wins::launch_with_newer(&program);
    eprintln!("kanto: could not start the desktop app: {error}");
    std::process::ExitCode::FAILURE
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("kanto: the desktop launcher is only used on Linux");
    std::process::ExitCode::FAILURE
}
