//! Modifie `~/.ssh/config` ligne par ligne : seules les lignes concernées
//! changent, tout le reste (commentaires, options inconnues de Lucarne,
//! mise en forme, fins de ligne) est rendu à l'octet près.

use crate::session::{AuthMethod, Session};
use crate::sshconfig;
use std::ops::Range;
use std::path::Path;

/// Machine décrite par un bloc `Host` : ce que la fiche sait modifier.
/// Un champ vide = option absente.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    /// Noms courts séparés par des espaces (motifs `*` et `?` admis).
    pub names: String,
    pub hostname: String,
    pub user: String,
    pub port: String,
    pub key: String,
    pub jump: String,
}

/// Bloc `Host` du fichier.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Lignes du bloc, celle du `Host` comprise.
    pub lines: Range<usize>,
    pub entry: Entry,
    /// Autres options, laissées telles quelles.
    pub others: Vec<String>,
}

const FIELDS: [&str; 5] = ["HostName", "User", "Port", "IdentityFile", "ProxyJump"];

impl Entry {
    fn get(&self, i: usize) -> &str {
        [&self.hostname, &self.user, &self.port, &self.key, &self.jump][i]
    }
    fn get_mut(&mut self, i: usize) -> &mut String {
        [&mut self.hostname, &mut self.user, &mut self.port, &mut self.key, &mut self.jump].into_iter().nth(i).unwrap()
    }
}

/// Mot-clé (en minuscules) et place de la valeur dans la ligne, guillemets compris.
fn split(line: &str) -> Option<(String, Range<usize>)> {
    let (k, v) = sshconfig::split_line(line)?;
    let at = v.as_ptr() as usize - line.as_ptr() as usize;
    Some((k, at..at + v.len()))
}

fn is_header(line: &str) -> bool {
    split(line).is_some_and(|(k, _)| k == "host" || k == "match")
}

/// Blocs `Host` du fichier, dans l'ordre. Les blocs `Match` n'y sont pas.
pub fn blocks(text: &str) -> Vec<Block> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let heads: Vec<usize> = (0..lines.len()).filter(|&i| is_header(lines[i])).collect();
    let mut out = vec![];
    for (n, &start) in heads.iter().enumerate() {
        let mut end = lines.len();
        if let Some(&next) = heads.get(n + 1) {
            // Les commentaires collés au-dessus du bloc suivant lui appartiennent.
            end = next;
            while end > start + 1 && lines[end - 1].starts_with('#') {
                end -= 1;
            }
        }
        let (kind, names) = split(lines[start]).unwrap();
        if kind != "host" {
            continue;
        }
        let mut b = Block { lines: start..end, entry: Entry { names: lines[start][names].replace('"', ""), ..Default::default() }, others: vec![] };
        for l in &lines[start + 1..end] {
            let Some((k, v)) = split(l) else { continue };
            match FIELDS.iter().position(|f| f.eq_ignore_ascii_case(&k)) {
                // Comme OpenSSH : la première valeur compte.
                Some(i) if b.entry.get(i).is_empty() => *b.entry.get_mut(i) = l[v].trim_matches('"').to_string(),
                _ => b.others.push(l.trim().to_string()),
            }
        }
        out.push(b);
    }
    out
}

fn quoted(v: &str) -> String {
    if v.contains(char::is_whitespace) { format!("\"{v}\"") } else { v.to_string() }
}

