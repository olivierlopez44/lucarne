//! Fichiers du PC (panneau du bas).

use crate::remote::Entry;
use std::path::{Path, PathBuf};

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

/// Nom à donner sur ce PC à un fichier de la cible. Sous Windows, voir
/// [`windows_name`] ; ailleurs, tout nom de la cible est valable tel quel.
pub fn local_name(name: &str) -> String {
    if cfg!(windows) { windows_name(name) } else { name.to_string() }
}

/// Nom accepté par Windows : les caractères interdits (`< > : " / \ | ? *`
/// et les caractères de contrôle) deviennent `_`, comme un point ou une
/// espace final, et les noms réservés (`CON`, `NUL`, `COM1`… avec ou sans
/// extension) prennent un `_` (`con.txt` → `con_.txt`).
pub fn windows_name(name: &str) -> String {
    let mut s: String = name.chars().map(|c| if c < ' ' || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    if s.ends_with(['.', ' ']) {
        s.pop();
        s.push('_');
    }
    let stem_len = s.find('.').unwrap_or(s.len());
    let stem = s[..stem_len].to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit() && stem.as_bytes()[3] != b'0');
    if reserved {
        s.insert(stem_len, '_');
    }
    if s.is_empty() { "_".into() } else { s }
}

/// Fichier écrit à côté de sa destination puis renommé : tant que
/// [`PartFile::commit`] n'a pas réussi, l'ancien contenu reste en place.
/// Abandonné (erreur, annulation), le fichier provisoire est supprimé.
pub struct PartFile {
    dest: PathBuf,
    pub part: PathBuf,
}

impl PartFile {
    pub fn new(dest: &std::path::Path) -> Self {
        // Lien symbolique : on remplace le fichier visé, pas le lien.
        let dest = std::fs::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
        let mut part = dest.clone().into_os_string();
        part.push(".lucarne-part");
        Self { dest, part: part.into() }
    }

    pub fn commit(self) -> std::io::Result<()> {
        #[cfg(unix)]
        if let Ok(m) = std::fs::metadata(&self.dest) {
            std::fs::set_permissions(&self.part, m.permissions())?;
        }
        std::fs::rename(&self.part, &self.dest)
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.part); // déjà renommé : sans effet
    }
}

/// Remplace le contenu d'un fichier d'un coup : une coupure ne laisse jamais
/// un fichier à moitié écrit.
pub fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // Une à la fois : deux sauvegardes du même fichier partageraient la copie provisoire.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let p = PartFile::new(path);
    let mut f = std::fs::File::create(&p.part)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    p.commit()
}

include!(concat!(env!("OUT_DIR"), "/manuel.rs"));

/// Écrit sur le disque le manuel embarqué, pour le navigateur. Renvoie la page à ouvrir.
pub fn manual() -> std::io::Result<PathBuf> {
    // Sous Linux, un navigateur installé par snap ne lit pas les dossiers cachés (~/.cache).
    let visible = if cfg!(windows) { None } else { directories::UserDirs::new().and_then(|d| d.document_dir().map(|p| p.join("Lucarne"))) };
    write_manual(&visible.unwrap_or_else(cache).join("manuel"))
}

fn write_manual(dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir.join("films"))?;
    for (name, bytes) in MANUAL {
        std::fs::write(dir.join(name), bytes)?;
    }
    Ok(dir.join("index.html"))
}

fn work_base() -> PathBuf {
    cache().join("travail")
}

fn cache() -> PathBuf {
    match std::env::var_os("LUCARNE_CONFIG_DIR") {
        Some(d) => PathBuf::from(d),
        None => directories::ProjectDirs::from("", "", "lucarne").map_or_else(std::env::temp_dir, |d| d.cache_dir().to_path_buf()),
    }
}

/// Dossier des copies de travail (édition, glisser vers l'explorateur), propre
/// à cette instance : deux Lucarne ouverts ne mélangent pas leurs fichiers.
/// Dans le profil de l'utilisateur et non dans `/tmp`, que tous partagent.
pub fn work_dir() -> std::io::Result<PathBuf> {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        work_base().join(format!("{}-{t}", std::process::id()))
    });
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(dir.clone())
}

/// Supprime les copies de travail laissées il y a plus de 30 jours.
pub fn clean_old_work() {
    clean_older(&work_base(), std::time::Duration::from_secs(30 * 24 * 3600));
}

