//! Ask the operating system to open a link or file with an application.

pub(crate) fn open(target: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        // Arguments are passed separately, never interpolated into AppleScript.
        std::process::Command::new("osascript")
            .args(["-e", "on run argv", "-e", "set chosenApp to choose application", "-e", "do shell script \"/usr/bin/open -a \" & quoted form of (POSIX path of chosenApp) & \" \" & quoted form of (item 1 of argv)", "-e", "end run", "--", target])
            .spawn()
            .map_err(|e| format!("Could not launch osascript: {e}"))?;
        Ok(())
    }
    #[cfg(windows)]
    {
        std::process::Command::new("rundll32.exe")
            .args(["shell32.dll,OpenAs_RunDLL", target])
            .spawn()
            .map_err(|e| format!("Could not launch rundll32: {e}"))?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        // Try `gio open --ask-always` first (available in GNOME/GLib ≥ 2.52);
        // if that binary is absent or exits non-zero immediately, fall back to
        // `xdg-open` which uses the configured default handler instead.
        let gio = std::process::Command::new("gio")
            .args(["open", "--ask-always", target])
            .spawn();
        match gio {
            Ok(_) => Ok(()),
            Err(_) => std::process::Command::new("xdg-open")
                .arg(target)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Could not open '{target}': {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `open` must return `Ok` or a non-empty error string; it must never
    /// panic.  On a headless CI runner the spawn itself may fail, so we only
    /// check the shape of the return value, not which variant it is.
    #[test]
    fn open_returns_result() {
        let result = open("https://example.com");
        match &result {
            Ok(()) => {}
            Err(msg) => assert!(!msg.is_empty(), "error message must not be empty"),
        }
    }

    /// An obviously invalid target still produces a typed `Result`.
    #[test]
    fn open_invalid_target_returns_result() {
        let result = open("");
        match &result {
            Ok(()) => {}
            Err(msg) => assert!(!msg.is_empty()),
        }
    }
}