/// Écrit `e` dans le texte : à la place du bloc qui commence ligne `at`, ou
/// dans un nouveau bloc. Renvoie le texte et la ligne où commence le bloc.
pub fn write(text: &str, at: Option<usize>, e: &Entry) -> (String, usize) {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let values = FIELDS.iter().enumerate().map(|(i, f)| (i, *f, e.get(i).trim()));

    let Some(b) = at.and_then(|at| blocks(text).into_iter().find(|b| b.lines.start == at)) else {
        let mut block = format!("Host {}{eol}", e.names.trim());
        for (_, f, v) in values.filter(|(_, _, v)| !v.is_empty()) {
            block.push_str(&format!("  {f} {}{eol}", quoted(v)));
        }
        // La première valeur trouvée compte : un bloc général (`Host *`)
        // placé avant prendrait le dessus, on se met donc devant.
        let general = lines.iter().position(|l| split(l).is_some_and(|(k, v)| k == "match" || (k == "host" && l[v].contains(['*', '?']))));
        let mut pos = general.unwrap_or(lines.len());
        if general.is_some() {
            while pos > 0 && lines[pos - 1].starts_with('#') {
                pos -= 1;
            }
            block.push_str(eol);
        }
        let mut start = pos;
        if let Some(prev) = pos.checked_sub(1).map(|i| &mut lines[i]) {
            if !prev.ends_with('\n') {
                prev.push_str(eol);
            }
            if !prev.trim().is_empty() {
                block.insert_str(0, eol);
                start += 1;
            }
        }
        lines.insert(pos, block);
        return (lines.concat(), start);
    };

    let start = b.lines.start;
    if e.names.trim() != b.entry.names {
        let r = split(&lines[start]).unwrap().1;
        lines[start].replace_range(r, e.names.trim());
    }
    let option = |l: &String| split(l).is_some();
    let indent = lines[start + 1..b.lines.end]
        .iter()
        .find(|l| option(l))
        .map_or("  ".to_string(), |l| l[..l.len() - l.trim_start().len()].to_string());
    let last = b.lines.clone().rev().find(|&i| option(&lines[i])).unwrap_or(start);
    let mut added = String::new();
    for (i, f, v) in values {
        if v == b.entry.get(i) {
            continue;
        }
        let found = b.lines.clone().skip(1).find_map(|n| split(&lines[n]).filter(|(k, _)| k.eq_ignore_ascii_case(f)).map(|(_, r)| (n, r)));
        match found {
            Some((n, _)) if v.is_empty() => lines[n].clear(),
            Some((n, r)) => lines[n].replace_range(r, &quoted(v)),
            None => added.push_str(&format!("{indent}{f} {}{eol}", quoted(v))),
        }
    }
    if !added.is_empty() {
        // `last` a pu être vidée juste au-dessus : l'ajout prend sa place.
        if !lines[last].is_empty() && !lines[last].ends_with('\n') {
            lines[last].push_str(eol);
        }
        lines[last].push_str(&added);
    }
    (lines.concat(), start)
}

/// Retire le bloc qui commence ligne `at`.
pub fn remove(text: &str, at: usize) -> String {
    let Some(b) = blocks(text).into_iter().find(|b| b.lines.start == at) else { return text.to_string() };
    text.split_inclusive('\n').enumerate().filter(|(i, _)| !b.lines.contains(i)).map(|(_, l)| l).collect()
}

/// Lignes du bloc qui commence ligne `at` (aperçu).
pub fn preview(text: &str, at: usize) -> String {
    let Some(b) = blocks(text).into_iter().find(|b| b.lines.start == at) else { return String::new() };
    text.split_inclusive('\n').skip(at).take(b.lines.len()).collect::<String>().trim_end().to_string()
}

