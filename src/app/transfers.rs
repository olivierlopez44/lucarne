//! Transferts : la liste (envois, récupérations, synchronisation, copies pour
//! l'éditeur ou l'explorateur), plusieurs à la fois.

use super::*;
use std::collections::HashSet;
use std::path::Path;

/// Transferts en cours en même temps ; les autres attendent leur tour. Limité
/// par les canaux que la cible accepte (voir `STREAMS` dans `remote::transfer`).
const MAX_RUNNING: usize = 3;

/// Ce que fait un transfert de la liste.
pub(crate) enum Work {
    /// Éléments du PC vers le dossier `dir` de la cible.
    Upload { dir: String, paths: Vec<PathBuf> },
    /// Fichiers de la cible d'un autre onglet vers le dossier `dir` de celle-ci.
    /// `sizes` : dans l'ordre des chemins, vide avant le départ.
    Copy { dir: String, from: remote::Origin, sizes: Vec<u64> },
    Download(Vec<PendingDownload>),
    Sync(remote::Plan),
    /// « Modifier sur le PC » : copie à ouvrir dans l'éditeur.
    Edit { remote: String, local: PathBuf, size: u64 },
    /// Glisser vers l'explorateur : copie temporaire, puis glisser du système.
    DragOut { items: Vec<PendingDownload>, released: bool },
}

impl Work {
    pub(crate) fn label(&self) -> String {
        match self {
            Work::Upload { paths, .. } => match paths.as_slice() {
                [one] => format!("↑ {}", file_name(one)),
                many => format!("↑ {} éléments", many.len()),
            },
            Work::Copy { from, .. } => match from.paths.as_slice() {
                [one] => format!("→ {}", remote::base_name(one)),
                many => format!("→ {} fichiers", many.len()),
            },
            Work::Download(items) => match items.as_slice() {
                [one] if one.is_dir => format!("↓ {}/", one.name),
                [one] => format!("↓ {}", one.name),
                many => format!("↓ {} éléments", many.len()),
            },
            Work::Sync(p) => format!("↑ {} fichier(s)", p.changes.len()),
            Work::Edit { remote, .. } => format!("✎ {}", remote.rsplit('/').next().unwrap_or_default()),
            Work::DragOut { items, .. } => format!("⇢ {} élément(s)", items.len()),
        }
    }

    /// Chemins lus ou écrits, des deux côtés.
    fn touches(&self) -> HashSet<String> {
        match self {
            Work::Upload { dir, paths } => paths.iter().flat_map(|p| [on_pc(p), on_target(&remote::join(dir, &file_name(p)))]).collect(),
            Work::Copy { dir, from, .. } => from.paths.iter().map(|p| on_target(&remote::join(dir, remote::base_name(p)))).collect(),
            Work::Download(items) | Work::DragOut { items, .. } => items.iter().flat_map(|d| [on_pc(&d.local), on_target(&d.remote)]).collect(),
            Work::Sync(p) => HashSet::from([on_pc(&p.local), on_target(&p.remote)]),
            Work::Edit { remote, local, .. } => HashSet::from([on_pc(local), on_target(remote)]),
        }
    }
}

fn on_target(path: &str) -> String {
    format!("cible:{}", path.trim_end_matches('/'))
}

fn on_pc(path: &Path) -> String {
    let p = path.to_string_lossy();
    // Windows ignore la casse : `README` et `readme` sont le même fichier.
    let p = if cfg!(windows) { p.replace('\\', "/").to_lowercase() } else { p.into_owned() };
    format!("pc:{}", p.trim_end_matches('/'))
}

/// Un chemin de l'un est-il aussi dans l'autre, ou dans un de ses dossiers ?
fn overlap(a: &HashSet<String>, b: &HashSet<String>) -> bool {
    let under = |x: &HashSet<String>, y: &HashSet<String>| x.iter().any(|p| p.match_indices('/').map(|(i, _)| &p[..i]).chain([p.as_str()]).any(|q| y.contains(q)));
    under(a, b) || under(b, a)
}

