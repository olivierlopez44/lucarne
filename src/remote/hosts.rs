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

/// Ligne de known_hosts, pour l'affichage.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownHost {
    /// Numéro de ligne dans le fichier (à partir de 0) et son texte exact.
    pub line: usize,
    pub raw: String,
    /// Machines, telles qu'écrites ; vide si le nom est masqué (`HashKnownHosts`).
    pub hosts: String,
    /// `ssh-ed25519`…
    pub kind: String,
    /// `SHA256:…` ; vide si la clé est illisible.
    pub fingerprint: String,
}

/// Lignes utiles de known_hosts (ni vides, ni commentaires).
pub fn list_known_hosts(text: &str) -> Vec<KnownHost> {
    let parse = |(line, raw): (usize, &str)| {
        if raw.trim().is_empty() || raw.trim_start().starts_with('#') {
            return None;
        }
        let mut w = raw.split_whitespace().peekable();
        let marker = w.next_if(|m| m.starts_with('@'));
        let hosts = w.next().unwrap_or_default();
        let kind = w.next().unwrap_or_default();
        let key = w.next().and_then(|k| russh::keys::parse_public_key_base64(k).ok());
        Some(KnownHost {
            line,
            raw: raw.to_string(),
            hosts: if hosts.starts_with("|1|") { String::new() } else { hosts.replace(',', ", ") },
            kind: marker.map_or(kind.to_string(), |m| format!("{m} {kind}")),
            fingerprint: key.map_or(String::new(), |k| k.fingerprint(HashAlg::Sha256).to_string()),
        })
    };
    text.lines().enumerate().filter_map(parse).collect()
}

/// Numéros des lignes qui valent pour cette machine, noms masqués compris.
/// `host` : `nom`, `nom:port` ou `[nom]:port`.
pub fn find_known_hosts(path: &std::path::Path, host: &str) -> Vec<usize> {
    let host = host.trim();
    let (name, port) = match host.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') || h.ends_with(']') => (h, p.parse().unwrap_or(22)),
        _ => (host, 22),
    };
    let name = name.trim_matches(['[', ']']);
    if name.is_empty() {
        return vec![];
    }
    // russh ne compte pas les commentaires.
    let text = String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned();
    let real: Vec<usize> = text.lines().enumerate().filter(|(_, l)| !l.starts_with('#')).map(|(i, _)| i).collect();
    let hits = russh::keys::known_hosts::known_host_keys_path(name, port, path).unwrap_or_default();
    hits.into_iter().filter_map(|(n, _)| real.get(n - 1).copied()).collect()
}

/// Supprime une ligne de known_hosts, après une copie `known_hosts.bak`.
pub fn remove_known_host(path: &std::path::Path, h: &KnownHost) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut lines: Vec<&[u8]> = data.split_inclusive(|b| *b == b'\n').collect();
    // `ssh` a pu écrire entre-temps : on ne retire que la ligne affichée.
    let same = lines.get(h.line).is_some_and(|l| String::from_utf8_lossy(l).trim_end_matches(['\r', '\n']) == h.raw);
    if !same {
        return Err("le fichier a changé entre-temps, la liste a été relue : recommence".into());
    }
    std::fs::write(path.with_extension("bak"), &data).map_err(|e| e.to_string())?;
    lines.remove(h.line);
    crate::local::write_atomic(path, &lines.concat()).map_err(|e| e.to_string())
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
    fn liste_recherche_et_suppression() {
        let f = temp_dir("kh-list").join("known_hosts");
        // Ligne masquée produite par OpenSSH (`ssh-keygen -H`) pour « banc7 ».
        let k = test_key(6).to_openssh().unwrap();
        let k = k.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
        let masked = "|1|cPtfBbY0L+6rQzH/6QOUTkYlXBY=|Bbo7zFGC6FCsRwATT9ea6YCEzpE=";
        std::fs::write(&f, format!("# commentaire\n\ncarte,10.0.0.5 {k}\r\n{masked} {k}\n@revoked * {k}\n[carte]:2222 {k}\nabîmée\n")).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        let l = list_known_hosts(&text);
        assert_eq!(l.iter().map(|h| h.line).collect::<Vec<_>>(), [2, 3, 4, 5, 6]);
        assert_eq!((l[0].hosts.as_str(), l[0].kind.as_str()), ("carte, 10.0.0.5", "ssh-ed25519"));
        assert!(l[0].fingerprint.starts_with("SHA256:") && l[1].hosts.is_empty() && l[4].fingerprint.is_empty());
        assert_eq!(l[2].kind, "@revoked ssh-ed25519");

        assert_eq!(find_known_hosts(&f, "10.0.0.5"), [2]);
        assert_eq!(find_known_hosts(&f, "carte:2222"), [5]);
        assert_eq!(find_known_hosts(&f, "[carte]:2222"), [5]);
        assert_eq!(find_known_hosts(&f, "banc7"), [3], "nom masqué retrouvé");
        assert!(find_known_hosts(&f, "").is_empty() && find_known_hosts(&f, "autre").is_empty());

        remove_known_host(&f, &l[1]).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), text.replace(&format!("{masked} {k}\n"), ""), "le reste est intact");
        assert_eq!(std::fs::read_to_string(f.with_extension("bak")).unwrap(), text);
        // Liste périmée : rien n'est supprimé.
        assert!(remove_known_host(&f, &l[2]).is_err());
        assert_eq!(list_known_hosts(&std::fs::read_to_string(&f).unwrap()).len(), 4);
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
