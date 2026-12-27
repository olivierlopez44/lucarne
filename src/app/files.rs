//! Panneaux de fichiers (cible et PC) : navigation, sélection, glisser interne, menu clic droit.

use super::*;
use super::keys::Shortcut;

/// Clic dans une liste : simple, Ctrl (ajoute/retire) ou Maj (plage).
pub(super) fn click_select(
    sel: &mut Vec<String>,
    anchor: &mut Option<String>,
    entries: &[Entry],
    name: &str,
    m: iced::keyboard::Modifiers,
) {
    if m.command() {
        if let Some(i) = sel.iter().position(|s| s == name) {
            sel.remove(i);
        } else {
            sel.push(name.to_string());
        }
        *anchor = Some(name.to_string());
    } else if m.shift() {
        let pos = |n: &str| entries.iter().position(|e| e.name == n);
        let (Some(a), Some(b)) = (anchor.as_deref().and_then(pos), pos(name)) else {
            *sel = vec![name.to_string()];
            *anchor = Some(name.to_string());
            return;
        };
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        *sel = entries[lo..=hi].iter().map(|e| e.name.clone()).collect();
    } else {
        *sel = vec![name.to_string()];
        *anchor = Some(name.to_string());
    }
}

pub(super) fn list(tab: &mut Tab, dir: String) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    let (id, n) = (tab.id, tab.files.listing.start());
    Task::perform(async move { r.list(&dir).await }, move |res| Msg::Listed(id, n, res))
}

pub(super) fn list_local(tab: &mut Tab, dir: PathBuf) -> Task<Msg> {
    let (id, n) = (tab.id, tab.files.local_listing.start());
    Task::perform(local::list(dir), move |r| Msg::LocalListed(id, n, r))
}

/// Zone défilante d'une liste de fichiers.
pub(crate) fn list_id(pane: Pane) -> iced::widget::Id {
    iced::widget::Id::new(if pane == Pane::Remote { "liste-cible" } else { "liste-pc" })
}

/// Fait défiler une liste juste assez pour montrer sa ligne `i`.
fn reveal(pane: Pane, i: usize) -> Task<Msg> {
    use crate::view::{PITCH, ROW};
    use iced::advanced::widget::operation::{Operation, Scrollable};
    struct Reveal {
        list: iced::widget::Id,
        top: f32,
    }
    impl<T> Operation<T> for Reveal {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
            operate(self);
        }
        fn scrollable(&mut self, id: Option<&iced::widget::Id>, bounds: iced::Rectangle, _: iced::Rectangle, scroll: iced::Vector, state: &mut dyn Scrollable) {
            if id != Some(&self.list) {
                return;
            }
            let y = scroll.y.min(self.top).max(self.top + ROW - bounds.height);
            if y != scroll.y {
                state.scroll_to(iced::widget::scrollable::AbsoluteOffset { x: None, y: Some(y) });
            }
        }
    }
    iced::advanced::widget::operate(Reveal { list: list_id(pane), top: i as f32 * PITCH })
}

impl App {
    /// Autre dossier affiché dans l'onglet `i` : montre la ligne choisie, sinon le haut.
    fn after_move(&mut self, i: usize, pane: Pane) -> Task<Msg> {
        let f = &self.tabs[i].files;
        let sel = if pane == Pane::Remote { &f.selected } else { &f.local_selected };
        match f.shown(pane).iter().position(|e| sel.contains(&e.name)) {
            Some(n) if self.active == Some(i) => reveal(pane, n),
            _ => self.scroll_top(i, pane),
        }
    }

    /// Flèches, Entrée et Retour arrière : dans la liste cliquée en dernier.
    pub(super) fn list_key(&mut self, sc: Shortcut) -> Task<Msg> {
        let show_local = self.store.layout.show_local;
        let confirm = self.snippet_confirm.is_some();
        let Some(t) = self.active_tab().filter(|t| !confirm && t.session.is_ssh()) else { return Task::none() };
        let local = t.local || (show_local && t.files.last_pane == Pane::Local);
        let pane = if local { Pane::Local } else { Pane::Remote };
        let f = &mut t.files;
        // Une question ou une saisie porte sur la sélection : elle ne bouge pas dessous.
        let asking = f.confirm_delete || f.denied.is_some() || f.sudo_ask.is_some() || f.overwrite.is_some() || !f.to_replace().is_empty();
        let typing = f.new_dir.is_some() || f.rename.is_some() || f.chmod.is_some();
        if asking || typing || (local && matches!(f.sync, Some(Sync::Ready(_)))) {
            return Task::none();
        }
        if sc == Shortcut::ListParent {
            return self.update(if local { Msg::LocalUp } else { Msg::Up });
        }
        let names: Vec<String> = f.shown(pane).into_iter().map(|e| e.name.clone()).collect();
        let filtered = !f.filter[pane as usize].is_empty();
        let (sel, anchor) = f.selection(pane);
        if sc == Shortcut::ListOpen {
            let name = match (sel.as_slice(), names.as_slice()) {
                ([one], _) => one.clone(),
                // Seul nom trouvé par le filtre. Sans filtre, un deuxième Entrée ouvrirait la suite.
                ([], [one]) if filtered => one.clone(),
                _ => return Task::none(),
            };
            return self.update(if local { Msg::LocalOpen(name) } else { Msg::Open(name) });
        }
        let at = anchor.as_ref().filter(|a| sel.contains(a)).and_then(|a| names.iter().position(|n| n == a));
        let i = match at {
            None => 0,
            Some(i) if sc == Shortcut::ListDown => (i + 1).min(names.len() - 1),
            Some(i) => i.saturating_sub(1),
        };
        let Some(name) = names.get(i) else { return Task::none() };
        *sel = vec![name.clone()];
        *anchor = Some(name.clone());
        reveal(pane, i)
    }