/// Un transfert de la liste, en cours ou en attente.
pub(crate) struct Job {
    pub(crate) id: u64,
    pub(crate) work: Work,
    touches: HashSet<String>,
    /// `None` : en attente.
    pub(crate) run: Option<Run>,
}

impl Job {
    pub(crate) fn new(work: Work) -> Self {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self { id: N.fetch_add(1, std::sync::atomic::Ordering::Relaxed), touches: work.touches(), work, run: None }
    }
}

/// Transfert en cours.
pub(crate) struct Run {
    /// La lâcher annule le transfert.
    _task: iced::task::Handle,
    /// De 0 à 1.
    pub(crate) progress: f32,
    /// Vitesse et temps restant.
    pub(crate) rate: lucarne::rate::Rate,
    /// MD5 des fichiers déjà envoyés (pour l'historique).
    hashes: Vec<(PathBuf, String)>,
    /// Passe par sudo.
    sudo: bool,
}

impl Run {
    pub(super) fn new(task: iced::task::Handle, sudo: bool) -> Self {
        Self { _task: task, progress: 0.0, rate: lucarne::rate::Rate::new(Instant::now()), hashes: vec![], sudo }
    }
}

/// Éléments du dossier courant de la cible, à récupérer dans `dir` sur le PC.
fn picked(f: &Files, names: &[String], dir: &Path) -> Vec<PendingDownload> {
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
    add_job(tab, Work::Download(all))
}

/// Ajoute un transfert à la liste ; il démarre s'il y a de la place.
pub(super) fn add_job(tab: &mut Tab, work: Work) -> Task<Msg> {
    if tab.files.remote().is_none() {
        tab.files.status = "Erreur : pas connecté".into();
        return Task::none();
    }
    tab.files.jobs.push(Job::new(work));
    start_jobs(tab)
}

/// Démarre les transferts en attente, dans l'ordre de la liste. Deux
/// transferts qui touchent au même fichier passent l'un après l'autre.
pub(super) fn start_jobs(tab: &mut Tab) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    // La réponse à une question sudo vaut aussi pour ceux qui attendent.
    if tab.files.denied.is_some() || tab.files.sudo_ask.is_some() {
        return Task::none();
    }
    let (tab_id, sudo) = (tab.id, sudo_for(tab));
    let jobs = &mut tab.files.jobs;
    let mut tasks = vec![];
    for i in 0..jobs.len() {
        if jobs.iter().filter(|j| j.run.is_some()).count() >= MAX_RUNNING {
            break;
        }
        let (before, rest) = jobs.split_at_mut(i);
        let job = &mut rest[0];
        if job.run.is_some() || before.iter().any(|b| overlap(&b.touches, &job.touches)) {
            continue;
        }
        let id = job.id;
        let msg = move |x| Msg::Transfer(tab_id, id, x);
        let task = match &job.work {
            Work::Upload { dir, paths } => Task::run(remote::upload_many(r.clone(), paths.clone(), dir.clone(), sudo.clone()), msg),
            Work::Copy { dir, from, .. } => Task::run(remote::copy_between(r.clone(), from.clone(), dir.clone(), sudo.clone()), msg),
            Work::Sync(p) => Task::run(remote::send_changes(r.clone(), p.clone(), sudo.clone()), msg),
            Work::Edit { remote, local, size } => Task::run(remote::download(r.clone(), remote.clone(), *size, local.clone(), sudo.clone()), msg),
            Work::Download(items) | Work::DragOut { items, .. } => {
                let list = items.iter().map(|p| remote::Fetch { remote: p.remote.clone(), local: p.local.clone(), size: p.size, is_dir: p.is_dir }).collect();
                Task::run(remote::download_items(r.clone(), list, sudo.clone()), msg)
            }
        };
        let (task, handle) = task.abortable();
        job.run = Some(Run::new(handle.abort_on_drop(), sudo.enabled));
        tasks.push(task);
    }
    Task::batch(tasks)
}

