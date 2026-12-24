//! Commandes favorites : écran de gestion, envoi, confirmation.

use super::*;

/// Fiche d'une commande favorite en cours de modification.
pub(crate) struct SnippetForm {
    pub(crate) s: lucarne::snippets::Snippet,
    pub(crate) content: iced::widget::text_editor::Content,
    pub(crate) error: Option<String>,
    /// « Appuie sur la touche voulue… »
    pub(crate) capturing: bool,
    pub(crate) confirm_delete: bool,
}

impl SnippetForm {
    pub(super) fn new(s: lucarne::snippets::Snippet) -> Self {
        let content = iced::widget::text_editor::Content::with_text(&s.command);
        Self { s, content, error: None, capturing: false, confirm_delete: false }
    }
}

pub(crate) fn snippet_name_id() -> iced::widget::Id {
    iced::widget::Id::new("snippet-name")
}

impl App {
    /// Recalcule, pour chaque terminal, les touches réservées aux commandes.
    fn refresh_pass_keys(&mut self) {
        for t in self.tabs.iter_mut() {
            let keys = pass_keys(&self.store.snippets, &t.session);
            if let Some(term) = t.term.as_mut() {
                term.handle(iced_term::Command::SetPassKeys(keys));
            }
        }
    }

    /// Envoie une commande favorite au terminal actif (et, en diffusion, aux
    /// onglets cochés), après avoir effacé `erase` caractères déjà tapés.
    pub(super) fn send_snippet(&mut self, id: u64, erase: usize) -> Task<Msg> {
        let Some(sn) = self.store.snippets.iter().find(|x| x.id == id).cloned() else { return Task::none() };
        let Some(a) = self.active else { return Task::none() };
        let mut bytes = vec![0x7f; erase];
        bytes.extend(sn.payload());
        let mut targets = vec![a];
        if self.broadcast && self.tabs[a].broadcast_on {
            for (i, t) in self.tabs.iter().enumerate() {
                if i != a && t.broadcast_on && matches!(t.files.conn, Conn::Ready(_)) {
                    targets.push(i);
                }
            }
        }
        let (mut sent, mut probes) = (0, vec![]);
        for i in targets {
            let t = &mut self.tabs[i];
            if let Some(term) = t.term.as_mut() {
                term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Write(bytes.clone())));
                t.line.reset();
                probes.push(cwd_after(t, &bytes));
                sent += 1;
            }
        }
        if sent == 0 {
            self.notify("Erreur : pas de terminal ouvert pour envoyer la commande".into());
        } else if sent > 1 {
            self.notify(format!("« {} » envoyé à {sent} cibles", sn.label()));
        }
        Task::batch(probes)
    }
}

impl App {
    /// Commandes favorites.
    pub(super) fn update_snippets(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::OpenSnippets(edit) => {
                self.close_screens();
                self.snippets_open = true;
                let pick = edit.and_then(|id| self.store.snippets.iter().find(|x| x.id == id)).or(self.store.snippets.first()).cloned();
                self.snippet_form = pick.map(SnippetForm::new);
            }
            Msg::CloseSnippets => self.close_screens(),
            Msg::NewSnippet => {
                // Pour toutes les sessions par défaut ; modifiable dans la fiche.
                let scope = lucarne::snippets::Scope::Toutes;
                if !self.snippets_open {
                    self.close_screens();
                    self.snippets_open = true;
                }
                let s = lucarne::snippets::Snippet { id: self.store.next_snippet_id(), scope, ..Default::default() };
                self.snippet_form = Some(SnippetForm::new(s));
                return iced::widget::operation::focus(snippet_name_id());
            }
            Msg::SnippetEdit(ed) => {
                let Some(f) = self.snippet_form.as_mut() else { return Task::none() };
                if !matches!(ed, SnippetEd::Delete) {
                    f.confirm_delete = false;
                }
                match ed {
                    SnippetEd::Name(v) => f.s.name = v,
                    SnippetEd::Command(a) => f.content.perform(a),
                    SnippetEd::Abbrev(v) => f.s.abbrev = v.trim().to_string(),
                    SnippetEd::Capture => {
                        f.capturing = !f.capturing;
                        f.error = None;
                    }
                    SnippetEd::ClearKey => {
                        f.s.key.clear();
                        f.capturing = false;
                    }
                    SnippetEd::Scope(sc) => f.s.scope = sc,
                    SnippetEd::Enter(v) => f.s.enter = v,
                    SnippetEd::Confirm(v) => f.s.confirm = v,
                    SnippetEd::Save => {
                        let mut s = f.s.clone();
                        s.command = f.content.text().trim_end_matches('\n').to_string();
                        if let Ok(k) = lucarne::snippets::KeySpec::parse(&s.key) {
                            s.key = k.to_string();
                        }
                        match s.validate(&self.store.snippets) {
                            Err(e) => f.error = Some(e),
                            Ok(()) => {
                                f.error = None;
                                f.s = s.clone();
                                match self.store.snippets.iter_mut().find(|x| x.id == s.id) {
                                    Some(x) => *x = s.clone(),
                                    None => self.store.snippets.push(s.clone()),
                                }
                                self.save_store();
                                self.refresh_pass_keys();
                                self.notify(format!("Commande « {} » enregistrée", s.label()));
                            }
                        }
                    }
                    SnippetEd::Delete => {
                        if !f.confirm_delete {
                            f.confirm_delete = true;
                        } else {
                            let id = f.s.id;
                            self.store.snippets.retain(|x| x.id != id);
                            self.save_store();
                            self.refresh_pass_keys();
                            self.snippet_form = self.store.snippets.first().cloned().map(SnippetForm::new);
                        }
                    }
                }
            }
            Msg::RunSnippet(id) => {
                let Some(sn) = self.store.snippets.iter().find(|x| x.id == id) else { return Task::none() };
                if sn.needs_confirm() {
                    self.snippet_confirm = Some((id, 0));
                    return self.unfocus();
                }
                return self.send_snippet(id, 0);
            }
            Msg::SnippetConfirm(ok) => {
                if let Some((id, erase)) = self.snippet_confirm.take() {
                    if ok {
                        return Task::batch([self.send_snippet(id, erase), self.focus_terminal()]);
                    }
                    // Annulé : on efface l'abréviation tapée pour ne rien laisser sur la ligne.
                    if erase > 0
                        && let Some(t) = self.active_tab().and_then(|t| t.term.as_mut()) {
                            t.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Write(vec![0x7f; erase])));
                        }
                }
                return self.focus_terminal();
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
