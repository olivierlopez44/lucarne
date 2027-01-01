//! Sessions enregistrées (hôte, port, utilisateur, clé, favori).
//! Stockées en TOML dans le dossier de configuration de l'utilisateur :
//!   Windows : %APPDATA%\lucarne\config\sessions.toml
//!   Linux   : ~/.config/lucarne/sessions.toml
//! Aucun mot de passe ni phrase de passe n'est enregistré.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AuthMethod {
    #[default]
    Key,
    Password,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: u64,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub auth: AuthMethod,
    /// Chemin de la clé privée (OpenSSH : id_ed25519, id_rsa…)
    #[serde(default)]
    pub key_path: String,
    /// Dossier de la cible affiché à l'ouverture (vide = dossier personnel)
    #[serde(default)]
    pub start_dir: String,
    /// Dossier du PC affiché à l'ouverture (vide = Téléchargements)
    #[serde(default)]
    pub local_dir: String,
    /// Reprendre les derniers dossiers utilisés plutôt que ceux de départ.
    #[serde(default = "yes")]
    pub remember_dirs: bool,
    /// Derniers dossiers utilisés (mis à jour automatiquement).
    #[serde(default)]
    pub last_dir: String,
    #[serde(default)]
    pub last_local_dir: String,
    /// Écrire via sudo (envoi dans /tmp puis déplacement en root).
    #[serde(default)]
    pub use_sudo: bool,
    #[serde(default)]
    pub favorite: bool,
    /// Groupe de rangement (ex. « Labo », « Banc 2 », « Client X »). Vide = aucun.
    #[serde(default)]
    pub group: String,
    /// Le panneau de fichiers suit le dossier courant du terminal (`cd`).
    #[serde(default)]
    pub follow_cd: bool,
    /// Commande tapée dans le terminal à chaque ouverture du shell, reconnexions comprises.
    #[serde(default)]
    pub on_connect: String,
    /// Session dont la machine sert de relais (`ProxyJump`).
    #[serde(default)]
    pub jump: Option<u64>,
    /// Session sur un port série : les champs SSH ne servent pas.
    #[serde(default)]
    pub serial: Option<crate::serial::Settings>,
    /// Écran distant (VNC) au lieu d'une cible SSH.
    #[serde(default)]
    pub vnc: Option<crate::vnc::Settings>,
    /// Bureau à distance (RDP) au lieu d'une cible SSH.
    #[serde(default)]
    pub rdp: Option<crate::rdp::Settings>,
    /// Ports de la cible ouverts sur le PC pendant la connexion.
    #[serde(default)]
    pub tunnels: Vec<crate::remote::Tunnel>,
}

fn yes() -> bool {
    true
}

impl Session {
    /// Dossier de la cible à ouvrir.
    pub fn initial_remote_dir(&self) -> String {
        if self.remember_dirs && !self.last_dir.is_empty() {
            self.last_dir.clone()
        } else {
            self.start_dir.trim().to_string()
        }
    }

