//! Import de `~/.ssh/config` : chaque `Host` nommé devient une session,
//! `ProxyJump` compris. Les mots-clés lus sont HostName, Port, User,
//! IdentityFile, ProxyJump et ProxyCommand (ce dernier pour l'écarter).

use crate::session::{AuthMethod, Session, Store};
use std::collections::HashMap;

/// Bloc `Host` : motifs et options (clé en minuscules, valeur).
struct Block {
    patterns: Vec<String>,
    opts: Vec<(String, String)>,
}

pub(crate) struct Config {
    blocks: Vec<Block>,
    /// Mots-clés présents mais non gérés (`Include`, `Match`).
    ignored: Vec<&'static str>,
}

/// Mot-clé et valeur d'une ligne (guillemets compris, sans le commentaire de
/// fin) ; rien pour une ligne vide ou un commentaire.
pub(crate) fn split_line(line: &str) -> Option<(String, &str)> {
    let line = line.trim_start_matches('\u{feff}').trim();
    if line.starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once(|c: char| c.is_whitespace() || c == '=')?;
    let value = value.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    let (mut quoted, mut blank) = (false, true);
    let end = value.char_indices().find_map(|(i, c)| {
        let comment = c == '#' && blank && !quoted;
        quoted ^= c == '"';
        blank = c.is_whitespace();
        comment.then_some(i)
    });
    Some((key.to_lowercase(), value[..end.unwrap_or(value.len())].trim_end()))
}

pub(crate) fn parse(text: &str) -> Config {
    // Avant le premier `Host`, les options valent pour toutes les machines.
    let mut blocks = vec![Block { patterns: vec!["*".into()], opts: vec![] }];
    let mut ignored = vec![];
    for (key, value) in text.lines().filter_map(split_line) {
        let value = value.trim_matches('"');
        match key.as_str() {
            "host" => {
                let patterns = value.split_whitespace().map(|p| p.trim_matches('"').to_string()).collect();
                blocks.push(Block { patterns, opts: vec![] });
            }
            // Conditions non évaluées : aucun motif, le bloc ne vaut pour personne.
            "match" => {
                ignored.push("Match");
                blocks.push(Block { patterns: vec![], opts: vec![] });
            }
            "include" => ignored.push("Include"),
            k => blocks.last_mut().unwrap().opts.push((k.into(), value.into())),
        }
    }
    ignored.dedup();
    Config { blocks, ignored }
}

/// Mots-clés du fichier que Lucarne ne gère pas (`Include`, `Match`).
pub fn unmanaged(text: &str) -> Vec<&'static str> {
    parse(text).ignored
}

/// Motif d'OpenSSH : `*` et `?`.
fn glob(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => glob(&p[1..], s) || (!s.is_empty() && glob(p, &s[1..])),
        (Some(b'?'), Some(_)) => glob(&p[1..], &s[1..]),
        (Some(a), Some(b)) => a == b && glob(&p[1..], &s[1..]),
        _ => false,
    }
}

impl Config {
    /// Première valeur trouvée pour cette machine, comme OpenSSH.
    pub(crate) fn get(&self, host: &str, key: &str) -> Option<&str> {
        let hit = |p: &str| glob(p.as_bytes(), host.as_bytes());
        self.blocks
            .iter()
            .filter(|b| b.patterns.iter().any(|p| hit(p)) && !b.patterns.iter().any(|p| p.strip_prefix('!').is_some_and(hit)))
            .flat_map(|b| &b.opts)
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn names(&self) -> Vec<String> {
        self.blocks.iter().flat_map(|b| &b.patterns).filter(|p| !p.contains(['*', '?', '!'])).cloned().collect()
    }
}

/// `[user@]host[:port]` d'un `ProxyJump`.
fn split_spec(spec: &str) -> (Option<&str>, &str, Option<u16>) {
    let spec = spec.strip_prefix("ssh://").unwrap_or(spec);
    let (user, rest) = spec.rsplit_once('@').map_or((None, spec), |(u, r)| (Some(u), r));
    if let Some((h, p)) = rest.rsplit_once(':')
        && let Ok(port) = p.parse()
        && (!h.contains(':') || h.ends_with(']'))
    {
        return (user, h.trim_matches(['[', ']']), Some(port));
    }
    (user, rest.trim_matches(['[', ']']), None)
}

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub added: usize,
    /// Machines déjà dans Lucarne (même nom), laissées telles quelles.
    pub existing: usize,
    /// Machines non importées, avec la raison.
    pub skipped: Vec<String>,
}

