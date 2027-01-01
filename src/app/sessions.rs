//! Sessions enregistrées, fiche d'une session, ouverture et fermeture des onglets.

use super::*;

/// Relève les ports série du PC.
fn scan_ports() -> Task<Msg> {
    Task::perform(async { tokio::task::spawn_blocking(serial::ports).await.unwrap_or_default() }, Msg::SerialPorts)
}

impl App {
    pub(super) fn update_editor(&mut self, ed: Ed) -> Task<Msg> {
        let Some(s) = self.editor.as_mut() else { return Task::none() };
        match ed {
            Ed::Name(v) => s.name = v,
            Ed::Host(v) => s.host = v,
            Ed::Port(v) => {
                if v.is_empty() {
                    s.port = 0;
                } else if let Ok(p) = v.parse() {
                    s.port = p;
                }
            }
            Ed::User(v) => s.user = v,
            Ed::Group(v) => s.group = v,
            Ed::Auth(a) => s.auth = a,
            Ed::KeyPath(v) => s.key_path = v,
            Ed::BrowseKey => {
                let start = directories::UserDirs::new().map(|d| d.home_dir().join(".ssh"));
                return Task::perform(
                    async move {
                        let mut d = rfd::AsyncFileDialog::new().set_title("Clé privée SSH");
                        if let Some(dir) = start {
                            d = d.set_directory(dir);
                        }
                        d.pick_file().await.map(|h| h.path().to_path_buf())
                    },
                    |p| Msg::Editor(Ed::KeyPicked(p)),
                );
            }
            Ed::KeyPicked(p) => {
                if let Some(p) = p {
                    s.key_path = p.display().to_string();
                }
            }
            Ed::StartDir(v) => s.start_dir = v,
            Ed::LocalDir(v) => s.local_dir = v,
            Ed::BrowseLocalDir => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Dossier du PC").pick_folder().await.map(|h| h.path().to_path_buf()) },
                    |p| Msg::Editor(Ed::LocalDirPicked(p)),
                );
            }
            Ed::LocalDirPicked(p) => {
                if let Some(p) = p {
                    s.local_dir = p.display().to_string();
                }
            }
            Ed::Remember(v) => s.remember_dirs = v,
            Ed::UseSudo(v) => s.use_sudo = v,
            Ed::Favorite(v) => s.favorite = v,
            Ed::FollowCd(v) => s.follow_cd = v,
            Ed::OnConnect(v) => s.on_connect = v,
            Ed::Jump(v) => s.jump = v,
            Ed::Advanced(v) => self.editor_advanced = v,
            Ed::Tunnel(ed) => {
                // Vide : 0, à compléter ; autre chose qu'un port : ignoré.
                let port = |old: &mut u16, v: String| *old = if v.is_empty() { 0 } else { v.parse().unwrap_or(*old) };
                let t = &mut s.tunnels;
                match ed {
                    TunnelEd::Add => t.push(Default::default()),
                    TunnelEd::Remove(i) if i < t.len() => drop(t.remove(i)),
                    TunnelEd::Port(i, v) if i < t.len() => port(&mut t[i].port, v),
                    TunnelEd::Dest(i, v) if i < t.len() => port(&mut t[i].dest, v),
                    TunnelEd::Host(i, v) if i < t.len() => t[i].host = v,
                    _ => {}
                }
            }
            Ed::Serial(v) => {
                let scan = v.is_some() && s.serial.is_none();
                if s.is_screen() {
                    (s.vnc, s.rdp) = (None, None);
                    let new = Session::new(s.id);
                    (s.port, s.user) = (new.port, new.user);
                }
                s.serial = v;
                if scan {
                    return scan_ports();
                }
            }
            Ed::Vnc(v) => {
                (s.serial, s.rdp) = (None, None);
                if s.vnc.replace(v).is_none() {
                    (s.port, s.user) = (lucarne::vnc::PORT, String::new());
                }
            }
            Ed::Rdp(v) => {
                (s.serial, s.vnc) = (None, None);
                if s.rdp.replace(v).is_none() {
                    (s.port, s.user) = (lucarne::rdp::PORT, String::new());
                }
            }
            Ed::Cancel => self.editor = None,
            Ed::Save => {
                if !s.is_complete() {
                    return Task::none();
                }
                let mut s = self.editor.take().unwrap();
                s.group = s.group.trim().to_string();
                if !s.is_ssh() {
                    s.jump = None;
                    s.tunnels.clear();
                }
                // Autre machine : le certificat retenu n'est pas le sien.
                if self.store.sessions.iter().any(|x| x.id == s.id && (&x.host, x.port) != (&s.host, s.port)) {
                    s.vnc.iter_mut().for_each(|v| v.cert = None);
                    s.rdp.iter_mut().for_each(|r| r.cert = None);
                }
                // Options qui s'appliquent tout de suite aux onglets ouverts.
                let mut tasks = vec![];
                for t in self.tabs.iter_mut().filter(|t| !t.local && t.session.id == s.id) {
                    t.session.follow_cd = s.follow_cd;
                    t.session.on_connect = s.on_connect.clone();
                    t.session.use_sudo = s.use_sudo;
                    if t.session.tunnels != s.tunnels {
                        t.session.tunnels = s.tunnels.clone();
                        tasks.push(start_tunnels(t));
                    }
                    // Autre vitesse, autre port : l'onglet garde ce qu'il affiche.
                    if let (Some(link), Some(new)) = (&t.serial, &s.serial)
                        && t.session.serial.as_ref() != Some(new)
                    {
                        link.set(new.clone());
                        t.session.serial = Some(new.clone());
                    }
                }
                match self.store.sessions.iter_mut().find(|x| x.id == s.id) {
                    Some(existing) => *existing = s,
                    None => self.store.sessions.push(s),
                }
                self.save_store();
                return Task::batch(tasks);
            }
        }
        Task::none()
    }
}

