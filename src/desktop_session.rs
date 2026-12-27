//! Session checks shared by opt-in COSMIC keyboard and pointer modes.
use anyhow::{Context, Result, ensure};
use std::{os::unix::fs::MetadataExt, time::Duration};
use tokio::process::Command;

fn active_cosmic(status: &str, uid: u32) -> bool {
    [
        "Active=yes",
        "LockedHint=no",
        "Remote=no",
        "Type=wayland",
        "Desktop=COSMIC",
        "Seat=seat0",
        &format!("User={uid}"),
    ]
    .iter()
    .all(|field| status.lines().any(|line| line == *field))
}

async fn loginctl(args: &[&str]) -> Result<String> {
    let result = tokio::time::timeout(
        Duration::from_millis(250),
        Command::new("loginctl")
            .kill_on_drop(true)
            .args(args)
            .output(),
    )
    .await
    .context("loginctl timed out")??;
    ensure!(
        result.status.success(),
        "loginctl could not verify the desktop session"
    );
    Ok(String::from_utf8(result.stdout)?.trim().to_owned())
}

// Pin the user's display session even when launched from SSH or a user unit.
pub struct DesktopSession {
    id: String,
    uid: u32,
}

impl DesktopSession {
    pub async fn current() -> Result<Self> {
        let uid = std::fs::metadata("/proc/self")
            .context("determining the current user")?
            .uid();
        let id = loginctl(&["show-user", &uid.to_string(), "-p", "Display", "--value"]).await?;
        ensure!(!id.is_empty(), "No local display");
        let session = Self { id, uid };
        session.verify().await?;
        Ok(session)
    }

    pub async fn verify(&self) -> Result<()> {
        let status = loginctl(&[
            "show-session",
            &self.id,
            "-p",
            "Active",
            "-p",
            "LockedHint",
            "-p",
            "Desktop",
            "-p",
            "Type",
            "-p",
            "Remote",
            "-p",
            "Seat",
            "-p",
            "User",
        ])
        .await?;
        ensure!(
            active_cosmic(&status, self.uid),
            "Live mode requires your active, unlocked, local COSMIC session on seat0"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_active_local_unlocked_cosmic_session_allows_live_output() {
        let ok = "Remote=no\nDesktop=COSMIC\nType=wayland\nActive=yes\nLockedHint=no\nSeat=seat0\nUser=1000\n";
        assert!(active_cosmic(ok, 1000));
        assert!(!active_cosmic(ok, 1001));
        assert!(!active_cosmic(
            &ok.replace("Seat=seat0", "Seat=seat1"),
            1000
        ));
        assert!(!active_cosmic(&ok.replace("User=1000", "User=10001"), 1000));
        for field in ok.lines() {
            assert!(!active_cosmic(&ok.replace(field, ""), 1000));
        }
        assert!(!active_cosmic(
            &ok.replace("LockedHint=no", "LockedHint=yes"),
            1000
        ));
        assert!(!active_cosmic(&ok.replace("Active=yes", "Active=no"), 1000));
    }
}
