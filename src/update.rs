//! Mise à jour automatique depuis les Releases GitHub.
//!
//! Le programme est téléchargé avec `curl` (fourni par Windows et presque
//! tous les Linux, il suit les certificats du système), son SHA-256 est
//! comparé à celui annoncé par GitHub, puis il prend la place de l'ancien.
//! La copie en cours d'exécution continue ; la nouvelle sert au démarrage
//! suivant. L'installeur n'est pas utilisé : en silencieux, il ferme de force
//! toutes les fenêtres de Lucarne.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const PAGE: &str = "https://github.com/olivierlopez44/lucarne/releases/latest";
const API: &str = "https://api.github.com/repos/olivierlopez44/lucarne/releases/latest";
const FILES: &str = "https://github.com/olivierlopez44/lucarne/releases/download/";

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    UpToDate,
    /// En place dans `exe`, utilisée au prochain démarrage.
    Installed { version: String, exe: PathBuf },
    /// Une version existe, mais elle est à installer à la main.
    Manual { version: String, why: String },
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
    browser_download_url: String,
}

/// Cherche la dernière version et la met en place (bloquant). `Err` : la
/// recherche elle-même a échoué (hors ligne, par exemple).
pub fn run() -> Result<Outcome, String> {
    let rel: Release = serde_json::from_slice(&curl(API)?).map_err(|e| format!("réponse de GitHub illisible : {e}"))?;
    let version = rel.tag_name.trim_start_matches('v').to_string();
    let latest = parse(&version).ok_or_else(|| format!("numéro de version illisible : {version}"))?;
    if Some(latest) <= parse(env!("CARGO_PKG_VERSION")) {
        return Ok(Outcome::UpToDate);
    }
    Ok(match install(&rel, &version) {
        Ok(exe) => Outcome::Installed { version, exe },
        Err(why) => Outcome::Manual { version, why },
    })
}

fn install(rel: &Release, version: &str) -> Result<PathBuf, String> {
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let (exe, suffix) = target(&current, std::env::var_os("APPIMAGE").map(PathBuf::from), std::env::var_os("APPDIR").map(PathBuf::from));
    if exe.with_file_name(".cargo-lock").exists() {
        return Err("programme compilé sur ce PC".into());
    }
    let asset = pick(rel, suffix)?;
    let new = with_suffix(&exe, &format!(".new-{}", std::process::id()));
    // Avant de télécharger : un dossier système (paquet .deb) n'est pas modifiable.
    std::fs::File::create(&new).map_err(|e| format!("{} : {e}", exe.parent().unwrap_or(&exe).display()))?;
    let done = curl(&asset.browser_download_url).and_then(|data| {
        verify(&data, asset.digest.as_deref())?;
        swap(&exe, &new, &data).map_err(|e| format!("remplacement impossible : {e}"))
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done?;
    #[cfg(windows)]
    if exe.with_file_name("uninstall.exe").exists() {
        // Version affichée dans « Applications installées ».
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Lucarne";
        let _ = system("reg.exe").args(["add", key, "/v", "DisplayVersion", "/d", version, "/f"]).output();
    }
    #[cfg(not(windows))]
    let _ = version;
    Ok(exe)
}

/// Efface l'ancien programme laissé par une mise à jour (Windows).
pub fn clean() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(with_suffix(&exe, ".old"));
    }
}

/// Démarre la version mise en place.
pub fn launch(exe: &Path) -> std::io::Result<()> {
    // Une AppImage pose LD_LIBRARY_PATH pour elle-même.
    Command::new(exe).env_remove("LD_LIBRARY_PATH").spawn().map(|_| ())
}

fn parse(v: &str) -> Option<(u32, u32, u32)> {
    let mut n = v.split('.').map(|x| x.parse().ok());
    let r = (n.next()??, n.next()??, n.next()??);
    n.next().is_none().then_some(r)
}

/// Fichier à remplacer, et fin du nom de son équivalent dans la Release.
/// `APPIMAGE` peut venir d'un autre programme (un terminal, par exemple) :
/// elle ne compte que si Lucarne tourne bien depuis `APPDIR`.
fn target(exe: &Path, appimage: Option<PathBuf>, appdir: Option<PathBuf>) -> (PathBuf, &'static str) {
    match (appimage, appdir) {
        (Some(img), Some(dir)) if !dir.as_os_str().is_empty() && exe.starts_with(&dir) => (img, "_x86_64.AppImage"),
        _ => (exe.to_path_buf(), if cfg!(windows) { "-windows-portable.exe" } else { "-linux" }),
    }
}

fn pick<'a>(rel: &'a Release, suffix: &str) -> Result<&'a Asset, String> {
    let supported = cfg!(all(target_arch = "x86_64", any(windows, target_os = "linux")));
    rel.assets
        .iter()
        .find(|a| supported && a.name.ends_with(suffix) && a.browser_download_url.starts_with(FILES))
        .ok_or_else(|| "pas de fichier pour ce système".into())
}