    /// Dossier du PC à ouvrir.
    pub fn initial_local_dir(&self) -> PathBuf {
        let pick = if self.remember_dirs && !self.last_local_dir.is_empty() {
            self.last_local_dir.clone()
        } else {
            self.local_dir.trim().to_string()
        };
        let p = PathBuf::from(&pick);
        if !pick.is_empty() && p.is_dir() {
            return p;
        }
        directories::UserDirs::new()
            .and_then(|d| d.download_dir().map(|x| x.to_path_buf()).or(Some(d.home_dir().to_path_buf())))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn new(id: u64) -> Self {
        Self {
            id,
            name: String::new(),
            host: String::new(),
            port: 22,
            user: "root".into(),
            auth: AuthMethod::Key,
            key_path: String::new(),
            start_dir: String::new(),
            favorite: false,
            group: String::new(),
            local_dir: String::new(),
            remember_dirs: true,
            last_dir: String::new(),
            last_local_dir: String::new(),
            use_sudo: false,
            follow_cd: false,
            on_connect: String::new(),
            jump: None,
            serial: None,
            vnc: None,
            rdp: None,
            tunnels: vec![],
        }
    }

    /// Correspond à une recherche (nom, hôte, utilisateur, groupe).
    pub fn matches(&self, q: &str) -> bool {
        let q = q.trim().to_lowercase();
        q.is_empty()
            || [&self.label(), &self.host, &self.user, &self.group, self.serial.as_ref().map_or(&String::new(), |s| &s.port)]
                .iter()
                .any(|f| f.to_lowercase().contains(&q))
    }

    pub fn label(&self) -> String {
        if self.name.trim().is_empty() {
            self.address()
        } else {
            self.name.clone()
        }
    }

    pub fn is_ssh(&self) -> bool {
        self.serial.is_none() && !self.is_screen()
    }

    /// Écran distant, VNC ou RDP.
    pub fn is_screen(&self) -> bool {
        self.vnc.is_some() || self.rdp.is_some()
    }

    /// Où elle se connecte : `root@10.0.0.5:22`, `10.0.0.5:5900` (VNC, RDP) ou `COM3 · 115200 8N1`.
    pub fn address(&self) -> String {
        match &self.serial {
            Some(s) => s.to_string(),
            None if self.is_screen() => format!("{}:{}", self.host, self.port),
            None => format!("{}@{}:{}", self.user, self.host, self.port),
        }
    }

    /// Assez remplie pour être enregistrée.
    pub fn is_complete(&self) -> bool {
        match &self.serial {
            Some(s) => !s.port.trim().is_empty() && s.baud > 0,
            None => !self.host.trim().is_empty() && self.port != 0 && self.tunnels.iter().all(|t| t.is_complete()),
        }
    }
}

/// Disposition de la fenêtre, mémorisée entre deux lancements.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Layout {
    pub sidebar_width: f32,
    pub files_width: f32,
    /// Barre latérale réduite à une colonne d'icônes (favoris seulement).
    pub compact: bool,
    /// Panneau PC affiché sous les fichiers de la cible, et sa hauteur.
    #[serde(default = "yes")]
    pub show_local: bool,
    #[serde(default = "default_local_height")]
    pub local_height: f32,
    /// Hauteur de la fenêtre quand `local_height` a été réglée (0 = inconnue).
    #[serde(default)]
    pub local_window: f32,
    /// Groupes repliés dans la barre latérale.
    #[serde(default)]
    pub collapsed_groups: Vec<String>,
    /// Tri des listes de fichiers (cible / PC).
    #[serde(default)]
    pub remote_sort: crate::remote::SortKey,
    #[serde(default)]
    pub remote_desc: bool,
    #[serde(default)]
    pub local_sort: crate::remote::SortKey,
    #[serde(default)]
    pub local_desc: bool,
    /// Sessions des onglets ouverts, pour les rouvrir au démarrage suivant.
    #[serde(default)]
    pub open_tabs: Vec<u64>,
    /// Dernières sessions ouvertes, la plus récente en tête (écran d'accueil).
    #[serde(default)]
    pub recent: Vec<u64>,
}

fn default_local_height() -> f32 {
    300.0
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            sidebar_width: 268.0,
            files_width: 400.0,
            compact: false,
            show_local: true,
            local_height: default_local_height(),
            local_window: 0.0,
            collapsed_groups: vec![],
            remote_sort: Default::default(),
            remote_desc: false,
            local_sort: Default::default(),
            local_desc: false,
            open_tabs: vec![],
            recent: vec![],
        }
    }
}

impl Layout {
    /// Hauteur du panneau PC dans une fenêtre haute de `window` : la même
    /// proportion que lors du réglage, pour qu'une taille choisie en plein
    /// écran n'écrase pas la cible dans une petite fenêtre.
    pub fn local_height_in(&self, window: f32) -> f32 {
        let h = if self.local_window > 0.0 {
            self.local_height * window / self.local_window
        } else {
            self.local_height.min(window / 2.0)
        };
        h.clamp(140.0, (window - 300.0).max(140.0))
    }
}

/// Préférences générales.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Prefs {
    /// Éditeur de texte pour « Modifier sur le PC » (vide = programme par défaut).
    #[serde(default)]
    pub editor: String,
    /// Thème clair.
    #[serde(default)]
    pub light: bool,
    /// Échelle de toute l'interface (1.0 = 100 %).
    #[serde(default = "one")]
    pub ui_scale: f32,
    /// Taille du texte du terminal.
    #[serde(default = "term_font")]
    pub term_font: f32,
    /// Journaliser automatiquement chaque session.
    #[serde(default)]
    pub log_auto: bool,
    /// Dossier des journaux (vide = Documents/Lucarne/journaux).
    #[serde(default)]
    pub log_dir: String,
    /// Barre de performances de la cible sous le terminal.
    #[serde(default = "yes")]
    pub monitor: bool,
    /// Shell du terminal local (vide = PowerShell / $SHELL).
    #[serde(default)]
    pub local_shell: String,
    /// Chercher et installer les nouvelles versions au démarrage.
    #[serde(default = "yes")]
    pub auto_update: bool,
}

