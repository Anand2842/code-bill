//! Background service installation (LaunchAgent / systemd user / schtasks).
//! Best-effort: prints exact manual commands when automation fails.

#[allow(unused_imports)] // PathBuf used only in macOS/Linux cfg blocks
use std::path::PathBuf;
use std::process::Command;

pub fn service_status() -> String {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let plist = home.join("Library/LaunchAgents/com.devmeter.daemon.plist");
        if plist.exists() {
            return "installed (LaunchAgent)".into();
        }
        return "not installed".into();
    }
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let unit = home.join(".config/systemd/user/devmeter.service");
        if unit.exists() {
            return "installed (systemd user)".into();
        }
        return "not installed".into();
    }
    #[cfg(target_os = "windows")]
    {
        return "check Task Scheduler for 'DevMeter'".into();
    }
    #[allow(unreachable_code)]
    "unknown platform".into()
}

pub fn install_service() -> anyhow::Result<String> {
    let exe = std::env::current_exe()?;
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = home.join("Library/LaunchAgents");
        std::fs::create_dir_all(&dir)?;
        let plist = dir.join("com.devmeter.daemon.plist");
        let content = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>com.devmeter.daemon</string>
    <key>ProgramArguments</key>
    <array><string>{exe}</string><string>watch</string></array>
    <key>RunAtLoad</key><true/>
    <key>KeepAlive</key><true/>
    <key>StandardOutPath</key><string>{home}/.devmeter/logs/watch.out.log</string>
    <key>StandardErrorPath</key><string>{home}/.devmeter/logs/watch.err.log</string>
</dict>
</plist>
"#,
            exe = exe.display(),
            home = home.display()
        );
        std::fs::write(&plist, content)?;
        let uid = Command::new("id")
            .arg("-u")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_else(|_| "501".into());
        let loaded = Command::new("launchctl")
            .args(["bootstrap", &format!("gui/{uid}"), &plist.to_string_lossy()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if loaded {
            Ok(format!(
                "LaunchAgent installed and loaded: {}",
                plist.display()
            ))
        } else {
            Ok(format!(
                "LaunchAgent written to {} (load manually: launchctl load {})",
                plist.display(),
                plist.display()
            ))
        }
    }
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = home.join(".config/systemd/user");
        std::fs::create_dir_all(&dir)?;
        let unit = dir.join("devmeter.service");
        let content = format!(
            "[Unit]\nDescription=DevMeter usage collector\nAfter=network.target\n\n[Service]\nType=simple\nExecStart={exe} watch\nRestart=on-failure\n\n[Install]\nWantedBy=default.target\n",
            exe = exe.display()
        );
        std::fs::write(&unit, content)?;
        let ok = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
            && Command::new("systemctl")
                .args(["--user", "enable", "--now", "devmeter.service"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        if ok {
            Ok("systemd user service installed and started".into())
        } else {
            Ok(format!(
                "unit written to {} (enable manually: systemctl --user enable --now devmeter)",
                unit.display()
            ))
        }
    }
    #[cfg(target_os = "windows")]
    {
        let tr = format!("\"{}\" watch", exe.display());
        let st = Command::new("schtasks")
            .args([
                "/create", "/tn", "DevMeter", "/tr", &tr, "/sc", "onlogon", "/f",
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if st {
            Ok("scheduled task 'DevMeter' created".into())
        } else {
            anyhow::bail!("schtasks failed; create a logon task running: {tr}")
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        anyhow::bail!("unsupported platform for service installation")
    }
}

pub fn uninstall_service() -> anyhow::Result<String> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let plist = home.join("Library/LaunchAgents/com.devmeter.daemon.plist");
        let _ = Command::new("launchctl")
            .args(["unload", &plist.to_string_lossy()])
            .status();
        if plist.exists() {
            std::fs::remove_file(&plist)?;
            Ok("LaunchAgent removed".into())
        } else {
            Ok("no LaunchAgent found".into())
        }
    }
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let unit = home.join(".config/systemd/user/devmeter.service");
        let _ = Command::new("systemctl")
            .args(["--user", "disable", "--now", "devmeter.service"])
            .status();
        if unit.exists() {
            std::fs::remove_file(&unit)?;
            Ok("systemd user unit removed".into())
        } else {
            Ok("no systemd unit found".into())
        }
    }
    #[cfg(target_os = "windows")]
    {
        let st = Command::new("schtasks")
            .args(["/delete", "/tn", "DevMeter", "/f"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        Ok(if st {
            "scheduled task removed".into()
        } else {
            "no task found".into()
        })
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        anyhow::bail!("unsupported platform")
    }
}
