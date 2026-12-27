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
    // Dans la liste de fichiers cliquée en dernier.
    ListUp,
    ListDown,
    ListOpen,
    /// Dossier parent.
    ListParent,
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
        (Key::Named(Named::ArrowUp), _) if m.is_empty() => Some(Shortcut::ListUp),
        (Key::Named(Named::ArrowDown), _) if m.is_empty() => Some(Shortcut::ListDown),
        (Key::Named(Named::Enter), _) if m.is_empty() => Some(Shortcut::ListOpen),
        (Key::Named(Named::Backspace), _) if m.is_empty() => Some(Shortcut::ListParent),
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

/// Champ de la case ouverte au-dessus des fichiers (renommer, nouveau dossier, droits).
pub(crate) fn inline_id() -> iced::widget::Id {
    iced::widget::Id::new("saisie-fichiers")
}

/// Champ du mot de passe sudo.
pub(crate) fn sudo_id() -> iced::widget::Id {
    iced::widget::Id::new("mot-de-passe-sudo")
}

pub(super) fn is_escape(key: &iced::keyboard::Key) -> bool {
    matches!(key, iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape))
}

impl App {
    /// Retire le clavier au terminal, au champ ou à l'écran distant qui
    /// l'avait : un dialogue attend une réponse.
    pub(super) fn unfocus(&mut self) -> Task<Msg> {
        if let Some(v) = self.active_tab().and_then(|t| t.vnc.as_mut()) {
            v.release();
            v.focused = false;
        }
        // Viser un champ absent retire le focus à tous.
        iced::widget::operation::focus(iced::widget::Id::new("personne"))
    }

    /// Un écran couvre le terminal et les fichiers.
    fn screen_open(&self) -> bool {
        self.prefs_open || self.history_open || self.about_open || self.snippets_open || self.ssh.is_some() || self.editor.is_some()
    }

    /// Fiche (session ou commande) avec une saisie pas encore enregistrée.
    pub(super) fn form_changed(&self) -> bool {
        let session = self.editor.as_ref().is_some_and(|s| match self.store.sessions.iter().find(|x| x.id == s.id) {
            Some(saved) => saved != s,
            None => *s != Session::new(s.id),
        });
        session
            || self.snippet_form.as_ref().is_some_and(|f| {
                let new = lucarne::snippets::Snippet { id: f.s.id, ..Default::default() };
                let saved = self.store.snippets.iter().find(|x| x.id == f.s.id).unwrap_or(&new);
                f.s != *saved || f.content.text().trim_end() != saved.command.trim_end()
            })
    }

    /// Échap ferme une seule chose : celle qui est au premier plan.
    fn escape(&mut self) -> Task<Msg> {
        if self.dnd.take().is_some_and(|d| d.active) {
            return Task::none();
        }
        if self.screen_open() {
            if self.form_changed() {
                self.notify("Fiche modifiée : enregistre-la, ou ferme-la avec Annuler ou ✕".into());
                return Task::none();
            }
            self.close_screens();
            return self.focus_terminal();
        }
        let confirm = self.snippet_confirm.is_some();
        let Some(t) = self.active_tab() else { return Task::none() };
        let f = &t.files;
        let inline = f.new_dir.is_some() || f.rename.is_some() || f.chmod.is_some() || f.confirm_delete;
        let filtered = [f.last_pane, Pane::Remote, Pane::Local].into_iter().find(|p| !f.filter[*p as usize].is_empty());
        let msg = if t.menu.is_some() {
            Msg::TermMenuClose
        } else if confirm {
            Msg::SnippetConfirm(false)
        } else if f.denied.is_some() {
            Msg::DeniedCancel
        } else if f.sudo_ask.is_some() {
            Msg::SudoCancel
        } else if f.overwrite.is_some() {
            Msg::OverwriteCancel
        } else if !f.to_replace().is_empty() {
            Msg::UploadReplace(false)
        } else if matches!(f.sync, Some(Sync::Comparing(_) | Sync::Ready(_))) {
            Msg::SyncCancel
        } else if let Some(e) = f.edits.iter().find(|e| e.conflict.is_some()) {
            Msg::EditConflict(e.local.clone(), EditChoice::Later)
        } else if let Some(p) = filtered.filter(|_| !inline) {
            Msg::Filter(p, String::new())
        } else {
            Msg::CancelInline
        };
        self.update(msg)
    }

    pub(super) fn on_shortcut(&mut self, sc: Shortcut) -> Task<Msg> {
        let n = self.tabs.len();
        if let Some(v) = self.active_tab().and_then(|t| t.vnc.as_mut()) {
            v.release();
            // Le champ de recherche prend le clavier.
            v.focused &= !matches!(sc, Shortcut::Search | Shortcut::Find);
        }
        match sc {
            // Les fichiers ne se voient pas : ne rien y faire.
            Shortcut::Rename | Shortcut::Delete | Shortcut::Refresh | Shortcut::SelectAll | Shortcut::ListUp | Shortcut::ListDown | Shortcut::ListOpen
            | Shortcut::ListParent
                if self.screen_open() => {}
            Shortcut::ListUp | Shortcut::ListDown | Shortcut::ListOpen | Shortcut::ListParent => return self.list_key(sc),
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
                    let pane = t.files.last_pane;
                    *t.files.selection(pane).0 = t.files.shown(pane).into_iter().map(|e| e.name.clone()).collect();
                }
            }
            Shortcut::FocusNext => return iced::widget::operation::focus_next(),
            Shortcut::FocusPrev => return iced::widget::operation::focus_previous(),
            Shortcut::Escape => return self.escape(),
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
                // 1. « Fermer quand même ? » attend une réponse : seul Échap compte.
                if self.closing.is_some() {
                    return if is_escape(&key) { self.update(Msg::CloseConfirm(false)) } else { Task::none() };
                }
                // 2. Fiche d'une commande : on enregistre la touche pressée.
                if let Some(f) = self.snippet_form.as_mut().filter(|f| f.capturing) {
                    if is_escape(&key) {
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
                // 3. Échap ferme la recherche du terminal ou la case de saisie des
                // fichiers, même tapé dans leur champ (qui prend la touche).
                if is_escape(&key) && !self.screen_open()
                    && let Some(t) = self.active_tab() {
                        if t.find.is_some() {
                            return self.update(Msg::FindClose);
                        }
                        if captured && (t.files.rename.is_some() || t.files.new_dir.is_some() || t.files.chmod.is_some()) {
                            return self.update(Msg::CancelInline);
                        }
                    }
                // 4. Raccourci d'une commande favorite de la session affichée.
                if !self.screen_open() && self.snippet_confirm.is_none()
                    && let (Some(k), Some(t)) = (key_spec(&key, mods), self.active.and_then(|a| self.tabs.get(a)).filter(|t| t.vnc.is_none())) {
                        let hit = lucarne::snippets::for_session(&self.store.snippets, &t.session)
                            .into_iter()
                            .find(|x| lucarne::snippets::KeySpec::parse(&x.key).ok() == Some(k))
                            .map(|x| x.id);
                        if let Some(id) = hit {
                            return self.update(Msg::RunSnippet(id));
                        }
                    }
                // 5. Raccourcis de l'appli.
                if let Some(sc) = shortcut(&key, mods, captured) {
                    return self.on_shortcut(sc);
                }
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