fn one() -> f32 {
    1.0
}
fn term_font() -> f32 {
    13.0
}

impl Default for Prefs {
    fn default() -> Self {
        Self { editor: String::new(), light: false, ui_scale: 1.0, term_font: 13.0, log_auto: false, log_dir: String::new(), monitor: true, local_shell: String::new(), auto_update: true }
    }
}

impl Prefs {
    /// Dossier où ranger les journaux de session.
    pub fn log_folder(&self) -> PathBuf {
        if !self.log_dir.trim().is_empty() {
            return PathBuf::from(self.log_dir.trim());
        }
        directories::UserDirs::new()
            .and_then(|d| d.document_dir().map(|p| p.to_path_buf()))
            .or_else(|| directories::UserDirs::new().map(|d| d.home_dir().to_path_buf()))
            .unwrap_or_else(std::env::temp_dir)
            .join("Lucarne")
            .join("journaux")
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub prefs: Prefs,
    #[serde(default)]
    pub layout: Layout,
    #[serde(default)]
    pub sessions: Vec<Session>,
    /// Commandes favorites (voir `snippets`).
    #[serde(default)]
    pub snippets: Vec<crate::snippets::Snippet>,
    /// Fichier existant mais ni lu ni mis de côté : on refuse de l'écraser.
    #[serde(skip)]
    pub locked: bool,
    /// Texte du fichier à la dernière lecture ou écriture : s'il n'est plus le
    /// même, une autre fenêtre de Lucarne l'a modifié. `None` : état créé sans
    /// lire de fichier, enregistré tel quel.
    #[serde(skip)]
    seen: Option<String>,
}

/// Identifiant jamais donné : comme l'heure avance, ce n'est ni celui d'une
/// session supprimée (un onglet, une commande ou un relais peut encore le
/// porter), ni celui qu'une autre fenêtre vient de donner.
fn fresh_id(used: impl Iterator<Item = u64>) -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    now.max(used.max().unwrap_or(0) + 1)
}

/// Listes de `Store` dont chaque élément porte un `id`.
const LISTS: [&str; 2] = ["sessions", "snippets"];

/// `Store` en TOML, avec les listes rangées par identifiant (pour `merge`).
fn keyed(store: &Store) -> Result<toml::Table, String> {
    let mut t = toml::Table::try_from(store).map_err(|e| e.to_string())?;
    for list in LISTS {
        let Some(toml::Value::Array(items)) = t.remove(list) else { continue };
        let mut by_id = toml::Table::new();
        for x in items {
            let mut k = format!("{:020}", x.get("id").and_then(|i| i.as_integer()).unwrap_or(0));
            // Doublon écrit à la main dans le fichier : on garde les deux.
            while by_id.contains_key(&k) {
                k.push('+');
            }
            by_id.insert(k, x);
        }
        t.insert(list.into(), toml::Value::Table(by_id));
    }
    Ok(t)
}

/// Réunit deux versions parties de la même (`base`) : ce qui a changé ici
/// (`mine`) l'emporte, champ par champ, le reste vient de `theirs`.
fn merge(base: Option<&toml::Value>, mine: Option<&toml::Value>, theirs: Option<&toml::Value>) -> Option<toml::Value> {
    if mine == base {
        return theirs.cloned();
    }
    let (Some(toml::Value::Table(m)), Some(toml::Value::Table(t))) = (mine, theirs) else { return mine.cloned() };
    let b = base.and_then(|b| b.as_table());
    let keys: std::collections::BTreeSet<&String> = m.keys().chain(t.keys()).collect();
    let merged = keys.into_iter().filter_map(|k| Some((k.clone(), merge(b.and_then(|b| b.get(k)), m.get(k), t.get(k))?)));
    Some(toml::Value::Table(merged.collect()))
}

