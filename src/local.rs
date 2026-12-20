//! Fichiers du PC (panneau du bas).

use crate::remote::Entry;
use std::path::PathBuf;

/// Liste un dossier local : dossiers d'abord, puis ordre alphabétique.
pub async fn list(dir: PathBuf) -> Result<(PathBuf, Vec<Entry>), String> {
    tokio::task::spawn_blocking(move || {
        let dir = std::fs::canonicalize(&dir).map(clean).unwrap_or(dir);
        let mut out = vec![];
        for e in std::fs::read_dir(&dir).map_err(|e| format!("{} : {e}", dir.display()))? {
            let Ok(e) = e else { continue };
            let Ok(ft) = e.file_type() else { continue };
            let is_link = ft.is_symlink();
            let meta = std::fs::metadata(e.path()).ok();
            let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
            let mtime = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            #[cfg(unix)]
            let mode = meta.as_ref().map(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o7777);
            #[cfg(not(unix))]
            let mode = None;
            out.push(Entry {
                name: e.file_name().to_string_lossy().to_string(),
                is_dir,
                is_link,
                size: if is_dir { 0 } else { meta.map(|m| m.len()).unwrap_or(0) },
                mode,
                mtime,
            });
        }
        crate::remote::sort_entries(&mut out, crate::remote::SortKey::Name, false);
        Ok((dir, out))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Sous Windows, `canonicalize` renvoie `\\?\C:\…` : on retire le préfixe.
pub fn clean(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

/// Programme et arguments du terminal local.
///
/// `pref` (⚙ Préférences) : vide = automatique ; sinon un chemin (espaces
/// permis s'il existe tel quel ou entre guillemets) suivi d'arguments,
/// ex. `"C:\Program Files\Git\bin\bash.exe" --login -i`.
/// Automatique : PowerShell 7 (`pwsh`) s'il est installé, sinon Windows
/// PowerShell ; ailleurs `$SHELL`, sinon `/bin/sh`.
pub fn shell_command(pref: &str) -> (String, Vec<String>) {
    let pref = pref.trim();
    if pref.is_empty() {
        return default_shell();
    }
    if std::path::Path::new(pref).is_file() {
        return (pref.to_string(), vec![]);
    }
    let (prog, rest) = match pref.strip_prefix('"').and_then(|r| r.split_once('"')) {
        Some((p, rest)) => (p.to_string(), rest),
        None => match pref.split_once(char::is_whitespace) {
            Some((p, rest)) => (p.to_string(), rest),
            None => (pref.to_string(), ""),
        },
    };
    (prog, rest.split_whitespace().map(str::to_string).collect())
}

fn in_path(exe: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe)).find(|p| p.is_file())
}

#[cfg(windows)]
fn default_shell() -> (String, Vec<String>) {
    if let Some(p) = in_path("pwsh.exe") {
        return (p.display().to_string(), vec!["-NoLogo".into()]);
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let ps = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    if ps.is_file() {
        return (ps.display().to_string(), vec!["-NoLogo".into()]);
    }
    ("cmd.exe".into(), vec![])
}

#[cfg(not(windows))]
fn default_shell() -> (String, Vec<String>) {
    let sh = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).or_else(|| in_path("bash").map(|p| p.display().to_string()));
    (sh.unwrap_or_else(|| "/bin/sh".into()), vec![])
}

/// Nom court d'un shell pour l'affichage (« pwsh », « bash », « cmd »).
pub fn shell_name(program: &str) -> String {
    let file = program.rsplit(['/', '\\']).next().unwrap_or(program);
    file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choix_du_shell_local() {
        let (p, a) = shell_command("");
        assert!(!p.is_empty(), "un shell par défaut");
        #[cfg(windows)]
        assert!(shell_name(&p) == "pwsh" || shell_name(&p) == "powershell" || p == "cmd.exe", "{p} {a:?}");
        assert_eq!(shell_command("cmd.exe"), ("cmd.exe".to_string(), vec![]));
        assert_eq!(shell_command("  bash --login -i "), ("bash".to_string(), vec!["--login".to_string(), "-i".to_string()]));
        assert_eq!(
            shell_command(r#""C:\Program Files\Git\bin\bash.exe" --login"#),
            (r"C:\Program Files\Git\bin\bash.exe".to_string(), vec!["--login".to_string()])
        );
        assert_eq!(shell_name(r"C:\Program Files\PowerShell\7\pwsh.exe"), "pwsh");
        assert_eq!(shell_name("/bin/bash"), "bash");
    }

    #[tokio::test]
    async fn liste_triee_dossiers_d_abord() {
        let d = std::env::temp_dir().join(format!("lucarne-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Zdossier")).unwrap();
        std::fs::create_dir_all(d.join("adossier")).unwrap();
        std::fs::write(d.join("b.bin"), vec![0u8; 2048]).unwrap();
        std::fs::write(d.join("A.txt"), b"x").unwrap();
        let (dir, e) = list(d.clone()).await.unwrap();
        assert_eq!(dir, clean(std::fs::canonicalize(&d).unwrap()));
        let names: Vec<&str> = e.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["adossier", "Zdossier", "A.txt", "b.bin"]);
        assert_eq!(e[3].size, 2048);
        assert!(e[0].is_dir && !e[2].is_dir);
    }

    #[tokio::test]
    async fn dossier_absent() {
        let err = list(PathBuf::from("/n/existe/pas")).await.unwrap_err();
        assert!(err.contains("/n/existe/pas"), "le message cite le dossier : {err}");
    }

    #[test]
    fn prefixe_windows_retire() {
        assert_eq!(clean(PathBuf::from(r"\\?\C:\Users\moi")), PathBuf::from(r"C:\Users\moi"));
        assert_eq!(clean(PathBuf::from(r"\\?\UNC\srv\partage")), PathBuf::from(r"\\?\UNC\srv\partage"), "UNC laissé tel quel");
        assert_eq!(clean(PathBuf::from("/home/x")), PathBuf::from("/home/x"));
    }
}
