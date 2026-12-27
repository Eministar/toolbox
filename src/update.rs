//! Auto-Updater über GitHub Releases.
use sha2::{Digest, Sha256};
use std::os::windows::process::CommandExt;
use std::process::Command;

/// Setzt der GitHub-Build; lokal gebaute Versionen aktualisieren sich nicht.
const REPO: Option<&str> = option_env!("TOOLBOX_REPO");
pub const VERSION: &str = match option_env!("TOOLBOX_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
const SETUP: &str = "Toolbox-Setup.exe";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone)]
pub struct Update {
    pub version: String,
    url: String,
    sha256: String,
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    // curl.exe gehört zu Windows.
    let system = std::env::var("SystemRoot").map_err(|_| "Windows-Ordner nicht gefunden.")?;
    let output = Command::new(format!(r"{system}\System32\curl.exe"))
        .args(["-fsSL", "--proto", "=https", "--max-time", "600", "-A", "Toolbox-Updater", url])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Download nicht möglich: {e}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err("Update-Server nicht erreichbar (oder noch kein Release).".into())
    }
}

fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

pub fn check() -> Result<Option<Update>, String> {
    let Some(repo) = REPO else {
        return Err("Selbst gebaute Version: Updates gibt es nur mit der Installation von GitHub.".into());
    };
    let body = download(&format!("https://api.github.com/repos/{repo}/releases/latest"))?;
    let release: serde_json::Value =
        serde_json::from_slice(&body).map_err(|_| "Antwort von GitHub nicht lesbar.")?;
    let tag = release["tag_name"].as_str().ok_or("Release ohne Version.")?;
    if numbers(tag) <= numbers(VERSION) {
        return Ok(None);
    }
    let asset = release["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["name"] == SETUP))
        .ok_or("Release ohne Installer.")?;
    let url = asset["browser_download_url"].as_str().unwrap_or_default();
    let sha256 = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:"));
    let expected = format!("https://github.com/{repo}/releases/download/");
    match sha256 {
        Some(sha256) if url.starts_with(&expected) => Ok(Some(Update {
            version: tag.trim_start_matches('v').into(),
            url: url.into(),
            sha256: sha256.into(),
        })),
        _ => Err("Installer ohne Prüfsumme oder mit fremder Adresse.".into()),
    }
}

/// Lädt den Installer, prüft ihn und startet ihn. Danach muss sich die App beenden.
pub fn install(update: &Update, visible: bool) -> Result<(), String> {
    let bytes = download(&update.url)?;
    let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if !hash.eq_ignore_ascii_case(&update.sha256) {
        return Err("Prüfsumme stimmt nicht, Update abgebrochen.".into());
    }
    let path = std::env::temp_dir().join(SETUP);
    std::fs::write(&path, bytes).map_err(|e| format!("Speichern fehlgeschlagen: {e}"))?;
    Command::new(path)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .arg(if visible { "/relaunchargs=" } else { "/relaunchargs=--hidden" })
        .spawn()
        .map_err(|e| format!("Installer startet nicht: {e}"))?;
    Ok(())
}
