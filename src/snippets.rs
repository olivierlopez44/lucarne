//! Commandes favorites : un nom, une commande, et en option un raccourci
//! clavier et une abréviation (on tape `toto` + Entrée → `shutdown` part).
//!
//! L'abréviation est développée **côté PC** : rien à configurer sur la cible,
//! et elle marche pareil sur toutes les cibles. Pour ne jamais surprendre,
//! elle ne se déclenche que si la ligne tapée est connue avec certitude :
//! dès qu'une flèche, Tab, un collage ou un raccourci a pu modifier la ligne
//! côté shell, on ne développe plus jusqu'à la prochaine ligne. Elle ne joue
//! pas non plus dans les programmes plein écran (vi, nano, top…).

use serde::{Deserialize, Serialize};

use crate::session::Session;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "type", content = "valeur")]
pub enum Scope {
    /// Toutes les sessions.
    #[default]
    Toutes,
    /// Les sessions d'un groupe.
    Groupe(String),
    /// Une seule session.
    Session(u64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snippet {
    pub id: u64,
    pub name: String,
    /// Peut tenir sur plusieurs lignes : chacune part comme une ligne tapée.
    pub command: String,
    /// Mot qui, tapé seul puis Entrée, est remplacé par la commande.
    #[serde(default)]
    pub abbrev: String,
    /// Raccourci, ex. « F9 », « Maj+F5 », « Alt+R », « Ctrl+Maj+K ».
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub scope: Scope,
    /// Appuyer sur Entrée après la commande (sinon elle reste à compléter).
    #[serde(default = "yes")]
    pub enter: bool,
    /// Demander confirmation avant d'envoyer.
    #[serde(default)]
    pub confirm: bool,
}

fn yes() -> bool {
    true
}

impl Default for Snippet {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            command: String::new(),
            abbrev: String::new(),
            key: String::new(),
            scope: Scope::Toutes,
            enter: true,
            confirm: false,
        }
    }
}

impl Snippet {
    pub fn label(&self) -> String {
        if self.name.trim().is_empty() {
            self.command.lines().next().unwrap_or("").trim().to_string()
        } else {
            self.name.trim().to_string()
        }
    }

    pub fn applies_to(&self, s: &Session) -> bool {
        match &self.scope {
            Scope::Toutes => true,
            Scope::Groupe(g) => s.group.trim().eq_ignore_ascii_case(g.trim()),
            Scope::Session(id) => *id == s.id,
        }
    }

    /// Octets envoyés au terminal. Fin de ligne `\r`, comme une touche Entrée.
    pub fn payload(&self) -> Vec<u8> {
        let lines: Vec<&str> = self.command.trim_end_matches(['\r', '\n']).lines().collect();
        let mut out = lines.join("\r");
        if self.enter {
            out.push('\r');
        }
        out.into_bytes()
    }

    /// Faut-il confirmer ? Oui si demandé, ou si la commande a l'air dangereuse.
    pub fn needs_confirm(&self) -> bool {
        self.confirm || looks_dangerous(&self.command)
    }

    /// Erreur lisible si la fiche n'est pas valable, compte tenu des autres.
    pub fn validate(&self, others: &[Snippet]) -> Result<(), String> {
        if self.command.trim().is_empty() {
            return Err("La commande est vide.".into());
        }
        let a = self.abbrev.trim();
        if !a.is_empty() {
            if a.chars().any(char::is_whitespace) {
                return Err("L'abréviation doit être un seul mot.".into());
            }
            if a.chars().count() < 2 {
                return Err("L'abréviation doit faire au moins 2 caractères.".into());
            }
            if let Some(o) = others.iter().find(|o| o.id != self.id && o.abbrev.trim() == a && scopes_overlap(&o.scope, &self.scope)) {
                return Err(format!("« {a} » est déjà l'abréviation de « {} ».", o.label()));
            }
        }
        if !self.key.trim().is_empty() {
            let k = KeySpec::parse(&self.key)?;
            if let Some(o) = others.iter().find(|o| {
                o.id != self.id && KeySpec::parse(&o.key).ok() == Some(k) && scopes_overlap(&o.scope, &self.scope)
            }) {
                return Err(format!("{} est déjà pris par « {} ».", k, o.label()));
            }
        }
        Ok(())
    }
}

fn scopes_overlap(a: &Scope, b: &Scope) -> bool {
    match (a, b) {
        (Scope::Toutes, _) | (_, Scope::Toutes) => true,
        (Scope::Session(x), Scope::Session(y)) => x == y,
        (Scope::Groupe(x), Scope::Groupe(y)) => x.trim().eq_ignore_ascii_case(y.trim()),
        // Une session peut appartenir au groupe : on reste prudent.
        _ => true,
    }
}