/// Ce que fermer cet onglet ferait perdre.
fn at_risk(tab: &Tab) -> Option<String> {
    let mut v = vec![];
    let (running, waiting): (Vec<&Job>, Vec<&Job>) = tab.files.jobs.iter().partition(|j| j.run.is_some());
    v.extend(running.iter().map(|j| format!("transfert en cours ({})", j.work.label())));
    if !waiting.is_empty() {
        v.push(format!("{} transfert(s) en attente", waiting.len()));
    }
    if !tab.files.to_replace().is_empty() {
        v.push("envoi en attente de réponse".into());
    }
    v.extend(unsent_edits(tab).into_iter().map(|e| format!("modification non envoyée, gardée ici : {}", e.display())));
    (!v.is_empty()).then(|| format!("{} : {}", tab.session.label(), v.join(" ; ")))
}

impl App {
    /// Lignes affichées avant de confirmer une fermeture.
    pub(crate) fn closing_risks(&self) -> Vec<String> {
        let tabs = self.tabs.iter().filter(|t| !matches!(self.closing, Some(Closing::Tab(id)) if id != t.id)).filter_map(at_risk);
        let form = !matches!(self.closing, Some(Closing::Tab(_))) && self.form_changed();
        tabs.chain(self.copies_from_closing()).chain(form.then(|| "fiche modifiée, pas encore enregistrée".into())).collect()
    }

