//! Transferts : envois (file d'attente), récupérations, glisser vers l'explorateur.

use super::*;

/// Éléments du dossier courant de la cible, à récupérer dans `dir` sur le PC.
fn picked(f: &Files, names: &[String], dir: &std::path::Path) -> Vec<PendingDownload> {
    let list: Vec<&Entry> = f.entries.iter().filter(|e| names.contains(&e.name)).collect();
    let locals = remote::local_paths(dir, list.iter().map(|e| (e.name.as_str(), e.is_dir)));
    list.into_iter()
        .zip(locals)
        .map(|(e, local)| PendingDownload {
            local,
            remote: remote::join(&f.cwd, &e.name),
            name: e.name.clone(),
            size: e.size,
            is_dir: e.is_dir,
        })
        .collect()
}

/// Récupère des éléments (dossiers compris), en demandant avant d'écraser.
fn download_all(tab: &mut Tab, all: Vec<PendingDownload>) -> Task<Msg> {
    if all.is_empty() {
        tab.files.status = "Rien à récupérer".into();
        return Task::none();
    }
    let conflicts: Vec<String> = all.iter().filter(|p| p.local.exists()).map(|p| p.name.clone()).collect();
    if !conflicts.is_empty() {
        tab.files.overwrite = Some(Overwrite { all, conflicts });
        return Task::none();
    }
    start_downloads(tab, all)
}

pub(super) fn start_downloads(tab: &mut Tab, items: Vec<PendingDownload>) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    if tab.files.transfer.is_some() {
        tab.files.status = "Un transfert est déjà en cours".into();
        return Task::none();
    }
    let id = tab.id;
    let label = match items.as_slice() {
        [one] if one.is_dir => format!("↓ {}/", one.name),
        [one] => format!("↓ {}", one.name),
        _ => format!("↓ {} éléments", items.len()),
    };
    tab.files.transfer = Some((label, 0.0));
    tab.files.current_download = Some(Pending::Download(items.clone()));
    let list: Vec<remote::Fetch> = items
        .into_iter()
        .map(|p| remote::Fetch { remote: p.remote, local: p.local, size: p.size, is_dir: p.is_dir })
        .collect();
    let sudo = sudo_for(tab);
    run_transfer(tab, remote::download_items(r, list, sudo), move |x| Msg::Transfer(id, x))
}

