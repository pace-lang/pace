use std::process::Command;

pub(crate) fn execute_upgrade() -> Result<(), String> {
    println!("Upgrading Pace toolchain from GitHub...");
    #[cfg(windows)]
    let status = {
        let ps_cmd =
            "irm https://raw.githubusercontent.com/pace-lang/pace/main/installer/install.ps1 | iex";
        Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                ps_cmd,
            ])
            .status()
            .or_else(|_| {
                Command::new("pwsh")
                    .args(["-NoProfile", "-Command", ps_cmd])
                    .status()
            })
            .map_err(|e| format!("Failed to invoke PowerShell for upgrade: {}", e))?
    };
    #[cfg(not(windows))]
    let status = Command::new("sh")
        .arg("-c")
        .arg("curl -fsSL https://raw.githubusercontent.com/pace-lang/pace/main/installer/install.sh | sh")
        .status()
        .map_err(|e| format!("Failed to invoke sh for upgrade: {}", e))?;

    if status.success() {
        println!("Upgrade complete!");
        Ok(())
    } else {
        Err("Upgrade failed.".to_string())
    }
}
