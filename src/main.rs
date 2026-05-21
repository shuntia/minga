//! Minga API — CLI & TUI

#[cfg(feature = "cli")]
mod cli_mode;

#[cfg(feature = "tui")]
mod tui_mode;

fn init_tracing() {
    // Use XDG_STATE_HOME/minga or $HOME/.local/state/minga or ./minga_logs
    let log_dir = std::env::var("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|_| std::path::PathBuf::from("."))
        .join("minga");
    std::fs::create_dir_all(&log_dir).ok();
    let log_path = log_dir.join("minga.log");

    let log_file = std::fs::File::create(&log_path)
        .unwrap_or_else(|_| std::fs::File::create("minga.log").expect("create minga.log"));
    let file_writer = std::sync::Mutex::new(log_file);

    tracing_subscriber::fmt()
        .with_writer(file_writer)
        .with_ansi(false)
        .with_target(true)
        .with_level(true)
        .init();

    tracing::info!("log initialized at {}", log_path.display());
}

fn main() {
    init_tracing();

    // TUI-only build — no --tui flag needed.
    #[cfg(all(feature = "tui", not(feature = "cli")))]
    {
        if let Err(e) = tui_mode::run() {
            eprintln!("TUI error: {}", e);
            std::process::exit(1);
        }
        return;
    }

    // Both features available — --tui flag selects mode.
    #[cfg(all(feature = "tui", feature = "cli"))]
    {
        let explicit_tui = std::env::args().any(|a| a == "--tui");
        if explicit_tui {
            if let Err(e) = tui_mode::run() {
                eprintln!("TUI error: {}", e);
                std::process::exit(1);
            }
            return;
        }
    }

    // CLI mode (fallback for default or explicit).
    #[cfg(feature = "cli")]
    {
        if let Err(e) = cli_mode::run() {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }

    #[cfg(not(any(feature = "cli", feature = "tui")))]
    {
        eprintln!("No binary mode enabled. Enable 'cli' or 'tui' feature.");
        std::process::exit(1);
    }
}