/// Commandes qui arrêtent, effacent ou reflashent : confirmation d'office.
pub fn looks_dangerous(cmd: &str) -> bool {
    const WORDS: &[&str] = &[
        "shutdown", "reboot", "halt", "poweroff", "init 0", "init 6", "mkfs", "fdisk", "parted", "wipefs",
        "flash_erase", "flashcp", "nandwrite", "fw_setenv", "sysupgrade", "swupdate", "rauc install", "kill -9 1",
    ];
    let c = cmd.to_lowercase();
    let c = c.split_whitespace().collect::<Vec<_>>().join(" ");
    WORDS.iter().any(|w| contains_word(&c, w))
        || removes_tree(cmd)
        || c.contains("dd ") && c.contains("of=/dev/")
        || c.contains("> /dev/mmcblk")
        || c.contains("> /dev/sd")
}

/// `rm` récursif sur un chemin absolu hors de `/tmp/`, quel que soit l'ordre des
/// options (`-fr`, `-r -f`…) et la place dans la ligne.
fn removes_tree(cmd: &str) -> bool {
    cmd.split([';', '&', '|', '\n', '(', ')']).any(|c| {
        let args: Vec<&str> = c.split_whitespace().skip_while(|w| w.rsplit('/').next() != Some("rm")).skip(1).collect();
        let recursive = |a: &&str| *a == "--recursive" || (a.starts_with('-') && !a.starts_with("--") && a.contains(['r', 'R']));
        let outside = |a: &&str| {
            let a = a.trim_matches(['"', '\'']);
            a.starts_with('/') && !a.starts_with("/tmp/")
        };
        args.iter().any(recursive) && args.iter().any(outside)
    })
}

fn contains_word(hay: &str, w: &str) -> bool {
    hay.match_indices(w).any(|(i, _)| {
        // « /var/log/reboot.log » ou « shutdown-guard » ne sont pas la commande.
        // (« /sbin/reboot » est bien la commande.)
        let part = |c: char| c.is_alphanumeric() || "_-./".contains(c);
        let before = hay[..i].chars().next_back().is_none_or(|c| c == '/' || !part(c));
        let after = hay[i + w.len()..].chars().next().is_none_or(|c| !part(c));
        before && after
    })
}

/// Commandes de la session, dans l'ordre de la liste.
pub fn for_session<'a>(all: &'a [Snippet], s: &Session) -> Vec<&'a Snippet> {
    all.iter().filter(|x| x.applies_to(s)).collect()
}

/// Commande dont l'abréviation est exactement `word` pour cette session.
/// Une commande propre à la session passe avant celle d'un groupe, elle-même
/// avant une commande pour toutes.
pub fn find_abbrev<'a>(all: &'a [Snippet], s: &Session, word: &str) -> Option<&'a Snippet> {
    let w = word.trim();
    if w.is_empty() {
        return None;
    }
    let rank = |x: &Snippet| match x.scope {
        Scope::Session(_) => 0,
        Scope::Groupe(_) => 1,
        Scope::Toutes => 2,
    };
    all.iter().filter(|x| x.applies_to(s) && x.abbrev.trim() == w).min_by_key(|x| rank(x))
}

// ---------------------------------------------------------------------------
// Raccourcis

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyName {
    F(u8),
    Char(char),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeySpec {
    pub key: KeyName,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// Lettres réservées par Lucarne avec Ctrl+Maj (onglets, recherche, terminal local, copier/coller).
const RESERVED_CTRL_SHIFT: &[char] = &['t', 'w', 'f', 'l', 'c', 'v'];

impl KeySpec {
    /// Lit « F9 », « Maj+F5 », « Ctrl+Alt+F2 », « Alt+R », « Ctrl+Maj+K ».
    /// Les touches qui gêneraient la frappe dans le terminal sont refusées.
    pub fn parse(s: &str) -> Result<KeySpec, String> {
        let mut spec = KeySpec { key: KeyName::F(0), ctrl: false, alt: false, shift: false };
        let parts: Vec<String> = s.split('+').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
        let Some((last, mods)) = parts.split_last() else {
            return Err("Raccourci vide.".into());
        };
        for m in mods {
            match m.as_str() {
                "ctrl" | "ctl" | "control" => spec.ctrl = true,
                "alt" => spec.alt = true,
                "maj" | "shift" => spec.shift = true,
                _ => return Err(format!("Modificateur inconnu : « {m} » (Ctrl, Alt ou Maj).")),
            }
        }
        spec.key = if let Some(n) = last.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
            if !(1..=12).contains(&n) {
                return Err("Touches de fonction : F1 à F12.".into());
            }
            KeyName::F(n)
        } else {
            let mut cs = last.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) if c.is_ascii_alphanumeric() => KeyName::Char(c),
                _ => return Err(format!("Touche inconnue : « {last} ».")),
            }
        };
        if let KeyName::Char(c) = spec.key {
            // Lettre seule, Maj+lettre ou Ctrl+lettre : réservées à la frappe
            // et aux raccourcis du shell (Ctrl+C, Ctrl+R…).
            let ok = (spec.alt && !spec.ctrl) || (spec.ctrl && spec.shift && !spec.alt);
            if !ok {
                return Err("Avec une lettre ou un chiffre, utilise Alt+… ou Ctrl+Maj+… (Ctrl+lettre est pris par le shell).".into());
            }
            if spec.ctrl && spec.shift && RESERVED_CTRL_SHIFT.contains(&c) {
                return Err(format!("Ctrl+Maj+{} est déjà utilisé par Lucarne.", c.to_ascii_uppercase()));
            }
        }
        Ok(spec)
    }
}

