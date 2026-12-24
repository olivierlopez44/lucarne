//! Écritures sur la cible (nouveau dossier, renommage, suppression, droits),
//! refus diagnostiqué et passage par sudo.

use super::*;

/// Mode d'écriture de l'onglet. Avec une session à mot de passe, on tente
/// d'abord ce mot de passe pour sudo (cas courant d'un compte admin).
pub(super) fn sudo_for(tab: &Tab) -> Sudo {
    sudo_for_parts(&tab.session, tab.sudo_now, &tab.sudo_pw, &tab.secret_mem)
}

pub(super) fn sudo_for_parts(s: &Session, now: bool, pw: &Option<String>, login: &str) -> Sudo {
    let password = pw
        .clone()
        .or_else(|| (s.auth == AuthMethod::Password && !login.is_empty()).then(|| login.to_string()));
    Sudo { enabled: s.use_sudo || now, password }
}

/// Action à rejouer quand le transfert en cours vient d'être refusé.
pub(super) fn failed_pending(tab: &mut Tab) -> Option<Pending> {
    tab.files.transfer = None;
    tab.files.transfer_task = None;
    if tab.files.take_sending().is_some() {
        return Some(Pending::Sync(true));
    }
    if let Some(p) = tab.files.current_download.take() {
        return Some(p);
    }
    let dir = tab.files.upload_dir.clone();
    let mut paths: Vec<_> = std::mem::take(&mut tab.files.current_upload).into_iter().map(|p| (dir.clone(), p)).collect();
    paths.extend(tab.files.queue.drain(..));
    (!paths.is_empty()).then_some(Pending::Upload(paths))
}

/// Lance (ou relance) une action d'écriture avec le mode d'écriture courant.
fn run_pending(tab: &mut Tab, p: Pending) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    let id = tab.id;
    let sudo = sudo_for(tab);
    match p {
        Pending::Upload(paths) => {
            let mut q: VecDeque<_> = paths.into();
            q.extend(tab.files.queue.drain(..));
            tab.files.queue = q;
            next_upload(tab)
        }
        Pending::Edit(local) => {
            // Le prochain tick renverra le fichier (avec le nouveau mode).
            if let Some(ed) = tab.files.edits.iter_mut().find(|e| e.local == local) {
                ed.stamp = None;
                ed.uploading = false;
            }
            Task::none()
        }
        Pending::Download(items) => start_downloads(tab, items),
        Pending::Sync(_) => start_compare(tab),
        Pending::EditOpen(name) => {
            tab.files.selected = vec![name];
            Task::done(Msg::EditRemote)
        }
        Pending::Mkdir(path) => {
            let p = Pending::Mkdir(path.clone());
            Task::perform(
                async move { r.mkdir(&path, &sudo).await.map(|_| format!("Dossier {path} créé")) },
                move |res| Msg::PrivDone(id, p.clone(), res),
            )
        }
        Pending::Rename(from, to) => {
            let p = Pending::Rename(from.clone(), to.clone());
            Task::perform(
                async move { r.rename(&from, &to, &sudo).await.map(|_| "Renommé".to_string()) },
                move |res| Msg::PrivDone(id, p.clone(), res),
            )
        }
        Pending::Chmod(paths, mode) => {
            let p = Pending::Chmod(paths.clone(), mode.clone());
            let label = format!("Droits {mode} appliqués ({} élément(s))", paths.len());
            Task::perform(
                async move { r.chmod(&paths, &mode, &sudo).await.map(|_| label) },
                move |res| Msg::PrivDone(id, p.clone(), res),
            )
        }
        Pending::Remove(paths) => {
            let p = Pending::Remove(paths.clone());
            let label = match paths.as_slice() {
                [one] => format!("{} supprimé", one.rsplit('/').next().unwrap_or(one)),
                _ => format!("{} éléments supprimés", paths.len()),
            };
            Task::perform(
                async move { r.remove_many(&paths, &sudo).await.map(|_| label) },
                move |res| Msg::PrivDone(id, p.clone(), res),
            )
        }
    }
}

