//! Clés d'hôte : ~/.ssh/known_hosts (le même fichier qu'OpenSSH).

use super::*;

fn known_hosts_file() -> Result<PathBuf, String> {
    std::env::home_dir()
        .map(|h| h.join(".ssh").join("known_hosts"))
        .ok_or_else(|| "dossier personnel introuvable".to_string())
}

/// Ajoute la clé de la cible à ~/.ssh/known_hosts (format OpenSSH, lisible
/// aussi par ssh.exe et PuTTY-compatibles).
fn learn_known_hosts(host: &str, port: u16, key: &PublicKey) -> Result<(), String> {
    learn_known_hosts_in(&known_hosts_file()?, host, port, key)
}

pub fn learn_known_hosts_in(path: &std::path::Path, host: &str, port: u16, key: &PublicKey) -> Result<(), String> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let host_port = if port == 22 { host.to_string() } else { format!("[{host}]:{port}") };
    let mut key_txt = key.to_openssh().map_err(|e| e.to_string())?;
    // On retire le commentaire éventuel : « type base64 »
    key_txt = key_txt.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let sep = if existing.is_empty() || existing.ends_with('\n') { "" } else { "\n" };
    writeln!(f, "{sep}{host_port} {key_txt}").map_err(|e| e.to_string())
}

/// Ajoute la clé de la cible à ~/.ssh/known_hosts (premier contact accepté).
pub fn trust_host(host: &str, port: u16, key: &PublicKey) -> Result<(), String> {
    learn_known_hosts(host, port, key)
}

/// Remplace l'ancienne clé (ligne `line` au sens de russh, qui ne compte pas
/// les commentaires) par la nouvelle. Une copie `known_hosts.bak` est gardée.
pub fn replace_host_key(host: &str, port: u16, key: &PublicKey, line: usize) -> Result<(), String> {
    replace_host_key_in(&known_hosts_file()?, host, port, key, line)
}

pub fn replace_host_key_in(
    path: &std::path::Path,
    host: &str,
    port: u16,
    key: &PublicKey,
    line: usize,
) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    std::fs::write(path.with_extension("bak"), &text).map_err(|e| e.to_string())?;
    let mut n = 0;
    let kept: Vec<&str> = text
        .split_inclusive('\n')
        .filter(|l| {
            if l.starts_with('#') {
                return true;
            }
            n += 1;
            n != line
        })
        .collect();
    crate::local::write_atomic(path, kept.concat().as_bytes()).map_err(|e| e.to_string())?;
    learn_known_hosts_in(path, host, port, key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::testutil::temp_dir;
    use russh::keys::check_known_hosts_path;

    fn test_key(seed: u8) -> PublicKey {
        let kp = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[seed; 32]);
        russh::keys::PrivateKey::from(kp).public_key().clone()
    }

    #[test]
    fn known_hosts_ajout_lisible_par_russh() {
        let d = temp_dir("kh-add");
        let f = d.join("known_hosts");
        let k = test_key(1);
        learn_known_hosts_in(&f, "10.0.0.5", 22, &k).unwrap();
        learn_known_hosts_in(&f, "10.0.0.5", 2222, &k).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.starts_with("10.0.0.5 ssh-ed25519 "), "port 22 : nom seul");
        assert!(text.contains("[10.0.0.5]:2222 ssh-ed25519 "), "autre port : [hôte]:port");
        assert!(check_known_hosts_path("10.0.0.5", 22, &k, &f).unwrap());
        assert!(check_known_hosts_path("10.0.0.5", 2222, &k, &f).unwrap());
        assert!(!check_known_hosts_path("10.0.0.6", 22, &k, &f).unwrap(), "autre hôte inconnu");
    }

    #[test]
    fn known_hosts_sans_retour_final() {
        let d = temp_dir("kh-nl");
        let f = d.join("known_hosts");
        std::fs::write(&f, "autre ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl").unwrap();
        learn_known_hosts_in(&f, "h", 22, &test_key(2)).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert_eq!(text.lines().count(), 2, "la nouvelle clé ne doit pas être collée à la ligne précédente");
    }

    #[test]
    fn known_hosts_remplacement_apres_reflash() {
        let d = temp_dir("kh-repl");
        let f = d.join("known_hosts");
        let (old, new, other) = (test_key(3), test_key(4), test_key(5));
        std::fs::write(&f, "# commentaire gardé\n").unwrap();
        learn_known_hosts_in(&f, "autre", 22, &other).unwrap();
        learn_known_hosts_in(&f, "cible", 22, &old).unwrap();

        // La cible a été reflashée : russh signale la ligne de l'ancienne clé.
        let line = match check_known_hosts_path("cible", 22, &new, &f) {
            Err(russh::keys::Error::KeyChanged { line }) => line,
            r => panic!("KeyChanged attendu, obtenu {r:?}"),
        };
        replace_host_key_in(&f, "cible", 22, &new, line).unwrap();

        assert!(check_known_hosts_path("cible", 22, &new, &f).unwrap());
        assert!(check_known_hosts_path("autre", 22, &other, &f).unwrap(), "les autres hôtes restent");
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("# commentaire gardé"));
        assert!(f.with_extension("bak").exists(), "copie de sauvegarde");
    }
}