/// Lance le transfert de l'onglet, annulable en lâchant `transfer_task`
/// (bouton ✕, coupure, onglet fermé).
pub(super) fn run_transfer(
    tab: &mut Tab,
    stream: impl iced::futures::Stream<Item = Transfer> + Send + 'static,
    f: impl Fn(Transfer) -> Msg + Send + 'static,
) -> Task<Msg> {
    let (task, handle) = Task::run(stream, f).abortable();
    tab.files.transfer_task = Some(handle.abort_on_drop());
    task
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Envoie tout ce qui attend dans la file, en un seul lot (fichiers
/// envoyés en parallèle).
pub(super) fn next_upload(tab: &mut Tab) -> Task<Msg> {
    if tab.files.transfer.is_some() {
        return Task::none(); // un transfert à la fois, la file attend
    }
    let Some(r) = tab.files.remote() else { return Task::none() };
    let Some((dir, _)) = tab.files.queue.front().cloned() else { return Task::none() };
    // Un lot = même dossier de destination et noms distincts (deux envois du
    // même nom écriraient le même fichier en même temps).
    let mut paths: Vec<PathBuf> = vec![];
    while let Some((d, p)) = tab.files.queue.front() {
        if *d != dir || paths.iter().any(|x| file_name(x) == file_name(p)) {
            break;
        }
        paths.extend(tab.files.queue.pop_front().map(|(_, p)| p));
    }
    let label = match paths.as_slice() {
        [one] => format!("↑ {}", file_name(one)),
        _ => format!("↑ {} éléments", paths.len()),
    };
    tab.files.transfer = Some((label, 0.0));
    tab.files.current_upload = paths.clone();
    tab.files.upload_dir = dir.clone();
    tab.files.hashes.clear();
    let id = tab.id;
    let sudo = sudo_for(tab);
    run_transfer(tab, remote::upload_many(r, paths, dir, sudo), move |x| Msg::Transfer(id, x))
}

/// Compare le dossier affiché du PC à celui de la cible.
pub(super) fn start_compare(tab: &mut Tab) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    if tab.files.transfer.is_some() {
        tab.files.status = "Un transfert est déjà en cours".into();
        return Task::none();
    }
    let id = tab.id;
    let work = remote::compare(r, tab.files.local_dir.clone(), tab.files.cwd.clone(), sudo_for(tab));
    let (task, handle) = Task::perform(work, move |res| Msg::SyncReady(id, res)).abortable();
    tab.files.sync = Some(Sync::Comparing(handle.abort_on_drop()));
    task
}

/// Glisser un fichier de la cible vers l'explorateur : copie locale
/// temporaire, puis glisser natif du système.
pub(super) fn start_drag_out(tab: &mut Tab, names: Vec<String>) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    let picked: Vec<Entry> = tab.files.entries.iter().filter(|e| names.contains(&e.name)).cloned().collect();
    if picked.is_empty() {
        return Task::none();
    }
    if tab.files.transfer.is_some() {
        tab.files.status = "Un transfert est déjà en cours".into();
        return Task::none();
    }
    let dir = local::work_dir().map(|d| d.join(format!("glisser-{}", tab.id)));
    let dir = match dir.and_then(|d| std::fs::create_dir_all(&d).map(|_| d)) {
        Ok(d) => d,
        Err(err) => {
            tab.files.status = format!("Erreur : dossier temporaire : {err}");
            return Task::none();
        }
    };
    let locals = remote::local_paths(&dir, picked.iter().map(|e| (e.name.as_str(), e.is_dir)));
    let items: Vec<remote::Fetch> = picked
        .iter()
        .zip(locals)
        .map(|(e, local)| {
            // Copie d'un glisser précédent : on repart d'un dossier vide.
            if e.is_dir {
                let _ = std::fs::remove_dir_all(&local);
            }
            remote::Fetch { remote: remote::join(&tab.files.cwd, &e.name), local, size: e.size, is_dir: e.is_dir }
        })
        .collect();
    let targets: Vec<PathBuf> = items.iter().map(|i| i.local.clone()).collect();
    tab.files.drag_out = Some(DragOut { count: picked.len(), released: false });
    tab.files.transfer = Some((format!("⇢ {} élément(s)", picked.len()), 0.0));
    let id = tab.id;
    let sudo = sudo_for(tab);
    run_transfer(tab, remote::download_items(r, items, sudo), move |x| match x {
        Transfer::Finished(Ok(_)) => Msg::DragOutReady(id, Ok(targets.clone())),
        Transfer::Finished(Err(err)) => Msg::DragOutReady(id, Err(err)),
        progress => Msg::Transfer(id, progress),
    })
}