/// Ce qui empêche d'enregistrer, puis ce qui mérite attention.
pub fn check(text: &str, at: Option<usize>, e: &Entry) -> (Vec<String>, Vec<String>) {
    let (mut errors, mut warnings) = (vec![], vec![]);
    let names: Vec<&str> = e.names.split_whitespace().collect();
    if names.is_empty() {
        errors.push("Donne un nom court à cette machine.".into());
    }
    // Un guillemet ou un saut de ligne ferait passer la suite pour une autre option.
    let bad = |s: &str| s.contains(|c: char| c.is_control() || c == '"');
    let word = |s: &str| !s.trim().contains(char::is_whitespace) && !s.contains('#') && !s.trim().starts_with('-');
    if bad(&e.names) || names.iter().any(|n| !word(n)) {
        errors.push("Nom court : pas de guillemet, de # ni de tiret au début.".into());
    }
    for (label, v) in [("Adresse", &e.hostname), ("Utilisateur", &e.user), ("Relais", &e.jump)] {
        if bad(v) || !word(v) {
            errors.push(format!("{label} : pas d'espace, de guillemet, de # ni de tiret au début."));
        }
    }
    if bad(&e.key) || e.key.contains('#') {
        errors.push("Clé privée : pas de guillemet ni de # dans le chemin.".into());
    }
    if !e.port.trim().is_empty() && !e.port.trim().parse::<u16>().is_ok_and(|p| p > 0) {
        errors.push("Port : un nombre de 1 à 65535.".into());
    }
    let all = blocks(text);
    let taken = |n: &str| all.iter().any(|b| Some(b.lines.start) != at && b.entry.names.split_whitespace().any(|x| x == n));
    for n in names.iter().filter(|n| taken(n)) {
        errors.push(format!("« {n} » existe déjà : modifie plutôt cette machine."));
    }
    let jump = e.jump.trim();
    if names.contains(&jump) {
        errors.push("Une machine ne peut pas être son propre relais.".into());
    }
    if !errors.is_empty() {
        return (errors, warnings);
    }

    if names.iter().any(|n| n.contains(['*', '?', '!'])) {
        warnings.push("Motif : ces réglages valent pour toutes les machines dont le nom correspond.".into());
    }
    let key = e.key.trim();
    if !key.is_empty() && !key.contains('%') && !key.eq_ignore_ascii_case("none") && !Path::new(&crate::remote::expand_home(key)).is_file() {
        warnings.push(format!("La clé {key} est introuvable sur ce PC."));
    }
    // Un nom sans point ni « user@ » vise en principe une machine du fichier.
    if !jump.is_empty() && !jump.contains(['.', '@', ':', ',']) && !jump.eq_ignore_ascii_case("none") && !taken(jump) {
        warnings.push(format!("Le relais « {jump} » n'est pas décrit dans ce fichier."));
    }
    let after = sshconfig::parse(&write(text, at, e).0);
    if let Some(n) = names.iter().find(|n| !n.contains(['*', '?', '!'])) {
        for (i, f) in FIELDS.iter().enumerate().filter(|(i, _)| *i != 3) {
            let want = e.get(i).trim();
            if let Some(v) = after.get(n, &f.to_lowercase()).filter(|v| !want.is_empty() && *v != want) {
                warnings.push(format!("{f} : une ligne placée plus haut dans le fichier impose « {v} »."));
            }
        }
    }
    (errors, warnings)
}

/// Chemin de clé tel qu'OpenSSH l'accepte partout : `~/…` et barres droites.
pub fn tidy_key(path: &str, home: &str) -> String {
    let windows = |p: &str| p.as_bytes().get(1) == Some(&b':');
    let fix = |p: &str| if windows(p) { p.replace('\\', "/") } else { p.to_string() };
    let (p, home) = (fix(path.trim()), fix(home));
    match p.get(..home.len()).filter(|h| !home.is_empty() && (*h == home || windows(&home) && h.eq_ignore_ascii_case(&home))) {
        Some(_) if p[home.len()..].starts_with('/') => format!("~{}", &p[home.len()..]),
        _ => p,
    }
}

/// Nom court tiré du nom d'une session : « Écran — labo » → `ecran-labo`.
fn short_name(label: &str) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    if !label.is_empty() && !label.starts_with('-') && label.chars().all(ok) {
        return label.to_string();
    }
    let plain = |c: char| match c {
        'à' | 'â' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'î' | 'ï' => 'i',
        'ô' | 'ö' => 'o',
        'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        c if ok(c) => c,
        _ => ' ',
    };
    let s: String = label.to_lowercase().chars().map(plain).collect();
    s.split([' ', '-']).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-")
}