impl std::fmt::Display for KeySpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift {
            f.write_str("Maj+")?;
        }
        match self.key {
            KeyName::F(n) => write!(f, "F{n}"),
            KeyName::Char(c) => write!(f, "{}", c.to_ascii_uppercase()),
        }
    }
}

// ---------------------------------------------------------------------------
// Suivi de la ligne tapée (pour les abréviations)

#[derive(Debug, Default, Clone)]
pub struct LineTracker {
    line: String,
    /// La ligne a pu changer côté shell sans qu'on le sache.
    unknown: bool,
}

impl LineTracker {
    /// Ligne en cours, si on la connaît avec certitude.
    pub fn line(&self) -> Option<&str> {
        (!self.unknown).then_some(self.line.as_str())
    }

    pub fn reset(&mut self) {
        self.line.clear();
        self.unknown = false;
    }

    /// Prend en compte des octets tapés par l'utilisateur.
    pub fn feed(&mut self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' | '\n' => self.reset(),
                // Ctrl+C, Ctrl+U : ligne abandonnée / effacée.
                '\u{3}' | '\u{15}' => self.reset(),
                // Ctrl+L : le shell redessine l'écran, la ligne ne change pas.
                '\u{c}' => {}
                '\u{7f}' | '\u{8}' => {
                    self.line.pop();
                }
                '\u{1b}' => {
                    // Flèches, Début/Fin, collage… : on perd la trace.
                    self.unknown = true;
                    // Avale le reste de la séquence de ce paquet.
                    while chars.peek().is_some() {
                        chars.next();
                    }
                }
                c if c.is_control() => self.unknown = true, // Tab (complétion), Ctrl+R…
                c => self.line.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: u64, group: &str) -> Session {
        Session { group: group.into(), ..Session::new(id) }
    }

    fn snip(id: u64, abbrev: &str, cmd: &str, scope: Scope) -> Snippet {
        Snippet { id, abbrev: abbrev.into(), command: cmd.into(), scope, ..Default::default() }
    }

    #[test]
    fn suivi_de_ligne() {
        let mut t = LineTracker::default();
        t.feed(b"tot");
        t.feed(b"o");
        assert_eq!(t.line(), Some("toto"));
        t.feed(b"x\x7f");
        assert_eq!(t.line(), Some("toto"), "retour arrière");
        t.feed(b"\x1b[D");
        assert_eq!(t.line(), None, "flèche : ligne incertaine");
        t.feed(b"\r");
        assert_eq!(t.line(), Some(""), "Entrée : nouvelle ligne");
        t.feed(b"to\t");
        assert_eq!(t.line(), None, "Tab (complétion) : incertaine");
        t.feed(b"\x03");
        assert_eq!(t.line(), Some(""), "Ctrl+C repart à zéro");
        t.feed(b"\x1b[200~toto\x1b[201~");
        assert_eq!(t.line(), None, "collage : incertaine");
        t.feed(b"\x15");
        t.feed("été".as_bytes());
        assert_eq!(t.line(), Some("été"), "accents");
        t.feed(b"\x0c");
        assert_eq!(t.line(), Some("été"), "Ctrl+L ne change pas la ligne");
    }

    #[test]
    fn abreviation_et_priorite() {
        let all = vec![
            snip(1, "toto", "shutdown -h now", Scope::Toutes),
            snip(2, "toto", "systemctl poweroff", Scope::Groupe("Banc".into())),
            snip(3, "st", "systemctl status app", Scope::Session(7)),
        ];
        let banc = session(7, "banc");
        let labo = session(8, "Labo");
        assert_eq!(find_abbrev(&all, &banc, "toto").unwrap().id, 2, "groupe avant « toutes »");
        assert_eq!(find_abbrev(&all, &labo, "toto").unwrap().id, 1);
        assert_eq!(find_abbrev(&all, &banc, " st ").unwrap().id, 3);
        assert!(find_abbrev(&all, &labo, "st").is_none(), "propre à une autre session");
        assert!(find_abbrev(&all, &banc, "").is_none());
        assert_eq!(for_session(&all, &labo).len(), 1);
    }