    /// Copies vers d'autres onglets, lues sur la connexion de celui qu'on ferme.
    fn copies_from_closing(&self) -> Vec<String> {
        let Some(Closing::Tab(id)) = self.closing else { return vec![] };
        let Some(source) = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.files.remote()) else { return vec![] };
        let reads = |j: &&Job| matches!(&j.work, Work::Copy { from, .. } if Arc::ptr_eq(&from.remote, &source));
        self.tabs.iter().flat_map(|t| t.files.jobs.iter().filter(reads).map(|j| format!("{} : copie depuis cet onglet ({})", t.session.label(), j.work.label()))).collect()
    }

    fn close_tab(&mut self, i: usize) {
        let tab = self.tabs.remove(i);
        stop_log(&tab);
        self.keep_work |= !unsent_edits(&tab).is_empty();
        if let Some(r) = tab.files.remote() {
            tokio::spawn(async move { r.close().await });
        }
        // L'onglet affiché le reste quand on en ferme un autre.
        self.active = match (self.active, self.tabs.len()) {
            (_, 0) => None,
            (Some(a), _) if a > i => Some(a - 1),
            (a, n) => a.map(|a| a.min(n - 1)),
        };
    }

    fn quit(&mut self) -> Task<Msg> {
        if std::mem::take(&mut self.restart)
            && let Some(Ok(update::Outcome::Installed { exe, .. })) = &self.update
            && let Err(e) = update::launch(exe)
        {
            self.notify(format!("Erreur : redémarrage impossible : {e}"));
            return Task::none();
        }
        self.close_screens(); // préférences encore ouvertes : enregistrées
        for t in &self.tabs {
            stop_log(t);
        }
        // Les copies de travail contiennent des fichiers de la cible : on ne
        // les laisse que si une modification n'est pas partie.
        if !self.keep_work
            && self.tabs.iter().all(|t| unsent_edits(t).is_empty())
            && let Ok(d) = local::work_dir()
        {
            let _ = std::fs::remove_dir_all(d);
        }
        iced::exit()
    }

    /// Sessions, fiche, onglets, assistant clé.
    pub(super) fn update_sessions(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::NewSession => {
                self.close_screens();
                self.editor = Some(Session::new(self.store.next_id()));
            }
            Msg::SerialScan => return scan_ports(),
            Msg::SerialPorts(v) => self.serial_ports = v,
            Msg::ImportSsh => {
                let ssh = self.ssh_dir.clone();
                let text = match std::fs::read(ssh.join("config")) {
                    Ok(b) => String::from_utf8_lossy(&b).into_owned(),
                    Err(e) => {
                        self.notify(format!("Erreur : {} : {e}", ssh.join("config").display()));
                        return Task::none();
                    }
                };
                let user = std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_else(|_| "root".into());
                let key = ["id_ed25519", "id_ecdsa", "id_rsa"].iter().find(|k| ssh.join(k).exists()).map(|k| format!("~/.ssh/{k}"));
                let r = lucarne::sshconfig::import(&mut self.store, &text, &user, key.as_deref());
                self.editor = None;
                self.save_store();
                let mut msg = format!("{} session(s) importée(s)", r.added);
                if r.existing > 0 {
                    msg.push_str(&format!(" · {} déjà présente(s)", r.existing));
                }
                if !r.skipped.is_empty() {
                    msg.push_str(&format!(" · ignoré : {}", r.skipped.join(", ")));
                }
                self.notify(msg);
            }
            Msg::DuplicateSession(id) => {
                // Copie modifiable : rien n'est enregistré avant « Enregistrer ».
                if let Some(src) = self.store.sessions.iter().find(|s| s.id == id).cloned() {
                    self.close_screens();
                    let mut copy = src;
                    copy.id = self.store.next_id();
                    copy.name = format!("{} (copie)", copy.label());
                    copy.favorite = false;
                    copy.last_dir.clear();
                    copy.last_local_dir.clear();
                    self.editor = Some(copy);
                }
            }
            Msg::EditSession(id) => {
                self.close_screens();
                self.editor = self.store.sessions.iter().find(|s| s.id == id).cloned();
                if self.editor.as_ref().is_some_and(|s| s.serial.is_some()) {
                    return scan_ports();
                }
            }
            Msg::DeleteSession(id) => {
                if let Some(s) = self.store.sessions.iter().find(|s| s.jump == Some(id)) {
                    let msg = format!("Erreur : cette session sert de relais à {}", s.label());
                    self.notify(msg);
                    return Task::none();
                }
                if self.confirm_delete_session == Some(id) {
                    self.store.sessions.retain(|s| s.id != id);
                    self.confirm_delete_session = None;
                    self.save_store();
                } else {
                    self.confirm_delete_session = Some(id);
                }
            }
            Msg::HoverSession(h) => {
                self.hovered_session = h;
                if self.confirm_delete_session != h {
                    self.confirm_delete_session = None;
                }
            }
            Msg::ToggleFavorite(id) => {
                if let Some(s) = self.store.sessions.iter_mut().find(|s| s.id == id) {
                    s.favorite = !s.favorite;
                }
                self.save_store();
            }
            Msg::Search(q) => self.search = q,
            Msg::ToggleGroup(g) => {
                let c = &mut self.store.layout.collapsed_groups;
                if let Some(i) = c.iter().position(|x| x == &g) {
                    c.remove(i);
                } else {
                    c.push(g);
                }
                self.save_store();
            }
            Msg::Connect(id) | Msg::ConnectNew(id) => {
                self.close_screens();
                // Session déjà ouverte : on y retourne, sauf si on demande un
                // onglet de plus (bouton ⊕, Ctrl+clic ou clic molette).
                let force = matches!(msg, Msg::ConnectNew(_)) || self.modifiers.control();
                if !force
                    && let Some(i) = self.tabs.iter().position(|t| t.session.id == id) {
                        return self.update(Msg::SelectTab(i));
                    }
                let Some(session) = self.store.sessions.iter().find(|s| s.id == id).cloned()
                else {
                    return Task::none();
                };
                // Enregistré avec la liste des onglets ouverts, qui change aussi.
                let recent = &mut self.store.layout.recent;
                recent.retain(|r| *r != id);
                recent.insert(0, id);
                recent.truncate(12);
                let tab_id = self.new_id();
                let relay = self.store.relay(&session);
                let mut tab = Tab::remote(tab_id, session, relay);
                if tab.session.serial.is_some() {
                    let task = open_serial(&mut tab);
                    self.tabs.push(tab);
                    self.active = Some(self.tabs.len() - 1);
                    return task;
                }
                if tab.session.is_screen() {
                    tab.vnc = Some(Vnc::default());
                    let task = open_vnc(&mut tab);
                    self.tabs.push(tab);
                    self.active = Some(self.tabs.len() - 1);
                    return task;
                }
                // Un mot de passe à saisir (cible ou relais) : on attend.
                let asks = |s: &Session| s.auth == AuthMethod::Password;
                let connect = if !asks(&tab.session) && !tab.relay.iter().flatten().any(asks) {
                    begin_connect(&mut tab)
                } else {
                    Task::none()
                };
                let dir = tab.files.local_dir.clone();
                let task = Task::batch([connect, list_local(&mut tab, dir)]);
                self.tabs.push(tab);
                self.active = Some(self.tabs.len() - 1);
                return task;
            }
            Msg::OpenLocalTerm => {
                self.close_screens();
                let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
                let mut session = Session::new(0);
                session.name = "Ce PC".into();
                let mut tab = Tab::local(self.new_id(), session, home);
                let term_id = self.new_id();
                let focus = start_local_shell(&mut tab, term_id, &self.store.prefs, &self.store.snippets);
                let dir = tab.files.local_dir.clone();
                let task = Task::batch([focus, list_local(&mut tab, dir)]);
                self.tabs.push(tab);
                self.active = Some(self.tabs.len() - 1);
                return task;
            }
            Msg::SelectTab(i) => {
                self.close_screens();
                if let Some(v) = self.active_tab().and_then(|t| t.vnc.as_mut()) {
                    v.release();
                }
                if let Some(v) = self.tabs.get_mut(i).and_then(|t| t.vnc.as_mut()) {
                    v.wake();
                }
                self.active = Some(i);
                self.editor = None;
                return self.focus_terminal();
            }
            Msg::CloseTab(i) => {
                let Some(tab) = self.tabs.get(i) else { return Task::none() };
                self.closing = Some(Closing::Tab(tab.id));
                if self.closing_risks().is_empty() {
                    self.closing = None;
                    self.close_tab(i);
                } else {
                    return self.unfocus();
                }
            }
            Msg::CloseWindow => {
                self.closing = Some(Closing::Window);
                if self.closing_risks().is_empty() {
                    self.closing = None;
                    return self.quit();
                }
                return self.unfocus();
            }
            Msg::CloseConfirm(yes) => match (self.closing.take(), yes) {
                (Some(Closing::Window), true) => return self.quit(),
                (Some(Closing::Tab(id)), true) => {
                    if let Some(i) = self.tab_index(id) {
                        self.close_tab(i);
                    }
                }
                _ => {
                    self.restart = false;
                    return self.focus_terminal();
                }
            },
            Msg::KeyAssistPw(v) => self.key_assist.password = v,
            Msg::KeyAssistRun => {
                let Some(s) = self.editor.as_ref() else { return Task::none() };
                if s.host.trim().is_empty() || self.key_assist.password.is_empty() {
                    return Task::none();
                }
                let key = if s.key_path.trim().is_empty() {
                    directories::UserDirs::new()
                        .map(|d| d.home_dir().join(".ssh").join("lucarne_ed25519"))
                        .unwrap_or_else(|| PathBuf::from("lucarne_ed25519"))
                } else {
                    PathBuf::from(remote::expand_home(s.key_path.trim()))
                };
                let relay = match self.store.relay(s) {
                    Ok(Some(r)) if r.auth == AuthMethod::Password => {
                        let e = format!("Le relais « {} » demande un mot de passe : installe d'abord une clé sur lui", r.label());
                        self.key_assist.result = Some(Err(e));
                        return Task::none();
                    }
                    Ok(r) => r.map(|r| session_params(&r, String::new(), None)),
                    Err(e) => {
                        self.key_assist.result = Some(Err(e));
                        return Task::none();
                    }
                };
                let with_password = Session { auth: AuthMethod::Password, ..s.clone() };
                let target = session_params(&with_password, std::mem::take(&mut self.key_assist.password), relay);
                self.key_assist.result = None;
                let work = async move { remote::install_key(target, &key).await.map(|_| key.display().to_string()) };
                let (task, handle) = Task::perform(work, Msg::KeyAssistDone).abortable();
                self.key_assist.task = Some(handle.abort_on_drop());
                return task;
            }
            Msg::KeyAssistDone(res) => {
                self.key_assist.task = None;
                if let (Ok(path), Some(s)) = (&res, self.editor.as_mut()) {
                    s.key_path = path.clone();
                    s.auth = AuthMethod::Key;
                }
                self.key_assist.result = Some(res);
            }
            Msg::ReopenTabs => {
                let open: Vec<u64> = self.tabs.iter().map(|t| t.session.id).collect();
                let ids = std::mem::take(&mut self.reopen).into_iter().filter(|id| !open.contains(id));
                let tasks: Vec<Task<Msg>> = ids.map(|id| self.update(Msg::ConnectNew(id))).collect();
                return Task::batch(tasks);
            }
            Msg::OpenGroup(g) => {
                let ids: Vec<u64> = self.store.sorted().iter().filter(|s| s.group.trim() == g).map(|s| s.id).collect();
                let tasks: Vec<Task<Msg>> = ids.into_iter().map(|id| self.update(Msg::Connect(id))).collect();
                return Task::batch(tasks);
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