/// Ajoute à `store` les machines de `text`. `user` et `key` servent quand le
/// fichier ne les précise pas (sans clé : session à mot de passe).
pub fn import(store: &mut Store, text: &str, user: &str, key: Option<&str>) -> Report {
    let cfg = parse(text);
    let mut report = Report { skipped: cfg.ignored.iter().map(|k| format!("« {k} » non géré")).collect(), ..Default::default() };
    let mut names = cfg.names();
    let mut ids: HashMap<String, u64> = HashMap::new();
    let mut new: Vec<(Session, Option<String>)> = vec![];
    let mut next = store.next_id();
    let mut i = 0;
    // Un relais écrit `user@machine:port` s'ajoute à la liste en cours de route.
    while let Some(name) = names.get(i).cloned() {
        i += 1;
        if names[..i - 1].contains(&name) {
            continue;
        }
        if let Some(s) = store.sessions.iter().find(|s| s.name == name) {
            ids.insert(name, s.id);
            report.existing += 1;
            continue;
        }
        let (spec_user, host, spec_port) = split_spec(&name);
        let get = |k| cfg.get(host, k).filter(|v| !v.eq_ignore_ascii_case("none"));
        if get("proxycommand").is_some() {
            report.skipped.push(format!("{name} (ProxyCommand)"));
            continue;
        }
        let jump = get("proxyjump").filter(|j| *j != name).map(str::to_string);
        if jump.as_ref().is_some_and(|j| j.contains(',')) {
            report.skipped.push(format!("{name} (plusieurs relais)"));
            continue;
        }
        let mut s = Session::new(next);
        next += 1;
        s.host = get("hostname").map_or(host.to_string(), |h| h.replace("%h", host));
        s.port = spec_port.or_else(|| get("port")?.parse().ok()).unwrap_or(22);
        s.user = spec_user.or(get("user")).unwrap_or(user).to_string();
        match get("identityfile").map(|k| k.replace("%d", "~")).or(key.map(str::to_string)) {
            Some(k) => s.key_path = k,
            None => s.auth = AuthMethod::Password,
        }
        ids.insert(name.clone(), s.id);
        s.name = name;
        names.extend(jump.clone());
        new.push((s, jump));
    }
    // Sans son relais, ou avec un relais qui en a lui-même un, une session ne
    // marcherait pas : on l'écarte, ainsi que celles qui passent par elle.
    for (s, jump) in &mut new {
        s.jump = jump.as_ref().and_then(|j| ids.get(j)).copied();
    }
    loop {
        let relay_ok = |id: u64| {
            new.iter().map(|(s, _)| s).chain(&store.sessions).any(|s| s.id == id && s.jump.is_none() && s.serial.is_none())
        };
        let Some(bad) = new.iter().position(|(s, j)| j.is_some() && !s.jump.is_some_and(relay_ok)) else { break };
        let (s, _) = new.remove(bad);
        report.skipped.push(format!("{} (relais inutilisable)", s.name));
    }
    report.added = new.len();
    store.sessions.extend(new.into_iter().map(|(s, _)| s));
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(store: &mut Store, text: &str) -> Report {
        import(store, text, "moi", Some("~/.ssh/id_ed25519"))
    }
    fn get<'a>(s: &'a Store, name: &str) -> &'a Session {
        s.sessions.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("{name} absent"))
    }

    #[test]
    fn hotes_valeurs_par_defaut_et_motifs() {
        let mut st = Store::default();
        let text = "\u{feff}# labo\nHost banc1 banc2\n  HostName=%h.labo.lan\n\tPort 2222\n  User root\n\
                    Host carte\n  HostName 10.0.0.9\n  IdentityFile \"%d/.ssh/ma cle\"\n\
                    Host * !carte\n  User tous\n  IdentityFile ~/.ssh/commune\n";
        assert_eq!(run(&mut st, text), Report { added: 3, ..Default::default() });
        let b = get(&st, "banc2");
        assert_eq!((b.host.as_str(), b.port, b.user.as_str(), b.key_path.as_str()), ("banc2.labo.lan", 2222, "root", "~/.ssh/commune"));
        let c = get(&st, "carte");
        assert_eq!((c.host.as_str(), c.port, c.user.as_str(), c.key_path.as_str()), ("10.0.0.9", 22, "moi", "~/.ssh/ma cle"));
        // Relancer l'import n'ajoute rien.
        assert_eq!(run(&mut st, text), Report { existing: 3, ..Default::default() });
        // Sans clé connue : mot de passe.
        let mut st = Store::default();
        import(&mut st, "Host x\n", "moi", None);
        assert_eq!((get(&st, "x").auth, get(&st, "x").host.as_str()), (AuthMethod::Password, "x"));
    }

    #[test]
    fn relais_nomme_ou_en_clair() {
        let mut st = Store::default();
        let r = run(&mut st, "Host carte\n ProxyJump bastion\nHost bastion\n HostName 1.2.3.4\nHost autre\n ProxyJump op@gw:2200\nHost *\n ProxyJump bastion\n");
        assert_eq!((r.added, get(&st, "carte").jump), (3, Some(get(&st, "bastion").id)));
        assert_eq!(get(&st, "bastion").jump, None, "pas son propre relais");
        // `Host *` donne aussi un relais à gw : deux sauts, non gérés.
        assert_eq!(r.skipped, ["autre (relais inutilisable)"]);

        let mut st = Store::default();
        run(&mut st, "Host autre\n ProxyJump op@gw:2200\n");
        let gw = get(&st, "op@gw:2200");
        assert_eq!((gw.host.as_str(), gw.port, gw.user.as_str()), ("gw", 2200, "op"));
        assert_eq!(get(&st, "autre").jump, Some(gw.id));
    }

    #[test]
    fn ce_qui_ne_marcherait_pas_est_ecarte() {
        let mut st = Store::default();
        let r = run(
            &mut st,
            "Include autre\nHost a\n ProxyCommand nc %h %p\nHost b\n ProxyJump a\nHost c\n ProxyJump x,y\nHost d\n ProxyJump none\nHost e\n ProxyJump f\nHost f\n ProxyJump e\nMatch user z\n Port 9\n",
        );
        assert_eq!(st.sessions.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["d"]);
        assert_eq!(st.sessions[0].port, 22, "bloc Match non appliqué");
        assert_eq!(r.skipped.len(), 7, "{:?}", r.skipped);
    }

    #[test]
    fn commentaires_de_fin_de_ligne() {
        assert_eq!(split_line("  User = root  # compte"), Some(("user".into(), "root")));
        assert_eq!(split_line("IdentityFile \"~/a #1\" # x"), Some(("identityfile".into(), "\"~/a #1\"")));
        assert_eq!(split_line("HostName a#b"), Some(("hostname".into(), "a#b")));
        assert_eq!((split_line("# User x"), split_line(""), split_line("User")), (None, None, None));
    }

    #[test]
    fn adresses_de_relais() {
        assert_eq!(split_spec("h"), (None, "h", None));
        assert_eq!(split_spec("ssh://u@h:22"), (Some("u"), "h", Some(22)));
        assert_eq!(split_spec("u@[fe80::1]:2222"), (Some("u"), "fe80::1", Some(2222)));
        assert_eq!(split_spec("fe80::1"), (None, "fe80::1", None));
    }
}