/// Ajoute des envois (dossier de la cible, élément du PC) à la liste, sans la
/// démarrer. Un lot = même dossier de destination et noms distincts.
fn queue_uploads(tab: &mut Tab, items: impl IntoIterator<Item = (String, PathBuf)>) {
    for (dir, path) in items {
        let dest = on_target(&remote::join(&dir, &file_name(&path)));
        match tab.files.jobs.last_mut() {
            Some(Job { run: None, work: Work::Upload { dir: d, paths }, touches, .. }) if *d == dir && !touches.contains(&dest) => {
                touches.extend([dest, on_pc(&path)]);
                paths.push(path);
            }
            _ => tab.files.jobs.push(Job::new(Work::Upload { dir, paths: vec![path] })),
        }
    }
}

/// Éléments du PC à envoyer dans le dossier affiché de la cible ; on demande
/// d'abord pour ceux qui en remplaceraient un.
fn pick_uploads(tab: &mut Tab, paths: Vec<PathBuf>) {
    if tab.files.remote().is_none() {
        tab.files.status = "Erreur : pas connecté".into();
        return;
    }
    let f = &mut tab.files;
    let exists = |p: &PathBuf| f.entries.iter().any(|e| e.name == file_name(p));
    let (ask, go): (Vec<_>, Vec<_>) = paths.into_iter().partition(exists);
    // Plusieurs fichiers lâchés arrivent un par un : on cumule.
    for p in ask {
        let item = (f.cwd.clone(), p);
        if !f.upload_ask.contains(&item) {
            f.upload_ask.push(item);
        }
    }
    let cwd = f.cwd.clone();
    queue_uploads(tab, go.into_iter().map(|p| (cwd.clone(), p)));
}

/// Fichiers d'un autre onglet à copier dans le dossier affiché de la cible ; on
/// demande d'abord pour ceux qui en remplaceraient un.
fn pick_copy(tab: &mut Tab, from: remote::Origin) {
    let f = &mut tab.files;
    if f.remote().is_none() {
        f.status = "Erreur : pas connecté".into();
        return;
    }
    let exists = |p: &String| f.entries.iter().any(|e| e.name == remote::base_name(p));
    let (ask, go): (Vec<_>, Vec<_>) = from.paths.iter().cloned().partition(exists);
    let work = |paths: Vec<String>| (!paths.is_empty()).then(|| Work::Copy { dir: f.cwd.clone(), from: remote::Origin { paths, ..from.clone() }, sizes: vec![] });
    f.jobs.extend(work(go).map(Job::new));
    f.copy_ask.extend(work(ask));
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Lignes d'historique d'un transfert fini, en échec, annulé ou coupé : une
/// par élément envoyé (avec MD5) ou récupéré. Rien s'il n'avait pas commencé.
pub(super) fn history_items(session: &Session, job: &Job, ok: bool, detail: &str) -> Vec<history::Item> {
    let Some(run) = &job.run else { return vec![] };
    let items: Vec<(&str, String, String, u64, Option<String>)> = match &job.work {
        Work::Upload { dir, paths } => paths
            .iter()
            .map(|p| {
                let name = file_name(p);
                let size = std::fs::metadata(p).map(|m| if m.is_dir() { 0 } else { m.len() }).unwrap_or(0);
                let md5 = run.hashes.iter().find(|(h, _)| h == p).map(|(_, m)| m.clone());
                ("envoi", remote::join(dir, &name), name, size, md5)
            })
            .collect(),
        Work::Copy { dir, from, sizes } => from
            .paths
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let name = remote::base_name(p);
                let md5 = run.hashes.iter().find(|(h, _)| h == Path::new(p)).map(|(_, m)| m.clone());
                ("envoi", remote::join(dir, name), name.to_string(), sizes.get(i).copied().unwrap_or(0), md5)
            })
            .collect(),
        Work::Download(list) => list.iter().map(|d| ("récupération", d.remote.clone(), d.name.clone(), d.size, None)).collect(),
        Work::Sync(p) => vec![("synchronisation", p.remote.clone(), file_name(&p.local), p.size(), None)],
        Work::Edit { .. } | Work::DragOut { .. } => vec![],
    };
    // Lot interrompu : les fichiers dont le MD5 est connu sont déjà en
    // place (avec sudo, ils attendaient dans /tmp : rien ne l'est).
    let in_place = |md5: &Option<String>| ok || (md5.is_some() && !run.sudo);
    items
        .into_iter()
        .map(|(kind, remote_path, name, size, md5)| history::Item {
            when: chrono::Local::now().timestamp(),
            session: session.label(),
            host: session.host.clone(),
            kind: kind.into(),
            remote_path,
            name,
            size,
            ok: in_place(&md5),
            detail: if in_place(&md5) && !ok { "envoyé avant l'arrêt du lot".into() } else { detail.into() },
            md5,
        })
        .collect()
}