/// Copie la config de l'ancien nom (TermCible) si la nouvelle n'existe pas
/// encore. Rien n'est supprimé. Renvoie le nombre de fichiers copiés.
pub fn migrate_from(old_dir: &std::path::Path, new_dir: &std::path::Path) -> std::io::Result<usize> {
    if new_dir.join("sessions.toml").exists() || !old_dir.join("sessions.toml").exists() {
        return Ok(0);
    }
    std::fs::create_dir_all(new_dir)?;
    let mut n = 0;
    for f in ["sessions.toml", "historique.jsonl"] {
        if old_dir.join(f).exists() {
            std::fs::copy(old_dir.join(f), new_dir.join(f))?;
            n += 1;
        }
    }
    Ok(n)
}

impl Store {
    pub fn next_snippet_id(&self) -> u64 {
        fresh_id(self.snippets.iter().map(|s| s.id))
    }

    /// Fichier des sessions. `LUCARNE_CONFIG_DIR` permet de le déplacer
    /// (tests, ou version portable sur une clé USB).
    pub fn path() -> Option<PathBuf> {
        if let Some(dir) = std::env::var_os("LUCARNE_CONFIG_DIR") {
            return Some(PathBuf::from(dir).join("sessions.toml"));
        }
        directories::ProjectDirs::from("", "", "lucarne").map(|d| d.config_dir().join("sessions.toml"))
    }

    /// Sessions enregistrées, et un avertissement si le fichier est illisible.
    /// Dans ce cas il est mis de côté, jamais écrasé.
    pub fn load() -> (Self, Option<String>) {
        // Ancien nom de l'appli : on reprend ses sessions et son historique.
        if std::env::var_os("LUCARNE_CONFIG_DIR").is_none()
            && let (Some(old), Some(new)) = (
                directories::ProjectDirs::from("", "", "termcible").map(|d| d.config_dir().to_path_buf()),
                Self::path().and_then(|p| p.parent().map(|d| d.to_path_buf())),
            ) {
                let _ = migrate_from(&old, &new);
            }
        Self::path().map(|p| Self::load_from(&p)).unwrap_or_default()
    }

    fn load_from(path: &std::path::Path) -> (Self, Option<String>) {
        let err = match std::fs::read_to_string(path) {
            Ok(s) => match toml::from_str(&s) {
                Ok(store) => return (Self { seen: Some(s), ..store }, None),
                Err(e) => e.message().to_string(),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Self { seen: Some(String::new()), ..Default::default() }, None),
            Err(e) => e.to_string(),
        };
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let aside = path.with_file_name(format!("sessions.illisible-{t}.toml"));
        match std::fs::rename(path, &aside) {
            Ok(()) => (
                Self { seen: Some(String::new()), ..Default::default() },
                Some(format!("Erreur : fichier des sessions illisible ({err}). Il est gardé ici : {}", aside.display())),
            ),
            Err(_) => (
                Self { locked: true, ..Default::default() },
                Some(format!("Erreur : fichier des sessions illisible ({err}). Rien ne sera enregistré pour ne pas l'écraser : {}", path.display())),
            ),
        }
    }

    /// Enregistre, en reprenant d'abord ce qu'une autre fenêtre aurait changé.
    pub fn save(&mut self) -> Result<(), String> {
        self.save_to(&Self::path().ok_or("dossier de configuration introuvable")?)
    }