    #[test]
    fn envoi_multiligne_et_sans_entree() {
        let mut s = snip(1, "", "cd /opt/app\n./run.sh --debug\n", Scope::Toutes);
        assert_eq!(s.payload(), b"cd /opt/app\r./run.sh --debug\r");
        s.enter = false;
        assert_eq!(s.payload(), b"cd /opt/app\r./run.sh --debug");
        assert_eq!(s.label(), "cd /opt/app", "sans nom : première ligne");
    }

    #[test]
    fn commandes_dangereuses() {
        for c in ["shutdown -h now", "sudo reboot", "poweroff", "dd if=img of=/dev/mmcblk0 bs=1M", "rm -rf /", "rm -fr /etc", "sudo rm -r -f '/opt/app'", "rm -rf /tmp/x; rm -rf /", "/bin/rm --recursive /data", "fw_setenv bootcmd x", "  HALT ", "/sbin/reboot -f"] {
            assert!(looks_dangerous(c), "{c}");
        }
        for c in ["uptime", "cat /var/log/reboot.log", "rm -rf /tmp/build", "rm -rf build", "rm -f /etc/x.lock", "rm -r /tmp/a && ls /", "systemctl status shutdown-guard", "ls -l /dev/mmcblk0"] {
            assert!(!looks_dangerous(c), "{c}");
        }
        assert!(snip(1, "", "reboot", Scope::Toutes).needs_confirm());
    }

    #[test]
    fn raccourcis() {
        assert_eq!(KeySpec::parse("F9").unwrap().to_string(), "F9");
        assert_eq!(KeySpec::parse("maj + f5").unwrap().to_string(), "Maj+F5");
        assert_eq!(KeySpec::parse("Ctrl+Alt+F12").unwrap().to_string(), "Ctrl+Alt+F12");
        assert_eq!(KeySpec::parse("Alt+r").unwrap().to_string(), "Alt+R");
        assert_eq!(KeySpec::parse("Ctrl+Shift+K").unwrap().to_string(), "Ctrl+Maj+K");
        assert_eq!(KeySpec::parse("alt+r"), KeySpec::parse("Alt+R"));
        for bad in ["", "F13", "r", "Ctrl+R", "Maj+R", "Ctrl+Maj+T", "Ctrl+Alt+R", "Super+F1", "Alt+é", "Alt+Entrée"] {
            assert!(KeySpec::parse(bad).is_err(), "{bad} devrait être refusé");
        }
    }

    #[test]
    fn validation() {
        let all = vec![Snippet { id: 1, abbrev: "toto".into(), key: "F9".into(), command: "x".into(), ..Default::default() }];
        let mut s = Snippet { id: 2, command: "uptime".into(), ..Default::default() };
        assert!(s.validate(&all).is_ok());
        s.abbrev = "toto".into();
        assert!(s.validate(&all).unwrap_err().contains("déjà"));
        s.abbrev = "deux mots".into();
        assert!(s.validate(&all).is_err());
        s.abbrev = "up".into();
        s.key = "f9".into();
        assert!(s.validate(&all).unwrap_err().contains("F9"));
        s.key = "F10".into();
        assert!(s.validate(&all).is_ok());
        // Même raccourci mais sessions différentes : permis.
        let a = vec![Snippet { id: 1, key: "F9".into(), command: "x".into(), scope: Scope::Session(1), ..Default::default() }];
        let b = Snippet { id: 2, key: "F9".into(), command: "y".into(), scope: Scope::Session(2), ..Default::default() };
        assert!(b.validate(&a).is_ok());
        // Modifier une fiche ne se compare pas à elle-même.
        assert!(all[0].validate(&all).is_ok());
        assert!(Snippet { id: 3, ..Default::default() }.validate(&all).is_err(), "commande vide");
    }

    #[test]
    fn lecture_ecriture_toml() {
        #[derive(Serialize, Deserialize)]
        struct W {
            snippets: Vec<Snippet>,
        }
        let w = W { snippets: vec![snip(1, "toto", "shutdown", Scope::Groupe("Banc".into())), snip(2, "", "uptime", Scope::Session(4))] };
        let t = toml::to_string(&w).unwrap();
        let back: W = toml::from_str(&t).unwrap();
        assert_eq!(back.snippets, w.snippets);
        // Champs optionnels absents (fichier écrit à la main) : valeurs par défaut.
        let w: W = toml::from_str("[[snippets]]\nid = 9\nname = \"Statut\"\ncommand = \"uptime\"\n").unwrap();
        assert!(w.snippets[0].enter && !w.snippets[0].confirm && w.snippets[0].scope == Scope::Toutes);
    }
}