    /// Remonte la liste de l'onglet `i` en haut (autre dossier affiché).
    fn scroll_top(&mut self, i: usize, pane: Pane) -> Task<Msg> {
        if self.active != Some(i) {
            return Task::none();
        }
        self.list_scroll[pane as usize] = 0.0;
        iced::widget::operation::scroll_to(list_id(pane), iced::widget::scrollable::AbsoluteOffset { x: None, y: Some(0.0) })
    }

    fn apply_sorts(&mut self) {
        let l = &self.store.layout;
        for t in &mut self.tabs {
            remote::sort_entries(&mut t.files.entries, l.remote_sort, l.remote_desc);
            remote::sort_entries(&mut t.files.local_entries, l.local_sort, l.local_desc);
        }
    }
}

impl App {
    /// Navigation dans les deux panneaux, sélection, glisser interne, menu clic droit, tri.
    pub(super) fn update_files(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Listed(id, n, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let f = &mut self.tabs[i].files;
                if !f.listing.finish(n) {
                    return Task::none();
                }
                match res {
                    Ok((cwd, entries)) => {
                        f.path_input = cwd.clone();
                        let from = std::mem::replace(&mut f.cwd, cwd.clone());
                        let moved = from != cwd;
                        f.entries = entries;
                        remote::sort_entries(&mut f.entries, self.store.layout.remote_sort, self.store.layout.remote_desc);
                        if moved {
                            f.filter[Pane::Remote as usize].clear();
                            f.selected.clear();
                            // Remonté d'un cran : le dossier qu'on quitte est choisi.
                            let left = from.rsplit('/').next().filter(|n| remote::parent(&from) == cwd && f.entries.iter().any(|e| e.name == *n));
                            f.selected.extend(left.map(String::from));
                            f.anchor = f.selected.first().cloned();
                        } else {
                            // Relu après un transfert : la sélection en cours reste.
                            f.keep_shown_selected(Pane::Remote);
                        }
                        let sid = self.tabs[i].session.id;
                        self.remember(sid, Some(cwd), None);
                        if moved {
                            return self.after_move(i, Pane::Remote);
                        }
                    }
                    Err(e) => {
                        f.path_input = f.cwd.clone();
                        f.status = format!("Erreur : {e}");
                    }
                }
            }
            Msg::HoverFile(h) => {
                if let Some(t) = self.active_tab() {
                    t.files.hovered = h;
                }
            }
            Msg::Open(name) => {
                self.dnd = None;
                if let Some(t) = self.active_tab() {
                    let is_dir = t.files.entries.iter().any(|e| e.name == name && e.is_dir);
                    if is_dir {
                        let dir = remote::join(&t.files.cwd, &name);
                        return list(t, dir);
                    }
                    t.files.selected = vec![name.clone()];
                    if self.store.layout.show_local {
                        return self.update(Msg::DownloadInto(vec![name]));
                    }
                    return self.update(Msg::Download);
                }
            }
            Msg::Up => {
                if let Some(t) = self.active_tab() {
                    let dir = remote::parent(&t.files.cwd);
                    return list(t, dir);
                }
            }
            Msg::Refresh => {
                if let Some(t) = self.active_tab() {
                    let dir = t.files.cwd.clone();
                    return list(t, dir);
                }
            }
            Msg::PathInput(p) => {
                if let Some(t) = self.active_tab() {
                    t.files.path_input = p;
                }
            }
            Msg::PathSubmit => {
                if let Some(t) = self.active_tab() {
                    let dir = t.files.path_input.clone();
                    return list(t, dir);
                }
            }
            Msg::RowPress(pane, name) => {
                let m = self.modifiers;
                let Some(t) = self.active_tab() else { return Task::none() };
                let f = &mut t.files;
                f.last_pane = pane;
                let (sel, anchor, entries) = match pane {
                    Pane::Remote => {
                        f.confirm_delete = false;
                        (&mut f.selected, &mut f.anchor, &f.entries)
                    }
                    Pane::Local => (&mut f.local_selected, &mut f.local_anchor, &f.local_entries),
                };
                let mut collapse_to = None;
                if !m.command() && !m.shift() && sel.len() > 1 && sel.contains(&name) {
                    // On garde la sélection pour pouvoir la glisser.
                    collapse_to = Some(name.clone());
                } else {
                    click_select(sel, anchor, entries, &name, m);
                    f.keep_shown_selected(pane); // une plage saute les lignes filtrées
                }
                let sel = f.selection(pane).0;
                if !sel.contains(&name) {
                    self.dnd = None; // Ctrl+clic qui retire l'élément : rien à glisser
                    return Task::none();
                }
                let names = sel.clone();
                let tab = t.id;
                self.dnd = Some(Dnd { tab, src: pane, names, collapse_to, origin: None, pos: Point::ORIGIN, active: false });
            }
            Msg::PressMove(p) => {
                let size = self.window_size;
                let Some(d) = self.dnd.as_mut() else { return Task::none() };
                d.pos = p;
                match d.origin {
                    None => d.origin = Some(p),
                    // Au-delà de quelques pixels avec le bouton enfoncé : c'est un glisser.
                    Some(o) if !d.active && (o.x - p.x).abs() + (o.y - p.y).abs() > 6.0 => d.active = true,
                    _ => {}
                }
                // Un fichier de la cible qui sort de la fenêtre : glisser vers l'explorateur.
                let outside = p.x <= 0.0 || p.y <= 0.0 || p.x >= size.width - 1.0 || p.y >= size.height - 1.0;
                if d.active && d.src == Pane::Remote && outside {
                    return self.update(Msg::CursorLeft);
                }
            }
            Msg::CursorLeft => {
                if let Some(d) = self.dnd.take()
                    && d.active && d.src == Pane::Remote
                        && let Some(i) = self.tab_index(d.tab) {
                            return start_drag_out(&mut self.tabs[i], d.names);
                        }
            }
            Msg::HoverPane(p) => self.hover_pane = p,
            Msg::MouseUp => {
                for t in &mut self.tabs {
                    for j in &mut t.files.jobs {
                        if let Work::DragOut { released, .. } = &mut j.work {
                            *released = true;
                        }
                    }
                }
                let Some(d) = self.dnd.take() else { return Task::none() };
                let Some(i) = self.tab_index(d.tab) else { return Task::none() };
                if !d.active {
                    if let Some(only) = d.collapse_to {
                        let f = &mut self.tabs[i].files;
                        match d.src {
                            Pane::Remote => f.selected = vec![only],
                            Pane::Local => f.local_selected = vec![only],
                        }
                    }
                    return Task::none();
                }
                match (d.src, self.hover_pane) {
                    (Pane::Remote, Some(Pane::Local)) => return self.update(Msg::DownloadInto(d.names)),
                    (Pane::Local, Some(Pane::Remote)) => {
                        let dir = self.tabs[i].files.local_dir.clone();
                        return self.update(Msg::UploadPicked(Some(d.tab), d.names.iter().map(|n| dir.join(n)).collect()));
                    }
                    _ => {}
                }
            }
            Msg::LocalListed(id, n, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let f = &mut self.tabs[i].files;
                if !f.local_listing.finish(n) {
                    return Task::none();
                }
                match res {
                    Ok((dir, entries)) => {
                        f.local_input = dir.display().to_string();
                        let from = std::mem::replace(&mut f.local_dir, dir.clone());
                        let moved = from != dir;
                        f.local_entries = entries;
                        remote::sort_entries(&mut f.local_entries, self.store.layout.local_sort, self.store.layout.local_desc);
                        if moved {
                            f.filter[Pane::Local as usize].clear();
                            f.local_selected.clear();
                            let left = from.file_name().map(|n| n.to_string_lossy().into_owned());
                            f.local_selected.extend(left.filter(|n| from.parent() == Some(&dir) && f.local_entries.iter().any(|e| e.name == *n)));
                            f.local_anchor = f.local_selected.first().cloned();
                        } else {
                            f.keep_shown_selected(Pane::Local);
                        }
                        let sid = self.tabs[i].session.id;
                        self.remember(sid, None, Some(dir.display().to_string()));
                        if moved {
                            return self.after_move(i, Pane::Local);
                        }
                    }
                    Err(e) => {
                        f.local_input = f.local_dir.display().to_string();
                        f.status = format!("Erreur : {e}");
                    }
                }
            }
            Msg::LocalOpen(name) => {
                self.dnd = None;
                if let Some(t) = self.active_tab() {
                    let path = t.files.local_dir.join(&name);
                    if path.is_dir() {
                        return list_local(t, path);
                    }
                    if t.local {
                        return open_path(path);
                    }
                    // Double-clic sur un fichier du PC : envoi dans le dossier courant de la cible.
                    return self.update(Msg::UploadPicked(None, vec![path]));
                }
            }
            Msg::LocalHover(h) => {
                if let Some(t) = self.active_tab() {
                    t.files.local_hovered = h;
                }
            }
            Msg::LocalUp => {
                if let Some(t) = self.active_tab()
                    && let Some(parent) = t.files.local_dir.parent().map(|p| p.to_path_buf()) {
                        return list_local(t, parent);
                    }
            }
            Msg::LocalRefresh => {
                if let Some(t) = self.active_tab() {
                    let dir = t.files.local_dir.clone();
                    return list_local(t, dir);
                }
            }
            Msg::LocalInput(v) => {
                if let Some(t) = self.active_tab() {
                    t.files.local_input = v;
                }
            }
            Msg::LocalSubmit => {
                if let Some(t) = self.active_tab() {
                    let dir = PathBuf::from(t.files.local_input.trim());
                    return list_local(t, dir);
                }
            }
            Msg::LocalBrowse => {
                let Some(t) = self.active_tab() else { return Task::none() };
                let (id, start) = (t.id, t.files.local_dir.clone());
                return Task::perform(rfd::AsyncFileDialog::new().set_title("Dossier du PC").set_directory(start).pick_folder(), move |p| {
                    p.map_or(Msg::Noop, |h| Msg::LocalBrowsed(id, h.path().to_path_buf()))
                });
            }
            Msg::LocalBrowsed(id, p) => {
                if let Some(i) = self.tab_index(id) {
                    return list_local(&mut self.tabs[i], p);
                }
            }
            Msg::Modifiers(m) => self.modifiers = m,
            Msg::ListScroll(pane, y) => self.list_scroll[pane as usize] = y,
            Msg::FileMenuOpen(pane, name) => {
                if let Some(t) = self.active_tab() {
                    let f = &mut t.files;
                    f.last_pane = pane;
                    let sel = match pane {
                        Pane::Remote => &mut f.selected,
                        Pane::Local => &mut f.local_selected,
                    };
                    if !sel.contains(&name) {
                        *sel = vec![name];
                    }
                    // Position dans la fenêtre ; le menu est dessiné par-dessus tout.
                    self.file_menu = Some(FileMenu { pane, at: *CURSOR.lock().unwrap() });
                }
            }
            Msg::CopyPath(p) => {
                self.notify(format!("Copié : {p}"));
                return iced::clipboard::write(p);
            }
            Msg::LocalOpenSystem(name) => {
                if let Some(t) = self.active_tab() {
                    return open_path(t.files.local_dir.join(name));
                }
            }
            Msg::LocalReveal(name) => {
                if let Some(t) = self.active_tab() {
                    let p = t.files.local_dir.join(name);
                    return Task::perform(
                        async move { tokio::task::spawn_blocking(move || opener::reveal(&p).map_err(|e| e.to_string())).await.map_err(|e| e.to_string())? },
                        |r: Result<(), String>| match r {
                            Ok(()) => Msg::Noop,
                            Err(e) => Msg::EditOpened(Err(e)),
                        },
                    );
                }
            }
            Msg::Filter(pane, text) => {
                let Some(i) = self.active else { return Task::none() };
                let f = &mut self.tabs[i].files;
                f.filter[pane as usize] = text;
                f.last_pane = pane;
                f.keep_shown_selected(pane);
                return self.scroll_top(i, pane);
            }
            Msg::FilterOpen(pane) => {
                if let Some(t) = self.active_tab() {
                    t.files.last_pane = pane;
                }
                return self.list_key(Shortcut::ListOpen);
            }
            Msg::SortBy(pane, key) => {
                let l = &mut self.store.layout;
                let (k, d) = match pane {
                    Pane::Remote => (&mut l.remote_sort, &mut l.remote_desc),
                    Pane::Local => (&mut l.local_sort, &mut l.local_desc),
                };
                if *k == key {
                    *d = !*d;
                } else {
                    *k = key;
                    // Taille et date : du plus grand / récent au plus petit / ancien d'abord.
                    *d = key != remote::SortKey::Name;
                }
                self.apply_sorts();
                self.save_store();
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
