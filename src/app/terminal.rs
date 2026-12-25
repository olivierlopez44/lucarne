//! Terminal d'un onglet : shell distant ou local, menu clic droit, saisie diffusée, journal.

use super::*;

pub(crate) type SharedLog = Arc<Mutex<Option<tlog::LogWriter<std::io::BufWriter<std::fs::File>>>>>;

fn now_text() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn term_settings(size: f32) -> iced_term::settings::Settings {
    iced_term::settings::Settings {
        font: iced_term::settings::FontSettings { size, font_type: style::MONO, ..Default::default() },
        theme: iced_term::settings::ThemeSettings::new(Box::new(style::terminal_palette())),
        ..Default::default()
    }
}

pub(super) fn open_shell(tab: &mut Tab) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    let id = tab.id;
    Task::perform(
        async move { r.open_shell().await.map(|io| ShellIo(Arc::new(Mutex::new(Some(io))))) },
        move |res| Msg::ShellOpened(id, res),
    )
}

/// Lance le shell du PC dans l'onglet (PTY local : ConPTY sous Windows).
pub(super) fn start_local_shell(tab: &mut Tab, term_id: u64, prefs: &session::Prefs, snippets: &[lucarne::snippets::Snippet]) -> Task<Msg> {
    let (program, args) = local::shell_command(&prefs.local_shell);
    let mut settings = term_settings(prefs.term_font);
    settings.backend = iced_term::settings::BackendSettings {
        program: program.clone(),
        args,
        env: [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")].into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
        working_directory: Some(tab.files.local_dir.clone()),
    };
    match iced_term::Terminal::new(term_id, settings) {
        Ok(mut term) => {
            term.handle(iced_term::Command::SetPassKeys(pass_keys(snippets, &tab.session)));
            let focus = iced_term::TerminalView::focus(term.widget_id().clone());
            // Onglet local : `host` porte le nom du shell (affiché au-dessus du terminal).
            tab.session.host = local::shell_name(&program);
            tab.term = Some(term);
            tab.shell_ended = false;
            tab.line.reset();
            focus
        }
        Err(e) => {
            tab.files.status = format!("Erreur : impossible de lancer {program} : {e}");
            Task::none()
        }
    }
}

/// Démarre le journal de l'onglet dans `folder/<session>/<date>.log`.
fn start_log(tab: &mut Tab, folder: &std::path::Path) {
    let dir = folder.join(tlog::safe_name(&tab.session.label()));
    match tlog::create(&dir, &chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()) {
        Ok((f, path)) => {
            let mut w = tlog::LogWriter::new(std::io::BufWriter::new(f));
            let _ = w.note(&now_text(), &format!("début du journal — {}", tab.session.address()));
            *tab.log.lock().unwrap() = Some(w);
            tab.files.status = format!("Journal : {}", path.display());
            tab.log_path = Some(path);
        }
        Err(e) => tab.files.status = format!("Erreur : journal impossible : {e}"),
    }
}

/// Arrête le journal ; renvoie son chemin.
pub(super) fn stop_log(tab: &Tab) -> Option<PathBuf> {
    let mut g = tab.log.lock().unwrap();
    let mut w = g.take()?;
    let _ = w.note(&now_text(), "fin du journal");
    let _ = w.finish(&now_text());
    tab.log_path.clone()
}

/// Suivi du terminal : relève le dossier du shell un peu après une
/// commande validée (Entrée), le temps qu'un `cd` soit fait.
pub(super) fn cwd_after(tab: &Tab, bytes: &[u8]) -> Task<Msg> {
    let alt = tab.term.as_ref().is_some_and(|t| t.is_alt_screen());
    if !bytes.contains(&b'\r') || alt {
        return Task::none();
    }
    probe_cwd(tab, false)
}

/// Relevé du dossier du shell. Au relevé initial (shell qui vient de
/// s'ouvrir), on réessaie quelques fois : le shell peut tarder à démarrer.
fn probe_cwd(tab: &Tab, init: bool) -> Task<Msg> {
    let Some(r) = tab.files.remote().filter(|_| tab.session.follow_cd && !tab.local) else { return Task::none() };
    let id = tab.id;
    Task::perform(
        async move {
            let (tries, wait) = if init { (5, 700) } else { (1, 400) };
            for _ in 0..tries {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                if let Some(d) = r.shell_cwd().await {
                    return Some(d);
                }
            }
            None
        },
        move |d| Msg::ShellCwd(id, init, d),
    )
}

impl App {
    /// Rend le clavier au terminal affiché.
    pub(super) fn focus_terminal(&mut self) -> Task<Msg> {
        let term = self.active_tab().and_then(|t| t.term.as_ref());
        term.map_or(Task::none(), |t| iced_term::TerminalView::focus(t.widget_id().clone()))
    }

    /// Terminal : shell, menu, collage, diffusion, journal.
    pub(super) fn update_terminal(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            // Collage au clavier : même chemin que le menu (diffusion, abréviations).
            Msg::Terminal(iced_term::Event::BackendCall(term_id, iced_term::BackendCommand::Paste(txt))) => {
                if let Some(i) = self.tab_of_term(term_id) {
                    return self.update(Msg::TermPasteText(self.tabs[i].id, Some(txt)));
                }
            }
            Msg::Terminal(iced_term::Event::BackendCall(term_id, cmd)) => {
                let mut probes = vec![];
                // Abréviations : « toto » + Entrée → la commande favorite.
                if let iced_term::BackendCommand::Write(bytes) = &cmd
                    && let Some(i) = self.tab_of_term(term_id) {
                        let tab = &mut self.tabs[i];
                        let alt = tab.term.as_ref().is_some_and(|t| t.is_alt_screen());
                        if bytes.as_slice() == b"\r" && !alt {
                            let hit = tab
                                .line
                                .line()
                                .and_then(|l| lucarne::snippets::find_abbrev(&self.store.snippets, &tab.session, l).map(|s| (s.id, l.chars().count(), s.needs_confirm())));
                            if let Some((id, erase, confirm)) = hit {
                                tab.line.reset();
                                if Some(i) == self.active {
                                    if confirm {
                                        self.snippet_confirm = Some((id, erase));
                                        return self.unfocus();
                                    }
                                    return self.send_snippet(id, erase);
                                }
                            }
                        }
                        self.tabs[i].line.feed(bytes);
                        probes.push(cwd_after(&self.tabs[i], bytes));
                    }
                // Saisie diffusée : les frappes du terminal actif partent aussi vers les autres onglets cochés.
                if self.broadcast
                    && let iced_term::BackendCommand::Write(bytes) = &cmd {
                        let from_active =
                            self.active.and_then(|a| self.tabs.get(a)).is_some_and(|t| t.broadcast_on && t.term.as_ref().is_some_and(|x| x.id == term_id));
                        if from_active {
                            for t in self.tabs.iter_mut() {
                                if t.broadcast_on && matches!(t.files.conn, Conn::Ready(_))
                                    && let Some(x) = t.term.as_mut().filter(|x| x.id != term_id) {
                                        x.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Write(bytes.clone())));
                                        t.line.feed(bytes);
                                        probes.push(cwd_after(t, bytes));
                                    }
                            }
                        }
                    }
                if let Some(i) = self.tab_of_term(term_id) {
                    let tab = &mut self.tabs[i];
                    let term = tab.term.as_mut().unwrap();
                    if term.handle(iced_term::Command::ProxyToBackend(cmd))
                        == iced_term::actions::Action::Shutdown
                    {
                        // Shell fermé. Connexion perdue → reconnexion ; sinon « exit ».
                        match tab.files.remote() {
                            Some(r) if r.is_closed() => {
                                let cut = mark_lost(tab, "connexion interrompue");
                                self.record(cut);
                            }
                            Some(_) => tab.shell_ended = true,
                            None if tab.local => tab.shell_ended = true,
                            None => {}
                        }
                    }
                }
                return Task::batch(probes);
            }
            Msg::RestartShell => {
                let term_id = self.new_id();
                let Some(i) = self.active else { return Task::none() };
                let Some(tab) = self.tabs.get_mut(i) else { return Task::none() };
                if tab.local {
                    return start_local_shell(tab, term_id, &self.store.prefs, &self.store.snippets);
                }
                return open_shell(tab);
            }
            Msg::ShellOpened(tab_id, res) => {
                let term_id = self.new_id();
                let Some(i) = self.tab_index(tab_id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                match res.map(|io| io.0.lock().unwrap().take()) {
                    Ok(Some((input, output))) => {
                        // Le journal (s'il est actif) lit au passage tout ce que la cible affiche.
                        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
                        let log = tab.log.clone();
                        std::thread::spawn(move || {
                            let mut output = output;
                            while let Some(b) = output.blocking_recv() {
                                // Disque plein, clé USB retirée : le journal s'arrête, `Tick` le signale.
                                let mut w = log.lock().unwrap();
                                if w.as_mut().is_some_and(|w| w.feed(&b, &now_text()).is_err()) {
                                    *w = None;
                                }
                                drop(w);
                                if tx.send(b).is_err() {
                                    break;
                                }
                            }
                        });
                        if let Some(w) = tab.log.lock().unwrap().as_mut() {
                            let _ = w.note(&now_text(), "nouveau shell (reconnexion)");
                        }
                        let auto = self.store.prefs.log_auto && tab.log_path.is_none();
                        let font = self.store.prefs.term_font;
                        let mut term = iced_term::Terminal::new_remote(term_id, term_settings(font), input, rx);
                        term.handle(iced_term::Command::SetPassKeys(pass_keys(&self.store.snippets, &tab.session)));
                        tab.line.reset();
                        tab.shell_cwd = None;
                        tab.find = None;
                        let focus = iced_term::TerminalView::focus(term.widget_id().clone());
                        let first = tab.session.on_connect.trim();
                        if tab.session.is_ssh() && !first.is_empty() {
                            let typed = format!("{first}\r").into_bytes();
                            term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Write(typed)));
                        }
                        tab.term = Some(term);
                        tab.shell_ended = false;
                        if auto {
                            let folder = self.store.prefs.log_folder();
                            start_log(tab, &folder);
                        }
                        return Task::batch([focus, probe_cwd(tab, true)]);
                    }
                    Ok(None) => {}
                    Err(e) => tab.files.status = format!("Erreur : ouverture du shell : {e}"),
                }
            }
            Msg::ShellCwd(id, init, dir) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                let Some(dir) = dir.filter(|d| tab.shell_cwd.as_ref() != Some(d)) else { return Task::none() };
                tab.shell_cwd = Some(dir.clone());
                // Le panneau ne bouge pas sous les doigts : saisie en cours,
                // option coupée entre-temps, ou relevé initial (le panneau
                // garde son dossier de départ jusqu'au premier cd).
                let f = &tab.files;
                let busy = f.new_dir.is_some() || f.rename.is_some() || f.chmod.is_some() || f.confirm_delete;
                if init || busy || !tab.session.follow_cd || dir == f.cwd || f.remote().is_none() {
                    return Task::none();
                }
                return list(tab, dir);
            }
            Msg::TermCursor(p) => {
                if let Some(t) = self.active_tab() {
                    t.term_cursor = p;
                }
            }
            Msg::TermMenuOpen => {
                if let Some(t) = self.active_tab() {
                    let has_selection = t.term.as_ref().and_then(|x| x.selection_text()).is_some();
                    t.menu = Some(TermMenu { at: t.term_cursor, has_selection });
                }
            }
            Msg::TermMenuClose => {
                if let Some(t) = self.active_tab() {
                    t.menu = None;
                }
            }
            Msg::TermCopy => {
                if let Some(t) = self.active_tab() {
                    t.menu = None;
                    if let Some(txt) = t.term.as_ref().and_then(|x| x.selection_text()) {
                        return iced::clipboard::write(txt);
                    }
                }
            }
            Msg::TermPaste => {
                if let Some(t) = self.active_tab() {
                    t.menu = None;
                    let id = t.id;
                    return iced::clipboard::read().map(move |txt| Msg::TermPasteText(id, txt));
                }
            }
            Msg::TermPasteText(id, Some(txt)) => {
                let all = self.broadcast && self.active.and_then(|a| self.tabs.get(a)).is_some_and(|t| t.id == id && t.broadcast_on);
                let mut tasks = vec![];
                for t in self.tabs.iter_mut().filter(|t| t.id == id || (all && t.broadcast_on)) {
                    let Some(x) = t.term.as_mut() else { continue };
                    x.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Paste(txt.clone())));
                    if t.id == id {
                        tasks.push(iced_term::TerminalView::focus(x.widget_id().clone()));
                    }
                    // Ligne inconnue jusqu'à Entrée : pas d'abréviation sur un texte collé.
                    t.line.feed(b"\x1b");
                    tasks.push(cwd_after(t, txt.replace('\n', "\r").as_bytes()));
                }
                return Task::batch(tasks);
            }
            Msg::TermPasteText(_, None) => {}
            Msg::TermScrollTo(n) => {
                if let Some(term) = self.active_tab().and_then(|t| t.term.as_mut()) {
                    term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::ScrollTo(n)));
                }
            }
            Msg::TermClear => {
                if let Some(t) = self.active_tab() {
                    t.menu = None;
                    if let Some(term) = t.term.as_mut() {
                        term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::ClearAll));
                        return iced_term::TerminalView::focus(term.widget_id().clone());
                    }
                }
            }
            Msg::FindOpen => {
                self.close_screens();
                self.mon_open = false;
                if let Some(t) = self.active_tab().filter(|t| t.term.is_some()) {
                    t.menu = None;
                    t.find.get_or_insert_default();
                    return Task::batch([iced::widget::operation::focus(find_id()), iced::widget::operation::select_all(find_id())]);
                }
            }
            Msg::FindQuery(q) => {
                if let Some(t) = self.active_tab()
                    && let (Some(term), Some(f)) = (&mut t.term, &mut t.find)
                {
                    f.pos = term.search(&q, iced_term::SearchStep::Stay);
                    f.query = q;
                }
            }
            Msg::FindStep(step) => {
                if let Some(t) = self.active_tab()
                    && let (Some(term), Some(f)) = (&mut t.term, &mut t.find)
                {
                    f.pos = term.search(&f.query, step);
                }
            }
            Msg::FindClose => {
                if let Some(t) = self.active_tab() {
                    t.find = None;
                    if let Some(term) = &mut t.term {
                        term.search("", iced_term::SearchStep::Stay);
                        return iced_term::TerminalView::focus(term.widget_id().clone());
                    }
                }
            }
            Msg::ToggleBroadcast => self.broadcast = !self.broadcast,
            Msg::BroadcastInclude(id) => {
                if let Some(i) = self.tab_index(id) {
                    self.tabs[i].broadcast_on = !self.tabs[i].broadcast_on;
                }
            }
            Msg::BroadcastLine(v) => self.broadcast_line = v,
            Msg::BroadcastSend => {
                let line = std::mem::take(&mut self.broadcast_line);
                let mut n = 0;
                let mut probes = vec![];
                for t in self.tabs.iter_mut().filter(|t| t.broadcast_on && matches!(t.files.conn, Conn::Ready(_))) {
                    if let Some(term) = t.term.as_mut() {
                        let bytes = format!("{line}\r").into_bytes();
                        term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Write(bytes.clone())));
                        t.line.feed(&bytes);
                        probes.push(cwd_after(t, &bytes));
                        n += 1;
                    }
                }
                self.notify(format!("Commande envoyée à {n} cible(s)"));
                return Task::batch(probes);
            }
            Msg::ToggleLog => {
                let folder = self.store.prefs.log_folder();
                if let Some(t) = self.active_tab() {
                    if t.local {
                        return Task::none();
                    }
                    match stop_log(t) {
                        Some(p) => {
                            t.log_path = None;
                            t.files.status = format!("Journal enregistré : {}", p.display());
                        }
                        None => start_log(t, &folder),
                    }
                }
            }
            Msg::OpenLogDir => {
                let dir = self.store.prefs.log_folder();
                let _ = std::fs::create_dir_all(&dir);
                return open_path(dir);
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