/// Relit les dossiers affichés où ce transfert a pu écrire.
fn refresh_after(tab: &mut Tab, job: &Job) -> Task<Msg> {
    let shows = |dir: String| overlap(&job.touches, &HashSet::from([dir]));
    match job.work {
        Work::Upload { .. } | Work::Copy { .. } | Work::Sync(_) if shows(on_target(&tab.files.cwd)) => {
            let dir = tab.files.cwd.clone();
            list(tab, dir)
        }
        Work::Download(_) if shows(on_pc(&tab.files.local_dir)) => {
            let dir = tab.files.local_dir.clone();
            list_local(tab, dir)
        }
        _ => Task::none(),
    }
}

/// Retire de la liste le transfert refusé auquel on renonce, et les envois en
/// attente vers le même dossier : ils seraient refusés aussi.
pub(super) fn drop_refused(tab: &mut Tab, p: Option<Pending>) {
    let Some(Pending::Job(id)) = p else { return };
    let jobs = &mut tab.files.jobs;
    let dest = |j: &Job| if let Work::Upload { dir, .. } | Work::Copy { dir, .. } = &j.work { Some(dir.clone()) } else { None };
    let same = jobs.iter().find(|j| j.id == id).and_then(dest);
    jobs.retain(|j| j.id != id && !(j.run.is_none() && same.is_some() && dest(j) == same));
}

