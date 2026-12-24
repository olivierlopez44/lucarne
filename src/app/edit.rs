//! « Modifier sur le PC » : copie locale ouverte dans un éditeur, renvoyée à chaque enregistrement.

use super::*;

/// Copies modifiées sur le PC mais pas (encore) arrivées sur la cible.
pub(super) fn unsent_edits(tab: &Tab) -> Vec<PathBuf> {
    let pending = |e: &&RemoteEdit| e.unsent || e.uploading || e.conflict.is_some() || file_stamp(&e.local) != e.stamp;
    tab.files.edits.iter().filter(pending).map(|e| e.local.clone()).collect()
}

/// Date de modification + taille, pour détecter un enregistrement.
fn file_stamp(p: &std::path::Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Ouvre un fichier dans l'éditeur choisi, sinon avec le programme par
/// défaut du système (Bloc-notes sous Windows si aucune association).
async fn open_in_editor(path: PathBuf, editor: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let editor = editor.trim();
        if !editor.is_empty() {
            return std::process::Command::new(editor).arg(&path).spawn().map(|_| ()).map_err(|e| format!("{editor} : {e}"));
        }
        // Un script ou un programme venu de la cible serait exécuté, pas édité.
        #[cfg(windows)]
        if local::runs_when_opened(&path) {
            return std::process::Command::new("notepad.exe").arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string());
        }
        #[cfg(not(windows))]
        if local::runs_when_opened(&path) {
            return Err("ce type de fichier s'exécuterait : choisis un éditeur dans ⚙ Préférences".into());
        }
        match opener::open(&path) {
            Ok(()) => Ok(()),
            #[cfg(windows)]
            Err(_) => std::process::Command::new("notepad.exe").arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string()),
            #[cfg(not(windows))]
            Err(e) => Err(e.to_string()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Chemin de « leur version » (celle de la cible) à côté de la copie du PC :
/// `config.ini` → `config.cible.ini`.
pub(super) fn theirs_path(local: &std::path::Path) -> PathBuf {
    let stem = local.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let name = match local.extension() {
        Some(ext) => format!("{stem}.cible.{}", ext.to_string_lossy()),
        None => format!("{stem}.cible"),
    };
    local.with_file_name(name)
}

/// Fichiers en édition modifiés sur le PC depuis le dernier passage : on
/// relève d'abord le MD5 de la cible (détection de conflit) avant de renvoyer.
pub(super) fn poll_edits(tab: &mut Tab) -> Vec<Task<Msg>> {
    let Some(r) = tab.files.remote() else { return vec![] };
    let sudo = sudo_for(tab);
    let id = tab.id;
    let mut tasks = vec![];
    for ed in &mut tab.files.edits {
        let now = file_stamp(&ed.local);
        if ed.uploading || ed.conflict.is_some() || now.is_none() || now == ed.stamp {
            continue;
        }
        ed.stamp = now;
        (ed.unsent, ed.abandon) = (true, false);
        ed.uploading = true;
        let (r, sudo, path, local) = (r.clone(), sudo.clone(), ed.remote_path.clone(), ed.local.clone());
        tasks.push(Task::perform(async move { r.md5(&path, &sudo).await }, move |m| Msg::EditChecked(id, local.clone(), m)));
    }
    tasks
}

/// Renvoie la copie du PC sur la cible.
fn send_edit(tab: &mut Tab, local: &std::path::Path) -> Task<Msg> {
    let remote = tab.files.remote();
    let Some(ed) = tab.files.edits.iter_mut().find(|e| e.local == local) else { return Task::none() };
    let Some(r) = remote else {
        // Coupure pendant la vérification : `poll_edits` reprendra à la reconnexion.
        (ed.uploading, ed.stamp) = (false, None);
        return Task::none();
    };
    ed.uploading = true;
    ed.conflict = None;
    let (id, local) = (tab.id, ed.local.clone());
    let dir = remote::parent(&ed.remote_path);
    let sudo = sudo_for(tab);
    Task::run(remote::upload(r, local.clone(), dir, sudo), move |x| match x {
        Transfer::Progress { .. } => Msg::Noop,
        other => Msg::EditTransfer(id, local.clone(), other),
    })
}

impl App {
    /// Fichiers de la cible modifiés sur le PC.
    pub(super) fn update_edit(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::EditRemote => {
                let copy = self.new_id();
                if let Some(t) = self.active_tab() {
                    let Some(r) = t.files.remote() else { return Task::none() };
                    let Some(e) = t.files.selected_entry().cloned() else {
                        t.files.status = "Sélectionne un seul fichier à modifier".into();
                        return Task::none();
                    };
                    if e.is_dir {
                        return Task::none();
                    }
                    if e.size > 20 * 1024 * 1024 {
                        t.files.status = "Erreur : fichier trop gros pour être modifié (> 20 Mo)".into();
                        return Task::none();
                    }
                    let remote_path = remote::join(&t.files.cwd, &e.name);
                    if let Some(ed) = t.files.edits.iter().find(|x| x.remote_path == remote_path) {
                        // Déjà en édition : on rouvre simplement l'éditeur.
                        let local = ed.local.clone();
                        let editor = self.store.prefs.editor.clone();
                        return Task::perform(open_in_editor(local, editor), Msg::EditOpened);
                    }
                    if t.files.transfer.is_some() {
                        t.files.status = "Un transfert est déjà en cours".into();
                        return Task::none();
                    }
                    let dir = local::work_dir().map(|d| d.join(format!("edition-{copy}")));
                    let dir = match dir.and_then(|d| std::fs::create_dir_all(&d).map(|_| d)) {
                        Ok(d) => d,
                        Err(err) => {
                            t.files.status = format!("Erreur : {err}");
                            return Task::none();
                        }
                    };
                    let local = dir.join(local::local_name(&e.name));
                    let id = t.id;
                    t.files.transfer = Some((format!("✎ {}", e.name), 0.0));
                    t.files.current_download = Some(Pending::EditOpen(e.name.clone()));
                    let (rp, lp) = (remote_path.clone(), local.clone());
                    let sudo = sudo_for(t);
                    return run_transfer(t, remote::download(r, remote_path, e.size, local, sudo), move |x| match x {
                        Transfer::Finished(res) => Msg::EditReady(id, rp.clone(), lp.clone(), res.map(|_| ())),
                        p => Msg::Transfer(id, p),
                    });
                }
            }
            Msg::EditReady(id, remote_path, local, res) => {
                let editor = self.store.prefs.editor.clone();
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let f = &mut self.tabs[i].files;
                f.transfer = None;
                f.current_download = None;
                if let Err(e) = res {
                    f.status = format!("Erreur : {e}");
                    return next_upload(&mut self.tabs[i]);
                }
                let (stamp, base_md5) = (file_stamp(&local), remote::md5_file(&local).ok());
                f.edits.push(RemoteEdit {
                    remote_path,
                    local: local.clone(),
                    stamp,
                    unsent: false,
                    abandon: false,
                    uploading: false,
                    saves: 0,
                    base_md5,
                    sent_md5: None,
                    conflict: None,
                });
                f.status = "Ouvert dans l'éditeur : chaque enregistrement est renvoyé sur la cible".into();
                return Task::batch([Task::perform(open_in_editor(local, editor), Msg::EditOpened), next_upload(&mut self.tabs[i])]);
            }
            Msg::EditOpened(res) => {
                if let Err(e) = res {
                    self.notify(format!("Erreur : impossible d'ouvrir : {e}"));
                }
            }
            Msg::EditTransfer(id, local, x) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                let Some(ed) = tab.files.edits.iter_mut().find(|e| e.local == local) else { return Task::none() };
                match x {
                    Transfer::Hashed(_, md5) => ed.sent_md5 = Some(md5),
                    Transfer::Finished(res) => {
                        ed.uploading = false;
                        let md5 = ed.sent_md5.take();
                        if res.is_ok() {
                            ed.unsent = false;
                            ed.saves += 1;
                            // La cible a maintenant notre version.
                            ed.base_md5 = md5.clone().or_else(|| remote::md5_file(&local).ok());
                        }
                        let name = ed.remote_path.rsplit('/').next().unwrap_or_default().to_string();
                        let it = history::Item {
                            when: chrono::Local::now().timestamp(),
                            session: tab.session.label(),
                            host: tab.session.host.clone(),
                            kind: "édition".into(),
                            name: name.clone(),
                            remote_path: ed.remote_path.clone(),
                            size: std::fs::metadata(&local).map(|m| m.len()).unwrap_or(0),
                            md5,
                            ok: res.is_ok(),
                            detail: res.clone().unwrap_or_else(|e| e),
                        };
                        tab.files.status = match res {
                            Ok(m) if m.contains('✓') => format!("{name} enregistré sur la cible · MD5 vérifié ✓"),
                            Ok(_) => format!("{name} enregistré sur la cible"),
                            Err(e) => format!("Erreur : {name} non enregistré sur la cible : {e}. Ta copie est gardée : enregistre-la de nouveau pour réessayer"),
                        };
                        let dir = tab.files.cwd.clone();
                        let task = list(tab, dir);
                        self.record(vec![it]);
                        return task;
                    }
                    Transfer::Denied(d) => {
                        ed.uploading = false;
                        tab.files.denied = Some((d, Pending::Edit(local)));
                    }
                    Transfer::SudoPassword => {
                        ed.uploading = false;
                        tab.sudo_pw = None;
                        tab.files.sudo_ask = Some(Pending::Edit(local));
                        if self.active == Some(i) {
                            return iced::widget::operation::focus(sudo_id());
                        }
                    }
                    Transfer::Progress { .. } => {}
                }
            }
            Msg::EditChecked(id, local, theirs) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                let Some(ed) = tab.files.edits.iter_mut().find(|e| e.local == local) else { return Task::none() };
                // MD5 inconnu (pas de md5sum, fichier supprimé…) : on envoie.
                if let (Some(base), Some(now)) = (&ed.base_md5, &theirs)
                    && base != now {
                        ed.uploading = false;
                        ed.conflict = theirs;
                        let name = ed.remote_path.rsplit('/').next().unwrap_or_default();
                        tab.files.status = format!("{name} a changé sur la cible depuis son ouverture : rien n'est envoyé, choisis quoi faire");
                        return Task::none();
                    }
                return send_edit(tab, &local);
            }
            Msg::EditConflict(local, choice) => {
                let Some(t) = self.active_tab() else { return Task::none() };
                let Some(ed) = t.files.edits.iter_mut().find(|e| e.local == local) else { return Task::none() };
                let (path, conflict) = (ed.remote_path.clone(), ed.conflict.clone());
                match choice {
                    EditChoice::Overwrite => return send_edit(t, &local),
                    EditChoice::Later => {
                        // Le prochain enregistrement redemandera.
                        ed.conflict = None;
                        t.files.status = "Copie du PC gardée, rien n'a été envoyé".into();
                    }
                    EditChoice::Theirs => {
                        let (Some(r), Some(md5)) = (t.files.remote(), conflict) else { return Task::none() };
                        let (id, theirs) = (t.id, theirs_path(&local));
                        let sudo = sudo_for(t);
                        let (l, th) = (local.clone(), theirs.clone());
                        return Task::run(remote::download(r, path, 0, theirs, sudo), move |x| match x {
                            Transfer::Finished(res) => Msg::EditTheirs(id, l.clone(), th.clone(), md5.clone(), res.map(|_| ())),
                            _ => Msg::Noop,
                        });
                    }
                }
            }
            Msg::EditTheirs(id, local, theirs, md5, res) => {
                let editor = self.store.prefs.editor.clone();
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let f = &mut self.tabs[i].files;
                let Some(ed) = f.edits.iter_mut().find(|e| e.local == local) else { return Task::none() };
                if let Err(e) = res {
                    f.status = format!("Erreur : leur version : {e}");
                    return Task::none();
                }
                // La copie du PC repose désormais sur leur version : le
                // prochain enregistrement l'écrasera sans redemander.
                ed.base_md5 = Some(md5);
                ed.conflict = None;
                let name = theirs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                f.status = format!(
                    "Leur version est ouverte ({name}) : reporte ce qu'il faut garder dans ta copie puis enregistre-la, elle sera envoyée"
                );
                return Task::perform(open_in_editor(theirs, editor), Msg::EditOpened);
            }
            Msg::EditStop(local) => {
                if let Some(t) = self.active_tab() {
                    let unsent = unsent_edits(t).contains(&local);
                    if let Some(ed) = t.files.edits.iter_mut().find(|e| e.local == local && unsent && !e.abandon) {
                        ed.abandon = true;
                        t.files.status = "Ta dernière modification n'est pas sur la cible : clique encore pour l'abandonner".into();
                        return Task::none();
                    }
                    t.files.edits.retain(|e| e.local != local);
                    let _ = std::fs::remove_file(&local);
                    let _ = std::fs::remove_file(theirs_path(&local));
                }
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