/// Fiche remplie d'après une session : bloc à modifier s'il existe déjà.
pub fn from_session(text: &str, s: &Session, relay: Option<&Session>, home: &str) -> (Option<usize>, Entry) {
    let all = blocks(text);
    let find = |n: &str| all.iter().find(|b| b.entry.names.split_whitespace().any(|x| x == n));
    let name = short_name(&s.label());
    let block = find(&name);
    let mut e = block.map_or(Entry { names: name, ..Default::default() }, |b| b.entry.clone());
    e.hostname = s.host.trim().to_string();
    e.user = s.user.trim().to_string();
    if s.port != 22 || !e.port.is_empty() {
        e.port = s.port.to_string();
    }
    if s.auth == AuthMethod::Key && !s.key_path.trim().is_empty() {
        e.key = tidy_key(&s.key_path, home);
    }
    if let Some(r) = relay {
        let name = short_name(&r.label());
        e.jump = if find(&name).is_some() {
            name
        } else {
            let host = if r.host.contains(':') { format!("[{}]", r.host.trim()) } else { r.host.trim().to_string() };
            let port = if r.port == 22 { String::new() } else { format!(":{}", r.port) };
            format!("{}@{host}{port}", r.user.trim())
        };
    }
    (block.map(|b| b.lines.start), e)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# en-tête\n\nHost carte  # la rouge\n\tHostName 10.0.0.9\n\t# ne pas toucher\n\tUser root # compte\n\tServerAliveInterval 5\n\n# réglages communs\nHost *\n  User tous\n  AddKeysToAgent yes\n";

    fn entry(names: &str, hostname: &str) -> Entry {
        Entry { names: names.into(), hostname: hostname.into(), ..Default::default() }
    }

    #[test]
    fn lecture_des_blocs() {
        let b = blocks(TEXT);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].entry, Entry { user: "root".into(), ..entry("carte", "10.0.0.9") }, "commentaires de fin de ligne ignorés");
        assert_eq!(b[0].others, ["ServerAliveInterval 5"]);
        assert_eq!(b[1].entry.names, "*");
        assert!(blocks("").is_empty() && blocks("User x\n").is_empty());
    }

    #[test]
    fn modifier_ne_touche_que_les_lignes_changees() {
        let at = blocks(TEXT)[0].lines.start;
        let mut e = blocks(TEXT)[0].entry.clone();
        assert_eq!(write(TEXT, Some(at), &e).0, TEXT, "rien changé : identique à l'octet près");
        e.user = "admin".into();
        e.port = "2222".into();
        e.key = "~/.ssh/ma cle".into();
        let (t, _) = write(TEXT, Some(at), &e);
        let want = TEXT
            .replace("User root # compte", "User admin # compte")
            .replace("ServerAliveInterval 5\n", "ServerAliveInterval 5\n\tPort 2222\n\tIdentityFile \"~/.ssh/ma cle\"\n");
        assert_eq!(t, want);
        assert_eq!(blocks(&t)[0].entry, e, "relu à l'identique");
        // Vider un champ retire sa ligne.
        e.port.clear();
        e.key.clear();
        e.user = "root".into();
        assert_eq!(write(&t, Some(at), &e).0, TEXT);
    }

    #[test]
    fn derniere_ligne_videe_et_ajout() {
        let e = Entry { port: "24".into(), ..entry("a", "") };
        assert_eq!(write("Host a\n  HostName x", Some(0), &e).0, "Host a\n  Port 24\n");
        assert_eq!(write("Host a", Some(0), &e).0, "Host a\n  Port 24\n");
    }

    #[test]
    fn nouveau_bloc_avant_les_reglages_generaux() {
        let e = Entry { user: "op".into(), ..entry("banc", "10.0.0.7") };
        let (t, at) = write(TEXT, None, &e);
        assert_eq!(t, TEXT.replace("# réglages communs", "Host banc\n  HostName 10.0.0.7\n  User op\n\n# réglages communs"));
        assert_eq!(preview(&t, at), "Host banc\n  HostName 10.0.0.7\n  User op");
        assert_eq!(check(TEXT, None, &e), (vec![], vec![]), "User op l'emporte sur Host *");
        assert_eq!(remove(&t, at), TEXT, "retirer le bloc rend le fichier d'avant");
        // Fichier vide, sans saut de ligne final, ou de Windows.
        assert_eq!(write("", None, &entry("x", "h")).0, "Host x\n  HostName h\n");
        assert_eq!(write("Host a", None, &entry("x", "h")), ("Host a\n\nHost x\n  HostName h\n".into(), 2));
        assert_eq!(write("Host a\r\n", None, &entry("x", "h")).0, "Host a\r\n\r\nHost x\r\n  HostName h\r\n");
    }

    #[test]
    fn supprimer_garde_les_voisins() {
        let t = remove(TEXT, blocks(TEXT)[0].lines.start);
        assert_eq!(t, "# en-tête\n\n# réglages communs\nHost *\n  User tous\n  AddKeysToAgent yes\n");
        assert_eq!(remove(TEXT, 999), TEXT);
    }

    #[test]
    fn saisies_refusees_ou_signalees() {
        let err = |e: Entry| check(TEXT, None, &e).0.len();
        assert_eq!(err(entry("", "h")), 1);
        assert_eq!(err(entry("carte", "h")), 1, "nom déjà pris");
        assert_eq!(err(entry("x", "h\nProxyCommand calc")), 1, "pas d'option glissée dans un champ");
        assert_eq!(err(entry("x", "-oProxyCommand=calc")), 1);
        assert_eq!(err(entry("x\nMatch", "h")), 1);
        assert_eq!(err(Entry { key: "a\" b".into(), ..entry("x", "h") }), 1);
        assert_eq!(err(Entry { port: "70000".into(), ..entry("x", "h") }), 1);
        assert_eq!(err(Entry { jump: "x".into(), ..entry("x", "h") }), 1);
        let warn = |t: &str, e: Entry| check(t, None, &e).1.len();
        assert_eq!(warn(TEXT, Entry { key: "/n/existe/pas".into(), jump: "inconnu".into(), ..entry("x", "h") }), 2);
        assert_eq!(warn(TEXT, Entry { jump: "carte".into(), ..entry("x", "h") }), 0);
        assert_eq!(warn("User avant\n", Entry { user: "op".into(), ..entry("x", "h") }), 1, "option en tête du fichier : elle l'emporte");
        assert_eq!(warn(TEXT, entry("*.lan", "")), 1);
    }

    #[test]
    fn depuis_une_session() {
        let mut s = Session::new(1);
        s.name = "Écran — labo".into();
        s.host = "10.0.0.5".into();
        s.key_path = r"C:\Users\Moi\.ssh\id_ed25519".into();
        let mut r = Session::new(2);
        (r.host, r.port, r.user) = ("gw".into(), 2200, "op".into());
        let (at, e) = from_session(TEXT, &s, Some(&r), r"c:\Users\moi");
        assert_eq!(at, None);
        let want = Entry { user: "root".into(), key: "~/.ssh/id_ed25519".into(), jump: "op@gw:2200".into(), ..entry("ecran-labo", "10.0.0.5") };
        assert_eq!(e, want);
        // Déjà dans le fichier : on modifie ce bloc.
        s.name = "carte".into();
        s.auth = AuthMethod::Password;
        r.name = "carte".into();
        let (at, e) = from_session(TEXT, &s, None, "");
        assert_eq!((at, e.names.as_str(), e.hostname.as_str()), (Some(2), "carte", "10.0.0.5"));
        assert_eq!(tidy_key("/home/moi2/k", "/home/moi"), "/home/moi2/k");
    }
}