impl App {
    /// Opérations sur la cible (dossier, renommage, suppression, droits) et sudo.
    pub(super) fn update_ops(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::ChmodStart => {
                if let Some(t) = self.active_tab() {
                    let first = t.files.entries.iter().find(|e| t.files.selected.contains(&e.name));
                    let mode = first.and_then(|e| e.mode).map(|m| format!("{:o}", m & 0o7777)).unwrap_or_else(|| "755".into());
                    t.files.chmod = Some(mode);
                    (t.files.new_dir, t.files.rename) = (None, None);
                    return iced::widget::operation::focus(inline_id());
                }
            }
            Msg::ChmodInput(v) => {
                if let Some(t) = self.active_tab() {
                    t.files.chmod = Some(v);
                }
            }
            Msg::ChmodOk => {
                if let Some(t) = self.active_tab() {
                    let Some(mode) = t.files.chmod.clone() else { return Task::none() };
                    if !remote::valid_mode(&mode) {
                        t.files.status = format!("Erreur : droits invalides « {mode} » (ex. 755, u+x, go-w)");
                        return Task::none();
                    }
                    t.files.chmod = None;
                    let paths: Vec<String> = t.files.selected.iter().map(|n| remote::join(&t.files.cwd, n)).collect();
                    if paths.is_empty() {
                        return Task::none();
                    }
                    return run_pending(t, Pending::Chmod(paths, mode.trim().to_string()));
                }
            }
            Msg::PrivDone(id, pending, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                match res {
                    Ok(m) => tab.files.status = m,
                    Err(OpError::Denied(d)) => {
                        tab.files.denied = Some((d, pending));
                        return Task::none();
                    }
                    Err(OpError::SudoPassword) => {
                        tab.sudo_pw = None;
                        tab.files.sudo_ask = Some(pending);
                        return iced::widget::operation::focus(sudo_id());
                    }
                    Err(OpError::Msg(e)) => tab.files.status = format!("Erreur : {e}"),
                }
                let dir = tab.files.cwd.clone();
                return list(tab, dir);
            }
            Msg::SudoOnce | Msg::SudoAlways => {
                let always = matches!(msg, Msg::SudoAlways);
                let Some(i) = self.active else { return Task::none() };
                let Some((_, pending)) = self.tabs[i].files.denied.take() else { return Task::none() };
                if always {
                    let sid = self.tabs[i].session.id;
                    self.tabs[i].session.use_sudo = true;
                    if let Some(s) = self.store.sessions.iter_mut().find(|s| s.id == sid) {
                        s.use_sudo = true;
                    }
                    self.save_store();
                } else {
                    self.tabs[i].sudo_now = true;
                }
                return run_pending(&mut self.tabs[i], pending);
            }
            Msg::DeniedCancel => {
                if let Some(t) = self.active_tab() {
                    t.files.denied = None;
                    t.files.status = "Écriture annulée".into();
                    return next_upload(t);
                }
            }
            Msg::SudoInput(v) => {
                if let Some(t) = self.active_tab() {
                    t.files.sudo_input = v;
                }
            }
            Msg::SudoSubmit => {
                if let Some(t) = self.active_tab() {
                    let Some(pending) = t.files.sudo_ask.take() else { return Task::none() };
                    t.sudo_pw = Some(std::mem::take(&mut t.files.sudo_input));
                    return run_pending(t, pending);
                }
            }
            Msg::SudoCancel => {
                if let Some(t) = self.active_tab() {
                    t.files.sudo_ask = None;
                    t.files.sudo_input.clear();
                    t.files.status = "Écriture annulée".into();
                    return next_upload(t);
                }
            }
            Msg::NewDirStart => {
                if let Some(t) = self.active_tab() {
                    t.files.new_dir = Some(String::new());
                    (t.files.rename, t.files.chmod) = (None, None);
                    return iced::widget::operation::focus(inline_id());
                }
            }
            Msg::NewDirName(n) => {
                if let Some(t) = self.active_tab() {
                    t.files.new_dir = Some(n);
                }
            }
            Msg::NewDirOk => {
                if let Some(t) = self.active_tab() {
                    let Some(name) = t.files.new_dir.take().filter(|n| !n.trim().is_empty()) else {
                        return Task::none();
                    };
                    let path = remote::join(&t.files.cwd, name.trim());
                    return run_pending(t, Pending::Mkdir(path));
                }
            }
            Msg::RenameStart => {
                if let Some(t) = self.active_tab() {
                    let f = &mut t.files;
                    f.rename = f.selected_entry().map(|e| (remote::join(&f.cwd, &e.name), e.name.clone()));
                    (f.new_dir, f.chmod) = (None, None);
                    return Task::batch([iced::widget::operation::focus(inline_id()), iced::widget::operation::select_all(inline_id())]);
                }
            }
            Msg::RenameName(n) => {
                if let Some((_, name)) = self.active_tab().and_then(|t| t.files.rename.as_mut()) {
                    *name = n;
                }
            }
            Msg::RenameOk => {
                if let Some(t) = self.active_tab() {
                    let Some((from, new)) = t.files.rename.take() else { return Task::none() };
                    let to = remote::join(&remote::parent(&from), new.trim());
                    if new.trim().is_empty() || to == from {
                        return Task::none();
                    }
                    return run_pending(t, Pending::Rename(from, to));
                }
            }
            Msg::DeleteAsk => {
                if let Some(t) = self.active_tab() {
                    t.files.confirm_delete = !t.files.selected.is_empty();
                }
            }
            Msg::DeleteConfirm => {
                if let Some(t) = self.active_tab() {
                    t.files.confirm_delete = false;
                    if t.files.remote().is_none() || t.files.selected.is_empty() {
                        return Task::none();
                    }
                    let names = std::mem::take(&mut t.files.selected);
                    let paths: Vec<String> = names.iter().map(|n| remote::join(&t.files.cwd, n)).collect();
                    return run_pending(t, Pending::Remove(paths));
                }
            }
            Msg::CancelInline => {
                if let Some(t) = self.active_tab() {
                    t.files.new_dir = None;
                    t.files.rename = None;
                    t.files.chmod = None;
                    t.files.confirm_delete = false;
                }
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
