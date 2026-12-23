//! Clavier : raccourcis de l'appli et touches des commandes favorites.

use super::*;

pub(crate) const F_KEYS: [iced::keyboard::key::Named; 12] = {
    use iced::keyboard::key::Named::*;
    [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12]
};

/// Raccourci tel que le décrit une commande favorite, à partir d'une touche.
pub(super) fn key_spec(key: &iced::keyboard::Key, m: Modifiers) -> Option<lucarne::snippets::KeySpec> {
    use iced::keyboard::Key;
    use lucarne::snippets::{KeyName, KeySpec};
    let k = match key {
        Key::Named(n) => KeyName::F(F_KEYS.iter().position(|x| x == n)? as u8 + 1),
        Key::Character(c) => {
            let mut it = c.chars();
            match (it.next(), it.next()) {
                (Some(ch), None) if ch.is_ascii_alphanumeric() => KeyName::Char(ch.to_ascii_lowercase()),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(KeySpec { key: k, ctrl: m.control(), alt: m.alt(), shift: m.shift() })
}

/// Touches que le terminal doit laisser à l'appli pour cette session.
pub(super) fn pass_keys(all: &[lucarne::snippets::Snippet], s: &Session) -> Vec<(iced_term::bindings::InputKind, Modifiers)> {
    use iced_term::bindings::InputKind;
    use lucarne::snippets::{KeyName, KeySpec};
    lucarne::snippets::for_session(all, s)
        .into_iter()
        .filter_map(|x| KeySpec::parse(&x.key).ok())
        .map(|k| {
            let mut m = Modifiers::empty();
            if k.ctrl {
                m |= Modifiers::CTRL;
            }
            if k.alt {
                m |= Modifiers::ALT;
            }
            if k.shift {
                m |= Modifiers::SHIFT;
            }
            let kind = match k.key {
                KeyName::F(n) => InputKind::KeyCode(F_KEYS[n as usize - 1]),
                KeyName::Char(c) => InputKind::Char(c.to_string()),
            };
            (kind, m)
        })
        .collect()
}

/// Raccourcis clavier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Shortcut {
    NewSession,
    LocalTerminal,
    CloseTab,
    NextTab,
    PrevTab,
    Search,
    /// Dans le terminal ; sans terminal, dans les sessions.
    Find,
    Rename,
    Delete,
    Refresh,
    SelectAll,
    Escape,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    /// Tab / Maj+Tab : champ suivant / précédent (fiche, préférences…).
    FocusNext,
    FocusPrev,
}

/// Associe une touche à un raccourci. `captured` : la touche a déjà été
/// prise par un widget (terminal ou champ de saisie qui a le focus). Dans ce
/// cas seules les combinaisons avec Ctrl+Maj (ou Ctrl+Tab, zoom) comptent,
/// pour ne pas voler Ctrl+W, Suppr… au shell ou au champ.
pub(super) fn shortcut(key: &iced::keyboard::Key, m: iced::keyboard::Modifiers, captured: bool) -> Option<Shortcut> {
    use iced::keyboard::Key;
    use iced::keyboard::key::Named;
    let ctrl = m.command();
    let shift = m.shift();
    let ch = match key {
        Key::Character(c) => Some(c.to_lowercase()),
        _ => None,
    };
    let ch = ch.as_deref();
    // Toujours actifs.
    match (key, ch) {
        (_, Some("t")) if ctrl && shift => return Some(Shortcut::NewSession),
        (_, Some("l")) if ctrl && shift => return Some(Shortcut::LocalTerminal),
        (_, Some("w")) if ctrl && shift => return Some(Shortcut::CloseTab),
        (_, Some("f")) if ctrl && shift => return Some(Shortcut::Find),
        (Key::Named(Named::Tab), _) if ctrl => return Some(if shift { Shortcut::PrevTab } else { Shortcut::NextTab }),
        (_, Some("=" | "+")) if ctrl => return Some(Shortcut::ZoomIn),
        (_, Some("-")) if ctrl => return Some(Shortcut::ZoomOut),
        (_, Some("0" | "à")) if ctrl => return Some(Shortcut::ZoomReset),
        _ => {}
    }
    if captured {
        return None;
    }
    match (key, ch) {
        (_, Some("t")) if ctrl => Some(Shortcut::NewSession),
        (_, Some("w")) if ctrl => Some(Shortcut::CloseTab),
        (_, Some("f")) if ctrl => Some(Shortcut::Search),
        (_, Some("a")) if ctrl => Some(Shortcut::SelectAll),
        (Key::Named(Named::F2), _) => Some(Shortcut::Rename),
        (Key::Named(Named::F5), _) => Some(Shortcut::Refresh),
        (Key::Named(Named::Delete), _) => Some(Shortcut::Delete),
        (Key::Named(Named::Escape), _) => Some(Shortcut::Escape),
        (Key::Named(Named::Tab), _) if !ctrl => Some(if shift { Shortcut::FocusPrev } else { Shortcut::FocusNext }),
        _ => None,
    }
}

/// Raccourci que l'appli garde pour elle, même quand un écran VNC a le clavier.
pub(crate) fn app_key(key: &iced::keyboard::Key, m: Modifiers) -> bool {
    shortcut(key, m, true).is_some()
}

/// Champ de recherche du terminal.
pub(crate) fn find_id() -> iced::widget::Id {
    iced::widget::Id::new("recherche-terminal")
}

/// Champ de recherche des sessions (pour Ctrl+F).
pub(crate) fn search_id() -> iced::widget::Id {
    iced::widget::Id::new("recherche-sessions")
}

impl App {
    pub(super) fn on_shortcut(&mut self, sc: Shortcut) -> Task<Msg> {
        let n = self.tabs.len();
        if let Some(v) = self.active_tab().and_then(|t| t.vnc.as_mut()) {
            v.release();
            // Le champ de recherche prend le clavier.
            v.focused &= !matches!(sc, Shortcut::Search | Shortcut::Find);
        }
        match sc {
            Shortcut::NewSession => return self.update(Msg::NewSession),
            Shortcut::LocalTerminal => return self.update(Msg::OpenLocalTerm),
            Shortcut::CloseTab => {
                if let Some(i) = self.active {
                    return self.update(Msg::CloseTab(i));
                }
            }
            Shortcut::NextTab | Shortcut::PrevTab if n > 0 => {
                let i = self.active.unwrap_or(0);
                let j = if sc == Shortcut::NextTab { (i + 1) % n } else { (i + n - 1) % n };
                return self.update(Msg::SelectTab(j));
            }
            Shortcut::Find if self.active_tab().is_some_and(|t| t.term.is_some()) => return self.update(Msg::FindOpen),
            Shortcut::Search | Shortcut::Find => {
                self.store.layout.compact = false;
                return iced::widget::operation::focus(search_id());
            }
            // Fichier du PC cliqué en dernier : surtout ne pas viser la cible.
            Shortcut::Rename | Shortcut::Delete if self.active_tab().is_some_and(|t| t.files.last_pane == Pane::Local) => {
                self.notify("F2 et Suppr n'agissent que sur la cible : pour un fichier du PC, passe par l'Explorateur".into());
            }
            Shortcut::Rename => return self.update(Msg::RenameStart),
            Shortcut::Delete => return self.update(Msg::DeleteAsk),
            Shortcut::Refresh => return Task::batch([self.update(Msg::Refresh), self.update(Msg::LocalRefresh)]),
            Shortcut::SelectAll => {
                if let Some(t) = self.active_tab() {
                    let f = &mut t.files;
                    match f.last_pane {
                        Pane::Remote => f.selected = f.entries.iter().map(|e| e.name.clone()).collect(),
                        Pane::Local => f.local_selected = f.local_entries.iter().map(|e| e.name.clone()).collect(),
                    }
                }
            }
            Shortcut::FocusNext => return iced::widget::operation::focus_next(),
            Shortcut::FocusPrev => return iced::widget::operation::focus_previous(),
            Shortcut::Escape => {
                self.file_menu = None;
                self.dnd = None;
                if let Some(t) = self.active_tab() {
                    t.menu = None;
                    t.files.chmod = None;
                    t.files.new_dir = None;
                    t.files.rename = None;
                    t.files.confirm_delete = false;
                }
                self.close_screens();
            }
            Shortcut::ZoomIn => return self.update(Msg::PrefScale(0.1)),
            Shortcut::ZoomOut => return self.update(Msg::PrefScale(-0.1)),
            Shortcut::ZoomReset => return self.update(Msg::PrefScale(0.0)),
            _ => {}
        }
        Task::none()
    }
}

impl App {
    /// Touche pressée : capture d'un raccourci, commande favorite, raccourci de l'appli.
    pub(super) fn update_keys(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Key(key, mods, captured) => {
                // 1. Fiche d'une commande : on enregistre la touche pressée.
                if let Some(f) = self.snippet_form.as_mut().filter(|f| f.capturing) {
                    use iced::keyboard::{Key, key::Named};
                    if matches!(key, Key::Named(Named::Escape)) {
                        f.capturing = false;
                        return Task::none();
                    }
                    if let Some(k) = key_spec(&key, mods) {
                        match lucarne::snippets::KeySpec::parse(&k.to_string()) {
                            Ok(k) => {
                                f.s.key = k.to_string();
                                f.error = None;
                                f.capturing = false;
                            }
                            Err(e) => f.error = Some(e),
                        }
                    }
                    return Task::none();
                }
                // 2. Échap ferme la recherche du terminal, même tapé dans son champ.
                let find = self.active_tab().is_some_and(|t| t.find.is_some());
                if find && key == iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape) {
                    return self.update(Msg::FindClose);
                }
                // 3. Raccourci d'une commande favorite de la session affichée.
                if !self.snippets_open && self.editor.is_none()
                    && let (Some(k), Some(t)) = (key_spec(&key, mods), self.active.and_then(|a| self.tabs.get(a)).filter(|t| t.vnc.is_none())) {
                        let hit = lucarne::snippets::for_session(&self.store.snippets, &t.session)
                            .into_iter()
                            .find(|x| lucarne::snippets::KeySpec::parse(&x.key).ok() == Some(k))
                            .map(|x| x.id);
                        if let Some(id) = hit {
                            return self.update(Msg::RunSnippet(id));
                        }
                    }
                // 4. Raccourcis de l'appli.
                if let Some(sc) = shortcut(&key, mods, captured) {
                    return self.on_shortcut(sc);
                }
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
