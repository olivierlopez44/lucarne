//! Outils des tests : dossiers temporaires et interpréteurs `sh` / BusyBox.
//! Les scripts envoyés à la cible sont exécutés ici avec le `sh` local, et
//! aussi avec BusyBox s'il est installé (comme sur les cibles Buildroot).

use std::path::PathBuf;

pub(crate) fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lucarne-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Un interpréteur de test : `sh` du système, ou BusyBox avec ses applets.
#[cfg(unix)]
#[derive(Clone)]
pub(crate) struct Sh {
    pub(crate) prog: PathBuf,
    pub(crate) path: Option<PathBuf>,
}

#[cfg(unix)]
impl Sh {
    pub(crate) fn cmd(&self) -> std::process::Command {
        let mut c = std::process::Command::new(&self.prog);
        if let Some(p) = &self.path {
            c.env("PATH", p);
        }
        c
    }
}

#[cfg(unix)]
pub(crate) fn shells() -> Vec<(String, Sh)> {
    let mut v = vec![("sh".to_string(), Sh { prog: "sh".into(), path: None })];
    if let Ok(bb) = which("busybox") {
        // Dossier d'applets : ls, stat, mv… viennent alors de BusyBox.
        let applets = std::env::temp_dir().join(format!("lucarne-bb-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&applets);
        for a in ["sh", "ls", "stat", "cat", "mv", "chmod", "chown", "cp", "pwd", "printf", "rm", "mkdir", "dirname", "find", "true", "tar", "df", "tail", "mktemp", "wc", "md5sum"] {
            let _ = std::os::unix::fs::symlink(&bb, applets.join(a));
        }
        v.push(("busybox".to_string(), Sh { prog: applets.join("sh"), path: Some(applets) }));
    }
    v
}

#[cfg(unix)]
pub(crate) fn which(prog: &str) -> Result<PathBuf, ()> {
    std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join(prog)).find(|f| f.exists()))
        .ok_or(())
}

#[cfg(unix)]
pub(crate) fn run_sh(sh: Sh, script: &str, stdin: &[u8]) -> (i32, String, String) {
    use std::io::Write;
    let mut child = sh
        .cmd()
        .arg("-c")
        .arg(script)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let o = child.wait_with_output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
}
