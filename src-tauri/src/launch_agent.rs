use std::fs;
use std::io;
use std::path::PathBuf;

const LABEL: &str = "com.pushpendra.rustalttab";

fn plist_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library/LaunchAgents")
            .join(format!("{LABEL}.plist")),
    )
}

pub fn is_enabled() -> bool {
    plist_path().map(|p| p.exists()).unwrap_or(false)
}

/// Writes a LaunchAgent plist pointing at the current executable, so the
/// app starts on login. Points at wherever the binary currently lives —
/// re-enable after moving/rebundling the app.
pub fn enable() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let path = plist_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME not set"))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#,
        exe.display()
    );
    fs::write(&path, plist)?;
    eprintln!("[launch_agent] enabled: {}", path.display());
    Ok(())
}

pub fn disable() -> io::Result<()> {
    let path = plist_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME not set"))?;
    if path.exists() {
        fs::remove_file(&path)?;
    }
    eprintln!("[launch_agent] disabled");
    Ok(())
}