fn clean_older(base: &std::path::Path, age: std::time::Duration) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > age);
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Vrai si ouvrir ce fichier l'exécuterait : un fichier venu de la cible ne
/// doit jamais se lancer sur le PC.
pub fn runs_when_opened(path: &std::path::Path) -> bool {
    const EXTS: &[&str] = &[
        "exe", "com", "bat", "cmd", "msi", "msp", "scr", "pif", "cpl", "msc", "jar", "js", "jse", "vbs", "vbe", "wsf", "wsh", "hta", "ps1",
        "psm1", "reg", "lnk", "url", "inf", "scf", "gadget", "application", "appref-ms", "chm", "py", "pyw", "pyz", "pl", "rb", "sh", "desktop",
        "command", "appimage", "settingcontent-ms", "library-ms", "search-ms", "msix", "appx", "ahk", "wsc", "sct", "ps1xml", "psd1", "xll", "mst",
        "diagcab", "jnlp", "xbap", "vb", "appinstaller", "msixbundle", "appxbundle",
    ];
    path.extension().is_some_and(|e| EXTS.contains(&e.to_string_lossy().to_lowercase().as_str()))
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
    fn ecriture_atomique_et_abandon() {
        let d = std::env::temp_dir().join(format!("lucarne-part-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.txt");
        write_atomic(&f, b"un").unwrap();
        write_atomic(&f, b"deux").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"deux");
        // Abandon en cours de route : l'ancien contenu reste, sans reliquat.
        let p = PartFile::new(&f);
        std::fs::write(&p.part, b"moit").unwrap();
        drop(p);
        assert_eq!(std::fs::read(&f).unwrap(), b"deux");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        clean_older(&d, std::time::Duration::from_secs(3600));
        assert!(f.exists(), "récent : gardé");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn fichiers_qui_s_executeraient() {
        let runs = |n: &str| runs_when_opened(std::path::Path::new(n));
        assert!(runs("app.js") && runs("SETUP.EXE") && runs("x.conf.bat") && runs("start.sh"));
        assert!(!runs("app.conf") && !runs("Makefile") && !runs("notes.txt"));
    }

    #[test]
    fn choix_du_shell_local() {
        let (p, _a) = shell_command("");
        assert!(!p.is_empty(), "un shell par défaut");
        #[cfg(windows)]
        assert!(shell_name(&p) == "pwsh" || shell_name(&p) == "powershell" || p == "cmd.exe", "{p} {_a:?}");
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
    fn noms_acceptes_par_windows() {
        for (cible, pc) in [
            ("a:b.txt", "a_b.txt"),
            ("quoi?*.log", "quoi__.log"),
            ("x<y>|\"z\\w", "x_y___z_w"),
            ("tab\there", "tab_here"),
            ("fin.", "fin_"),
            ("fin ", "fin_"),
            ("CON", "CON_"),
            ("con.txt", "con_.txt"),
            ("com1", "com1_"),
            ("LPT9.tar.gz", "LPT9_.tar.gz"),
            ("COM0", "COM0"),
            ("console", "console"),
            ("normal.c", "normal.c"),
            (".cache", ".cache"),
        ] {
            assert_eq!(windows_name(cible), pc, "{cible}");
        }
        #[cfg(not(windows))]
        assert_eq!(local_name("a:b"), "a:b", "rien à changer hors Windows");
    }

    /// Chaque film cité par la page est embarqué avec toutes ses images, et inversement.
    #[test]
    fn manuel_complet() {
        let dir = std::env::temp_dir().join(format!("lucarne-manuel-{}", std::process::id()));
        let page = std::fs::read_to_string(write_manual(&dir).unwrap()).unwrap();
        let mut cited: Vec<&str> = page.split("data-film=\"").skip(1).map(|s| s.split('"').next().unwrap()).collect();
        let mut expected = vec!["index.html".to_string()];
        cited.sort_unstable();
        for film in cited {
            let steps = std::fs::read_to_string(dir.join(format!("films/{film}.js"))).unwrap_or_else(|_| panic!("film {film} absent"));
            expected.push(format!("films/{film}.js"));
            expected.extend((1..=steps.matches("\"texte\"").count()).map(|n| format!("films/{film}-{n}.png")));
        }
        let mut embedded: Vec<String> = MANUAL.iter().map(|m| m.0.to_string()).collect();
        (expected.sort(), embedded.sort());
        assert_eq!(expected, embedded);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn prefixe_windows_retire() {
        assert_eq!(clean(PathBuf::from(r"\\?\C:\Users\moi")), PathBuf::from(r"C:\Users\moi"));
        assert_eq!(clean(PathBuf::from(r"\\?\UNC\srv\partage")), PathBuf::from(r"\\?\UNC\srv\partage"), "UNC laissé tel quel");
        assert_eq!(clean(PathBuf::from("/home/x")), PathBuf::from("/home/x"));
    }
}