#[cfg(any(windows, target_os = "macos"))]
fn os_drag(paths: Vec<PathBuf>) -> Task<Msg> {
    const ICON: &[u8] = include_bytes!("../../assets/drag.png");
    window::latest()
        .and_then(move |id| {
            let paths = paths.clone();
            window::run(id, move |w| match w.window_handle() {
                Ok(h) => drag::start_drag(
                    &h,
                    drag::DragItem::Files(paths),
                    drag::Image::Raw(ICON.to_vec()),
                    |_, _| {},
                    drag::Options::default(),
                )
                .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            })
        })
        .map(Msg::DragOutDone)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn os_drag(paths: Vec<PathBuf>) -> Task<Msg> {
    Task::done(Msg::DragOutDone(Err(format!(
        "glisser vers le bureau disponible sous Windows et macOS ; {} fichier(s) copié(s) dans {}",
        paths.len(),
        paths.first().and_then(|p| p.parent()).map(|p| p.display().to_string()).unwrap_or_default()
    ))))
}

impl App {
    /// Envois et récupérations.
    pub(super) fn update_transfers(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::FileHovered => self.hovering_file = true,
            Msg::HoverLeft => self.hovering_file = false,
            Msg::FileDropped(path) => {
                self.hovering_file = false;
                return self.update(Msg::UploadPicked(None, vec![path]));
            }
            Msg::UploadPick => {
                let id = self.active_tab().map(|t| t.id);
                return Task::perform(rfd::AsyncFileDialog::new().set_title("Fichiers à envoyer sur la cible").pick_files(), move |v| {
                    v.map_or(Msg::Noop, |v| Msg::UploadPicked(id, v.iter().map(|h| h.path().to_path_buf()).collect()))
                });
            }
            Msg::UploadPicked(id, paths) => {
                let i = id.map_or(self.active, |id| self.tab_index(id));
                if let Some(t) = i.and_then(|i| self.tabs.get_mut(i)) {
                    if t.files.remote().is_none() {
                        t.files.status = "Erreur : pas connecté".into();
                        return Task::none();
                    }
                    let f = &mut t.files;
                    let exists = |p: &PathBuf| f.entries.iter().any(|e| e.name == file_name(p));
                    let (ask, go): (Vec<_>, Vec<_>) = paths.into_iter().partition(exists);
                    // Plusieurs fichiers lâchés arrivent un par un : on cumule.
                    for p in ask {
                        let item = (f.cwd.clone(), p);
                        if !f.upload_ask.contains(&item) {
                            f.upload_ask.push(item);
                        }
                    }
                    f.queue.extend(go.into_iter().map(|p| (f.cwd.clone(), p)));
                    return next_upload(t);
                }
            }
            Msg::Download => {
                if let Some(t) = self.active_tab() {
                    // Relevé maintenant : pendant le choix, on peut changer d'onglet ou de dossier.
                    let (id, items) = (t.id, picked(&t.files, &t.files.selected, std::path::Path::new("")));
                    match items.as_slice() {
                        [] => t.files.status = "Sélectionne un fichier ou un dossier".into(),
                        [one] if !one.is_dir => {
                            let one = one.clone();
                            let name = one.local.display().to_string();
                            return Task::perform(rfd::AsyncFileDialog::new().set_title("Enregistrer sur le PC").set_file_name(name).save_file(), move |h| {
                                h.map_or(Msg::Noop, |h| Msg::DownloadTo(id, PendingDownload { local: h.path().to_path_buf(), ..one.clone() }))
                            });
                        }
                        // Dossier(s) ou plusieurs éléments : on choisit où les ranger.
                        _ => {
                            return Task::perform(rfd::AsyncFileDialog::new().set_title("Dossier du PC où récupérer").pick_folder(), move |h| {
                                let into = |dir: &std::path::Path| items.iter().map(|p| PendingDownload { local: dir.join(&p.local), ..p.clone() }).collect();
                                h.map_or(Msg::Noop, |h| Msg::DownloadToDir(id, into(h.path())))
                            });
                        }
                    }
                }
            }
            Msg::DownloadTo(id, item) => {
                if let Some(i) = self.tab_index(id) {
                    return start_downloads(&mut self.tabs[i], vec![item]);
                }
            }
            Msg::DownloadToDir(id, items) => {
                if let Some(i) = self.tab_index(id) {
                    return download_all(&mut self.tabs[i], items);
                }
            }
            Msg::Transfer(id, tr) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                // Glisser vers l'Explorateur : le bouton est relâché depuis
                // longtemps quand on aurait répondu à la question sudo.
                if matches!(tr, Transfer::Denied(_) | Transfer::SudoPassword) && tab.files.drag_out.take().is_some() {
                    tab.files.transfer = None;
                    tab.files.transfer_task = None;
                    tab.files.status = "Erreur : lecture refusée. Passe par « Récupérer », qui propose sudo".into();
                    return next_upload(tab);
                }
                match tr {
                    Transfer::Progress { done, total } => {
                        if let Some((label, p)) = tab.files.transfer.as_mut() {
                            *p = if total == 0 { 1.0 } else { done as f32 / total as f32 };
                            let now = Instant::now();
                            let same = tab.files.rate.as_mut().is_some_and(|r| r.label == *label && r.feed(done, total, now));
                            if !same {
                                let mut r = lucarne::rate::Rate::new(label, now);
                                r.feed(done, total, now);
                                tab.files.rate = Some(r);
                            }
                        }
                    }
                    Transfer::Denied(d) => {
                        let p = failed_pending(tab);
                        tab.files.denied = p.map(|p| (d, p));
                    }
                    Transfer::SudoPassword => {
                        tab.sudo_pw = None;
                        tab.files.sudo_ask = failed_pending(tab);
                        if self.active == Some(i) {
                            return iced::widget::operation::focus(sudo_id());
                        }
                    }
                    Transfer::Hashed(path, md5) => tab.files.hashes.push((path, md5)),
                    Transfer::Finished(res) => {
                        // Vitesse moyenne ajoutée au message (et à l'historique).
                        let avg = tab.files.rate.take().and_then(|r| r.average(Instant::now()));
                        let res = match (res, avg) {
                            (Ok(m), Some(v)) => Ok(format!("{m} · {}", lucarne::rate::fmt_speed(v))),
                            (r, _) => r,
                        };
                        let was_upload = tab.files.transfer.as_ref().is_some_and(|(l, _)| l.starts_with('↑'));
                        let was_download = tab.files.transfer.as_ref().is_some_and(|(l, _)| l.starts_with('↓'));
                        // Historique : un élément par fichier envoyé (avec MD5) ou récupéré.
                        let (ok, detail) = match &res {
                            Ok(m) => (true, m.clone()),
                            Err(e) => (false, e.clone()),
                        };
                        let sudo = sudo_for(tab).enabled;
                        let f = &mut tab.files;
                        let mut items = vec![];
                        if was_upload {
                            for p in std::mem::take(&mut f.current_upload) {
                                let name = file_name(&p);
                                let size = std::fs::metadata(&p).map(|m| if m.is_dir() { 0 } else { m.len() }).unwrap_or(0);
                                let md5 = f.hashes.iter().find(|(h, _)| *h == p).map(|(_, m)| m.clone());
                                items.push(("envoi", remote::join(&f.upload_dir, &name), name, size, md5));
                            }
                        }
                        if let (true, Some(Pending::Download(list))) = (was_download, &f.current_download) {
                            for d in list {
                                items.push(("récupération", d.remote.clone(), d.name.clone(), d.size, None));
                            }
                        }
                        if let Some(p) = f.take_sending() {
                            items.push(("synchronisation", p.remote.clone(), file_name(&p.local), p.size(), None));
                        }
                        f.current_upload.clear();
                        f.current_download = None;
                        f.hashes.clear();
                        // Lot interrompu : les fichiers dont le MD5 est connu sont déjà en
                        // place (avec sudo, ils attendaient dans /tmp : rien ne l'est).
                        let in_place = |md5: &Option<String>| ok || (md5.is_some() && !sudo);
                        let sent = items.iter().filter(|i| in_place(&i.4)).count();
                        let res = match res {
                            Err(e) if sent > 0 => Err(format!("{e} · {sent} envoyé(s) sur {}", items.len())),
                            r => r,
                        };
                        let items: Vec<history::Item> = items
                            .into_iter()
                            .map(|(kind, remote_path, name, size, md5)| history::Item {
                                when: chrono::Local::now().timestamp(),
                                session: tab.session.label(),
                                host: tab.session.host.clone(),
                                kind: kind.into(),
                                remote_path,
                                name,
                                size,
                                ok: in_place(&md5),
                                detail: if in_place(&md5) && !ok { "envoyé avant l'échec du lot".into() } else { detail.clone() },
                                md5,
                            })
                            .collect();
                        tab.files.transfer = None;
                        tab.files.status = match res {
                            Ok(m) => m,
                            Err(e) => format!("Erreur : {e}"),
                        };
                        let refresh = if was_download {
                            let dir = tab.files.local_dir.clone();
                            list_local(tab, dir)
                        } else if was_upload && tab.files.queue.is_empty() {
                            let dir = tab.files.cwd.clone();
                            list(tab, dir)
                        } else {
                            Task::none()
                        };
                        // Des envois ont pu être demandés pendant n'importe quel transfert.
                        let next = next_upload(tab);
                        self.record(items);
                        return Task::batch([refresh, next]);
                    }
                }
            }
            Msg::DownloadInto(names) => {
                if let Some(t) = self.active_tab() {
                    let items = picked(&t.files, &names, &t.files.local_dir);
                    return download_all(t, items);
                }
            }
            Msg::OverwriteAll => {
                if let Some(t) = self.active_tab()
                    && let Some(o) = t.files.overwrite.take() {
                        return start_downloads(t, o.all);
                    }
            }
            Msg::OverwriteSkip => {
                if let Some(t) = self.active_tab()
                    && let Some(o) = t.files.overwrite.take() {
                        let rest: Vec<PendingDownload> =
                            o.all.into_iter().filter(|p| !o.conflicts.contains(&p.name)).collect();
                        if rest.is_empty() {
                            t.files.status = "Rien à récupérer".into();
                            return Task::none();
                        }
                        return start_downloads(t, rest);
                    }
            }
            Msg::OverwriteCancel => {
                if let Some(t) = self.active_tab() {
                    t.files.overwrite = None;
                }
            }
            Msg::UploadReplace(yes) => {
                if let Some(t) = self.active_tab() {
                    let ask = std::mem::take(&mut t.files.upload_ask);
                    if yes {
                        t.files.queue.extend(ask);
                        return next_upload(t);
                    }
                }
            }
            Msg::TransferCancel => {
                if let Some(t) = self.active_tab().filter(|t| t.files.transfer.is_some()) {
                    let f = &mut t.files;
                    let upload = !f.current_upload.is_empty() || f.take_sending().is_some();
                    f.transfer_task = None;
                    f.transfer = None;
                    f.rate = None;
                    f.queue.clear();
                    f.current_upload.clear();
                    f.current_download = None;
                    f.drag_out = None;
                    f.status = "Transfert annulé : les fichiers déjà passés restent en place".into();
                    if upload {
                        let dir = f.cwd.clone();
                        return list(t, dir);
                    }
                    let dir = t.files.local_dir.clone();
                    return list_local(t, dir);
                }
            }
            Msg::SyncCompare => {
                if let Some(t) = self.active_tab() {
                    return start_compare(t);
                }
            }
            Msg::SyncReady(id, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let f = &mut self.tabs[i].files;
                // Annulée entre-temps.
                if !matches!(f.sync, Some(Sync::Comparing(_))) {
                    return Task::none();
                }
                f.sync = None;
                match res {
                    Ok(p) if p.is_empty() => f.status = format!("Déjà à jour : {} fichier(s) identique(s)", p.same),
                    Ok(p) => f.sync = Some(Sync::Ready(p)),
                    Err(OpError::Denied(d)) => f.denied = Some((d, Pending::Sync(false))),
                    Err(OpError::SudoPassword) => {
                        f.sudo_ask = Some(Pending::Sync(false));
                        self.tabs[i].sudo_pw = None;
                        if self.active == Some(i) {
                            return iced::widget::operation::focus(sudo_id());
                        }
                    }
                    Err(OpError::Msg(e)) => f.status = format!("Erreur : comparaison : {e}"),
                }
            }
            Msg::SyncSend => {
                if let Some(t) = self.active_tab() {
                    let Some(r) = t.files.remote() else { return Task::none() };
                    if t.files.transfer.is_some() {
                        t.files.status = "Un transfert est déjà en cours".into();
                        return Task::none();
                    }
                    let Some(Sync::Ready(p)) = t.files.sync.take_if(|s| matches!(s, Sync::Ready(_))) else { return Task::none() };
                    t.files.transfer = Some((format!("↑ {} fichier(s)", p.changes.len()), 0.0));
                    let (id, sudo) = (t.id, sudo_for(t));
                    let work = remote::send_changes(r, p.clone(), sudo);
                    t.files.sync = Some(Sync::Sending(p));
                    return run_transfer(t, work, move |x| Msg::Transfer(id, x));
                }
            }
            Msg::SyncCancel => {
                if let Some(t) = self.active_tab() {
                    t.files.sync = None;
                }
            }
            Msg::DragOutReady(id, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let f = &mut self.tabs[i].files;
                let Some(d) = f.drag_out.take() else { return Task::none() };
                f.transfer = None;
                let next = next_upload(&mut self.tabs[i]);
                let f = &mut self.tabs[i].files;
                match res {
                    Ok(paths) if !d.released => return Task::batch([os_drag(paths), next]),
                    Ok(paths) => {
                        f.status = format!(
                            "{} fichier(s) prêt(s), mais le bouton a été relâché trop tôt. Copie dans {}",
                            d.count,
                            paths.first().and_then(|p| p.parent()).map(|p| p.display().to_string()).unwrap_or_default()
                        )
                    }
                    Err(e) => f.status = format!("Erreur : {e}"),
                }
                return next;
            }
            Msg::DragOutDone(res) => {
                if let Some(t) = self.active_tab() {
                    t.files.status = match res {
                        Ok(()) => "Glisser terminé".into(),
                        Err(e) => format!("Erreur : glisser : {e}"),
                    };
                }
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
