//! Dossier courant du shell du terminal, pour que le panneau de la cible le
//! suive (option de la session).
//!
//! Rien à configurer sur la cible, rien n'est tapé dans le terminal : depuis
//! un canal exec de la même connexion, on retrouve le shell (le processus
//! frère qui a un terminal : même parent `sshd` ou `dropbear`), puis le
//! programme au premier plan de ce terminal (le shell de `su`, par exemple),
//! et on lit son dossier dans `/proc/<pid>/cwd`. Ce dossier n'est lisible que
//! pour les processus de l'utilisateur connecté : après `su` ou `sudo -i`,
//! le relevé échoue et le panneau ne bouge pas.

use super::*;

/// Script du relevé : affiche le dossier courant du shell, ou échoue. Il
/// doit être la commande même du canal exec (pas `sh -c …`), pour que
/// `$PPID` soit le processus `sshd` ou `dropbear` de la connexion.
pub fn shell_cwd_script() -> String {
    script("/proc", "$PPID")
}

/// `proc` : racine de /proc ; `parent` : PID du parent commun (les tests
/// passent un faux /proc).
fn script(proc: &str, parent: &str) -> String {
    // Champs de /proc/<pid>/stat après « (nom) » : état, parent, groupe,
    // session, terminal, groupe au premier plan du terminal.
    format!(
        r#"cd {proc} || exit 1; pp={parent}; s=; g=
for d in [0-9]*; do
  read -r st 2>/dev/null < "$d/stat" || continue
  set -- ${{st##*") "}}
  [ "$2" = "$pp" ] && [ "$5" != 0 ] && {{ s=$d; g=$6; break; }}
done
[ -n "$s" ] || exit 1
[ "$g" -gt 0 ] 2>/dev/null || g=$s
cd "$g/cwd" 2>/dev/null && pwd -P"#,
        proc = quote(proc)
    )
}

impl Remote {
    /// Dossier courant du shell ouvert sur cette connexion, s'il se laisse lire.
    pub async fn shell_cwd(&self) -> Option<String> {
        let out = self.run(&shell_cwd_script()).await.ok()?;
        let dir = String::from_utf8_lossy(&out.stdout).trim_end_matches(['\n', '\r']).to_string();
        (out.code == Some(0) && dir.starts_with('/')).then_some(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use super::super::testutil::{run_sh, shells, temp_dir};

    /// Faux /proc : le shell (100, avec un terminal), le canal exec du relevé
    /// (101, sans terminal), un processus d'une autre connexion (102, nom avec
    /// parenthèse et espace) et, si demandé, un programme au premier plan (105).
    #[cfg(unix)]
    fn fake_proc(name: &str, foreground: Option<bool>) -> (PathBuf, PathBuf, PathBuf) {
        let root = temp_dir(name);
        let (proc, home, other) = (root.join("proc"), root.join("maison l'eau"), root.join("ailleurs"));
        for d in [&home, &other] {
            std::fs::create_dir_all(d).unwrap();
        }
        let tpgid = if foreground.is_some() { 105 } else { 100 };
        let procs = [
            (100, format!("100 (bash) S 77 100 100 34816 {tpgid} 4194560"), Some(&home)),
            (101, "101 (sh) R 77 101 101 0 -1 4194304".to_string(), None),
            (102, "102 (a) b) S 1 102 102 34817 102 0".to_string(), Some(&other)),
        ];
        for (pid, stat, cwd) in procs {
            let d = proc.join(pid.to_string());
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("stat"), format!("{stat}\n")).unwrap();
            if let Some(c) = cwd {
                std::os::unix::fs::symlink(c, d.join("cwd")).unwrap();
            }
        }
        if let Some(readable) = foreground {
            let d = proc.join("105");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("stat"), "105 (vi) S 100 105 100 34816 105 0\n").unwrap();
            if readable {
                std::os::unix::fs::symlink(&other, d.join("cwd")).unwrap();
            }
        }
        (proc, std::fs::canonicalize(home).unwrap(), std::fs::canonicalize(other).unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn dossier_du_shell_retrouve() {
        for (name, sh) in shells() {
            let (proc, home, _) = fake_proc(&format!("cwd-{name}"), None);
            let (code, out, err) = run_sh(sh, &script(&proc.display().to_string(), "77"), b"");
            assert_eq!((code, out.trim_end()), (0, home.display().to_string().as_str()), "[{name}] {err}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn programme_au_premier_plan() {
        for (name, sh) in shells() {
            let (proc, _, other) = fake_proc(&format!("cwd-fg-{name}"), Some(true));
            let (code, out, _) = run_sh(sh.clone(), &script(&proc.display().to_string(), "77"), b"");
            assert_eq!((code, out.trim_end()), (0, other.display().to_string().as_str()), "[{name}] shell de su : son dossier");
            // Programme d'un autre utilisateur (cwd illisible) : échec, le panneau ne bouge pas.
            let (proc, _, _) = fake_proc(&format!("cwd-fg-ko-{name}"), Some(false));
            let (code, out, _) = run_sh(sh, &script(&proc.display().to_string(), "77"), b"");
            assert!(code != 0 && out.is_empty(), "[{name}] {out}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn pas_de_shell_avec_terminal() {
        for (name, sh) in shells() {
            let (proc, _, _) = fake_proc(&format!("cwd-none-{name}"), None);
            let (code, out, _) = run_sh(sh, &script(&proc.display().to_string(), "999"), b"");
            assert!(code != 0 && out.is_empty(), "[{name}] {out}");
        }
    }

    #[test]
    fn script_reel_lance_tel_quel() {
        let s = shell_cwd_script();
        assert!(s.starts_with("cd '/proc' ||") && s.contains("pp=$PPID"), "{s}");
    }
}