/// Compare le dossier affiché du PC à celui de la cible.
pub(super) fn start_compare(tab: &mut Tab) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    // Un fichier à moitié arrivé passerait pour un fichier à envoyer.
    if !tab.files.jobs.is_empty() {
        tab.files.status = "Attends la fin des transferts pour comparer".into();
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
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    if tab.files.remote().is_none() {
        return Task::none();
    }
    // Un dossier par glisser : le précédent est peut-être encore en train d'être lu.
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = local::work_dir().map(|d| d.join(format!("glisser-{n}")));
    let dir = match dir.and_then(|d| std::fs::create_dir_all(&d).map(|_| d)) {
        Ok(d) => d,
        Err(err) => {
            tab.files.status = format!("Erreur : dossier temporaire : {err}");
            return Task::none();
        }
    };
    let items = picked(&tab.files, &names, &dir);
    if items.is_empty() {
        return Task::none();
    }
    add_job(tab, Work::DragOut { items, released: false })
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
    /// Un transfert de l'onglet `i` est arrivé au bout.
    fn transfer_done(&mut self, i: usize, job: Job, res: Result<String, String>) -> Task<Msg> {
        let tab = &mut self.tabs[i];
        // Vitesse moyenne ajoutée au message (et à l'historique).
        let avg = job.run.as_ref().and_then(|r| r.rate.average(Instant::now()));
        let after = match job.work {
            Work::Edit { remote, local, .. } => self.edit_ready(i, remote, local, res.map(|_| ())),
            Work::DragOut { items, released } => {
                let paths: Vec<PathBuf> = items.into_iter().map(|d| d.local).collect();
                match res {
                    Ok(_) if !released => os_drag(paths),
                    Ok(_) => {
                        tab.files.status = format!(
                            "{} fichier(s) prêt(s), mais le bouton a été relâché trop tôt. Copie dans {}",
                            paths.len(),
                            paths.first().and_then(|p| p.parent()).map(|p| p.display().to_string()).unwrap_or_default()
                        );
                        Task::none()
                    }
                    Err(e) => {
                        tab.files.status = format!("Erreur : {e}");
                        Task::none()
                    }
                }
            }
            _ => {
                let res = match (res, avg) {
                    (Ok(m), Some(v)) => Ok(format!("{m} · {}", lucarne::rate::fmt_speed(v))),
                    (r, _) => r,
                };
                let (Ok(detail) | Err(detail)) = &res;
                let items = history_items(&tab.session, &job, res.is_ok(), detail);
                let sent = items.iter().filter(|i| i.ok).count();
                tab.files.status = match res {
                    Ok(m) => m,
                    Err(e) if sent > 0 => format!("Erreur : {e} · {sent} envoyé(s) sur {}", items.len()),
                    Err(e) => format!("Erreur : {e}"),
                };
                let refresh = refresh_after(tab, &job);
                self.record(items);
                refresh
            }
        };
        Task::batch([after, start_jobs(&mut self.tabs[i])])
    }

    /// Envois et récupérations.
    pub(super) fn update_transfers(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::FileHovered => self.hovering_file = true,
            Msg::HoverLeft => self.hovering_file = false,
            Msg::FileDropped(path) => {
                self.hovering_file = false;
                if let Some(t) = self.active_tab() {
                    pick_uploads(t, vec![path]);
                    // Plusieurs fichiers lâchés arrivent un par un : on les laisse se réunir en un lot.
                    let id = t.id;
                    return Task::perform(async { tokio::time::sleep(Duration::from_millis(50)).await }, move |()| Msg::StartJobs(id));
                }
            }
            Msg::StartJobs(id) => {
                if let Some(i) = self.tab_index(id) {
                    return start_jobs(&mut self.tabs[i]);
                }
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
                    pick_uploads(t, paths);
                    return start_jobs(t);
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
                    return add_job(&mut self.tabs[i], Work::Download(vec![item]));
                }
            }
            Msg::DownloadToDir(id, items) => {
                if let Some(i) = self.tab_index(id) {
                    return download_all(&mut self.tabs[i], items);
                }
            }
            Msg::Transfer(id, job, tr) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                let elevated = sudo_for(tab).enabled;
                let f = &mut tab.files;
                // Annulé entre-temps : ce message est périmé.
                let Some(k) = f.jobs.iter().position(|j| j.id == job && j.run.is_some()) else { return Task::none() };
                let dragging = matches!(f.jobs[k].work, Work::DragOut { .. });
                let Some(run) = f.jobs[k].run.as_mut() else { return Task::none() };
                match tr {
                    Transfer::Progress { done, total } => {
                        run.progress = if total == 0 { 1.0 } else { done as f32 / total as f32 };
                        let now = Instant::now();
                        // Compteur qui recule : le fichier est repris à zéro.
                        if !run.rate.feed(done, total, now) {
                            run.rate = lucarne::rate::Rate::new(now);
                            run.rate.feed(done, total, now);
                        }
                    }
                    Transfer::Hashed(path, md5) => run.hashes.push((path, md5)),
                    Transfer::Sizes(v) => {
                        if let Work::Copy { sizes, .. } = &mut f.jobs[k].work {
                            *sizes = v;
                        }
                    }
                    Transfer::Finished(res) => {
                        let job = f.jobs.remove(k);
                        return self.transfer_done(i, job, res);
                    }
                    // Glisser vers l'Explorateur : le bouton est relâché depuis
                    // longtemps quand on aurait répondu à la question sudo.
                    Transfer::Denied(_) | Transfer::SudoPassword if dragging => {
                        f.jobs.remove(k);
                        f.status = "Erreur : lecture refusée. Passe par « Récupérer », qui propose sudo".into();
                        return start_jobs(tab);
                    }
                    // Refusé : il reste dans la liste, et repartira après la réponse.
                    // Une seule question à la fois ; les autres refusés attendent aussi.
                    Transfer::Denied(d) => {
                        let was = run.sudo;
                        f.jobs[k].run = None;
                        if !was && elevated {
                            return start_jobs(tab); // sudo accepté entre-temps
                        }
                        if f.denied.is_none() && f.sudo_ask.is_none() {
                            f.denied = Some((d, Pending::Job(job)));
                        }
                    }
                    Transfer::SudoPassword => {
                        f.jobs[k].run = None;
                        if f.denied.is_none() && f.sudo_ask.is_none() {
                            f.sudo_ask = Some(Pending::Job(job));
                            tab.sudo_pw = None;
                            if self.active == Some(i) {
                                return iced::widget::operation::focus(sudo_id());
                            }
                        }
                    }
                }
            }
            Msg::DownloadInto(names) => {
                if let Some(t) = self.active_tab() {
                    let items = picked(&t.files, &names, &t.files.local_dir);
                    return download_all(t, items);
                }
            }
            Msg::SendToTab(id) => {
                let (Some(to), Some(t)) = (self.tab_index(id), self.active_tab()) else { return Task::none() };
                let Some(remote) = t.files.remote().filter(|_| t.id != id && !t.files.selected.is_empty()) else { return Task::none() };
                let paths = t.files.selected.iter().map(|n| remote::join(&t.files.cwd, n)).collect();
                let from = remote::Origin { remote, name: t.session.label(), sudo: sudo_for(t), paths };
                // L'arrivée s'affiche : c'est là que se voient l'avancement et les questions (remplacer, sudo).
                let show = self.update(Msg::SelectTab(to));
                let t = &mut self.tabs[to];
                pick_copy(t, from);
                return Task::batch([show, start_jobs(t)]);
            }
            Msg::OverwriteAll => {
                if let Some(t) = self.active_tab()
                    && let Some(o) = t.files.overwrite.take() {
                        return add_job(t, Work::Download(o.all));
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
                        return add_job(t, Work::Download(rest));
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
                    let copies = std::mem::take(&mut t.files.copy_ask);
                    if yes {
                        queue_uploads(t, ask);
                        t.files.jobs.extend(copies.into_iter().map(Job::new));
                        return start_jobs(t);
                    }
                }
            }
            Msg::TransferCancel(which) => {
                if let Some(t) = self.active_tab() {
                    let (gone, kept): (Vec<Job>, Vec<Job>) = std::mem::take(&mut t.files.jobs).into_iter().partition(|j| which.is_none_or(|id| j.id == id));
                    t.files.jobs = kept;
                    // La question posée pour l'un d'eux n'a plus d'objet.
                    let moot = |p: &Pending| matches!(p, Pending::Job(id) if gone.iter().any(|j| j.id == *id));
                    t.files.denied.take_if(|(_, p)| moot(p));
                    if t.files.sudo_ask.take_if(|p| moot(p)).is_some() {
                        t.files.sudo_input.clear();
                    }
                    if gone.iter().any(|j| j.run.is_some()) {
                        t.files.status = "Transfert annulé : les fichiers déjà passés restent en place".into();
                    }
                    let mut tasks = vec![];
                    let mut items = vec![];
                    for j in gone.iter().filter(|j| j.run.is_some()) {
                        items.extend(history_items(&t.session, j, false, "annulé avant la fin du transfert"));
                        tasks.push(refresh_after(t, j));
                    }
                    drop(gone); // arrête ceux qui étaient en cours
                    tasks.push(start_jobs(t));
                    self.record(items);
                    return Task::batch(tasks);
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
                    Err(OpError::Denied(d)) => f.denied = Some((d, Pending::Compare)),
                    Err(OpError::SudoPassword) => {
                        f.sudo_ask = Some(Pending::Compare);
                        self.tabs[i].sudo_pw = None;
                        if self.active == Some(i) {
                            return iced::widget::operation::focus(sudo_id());
                        }
                    }
                    Err(OpError::Msg(e)) => f.status = format!("Erreur : comparaison : {e}"),
                }
            }
            Msg::SyncSend => {
                if let Some(t) = self.active_tab()
                    && t.files.remote().is_some()
                    && let Some(Sync::Ready(p)) = t.files.sync.take_if(|s| matches!(s, Sync::Ready(_)))
                {
                    return add_job(t, Work::Sync(p));
                }
            }
            Msg::SyncCancel => {
                if let Some(t) = self.active_tab() {
                    t.files.sync = None;
                }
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