    fn save_to(&mut self, path: &std::path::Path) -> Result<(), String> {
        if self.locked {
            return Err("le fichier des sessions n'a pas pu être lu au démarrage".into());
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        // shortcut: pas de verrou entre la relecture et l'écriture (quelques ms), verrouiller le fichier si deux fenêtres écrivent sans arrêt.
        if let Some(seen) = &self.seen {
            match std::fs::read_to_string(path) {
                Ok(now) if now != *seen => *self = self.merged(seen, &now).map_err(|e| format!("le fichier a été modifié ailleurs et n'est plus lisible : {e}"))?,
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        let s = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        crate::local::write_atomic(path, s.as_bytes()).map_err(|e| e.to_string())?;
        if self.seen.is_some() {
            self.seen = Some(s);
        }
        Ok(())
    }

    /// Cet état, plus ce que le fichier (`now`) a changé depuis `seen`.
    fn merged(&self, seen: &str, now: &str) -> Result<Self, String> {
        // Relu par `Store` : un champ absent d'un ancien fichier y prend sa valeur par défaut.
        let read = |text: &str| toml::from_str::<Store>(text).map_err(|e| e.message().to_string()).and_then(|s| keyed(&s)).map(toml::Value::Table);
        let mut all = merge(Some(&read(seen)?), Some(&toml::Value::Table(keyed(self)?)), Some(&read(now)?)).unwrap_or(toml::Value::Table(Default::default()));
        for list in LISTS {
            if let Some(toml::Value::Table(by_id)) = all.get(list).cloned() {
                all[list] = toml::Value::Array(by_id.into_iter().map(|(_, x)| x).collect());
            }
        }
        let store: Store = all.try_into().map_err(|e: toml::de::Error| e.message().to_string())?;
        Ok(Self { seen: Some(now.into()), ..store })
    }

    pub fn next_id(&self) -> u64 {
        fresh_id(self.sessions.iter().map(|s| s.id))
    }

    /// Session relais de `s`. Un relais manquant est une erreur : on ne se
    /// connecte jamais en direct à sa place.
    // shortcut: un seul relais, passer à une liste (un secret par relais) si des chaînes sont demandées.
    pub fn relay(&self, s: &Session) -> Result<Option<Session>, String> {
        let Some(id) = s.jump else { return Ok(None) };
        match self.sessions.iter().find(|r| r.id == id) {
            None => Err("La session relais n'existe plus : choisis-en une autre dans la fiche".into()),
            Some(r) if !r.is_ssh() => Err(format!("Le relais {} n'est pas une session SSH", r.label())),
            Some(r) if r.jump.is_some() => Err(format!("Le relais {} passe lui-même par un relais : un seul est géré", r.label())),
            Some(r) => Ok(Some(r.clone())),
        }
    }

    /// Groupes existants, triés (pour l'aide à la saisie).
    pub fn groups(&self) -> Vec<String> {
        let mut g: Vec<String> = self
            .sessions
            .iter()
            .map(|s| s.group.trim().to_string())
            .filter(|g| !g.is_empty())
            .collect();
        // Tri sans casse, puis à casse égale : les doublons exacts deviennent
        // voisins et `dedup` les retire tous.
        g.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
        g.dedup();
        g
    }

    /// Favoris d'abord, puis ordre alphabétique.
    pub fn sorted(&self) -> Vec<&Session> {
        let mut v: Vec<&Session> = self.sessions.iter().collect();
        v.sort_by(|a, b| {
            b.favorite
                .cmp(&a.favorite)
                .then_with(|| a.label().to_lowercase().cmp(&b.label().to_lowercase()))
        });
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: u64, name: &str, fav: bool, group: &str) -> Session {
        Session { name: name.into(), host: format!("10.0.0.{id}"), favorite: fav, group: group.into(), ..Session::new(id) }
    }

    #[test]
    fn valeurs_par_defaut() {
        let x = Session::new(7);
        assert_eq!((x.port, x.user.as_str(), x.auth), (22, "root", AuthMethod::Key));
        assert!(x.remember_dirs, "reprendre les derniers dossiers : activé par défaut");
        assert!(!x.use_sudo);
    }

    #[test]
    fn libelle() {
        let mut x = Session::new(1);
        x.host = "192.168.1.5".into();
        x.port = 2200;
        assert_eq!(x.label(), "root@192.168.1.5:2200", "sans nom : user@hôte:port");
        x.name = "Carte".into();
        assert_eq!(x.label(), "Carte");
    }

    #[test]
    fn recherche() {
        let mut x = s(1, "Passerelle", false, "Labo");
        x.user = "admin".into();
        for q in ["", "  ", "pass", "RELLE", "10.0.0.1", "adm", "labo"] {
            assert!(x.matches(q), "{q:?} devrait correspondre");
        }
        assert!(!x.matches("autre"));
    }

    #[test]
    fn tri_favoris_puis_alphabetique() {
        let st = Store {
            sessions: vec![s(1, "zeta", false, ""), s(2, "Beta", true, ""), s(3, "alpha", false, ""), s(4, "Alpha fav", true, "")],
            ..Default::default()
        };
        let order: Vec<&str> = st.sorted().iter().map(|x| x.name.as_str()).collect();
        assert_eq!(order, ["Alpha fav", "Beta", "alpha", "zeta"]);
    }

    #[test]
    fn identifiant_jamais_reutilise() {
        let mut st = Store { sessions: vec![s(1, "a", false, ""), s(u64::MAX / 4, "b", false, "")], ..Default::default() };
        assert_eq!(st.next_id(), u64::MAX / 4 + 1, "toujours plus grand que les autres");
        st.sessions.pop();
        let id = st.next_id();
        st.sessions.push(s(id, "supprimée", false, ""));
        st.sessions.pop();
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert!(st.next_id() > id, "pas celui de la session supprimée");
    }

    #[test]
    fn deux_fenetres_ne_s_ecrasent_pas() {
        let f = std::env::temp_dir().join(format!("lucarne-2f-{}", std::process::id())).join("sessions.toml");
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
        let mut first = Store::load_from(&f).0;
        first.sessions = vec![s(1, "commune", false, ""), s(2, "à supprimer", false, "")];
        first.save_to(&f).unwrap();

        let (mut a, mut b) = (Store::load_from(&f).0, Store::load_from(&f).0);
        a.sessions.push(s(3, "de A", false, ""));
        a.sessions[0].host = "10.0.0.9".into();
        a.prefs.light = true;
        a.save_to(&f).unwrap();
        // B ne sait rien de A : elle change un autre champ de la même session,
        // en supprime une, en ajoute une.
        b.sessions.retain(|x| x.id != 2);
        b.sessions[0].last_dir = "/var/log".into();
        b.sessions.push(s(4, "de B", false, ""));
        b.layout.compact = true;
        b.save_to(&f).unwrap();

        let r = Store::load_from(&f).0;
        assert_eq!(r.sessions.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["commune", "de A", "de B"]);
        assert_eq!((r.sessions[0].host.as_str(), r.sessions[0].last_dir.as_str()), ("10.0.0.9", "/var/log"));
        assert!(r.prefs.light && r.layout.compact);
        assert_eq!(b.sessions.len(), 3, "B affiche aussi la session de A");
        // Supprimée dans B, jamais touchée dans A : elle ne revient pas.
        a.save_to(&f).unwrap();
        assert!(a.sessions.iter().all(|x| x.id != 2) && Store::load_from(&f).0.sessions.len() == 3);
        // Fichier abîmé à la main entre-temps : il n'est pas écrasé.
        std::fs::write(&f, "[[sessions]]\nid = ").unwrap();
        assert!(a.save_to(&f).is_err() && std::fs::read_to_string(&f).unwrap().ends_with("id = "));
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }

    #[test]
    fn groupes_uniques_et_tries() {
        let st = Store {
            sessions: vec![s(1, "a", false, "Labo"), s(2, "b", false, " labo "), s(3, "c", false, "Banc"), s(4, "d", false, ""), s(5, "e", false, "Labo")],
            ..Default::default()
        };
        assert_eq!(st.groups(), ["Banc", "Labo", "labo"]);
    }

    #[test]
    fn dossiers_de_depart() {
        let tmp = std::env::temp_dir();
        let mut x = Session::new(1);
        x.start_dir = " /opt/app ".into();
        x.local_dir = tmp.display().to_string();
        assert_eq!(x.initial_remote_dir(), "/opt/app");
        assert_eq!(x.initial_local_dir(), tmp);

        x.last_dir = "/var/log".into();
        x.last_local_dir = "/n/existe/pas".into();
        assert_eq!(x.initial_remote_dir(), "/var/log", "on reprend le dernier dossier");
        assert_ne!(x.initial_local_dir(), PathBuf::from("/n/existe/pas"), "dossier PC disparu : repli");

        x.remember_dirs = false;
        assert_eq!(x.initial_remote_dir(), "/opt/app", "option décochée : dossier de la fiche");
    }

    #[test]
    fn panneau_pc_proportionnel_a_la_fenetre() {
        let mut l = Layout { local_height: 520.0, ..Default::default() };
        assert_eq!(l.local_height_in(820.0), 410.0, "ancien réglage : la cible garde la moitié");
        assert_eq!(l.local_height_in(1400.0), 520.0);
        l.local_window = 1400.0;
        assert_eq!(l.local_height_in(1400.0), 520.0, "fenêtre du réglage : inchangé");
        assert!((l.local_height_in(700.0) - 260.0).abs() < 0.1);
        assert_eq!(l.local_height_in(300.0), 140.0, "toute petite fenêtre");
    }

    #[test]
    fn aller_retour_toml() {
        let mut st = Store::default();
        let mut x = s(3, "Carte", true, "Banc");
        x.auth = AuthMethod::Password;
        x.use_sudo = true;
        x.serial = Some(crate::serial::Settings { port: "COM3".into(), ..Default::default() });
        st.sessions.push(x.clone());
        st.prefs.editor = "code".into();
        st.layout.collapsed_groups = vec!["Labo".into()];
        let txt = toml::to_string_pretty(&st).unwrap();
        let back: Store = toml::from_str(&txt).unwrap();
        assert_eq!(back.sessions, vec![x]);
        assert_eq!(back.prefs.editor, "code");
        assert_eq!(back.layout.collapsed_groups, ["Labo"]);
    }

    #[test]
    fn ancien_fichier_toujours_lisible() {
        // Format de la toute première version : les champs ajoutés depuis
        // doivent prendre leur valeur par défaut.
        let old = r#"
            [[sessions]]
            id = 1
            name = "Carte"
            host = "192.168.1.50"
            port = 22
            user = "root"
            auth = "Key"
            key_path = "C:\\Users\\moi\\.ssh\\id_ed25519"
        "#;
        let st: Store = toml::from_str(old).unwrap();
        let x = &st.sessions[0];
        assert!(x.remember_dirs && !x.use_sudo && !x.favorite && x.group.is_empty());
        assert!(st.layout.show_local);
        assert_eq!(st.layout.local_height, 300.0);
        assert!(st.prefs.editor.is_empty());
        assert_eq!((st.prefs.ui_scale, st.prefs.term_font, st.prefs.light), (1.0, 13.0, false));
    }

    #[test]
    fn sauvegarde_et_relecture_dans_un_dossier_choisi() {
        let dir = std::env::temp_dir().join(format!("lucarne-store-{}", std::process::id()));
        // Sûr ici : seul ce test lit cette variable dans ce binaire de test.
        unsafe { std::env::set_var("LUCARNE_CONFIG_DIR", &dir) };
        let mut st = Store::default();
        st.sessions.push(s(1, "a", false, ""));
        st.save().unwrap();
        assert!(dir.join("sessions.toml").exists());
        assert_eq!(Store::load().0.sessions.len(), 1);
        unsafe { std::env::remove_var("LUCARNE_CONFIG_DIR") };
    }

    #[test]
    fn reprise_de_l_ancienne_config() {
        let base = std::env::temp_dir().join(format!("lucarne-migr-{}", std::process::id()));
        let (old, new) = (base.join("termcible"), base.join("lucarne"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("sessions.toml"), "[[sessions]]\nid = 1\nhost = \"10.0.0.1\"\n").unwrap();
        std::fs::write(old.join("historique.jsonl"), "{}\n").unwrap();
        assert_eq!(migrate_from(&old, &new).unwrap(), 2);
        assert!(new.join("sessions.toml").exists() && old.join("sessions.toml").exists(), "copie, pas déplacement");
        std::fs::write(new.join("sessions.toml"), "nouveau").unwrap();
        assert_eq!(migrate_from(&old, &new).unwrap(), 0, "ne remplace jamais une config existante");
        assert_eq!(std::fs::read_to_string(new.join("sessions.toml")).unwrap(), "nouveau");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn fichier_illisible_mis_de_cote_jamais_ecrase() {
        let d = std::env::temp_dir().join(format!("lucarne-bad-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("sessions.toml");
        assert!(Store::load_from(&f).1.is_none(), "premier lancement : pas d'alerte");
        std::fs::write(&f, "[[sessions]]\nid = 1\nname = \"coup").unwrap();
        let (store, warn) = Store::load_from(&f);
        assert!(store.sessions.is_empty() && !store.locked && warn.unwrap().contains("illisible"));
        let kept = std::fs::read_dir(&d).unwrap().next().unwrap().unwrap().path();
        assert!(std::fs::read_to_string(kept).unwrap().contains("coup"));
        // Ni lu ni déplacé : la sauvegarde est refusée.
        assert!(Store { locked: true, ..Default::default() }.save().is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