fn verify(data: &[u8], digest: Option<&str>) -> Result<(), String> {
    let want = digest.and_then(|d| d.strip_prefix("sha256:")).ok_or("empreinte absente de la Release")?;
    let got: String = Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect();
    if got.eq_ignore_ascii_case(want) { Ok(()) } else { Err("le fichier téléchargé ne correspond pas à son empreinte".into()) }
}

fn swap(exe: &Path, new: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(new)?;
    std::io::Write::write_all(&mut f, data)?;
    f.sync_all()?;
    drop(f);
    std::fs::set_permissions(new, std::fs::metadata(exe)?.permissions())?;
    if cfg!(windows) {
        // Windows refuse d'écraser un programme en cours, mais accepte de le renommer.
        let old = with_suffix(exe, ".old");
        std::fs::rename(exe, &old)?;
        std::fs::rename(new, exe).inspect_err(|_| {
            let _ = std::fs::rename(&old, exe);
        })
    } else {
        std::fs::rename(new, exe)
    }
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    s.into()
}

/// Outil de Windows, pris dans System32 (jamais dans le dossier courant) et
/// sans fenêtre de console.
#[cfg(windows)]
fn system(name: &str) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut c = Command::new(Path::new(&root).join("System32").join(name));
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

#[cfg(not(windows))]
fn system(name: &str) -> Command {
    let mut c = Command::new(name);
    c.env_remove("LD_LIBRARY_PATH");
    c
}

fn curl(url: &str) -> Result<Vec<u8>, String> {
    let out = system(if cfg!(windows) { "curl.exe" } else { "curl" })
        .args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--connect-timeout", "15", "--speed-limit", "1000", "--speed-time", "30", "--max-time", "900"])
        .args(["--max-filesize", "200000000", "--user-agent", "lucarne", url])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("curl : {e}"))?;
    if out.status.success() { Ok(out.stdout) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_comparees_en_nombres() {
        assert!(parse("0.10.0") > parse("0.9.9"));
        assert!(parse("1.0.0") > parse("0.99.99"));
        for bad in ["", "1.2", "1.2.3.4", "1.2.x", "1.2.3-rc1"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert!(parse(env!("CARGO_PKG_VERSION")).is_some());
    }

    #[test]
    fn empreinte_exigee() {
        let ok = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify(b"abc", Some(ok)).is_ok());
        assert!(verify(b"abd", Some(ok)).is_err(), "fichier abîmé");
        assert!(verify(b"abc", None).is_err(), "sans empreinte : refusé");
        assert!(verify(b"abc", Some("md5:900150983cd24fb0d6963f7d28e17f72")).is_err());
    }

    #[test]
    fn appimage_d_un_autre_programme_ignoree() {
        let (img, dir) = (Some(PathBuf::from("/home/moi/App.AppImage")), Some(PathBuf::from("/tmp/.mount_App")));
        let own = Path::new("/tmp/.mount_App/usr/bin/lucarne");
        assert_eq!(target(own, img.clone(), dir.clone()).0, Path::new("/home/moi/App.AppImage"));
        let other = Path::new("/usr/bin/lucarne");
        assert_eq!(target(other, img.clone(), dir).0, other);
        assert_eq!(target(other, img, Some(PathBuf::new())).0, other, "APPDIR vide");
    }

    #[test]
    #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
    fn fichier_de_la_release() {
        let json = format!(
            r#"{{"tag_name":"v9.0.0","assets":[
                {{"name":"lucarne_9.0.0_x64-setup.exe","digest":null,"browser_download_url":"{FILES}v9.0.0/a"}},
                {{"name":"lucarne-v9.0.0-linux","digest":null,"browser_download_url":"{FILES}v9.0.0/b"}},
                {{"name":"lucarne-v9.0.0-windows-portable.exe","digest":null,"browser_download_url":"https://ailleurs.example/c"}}]}}"#
        );
        let rel: Release = serde_json::from_str(&json).unwrap();
        assert_eq!(pick(&rel, "-linux").unwrap().name, "lucarne-v9.0.0-linux");
        assert!(pick(&rel, "-windows-portable.exe").is_err(), "adresse hors du dépôt");
        assert!(pick(&rel, "_x86_64.AppImage").is_err(), "absent");
    }

    #[test]
    fn remplacement_et_retour_arriere() {
        let d = std::env::temp_dir().join(format!("lucarne-maj-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (exe, new) = (d.join("lucarne"), d.join("lucarne.new-1"));
        std::fs::write(&exe, "ancien").unwrap();
        swap(&exe, &new, b"nouveau").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"nouveau");
        assert!(!new.exists());
        // Une deuxième fois, alors que l'ancien est encore là.
        swap(&exe, &new, b"suivant").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"suivant");
        // Écriture impossible : le programme en place ne bouge pas.
        assert!(swap(&exe, &d.join("absent").join("x"), b"perdu").is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"suivant");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
