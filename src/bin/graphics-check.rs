//! Standalone Windows graphics startup check. Never opens the note store.
#[cfg(windows)]
fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    // Repeat initialization in one process to exercise cached bytecode with
    // newly created devices, as happens when a device must be recovered.
    let result = gpui::validate_windows_graphics().and_then(|()| gpui::validate_windows_graphics());
    let report = match &result {
        Ok(()) => format!(
            "OpenCopper {}\nPASS: Direct3D device, DirectWrite initialization, all 16 embedded shaders, bytecode cache reuse, and device recreation.\n",
            env!("CARGO_PKG_VERSION")
        ),
        Err(error) => format!(
            "OpenCopper {}\nFAIL: {error:#}\n",
            env!("CARGO_PKG_VERSION")
        ),
    };
    print!("{report}");
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        let path = directory.join("OpenCopper-graphics-report.txt");
        if let Err(error) = std::fs::write(&path, &report) {
            eprintln!("Could not write {}: {error}", path.display());
        }
    }
    if result.is_err() {
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The graphics startup check requires Windows.");
    std::process::exit(1);
}
