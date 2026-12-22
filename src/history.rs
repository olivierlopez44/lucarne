//! Historique des transferts : « quel fichier, sur quelle cible, quand, avec
//! quel MD5 ». Une ligne JSON par transfert dans `historique.jsonl`, à côté
//! de `sessions.toml` (facile à relire, à filtrer ou à importer ailleurs).

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Secondes depuis 1970.
    pub when: i64,
    pub session: String,
    pub host: String,
    /// « envoi », « récupération » ou « édition »
    pub kind: String,
    pub name: String,
    pub remote_path: String,
    pub size: u64,
    #[serde(default)]
    pub md5: Option<String>,
    pub ok: bool,
    #[serde(default)]
    pub detail: String,
}

impl Item {
    pub fn matches(&self, q: &str) -> bool {
        let q = q.trim().to_lowercase();
        q.is_empty()
            || [&self.session, &self.host, &self.name, &self.remote_path, &self.kind]
                .iter()
                .any(|f| f.to_lowercase().contains(&q))
            || self.md5.as_deref().is_some_and(|m| m.starts_with(&q))
    }
}

pub fn path() -> Option<PathBuf> {
    crate::session::Store::path().and_then(|p| p.parent().map(|d| d.join("historique.jsonl")))
}

/// Les `max` derniers éléments, du plus récent au plus ancien.
pub fn load_from(file: &Path, max: usize) -> Vec<Item> {
    let text = String::from_utf8_lossy(&std::fs::read(file).unwrap_or_default()).into_owned();
    let mut v: Vec<Item> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    v.reverse();
    v.truncate(max);
    v
}

pub fn append_to(file: &Path, item: &Item) -> Result<(), String> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let line = serde_json::to_string(item).map_err(|e| e.to_string())?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(file).map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())
}

pub fn load(max: usize) -> Vec<Item> {
    path().map(|p| load_from(&p, max)).unwrap_or_default()
}

pub fn append(item: &Item) -> Result<(), String> {
    append_to(&path().ok_or("dossier de configuration introuvable")?, item)
}

pub fn clear() -> Result<(), String> {
    match path() {
        Some(p) if p.exists() => std::fs::remove_file(p).map_err(|e| e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(n: &str, t: i64) -> Item {
        Item {
            when: t,
            session: "Carte labo".into(),
            host: "192.168.1.50".into(),
            kind: "envoi".into(),
            name: n.into(),
            remote_path: format!("/opt/{n}"),
            size: 10,
            md5: Some("552a7a4272b9be295dc6608c2c1daf15".into()),
            ok: true,
            detail: String::new(),
        }
    }

    #[test]
    fn ajout_et_relecture_du_plus_recent_au_plus_ancien() {
        let f = std::env::temp_dir().join(format!("lucarne-hist-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&f);
        for (i, n) in ["a.bin", "b.bin", "c.bin"].iter().enumerate() {
            append_to(&f, &item(n, i as i64)).unwrap();
        }
        std::fs::OpenOptions::new().append(true).open(&f).unwrap().write_all(b"ligne corrompue\n").unwrap();
        let v = load_from(&f, 2);
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["c.bin", "b.bin"]);
        assert_eq!(v[0], item("c.bin", 2), "aller-retour exact");
    }

    #[test]
    fn recherche() {
        let x = item("carte_v2.5.0.bin", 0);
        for q in ["", "v2.5", "CARTE LABO", "192.168", "/opt", "552a7a", "envoi"] {
            assert!(x.matches(q), "{q}");
        }
        assert!(!x.matches("autre"));
    }
}
