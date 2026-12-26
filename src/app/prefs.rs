//! Disposition, apparence, préférences, historique des transferts et notifications.

use super::*;

impl App {
    /// Disposition, apparence, préférences, historique, notifications.
    pub(super) fn update_prefs(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::DragStart(split) => self.drag = Some(split),
            Msg::DragMove(p) => {
                let l = &mut self.store.layout;
                match self.drag {
                    Some(Split::Sidebar) => l.sidebar_width = p.x.clamp(200.0, 480.0),
                    Some(Split::Files) => {
                        let left = if l.compact { COMPACT_WIDTH } else { l.sidebar_width };
                        l.files_width = (p.x - left - 1.0).clamp(260.0, 1000.0);
                    }
                    Some(Split::Local) => {
                        let h = self.window_size.height;
                        l.local_height = (h - p.y - 4.0).clamp(140.0, (h - 300.0).max(140.0));
                        l.local_window = h;
                    }
                    None => {}
                }
            }
            Msg::DragEnd => {
                if self.drag.take().is_some() {
                    self.save_store();
                }
            }
            Msg::ToggleCompact => {
                self.store.layout.compact = !self.store.layout.compact;
                self.save_store();
            }
            Msg::WindowResized(s) => self.window_size = s,
            Msg::ToggleLocal => {
                self.store.layout.show_local = !self.store.layout.show_local;
                self.save_store();
            }
            Msg::ToggleTheme => {
                self.store.prefs.light = !self.store.prefs.light;
                style::set_light(self.store.prefs.light);
                for t in &mut self.tabs {
                    if let Some(term) = t.term.as_mut() {
                        term.handle(iced_term::Command::ChangeTheme(Box::new(style::terminal_palette())));
                    }
                }
                self.save_store();
            }
            Msg::PrefScale(delta) => {
                let p = &mut self.store.prefs;
                p.ui_scale = if delta == 0.0 { 1.0 } else { ((p.ui_scale + delta) * 10.0).round() / 10.0 };
                p.ui_scale = p.ui_scale.clamp(0.7, 1.8);
                self.save_store();
            }
            Msg::PrefTermFont(delta) => {
                let p = &mut self.store.prefs;
                p.term_font = if delta == 0.0 { 13.0 } else { (p.term_font + delta).clamp(9.0, 24.0) };
                let font = iced_term::settings::FontSettings { size: p.term_font, font_type: style::MONO, ..Default::default() };
                for t in &mut self.tabs {
                    if let Some(term) = t.term.as_mut() {
                        term.handle(iced_term::Command::ChangeFont(font.clone()));
                    }
                }
                self.save_store();
            }
            Msg::OpenAbout => {
                self.close_screens();
                self.about_open = true;
            }
            Msg::CloseAbout => self.about_open = false,
            Msg::OpenConfigDir => {
                if let Some(dir) = Store::path().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
                    let _ = std::fs::create_dir_all(&dir);
                    return open_path(dir);
                }
            }
            Msg::OpenManual => {
                return Task::perform(
                    async {
                        let open = || opener::open(local::manual().map_err(|e| e.to_string())?).map_err(|e| e.to_string());
                        tokio::task::spawn_blocking(open).await.map_err(|e| e.to_string())?
                    },
                    |r: Result<(), String>| r.map_or_else(|e| Msg::EditOpened(Err(e)), |()| Msg::Noop),
                );
            }
            Msg::ToastClose(id) => self.toasts.retain(|t| t.id != id),
            Msg::ToastTick => {
                self.toasts.retain(|t| t.at.elapsed() < if t.error { Duration::from_secs(9) } else { Duration::from_secs(4) });
            }
            Msg::OpenHistory => {
                self.close_screens();
                self.history_open = true;
            }
            Msg::CloseHistory => self.close_screens(),
            Msg::HistoryQuery(q) => self.history_query = q,
            Msg::HistoryClear => {
                if self.history_confirm_clear {
                    self.history_confirm_clear = false;
                    match history::clear() {
                        Ok(()) => self.history.clear(),
                        Err(e) => self.notify(format!("Erreur : historique non effacé : {e}")),
                    }
                } else {
                    self.history_confirm_clear = true;
                }
            }
            Msg::PrefLogAuto(v) => {
                self.store.prefs.log_auto = v;
                self.save_store();
            }
            Msg::PrefMonitor(v) => {
                self.store.prefs.monitor = v;
                if !v {
                    self.mon_open = false;
                }
                self.save_store();
            }
            Msg::PrefLogDir(v) => self.store.prefs.log_dir = v,
            Msg::PrefBrowseLogDir => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Dossier des journaux").pick_folder().await.map(|h| h.path().to_path_buf()) },
                    Msg::PrefLogDirPicked,
                );
            }
            Msg::PrefLogDirPicked(p) => {
                if let Some(p) = p {
                    self.store.prefs.log_dir = p.display().to_string();
                }
            }
            Msg::OpenPrefs => {
                self.close_screens();
                self.prefs_open = true;
            }
            Msg::ClosePrefs => {
                self.prefs_open = false;
                self.save_store();
            }
            Msg::PrefEditor(v) => self.store.prefs.editor = v,
            Msg::PrefLocalShell(v) => self.store.prefs.local_shell = v,
            Msg::PrefBrowseShell => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Shell du terminal local").pick_file().await.map(|h| h.path().to_path_buf()) },
                    Msg::PrefShellPicked,
                );
            }
            Msg::PrefShellPicked(p) => {
                if let Some(p) = p {
                    self.store.prefs.local_shell = p.display().to_string();
                }
            }
            Msg::PrefBrowseEditor => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Éditeur de texte").pick_file().await.map(|h| h.path().to_path_buf()) },
                    Msg::PrefEditorPicked,
                );
            }
            Msg::PrefEditorPicked(p) => {
                if let Some(p) = p {
                    self.store.prefs.editor = p.display().to_string();
                }
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
