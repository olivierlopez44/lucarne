//! Clés d'hôte : ~/.ssh/known_hosts (le même fichier qu'OpenSSH).

use super::*;
use russh::Preferred;
use russh::keys::{Algorithm, check_known_hosts_path, known_hosts::known_host_keys_path};
use std::path::Path;

fn known_hosts_file() -> Result<PathBuf, String> {
    // Les tests ne touchent jamais au vrai fichier.
    if cfg!(test) {
        return Ok(std::env::temp_dir().join(format!("lucarne-test-{}-hosts", std::process::id())).join("known_hosts"));
    }
    std::env::home_dir()
        .map(|h| h.join(".ssh").join("known_hosts"))
        .ok_or_else(|| "dossier personnel introuvable".to_string())
}

/// La clé présentée est-elle celle qu'on connaît ? `Ok(false)` : première connexion.
pub(super) fn check_host_key(host: &str, port: u16, key: &PublicKey) -> Result<bool, russh::keys::Error> {
    check_host_key_in(&known_hosts_file().map_err(|_| russh::keys::Error::NoHomeDir)?, host, port, key)
}

/// russh répond « inconnue » quand la machine est enregistrée avec un autre
/// type de clé : une machine qui se fait passer pour elle n'aurait qu'à en
/// présenter une d'un autre type. C'est un changement de clé.
fn check_host_key_in(path: &Path, host: &str, port: u16, key: &PublicKey) -> Result<bool, russh::keys::Error> {
    if check_known_hosts_path(host, port, key, path)? {
        return Ok(true);
    }
    match known_host_keys_path(host, port, path)?.first() {
        Some((line, _)) => Err(russh::keys::Error::KeyChanged { line: *line }),
        None => Ok(false),
    }
}

/// Demande d'abord à la machine une clé d'un type déjà enregistré pour elle,
/// comme OpenSSH : connue par sa seule clé RSA, elle présenterait sinon sa clé
/// ed25519, jamais vue.
pub(super) fn known_keys_first(host: &str, port: u16) -> Preferred {
    let mut p = Preferred::DEFAULT;
    if let Ok(path) = known_hosts_file() {
        known_first(&path, host, port, p.key.to_mut());
    }
    p
}

fn known_first(path: &Path, host: &str, port: u16, algs: &mut [Algorithm]) {
    let known: Vec<_> = known_host_keys_path(host, port, path).unwrap_or_default().into_iter().map(|(_, k)| k.algorithm()).collect();
    let is_known = |a: &Algorithm| known.iter().any(|k| k == a || matches!((k, a), (Algorithm::Rsa { .. }, Algorithm::Rsa { .. })));
    algs.sort_by_key(|a| !is_known(a));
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
    // En une seule écriture : deux connexions simultanées ne mélangent pas leurs lignes.
    f.write_all(format!("{sep}{host_port} {key_txt}\n").as_bytes()).map_err(|e| e.to_string())
}

/// Ajoute la clé de la cible à ~/.ssh/known_hosts (premier contact accepté).
pub fn trust_host(host: &str, port: u16, key: &PublicKey) -> Result<(), String> {
    learn_known_hosts(host, port, key)
}

/// Remplace l'ancienne clé (ligne `line` au sens de russh, qui ne compte pas
/// les commentaires) par la nouvelle, et retire celles d'un autre type : la
/// cible reflashée les a toutes changées. Une copie `known_hosts.bak` est gardée.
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
    let mut old: Vec<usize> = known_host_keys_path(host, port, path).unwrap_or_default().into_iter().map(|(n, _)| n).collect();
    old.push(line);
    let mut n = 0;
    let kept: Vec<&str> = text
        .split_inclusive('\n')
        .filter(|l| {
            if l.starts_with('#') {
                return true;
            }
            n += 1;
            !old.contains(&n)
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
    let hits = known_host_keys_path(name, port, path).unwrap_or_default();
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

    /// Machine connue par sa clé RSA : une clé d'un autre type n'est pas une
    /// première connexion, et c'est la clé RSA qu'on lui demande d'abord.
    #[test]
    fn autre_type_de_cle_signale() {
        let f = temp_dir("kh-type").join("known_hosts");
        let rsa = "AAAAB3NzaC1yc2EAAAADAQABAAAAgQDxciKv95GzkMD0pNb/jZZjwlpNfrw+p1Y28dm10Dov8XS3wqtu+igru7KlcbMg+8Xl+BNKDC0zGmO7NQqzqhSbUDU3HocO0RJDAbSsksmVDOwRfqDRmv3lUFYiFCDZkV1iM7orncgbIpZeHVPpo2vQ9wjscZLzVYIormr+/9DLhQ==";
        std::fs::write(&f, format!("# note\ncarte ssh-rsa {rsa}\n")).unwrap();
        let ed = test_key(8);
        assert!(matches!(check_host_key_in(&f, "carte", 22, &ed), Err(russh::keys::Error::KeyChanged { line: 1 })));
        assert!(matches!(check_host_key_in(&f, "autre", 22, &ed), Ok(false)), "vraie première connexion");

        let mut algs = Preferred::DEFAULT.key.to_vec();
        known_first(&f, "autre", 22, &mut algs);
        assert_eq!(algs, Preferred::DEFAULT.key.to_vec());
        known_first(&f, "carte", 22, &mut algs);
        assert!(matches!(algs[0], Algorithm::Rsa { hash: Some(HashAlg::Sha512) }), "{algs:?}");

        // Clé acceptée malgré tout : l'ancienne, d'un autre type, ne redonne pas l'alerte.
        replace_host_key_in(&f, "carte", 22, &ed, 1).unwrap();
        assert!(check_host_key_in(&f, "carte", 22, &ed).unwrap());
        assert_eq!(std::fs::read_to_string(&f).unwrap().lines().count(), 2);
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
