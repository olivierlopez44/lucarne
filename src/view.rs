//! Toutes les vues de l'application.

use super::{App, AuthMethod, COMPACT_WIDTH, Conn, Dnd, Ed, Entry, Files, KeyAssist, Msg, Pane, Session, Split, Tab, remote};
use remote::SortKey;
use crate::remote::ConnectError;
use crate::style::{self as st, ic, icon};
use iced::widget::text::Wrapping;
use iced::widget::{
    Space, Tooltip, button, column, container, mouse_area, progress_bar, row, scrollable, stack, text,
    text_input, tooltip,
};
use iced::{Alignment, Color, Element, Length, Padding};

/// Couleur du point d'état d'une connexion.
fn conn_color(c: &Conn) -> Color {
    match c {
        Conn::Ready(_) => st::c().success,
        Conn::Failed(_) => st::c().danger,
        Conn::Lost { .. } | Conn::Connecting => st::c().star,
        Conn::NeedSecret => st::c().faint,
    }
}

impl App {
    pub(crate) fn view(&self) -> Element<'_, Msg> {
        let layout = &self.store.layout;
        let content: Element<Msg> = if self.prefs_open {
            view_prefs(&self.store.prefs)
        } else if self.about_open {
            view_about()
        } else if self.history_open {
            self.view_history()
        } else if self.snippets_open {
            self.view_snippets()
        } else if let Some(s) = &self.editor {
            view_editor(s, self.store.groups(), &self.key_assist, self.store.sessions.iter().all(|x| x.id != s.id))
        } else if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)).filter(|t| t.local) {
            let f = &tab.files;
            let dragging_from = self.dnd.as_ref().filter(|d| d.active).map(|d| d.src);
            row![
                container(view_local(f, dragging_from, self.hover_pane, false, layout, layout.files_width >= 360.0))
                    .padding(Padding { top: 16.0, left: 16.0, right: 16.0, bottom: 12.0 })
                    .width(layout.files_width)
                    .height(Length::Fill)
                    .style(st::bg(st::c().bg)),
                splitter(Split::Files, self.drag),
                view_terminal(tab, false, false, self.snippet_bar(tab), self.snippet_confirm_banner()),
            ]
            .height(Length::Fill)
            .into()
        } else if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) {
            row![
                container(view_files(tab, self.hovering_file, self.dnd.as_ref(), self.hover_pane, layout))
                    .width(layout.files_width)
                    .height(Length::Fill)
                    .style(st::bg(st::c().bg)),
                splitter(Split::Files, self.drag),
                view_terminal(tab, self.mon_open, self.store.prefs.monitor, self.snippet_bar(tab), self.snippet_confirm_banner()),
            ]
            .height(Length::Fill)
            .into()
        } else {
            empty_state()
        };

        let left: Element<Msg> = if layout.compact {
            row![self.view_rail(), vline()].into()
        } else {
            row![self.view_sidebar(), splitter(Split::Sidebar, self.drag)].into()
        };

        let mut main_col = column![self.view_tabs(), hline()];
        if self.broadcast {
            main_col = main_col.push(self.view_broadcast_bar()).push(hline());
        }
        let root: Element<Msg> = row![left, main_col.push(content).width(Length::Fill)].into();
        let root: Element<Msg> = if self.toasts.is_empty() { root } else { stack![root, self.view_toasts()].into() };
        // Menu clic droit des fichiers, dessiné par-dessus tout, là où on a cliqué.
        let root: Element<Msg> = match (self.file_menu, self.active.and_then(|i| self.tabs.get(i))) {
            (Some(m), Some(tab)) if self.editor.is_none() => {
                let f = &tab.files;
                let items = match m.pane {
                    Pane::Remote => remote_menu(f, self.store.layout.show_local),
                    Pane::Local => local_menu(f, matches!(f.conn, Conn::Ready(_))),
                };
                let (w, h) = (230.0, if m.pane == Pane::Remote { 230.0 } else { 160.0 });
                let x = m.at.x.min(self.window_size.width - w - 8.0).max(0.0);
                let y = m.at.y.min(self.window_size.height - h - 8.0).max(0.0);
                stack![
                    root,
                    container(container(items).padding(5).width(w).style(st::menu)).padding(Padding { top: y, left: x, right: 0.0, bottom: 0.0 }),
                ]
                .into()
            }
            _ => root,
        };

        // Vignette du fichier glissé, qui suit le curseur.
        match &self.dnd {
            Some(d) if d.active => {
                let chip = container(
                    row![
                        icon(ic::FILE).size(13).color(st::c().accent),
                        text(match d.names.as_slice() {
                            [one] => one.clone(),
                            many => format!("{} éléments", many.len()),
                        })
                        .size(12.5)
                    ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                )
                .padding([5, 10])
                .style(st::drag_chip);
                stack![
                    root,
                    container(chip).padding(Padding { left: d.pos.x + 14.0, top: d.pos.y + 10.0, right: 0.0, bottom: 0.0 })
                ]
                .into()
            }
            _ => root,
        }
    }

    /// Barre latérale réduite : une seule colonne, favoris uniquement.
    fn view_rail(&self) -> Element<'_, Msg> {
        let mut col = column![
            hint_right(
                button(icon(ic::EXPAND).size(16)).style(st::ghost).padding(8).on_press(Msg::ToggleCompact),
                "Afficher toutes les sessions",
            ),
            hint_right(
                button(icon(ic::PLUS).size(16)).style(st::ghost).padding(8).on_press(Msg::NewSession),
                "Nouvelle session",
            ),
            container(Space::new()).height(1).width(28).style(st::hairline),
        ]
        .spacing(6)
        .align_x(Alignment::Center);

        let favs: Vec<&Session> = self.store.sorted().into_iter().filter(|s| s.favorite).collect();
        for s in &favs {
            let tab = self.tabs.iter().find(|t| t.session.id == s.id);
            let badge = container(text(initials(&s.label())).size(12).font(st::UI_SEMI))
                .center_x(38)
                .center_y(38)
                .style(st::avatar(tab.is_some()));
            let mut item = column![badge].spacing(3).align_x(Alignment::Center);
            if let Some(t) = tab {
                item = item.push(container(Space::new().width(5).height(5)).style(st::dot(conn_color(&t.files.conn))));
            }
            let tip: Element<Msg> = column![
                text(s.label()).size(12).font(st::UI_MEDIUM),
                text(format!("{}@{}:{}", s.user, s.host, s.port)).size(11).font(st::MONO).color(st::c().muted),
            ]
            .spacing(2)
            .into();
            col = col.push(
                tooltip(
                    button(item).style(st::ghost).padding(3).on_press(Msg::Connect(s.id)),
                    container(tip).padding([6, 10]).style(st::tooltip_box),
                    tooltip::Position::Right,
                )
                .gap(8),
            );
        }
        if favs.is_empty() {
            col = col.push(hint_right(
                container(icon(ic::STAR).size(15).color(st::c().faint)).padding(8),
                "Aucun favori : marque une session avec ★",
            ));
        }

        container(column![scrollable(col).direction(thin_scroll()).height(Length::Fill), self.sidebar_footer(true)].align_x(Alignment::Center))
            .padding([12, 0])
            .center_x(COMPACT_WIDTH)
            .height(Length::Fill)
            .style(st::sidebar)
            .into()
    }

    fn view_sidebar(&self) -> Element<'_, Msg> {
        let brand = row![
            container(icon(ic::TERMINAL).size(14).color(st::c().accent))
                .padding(6)
                .style(st::notice(st::c().accent)),
            text("Lucarne").size(14).font(st::UI_SEMI),
            Space::new().width(Length::Fill),
            hint(
                button(icon(ic::COLLAPSE).size(15)).style(st::ghost).padding(6).on_press(Msg::ToggleCompact),
                "Réduire : favoris sur une colonne"
            ),
            hint(
                button(icon(ic::PLUS).size(16)).style(st::ghost).padding(6).on_press(Msg::NewSession),
                "Nouvelle session"
            ),
        ]
        .spacing(4)
        .align_y(Alignment::Center);

        let search = container(
            row![
                icon(ic::SEARCH).size(13).color(st::c().faint),
                text_input("Rechercher…  (Ctrl+F)", &self.search)
                    .id(crate::search_id())
                    .on_input(Msg::Search)
                    .size(12.5)
                    .padding([6, 0])
                    .style(st::input_bare),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([1, 10])
        .style(st::field_box);

        // Sections : Favoris, puis un groupe par dossier, puis « Sans groupe ».
        let searching = !self.search.trim().is_empty();
        let visible: Vec<&Session> = self.store.sorted().into_iter().filter(|s| s.matches(&self.search)).collect();
        let mut sections: Vec<(String, Option<String>, Vec<&Session>)> = vec![];
        let mut counts: Vec<usize> = vec![];
        let favs: Vec<&Session> = visible.iter().copied().filter(|s| s.favorite).collect();
        if !favs.is_empty() {
            sections.push(("Favoris".into(), None, favs));
        }
        for g in self.store.groups() {
            let total = visible.iter().filter(|s| s.group.trim() == g).count();
            let items: Vec<&Session> =
                visible.iter().copied().filter(|s| !s.favorite && s.group.trim() == g).collect();
            if !items.is_empty() {
                sections.push((g.clone(), Some(g), items));
                counts.push(total);
            }
        }
        let loose: Vec<&Session> =
            visible.iter().copied().filter(|s| !s.favorite && s.group.trim().is_empty()).collect();
        if !loose.is_empty() {
            let title = if sections.is_empty() { "Sessions" } else { "Sans groupe" };
            sections.push((title.into(), None, loose));
        }

        let mut list = column![].spacing(2);
        let mut counts = counts.into_iter();
        for (title, group, items) in sections {
            let count = if group.is_some() { counts.next().unwrap_or(items.len()) } else { items.len() };
            let collapsed = !searching
                && group.as_ref().is_some_and(|g| self.store.layout.collapsed_groups.contains(g));
            let header: Element<Msg> = match &group {
                Some(g) => button(
                    row![
                        icon(if collapsed { ic::CHEVRON_RIGHT } else { ic::CHEVRON_DOWN }).size(11).color(st::c().faint),
                        st::caption(&title),
                        Space::new().width(Length::Fill),
                        text(count.to_string()).size(10.5).color(st::c().faint),
                        hint(
                            button(icon(ic::LAYERS).size(12)).style(st::ghost).padding(3).on_press(Msg::OpenGroup(g.clone())),
                            "Ouvrir toutes les cibles du groupe",
                        ),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .style(st::ghost)
                .padding([4, 6])
                .width(Length::Fill)
                .on_press(Msg::ToggleGroup(g.clone()))
                .into(),
                None => container(st::caption(&title)).padding([4, 6]).into(),
            };
            list = list.push(container(header).padding(Padding { top: 10.0, bottom: 2.0, left: 4.0, right: 0.0 }));
            if !collapsed {
                for s in items {
                    list = list.push(self.session_row(s));
                }
            }
        }
        if visible.is_empty() {
            let msg = if self.store.sessions.is_empty() {
                "Aucune session.\nCrée-en une avec +"
            } else {
                "Aucune session ne correspond."
            };
            list = list.push(container(text(msg).size(12).color(st::c().muted)).padding(10));
        }

        container(
            column![brand, search, scrollable(list).height(Length::Fill).direction(thin_scroll()), self.sidebar_footer(false)].spacing(10),
        )
            .padding(Padding { top: 12.0, bottom: 12.0, left: 10.0, right: 10.0 })
            .width(self.store.layout.sidebar_width)
            .height(Length::Fill)
            .style(st::sidebar)
            .into()
    }

    /// Boutons du bas : thème, historique, à propos, préférences.
    fn sidebar_footer(&self, vertical: bool) -> Element<'_, Msg> {
        let light = self.store.prefs.light;
        let b = |ico: char, msg: Msg, label: &'static str| -> Element<'static, Msg> {
            let btn = button(icon(ico).size(15)).style(st::ghost).padding(7).on_press(msg);
            if vertical { hint_right(btn, label) } else { tooltip(btn, container(text(label).size(11.5)).padding([4, 8]).style(st::tooltip_box), tooltip::Position::Top).gap(4).into() }
        };
        let items = [
            b(if light { ic::MOON } else { ic::SUN }, Msg::ToggleTheme, if light { "Thème sombre" } else { "Thème clair" }),
            b(ic::ZAP, Msg::OpenSnippets(None), "Commandes favorites"),
            b(ic::HISTORY, Msg::OpenHistory, "Historique des transferts"),
            b(ic::SETTINGS, Msg::OpenPrefs, "Préférences"),
            b(ic::INFO, Msg::OpenAbout, "À propos et raccourcis"),
        ];
        if vertical {
            column(items).spacing(2).align_x(Alignment::Center).into()
        } else {
            container(row(items).spacing(2)).padding(Padding { top: 6.0, ..Padding::ZERO }).into()
        }
    }

    fn session_row<'a>(&'a self, s: &'a Session) -> Element<'a, Msg> {
        let tab = self.tabs.iter().find(|t| t.session.id == s.id);
        let open = tab.is_some();
        let confirm = self.confirm_delete_session == Some(s.id);
        let hovered = self.hovered_session == Some(s.id) || confirm;

        let leading = container(icon(ic::SERVER).size(14).color(if open { st::c().accent } else { st::c().muted }))
            .padding(7)
            .style(st::bg(if open { st::alpha(st::c().accent, 0.12) } else { st::c().surface }));

        let one_line = |t: text::Text<'a>| t.wrapping(Wrapping::None).width(Length::Fill);
        // Place réelle du texte : largeur de la barre moins l'icône, les marges
        // et, au survol, les boutons d'action.
        let room = self.store.layout.sidebar_width - 12.0 - 28.0 - 10.0 - 24.0 - if hovered { 5.0 * 24.0 } else { 0.0 };
        let name = crate::fit::end(&s.label(), crate::fit::Face::Ui, 13.0, room);
        let addr = crate::fit::middle(&format!("{}@{}:{}", s.user, s.host, s.port), crate::fit::Face::Mono, 11.0, room, 6);
        let body = column![
            one_line(text(name).size(13).font(st::UI_MEDIUM)),
            one_line(text(addr).size(11).font(st::MONO).color(st::c().faint)),
        ]
        .spacing(2)
        .width(Length::Fill)
        .clip(true);

        let mut line = row![leading, body].spacing(10).align_y(Alignment::Center);

        // Actions visibles seulement au survol, pour garder la liste épurée.
        if hovered {
            let star = button(icon(ic::STAR).size(13).color(if s.favorite { st::c().star } else { st::c().muted }))
                .style(st::ghost)
                .padding(5)
                .on_press(Msg::ToggleFavorite(s.id));
            let edit = hint(button(icon(ic::PENCIL).size(13)).style(st::ghost).padding(5).on_press(Msg::EditSession(s.id)), "Modifier");
            let dup = hint(button(icon(ic::COPY).size(13)).style(st::ghost).padding(5).on_press(Msg::DuplicateSession(s.id)), "Dupliquer la session");
            let more: Element<Msg> = if open {
                hint(
                    button(icon(ic::PLUS).size(13)).style(st::ghost).padding(5).on_press(Msg::ConnectNew(s.id)),
                    "Ouvrir un onglet de plus (ou Ctrl+clic)",
                )
                .into()
            } else {
                Space::new().into()
            };
            let del: Element<Msg> = if confirm {
                button(text("Supprimer").size(11)).style(st::danger_soft).padding([3, 7]).on_press(Msg::DeleteSession(s.id)).into()
            } else {
                button(icon(ic::TRASH).size(13)).style(st::ghost_danger).padding(5).on_press(Msg::DeleteSession(s.id)).into()
            };
            line = line.push(row![more, star, dup, edit, del].align_y(Alignment::Center));
        } else if let Some(t) = tab {
            line = line.push(container(Space::new().width(6).height(6)).style(st::dot(conn_color(&t.files.conn))));
        }

        mouse_area(button(line).style(st::list_row).padding([6, 6]).width(Length::Fill).on_press(Msg::Connect(s.id)))
            .on_middle_press(Msg::ConnectNew(s.id))
            .on_enter(Msg::HoverSession(Some(s.id)))
            .on_exit(Msg::HoverSession(None))
            .into()
    }

    fn view_tabs(&self) -> Element<'_, Msg> {
        let mut r = row![].spacing(4).align_y(Alignment::Center);
        for (i, t) in self.tabs.iter().enumerate() {
            let active = self.active == Some(i) && self.editor.is_none();
            let mut chip = row![].spacing(8).align_y(Alignment::Center);
            if self.broadcast && !t.local {
                chip = chip.push(hint(
                    button(
                        container(icon(if t.broadcast_on { ic::CHECK } else { ' ' }).size(10).color(st::c().on_accent))
                            .center_x(14)
                            .center_y(14)
                            .style(st::bg(if t.broadcast_on { st::c().star } else { st::c().border_strong })),
                    )
                    .style(st::ghost)
                    .padding(0)
                    .on_press(Msg::BroadcastInclude(t.id)),
                    "Inclure dans la diffusion",
                ));
            }
            chip = chip
                .push(if t.local {
                    Element::from(icon(ic::LAPTOP).size(11).color(st::c().accent))
                } else {
                    container(Space::new().width(6).height(6)).style(st::dot(conn_color(&t.files.conn))).into()
                })
                .push(text(crate::fit::end(&tab_label(&self.tabs, i), crate::fit::Face::Ui, 12.5, 170.0)).size(12.5).wrapping(Wrapping::None));
            if t.log_path.is_some() {
                chip = chip.push(hint(text("REC").size(9.5).font(st::UI_SEMI).color(st::c().danger), "Journal en cours"));
            }
            chip = chip.push(button(icon(ic::X).size(11)).style(st::ghost).padding(3).on_press(Msg::CloseTab(i)));
            r = r.push(
                button(chip)
                .style(st::tab(active))
                .padding(Padding { top: 4.0, bottom: 4.0, left: 10.0, right: 4.0 })
                .on_press(Msg::SelectTab(i)),
            );
        }
        if self.tabs.is_empty() {
            r = r.push(text("Aucune connexion ouverte").size(12).color(st::c().faint));
        }
        let bc = hint(
            button(
                row![icon(ic::MEGAPHONE).size(14), text("Diffusion").size(12)].spacing(6).align_y(Alignment::Center),
            )
                        .style({
                let on = self.broadcast;
                move |t: &iced::Theme, s| if on { st::tab(true)(t, s) } else { st::ghost(t, s) }
            })
            .padding([5, 10])
            .on_press_maybe((self.tabs.len() > 1 || self.broadcast).then_some(Msg::ToggleBroadcast)),
            "Taper la même chose dans plusieurs cibles",
        );
        let local = hint(
            button(row![icon(ic::LAPTOP).size(14), text("Terminal local").size(12)].spacing(6).align_y(Alignment::Center))
                .style(st::ghost)
                .padding([5, 10])
                .on_press(Msg::OpenLocalTerm),
            "Un shell sur ce PC (PowerShell…) · Ctrl+Maj+L",
        );
        container(
            row![
                container(scrollable(r).direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(2).scroller_width(2),
                )))
                .width(Length::Fill),
                local,
                bc,
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([8, 10])
        .height(46)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .style(st::bg(st::c().bg_sidebar))
        .into()
    }

    /// Bandeau sous les onglets en mode diffusion.
    fn view_broadcast_bar(&self) -> Element<'_, Msg> {
        let n = self.tabs.iter().filter(|t| t.broadcast_on && matches!(t.files.conn, Conn::Ready(_))).count();
        container(
            row![
                icon(ic::MEGAPHONE).size(14).color(st::c().star),
                column![
                    text(format!("Diffusion vers {n} cible(s)")).size(12.5).font(st::UI_MEDIUM),
                    text("Ce que tu tapes dans le terminal actif part aussi dans les onglets cochés.").size(11).color(st::c().muted),
                ]
                .spacing(1),
                container(
                    text_input("Commande pour toutes les cibles…", &self.broadcast_line)
                        .on_input(Msg::BroadcastLine)
                        .on_submit(Msg::BroadcastSend)
                        .font(st::MONO)
                        .size(12.5)
                        .padding([7, 10])
                        .style(st::input),
                )
                .width(Length::Fill),
                button(row![icon(ic::SEND).size(13), text("Envoyer").size(12.5)].spacing(6))
                    .style(st::primary)
                    .padding([7, 12])
                    .on_press_maybe((!self.broadcast_line.trim().is_empty() && n > 0).then_some(Msg::BroadcastSend)),
                button(icon(ic::X).size(13)).style(st::ghost).padding(6).on_press(Msg::ToggleBroadcast),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .padding([8, 14])
        .width(Length::Fill)
        .style(st::banner(st::c().star))
        .into()
    }

    /// Notifications en bas à droite.
    fn view_toasts(&self) -> Element<'_, Msg> {
        let mut col = column![].spacing(8).align_x(Alignment::End);
        for t in &self.toasts {
            let ico = if t.error { ic::ALERT } else { ic::CHECK };
            let color = if t.error { st::c().danger } else { st::c().success };
            col = col.push(
                container(
                    row![
                        icon(ico).size(14).color(color),
                        text(&t.text).size(12.5).width(Length::Fill),
                        button(icon(ic::X).size(11)).style(st::ghost).padding(3).on_press(Msg::ToastClose(t.id)),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding([9, 12])
                .max_width(420)
                .style(st::toast(t.error)),
            );
        }
        container(col).align_right(Length::Fill).align_bottom(Length::Fill).padding(18).into()
    }

    /// Historique des transferts.
    /// Boutons des commandes favorites de la session, au-dessus du terminal.
    fn snippet_bar<'a>(&'a self, tab: &'a Tab) -> Element<'a, Msg> {
        let list = lucarne::snippets::for_session(&self.store.snippets, &tab.session);
        let ready = tab.term.is_some();
        let mut r = row![].spacing(6).align_y(Alignment::Center);
        for sn in &list {
            let mut chip = row![
                icon(ic::ZAP).size(11).color(if sn.needs_confirm() { st::c().danger } else { st::c().accent }),
                text(crate::fit::end(&sn.label(), crate::fit::Face::Ui, 12.0, 150.0)).size(12).wrapping(Wrapping::None),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            if !sn.key.is_empty() {
                chip = chip.push(container(text(&sn.key).size(9.5).font(st::MONO).color(st::c().muted)).padding([0, 4]).style(st::key_badge));
            }
            let tip = format!(
                "{}{}{}\nClic droit : modifier",
                sn.command.lines().next().unwrap_or(""),
                if sn.abbrev.is_empty() { String::new() } else { format!("\nAbréviation : {} + Entrée", sn.abbrev) },
                if sn.needs_confirm() { "\nDemande confirmation" } else { "" },
            );
            let btn = button(chip).style(st::outline).padding([3, 8]).on_press_maybe(ready.then_some(Msg::RunSnippet(sn.id)));
            r = r.push(
                mouse_area(tooltip(btn, container(text(tip).size(11.5)).padding([4, 8]).style(st::tooltip_box), tooltip::Position::Bottom).gap(4))
                    .on_right_press(Msg::OpenSnippets(Some(sn.id))),
            );
        }
        let add = button(
            row![icon(ic::PLUS).size(12), text(if list.is_empty() { "Commande favorite" } else { "" }).size(11.5)]
                .spacing(4)
                .align_y(Alignment::Center),
        )
        .style(st::ghost)
        .padding([3, 6])
        .on_press(Msg::NewSnippet);
        r = r.push(hint(add, "Nouvelle commande favorite (bouton, raccourci, abréviation)"));
        if !list.is_empty() {
            r = r.push(hint(button(icon(ic::SETTINGS).size(12)).style(st::ghost).padding([3, 6]).on_press(Msg::OpenSnippets(None)), "Gérer les commandes"));
        }
        scrollable(r)
            .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::new().width(3).scroller_width(3)))
            .width(Length::Fill)
            .into()
    }

    /// Bandeau « Envoyer cette commande ? » (commande dangereuse ou demandée).
    fn snippet_confirm_banner(&self) -> Option<Element<'_, Msg>> {
        let (id, _) = self.snippet_confirm?;
        let sn = self.store.snippets.iter().find(|x| x.id == id)?;
        let a = self.active?;
        let mut n = 1;
        if self.broadcast && self.tabs[a].broadcast_on {
            n += self.tabs.iter().enumerate().filter(|(i, t)| *i != a && t.broadcast_on && matches!(t.files.conn, Conn::Ready(_))).count();
        }
        let target = if n > 1 { format!("{} et {} autre(s) cible(s) en diffusion", self.tabs[a].session.label(), n - 1) } else { self.tabs[a].session.label() };
        Some(
            container(
                row![
                    icon(ic::ALERT).size(16).color(st::c().danger),
                    column![
                        text(format!("Envoyer « {} » ?", sn.label())).size(12.5).font(st::UI_MEDIUM),
                        text(crate::fit::end(&sn.command.replace('\n', " ; "), crate::fit::Face::Mono, 11.5, 360.0)).size(11.5).font(st::MONO),
                        text(format!("vers {target}")).size(11).color(st::c().muted),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(text("Annuler").size(12.5)).style(st::outline).padding([6, 12]).on_press(Msg::SnippetConfirm(false)),
                    button(text("Envoyer").size(12.5)).style(st::danger_soft).padding([6, 12]).on_press(Msg::SnippetConfirm(true)),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .style(st::notice(st::c().danger))
            .into(),
        )
    }

    /// Écran de gestion des commandes favorites.
    fn view_snippets(&self) -> Element<'_, Msg> {
        use lucarne::snippets::Scope;
        let sel = self.snippet_form.as_ref().map(|f| f.s.id);
        let mut list = column![].spacing(2);
        for sn in &self.store.snippets {
            let scope = match &sn.scope {
                Scope::Toutes => "toutes les sessions".to_string(),
                Scope::Groupe(g) => format!("groupe {g}"),
                Scope::Session(id) => self.store.sessions.iter().find(|x| x.id == *id).map(|x| x.label()).unwrap_or_else(|| "session supprimée".into()),
            };
            let mut badges = row![text(crate::fit::end(&scope, crate::fit::Face::Ui, 11.0, 150.0)).size(11).color(st::c().faint)].spacing(6);
            if !sn.key.is_empty() {
                badges = badges.push(container(text(&sn.key).size(9.5).font(st::MONO).color(st::c().muted)).padding([0, 4]).style(st::key_badge));
            }
            if !sn.abbrev.is_empty() {
                badges = badges.push(container(text(&sn.abbrev).size(9.5).font(st::MONO).color(st::c().accent)).padding([0, 4]).style(st::key_badge));
            }
            list = list.push(
                button(
                    column![
                        row![
                            icon(ic::ZAP).size(12).color(if sn.needs_confirm() { st::c().danger } else { st::c().accent }),
                            text(crate::fit::end(&sn.label(), crate::fit::Face::Ui, 13.0, 230.0)).size(13).font(st::UI_MEDIUM).wrapping(Wrapping::None),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        text(crate::fit::end(sn.command.lines().next().unwrap_or(""), crate::fit::Face::Mono, 11.0, 250.0)).size(11).font(st::MONO).color(st::c().muted).wrapping(Wrapping::None),
                        badges,
                    ]
                    .spacing(3),
                )
                .style(st::segment(sel == Some(sn.id)))
                .padding([7, 10])
                .width(Length::Fill)
                .on_press(Msg::OpenSnippets(Some(sn.id))),
            );
        }
        if self.store.snippets.is_empty() {
            list = list.push(
                text("Aucune commande. Exemples : « Statut » systemctl status app, « Logs » journalctl -f -u app, « Arrêt » shutdown -h now avec l'abréviation toto.")
                    .size(12)
                    .color(st::c().faint),
            );
        }
        let form: Element<Msg> = match &self.snippet_form {
            Some(f) => self.snippet_form_view(f),
            None => container(text("Choisis une commande ou crée-en une.").size(12.5).color(st::c().faint)).center(Length::Fill).into(),
        };
        let head = row![
            column![
                text("Commandes favorites").size(18).font(st::UI_SEMI),
                text("Un clic, un raccourci clavier, ou une abréviation tapée dans le terminal (ex. toto + Entrée → shutdown).")
                    .size(12)
                    .color(st::c().muted),
            ]
            .spacing(3)
            .width(Length::Fill),
            button(row![icon(ic::PLUS).size(13), text("Nouvelle").size(12.5)].spacing(6).align_y(Alignment::Center))
                .style(st::primary)
                .padding([6, 12])
                .on_press(Msg::NewSnippet),
            button(icon(ic::X).size(14)).style(st::ghost).padding(7).on_press(Msg::Shortcut(crate::Shortcut::Escape)),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let body = row![
            container(scrollable(list).direction(thin_scroll()).height(Length::Fill)).width(300),
            container(Space::new()).width(1).height(Length::Fill).style(st::hairline),
            container(scrollable(form).direction(thin_scroll()).height(Length::Fill)).width(Length::Fill),
        ]
        .spacing(16)
        .height(Length::Fill);
        container(container(column![head, body].spacing(16)).padding(24).max_width(1000).height(Length::Fill).style(st::card))
            .center_x(Length::Fill)
            .padding(24)
            .height(Length::Fill)
            .style(st::bg(st::c().bg))
            .into()
    }

    fn snippet_form_view<'a>(&'a self, f: &'a crate::SnippetForm) -> Element<'a, Msg> {
        use crate::SnippetEd as E;
        use lucarne::snippets::Scope;
        let ed = |e: E| Msg::SnippetEdit(e);
        let label = |t: &'static str| text(t).size(11.5).font(st::UI_MEDIUM).color(st::c().muted);
        let help = |t: &'static str| text(t).size(11).color(st::c().faint);
        let s = &f.s;

        let key_btn_label = if f.capturing {
            "Appuie sur la touche… (Échap pour annuler)".to_string()
        } else if s.key.is_empty() {
            "Choisir une touche".to_string()
        } else {
            s.key.clone()
        };
        let mut key_row = row![
            button(row![icon(ic::KEYBOARD).size(13), text(key_btn_label).size(12.5)].spacing(8).align_y(Alignment::Center))
                .style(if f.capturing { st::primary } else { st::outline })
                .padding([7, 12])
                .on_press(ed(E::Capture)),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if !s.key.is_empty() && !f.capturing {
            key_row = key_row.push(hint(button(icon(ic::X).size(13)).style(st::ghost).padding(6).on_press(ed(E::ClearKey)), "Retirer le raccourci"));
        }

        // Portée.
        let groups = self.store.groups();
        let sessions: Vec<SessionChoice> = self.store.sessions.iter().map(|x| SessionChoice { id: x.id, label: x.label() }).collect();
        let active_session = self.active.and_then(|a| self.tabs.get(a)).map(|t| t.session.clone());
        let first_group = active_session.as_ref().map(|x| x.group.trim().to_string()).filter(|g| !g.is_empty()).or(groups.first().cloned());
        let first_session = active_session.as_ref().map(|x| x.id).or(sessions.first().map(|x| x.id));
        let seg = |on: bool, t: &'static str, msg: Option<Msg>| button(text(t).size(12)).style(st::segment(on)).padding([5, 10]).on_press_maybe(msg);
        let mut scope = column![
            container(
                row![
                    seg(s.scope == Scope::Toutes, "Toutes les sessions", Some(ed(E::Scope(Scope::Toutes)))),
                    seg(matches!(s.scope, Scope::Groupe(_)), "Un groupe", first_group.clone().map(|g| ed(E::Scope(Scope::Groupe(g))))),
                    seg(matches!(s.scope, Scope::Session(_)), "Une session", first_session.map(|id| ed(E::Scope(Scope::Session(id))))),
                ]
                .spacing(2)
            )
            .padding(2)
            .style(st::segment_box),
        ]
        .spacing(6);
        match &s.scope {
            Scope::Groupe(g) => {
                scope = scope.push(
                    iced::widget::pick_list(groups.clone(), Some(g.clone()), move |g| Msg::SnippetEdit(E::Scope(Scope::Groupe(g)))).text_size(12.5).padding([6, 10]),
                )
            }
            Scope::Session(id) => {
                let cur = sessions.iter().find(|x| x.id == *id).cloned();
                scope = scope.push(
                    iced::widget::pick_list(sessions.clone(), cur, |c: SessionChoice| Msg::SnippetEdit(E::Scope(Scope::Session(c.id)))).text_size(12.5).padding([6, 10]),
                )
            }
            Scope::Toutes => {}
        }

        let cmd_text = f.content.text();
        let dangerous = lucarne::snippets::looks_dangerous(&cmd_text);
        let mut opts = column![
            check_row(s.enter, "Appuyer sur Entrée après la commande", ed(E::Enter(!s.enter))),
            check_row(s.confirm || dangerous, "Demander confirmation avant d'envoyer", ed(E::Confirm(!s.confirm))),
        ]
        .spacing(6);
        if dangerous {
            opts = opts.push(text("Confirmation toujours demandée : cette commande arrête, efface ou reflashe la cible.").size(11).color(st::c().danger));
        }

        let saved = self.store.snippets.iter().any(|x| x.id == s.id);
        let can_run = saved && self.active.and_then(|a| self.tabs.get(a)).is_some_and(|t| t.term.is_some());
        let mut buttons = row![].spacing(8).align_y(Alignment::Center);
        if saved {
            buttons = buttons.push(
                button(text(if f.confirm_delete { "Confirmer la suppression" } else { "Supprimer" }).size(12.5))
                    .style(if f.confirm_delete { st::danger_soft } else { st::ghost })
                    .padding([7, 12])
                    .on_press(ed(E::Delete)),
            );
        }
        buttons = buttons.push(Space::new().width(Length::Fill));
        if saved {
            buttons = buttons.push(hint(
                button(row![icon(ic::PLAY).size(12), text("Envoyer maintenant").size(12.5)].spacing(6).align_y(Alignment::Center))
                    .style(st::outline)
                    .padding([7, 12])
                    .on_press_maybe(can_run.then_some(Msg::RunSnippet(s.id))),
                "Vers le terminal de l'onglet actif",
            ));
        }
        buttons = buttons.push(button(text("Enregistrer").size(12.5)).style(st::primary).padding([7, 16]).on_press(ed(E::Save)));

        let mut col = column![
            column![label("Nom"), text_input("ex. Arrêt de la cible", &s.name).id(crate::snippet_name_id()).on_input(|v| Msg::SnippetEdit(E::Name(v))).size(13).padding([8, 10]).style(st::input)].spacing(5),
            column![
                label("Commande"),
                iced::widget::text_editor(&f.content)
                    .on_action(|a| Msg::SnippetEdit(E::Command(a)))
                    .font(st::MONO)
                    .size(12.5)
                    .height(96)
                    .padding(8)
                    .placeholder("ex. shutdown -h now"),
                help("Plusieurs lignes = plusieurs commandes, envoyées à la suite."),
            ]
            .spacing(5),
            row![
                column![
                    label("Abréviation"),
                    text_input("ex. toto", &s.abbrev).on_input(|v| Msg::SnippetEdit(E::Abbrev(v))).font(st::MONO).size(13).padding([8, 10]).style(st::input),
                    help("Tapée seule sur la ligne puis Entrée : remplacée par la commande. Pas dans vi, nano, top…"),
                ]
                .spacing(5)
                .width(Length::Fill),
                column![label("Raccourci clavier"), key_row, help("F1 à F12 (avec Ctrl/Alt/Maj si tu veux), Alt+lettre ou Ctrl+Maj+lettre.")]
                    .spacing(5)
                    .width(Length::Fill),
            ]
            .spacing(16),
            column![label("Pour"), scope].spacing(5),
            opts,
        ]
        .spacing(16)
        .padding(Padding { right: 12.0, ..Padding::ZERO });
        if let Some(e) = &f.error {
            col = col.push(text(e).size(12).color(st::c().danger));
        }
        col.push(buttons).into()
    }

    fn view_history(&self) -> Element<'_, Msg> {
        let q = &self.history_query;
        // Colonnes fixes : date, icône, cible, taille, MD5, espaces et marges.
        let sidebar = if self.store.layout.compact { 64.0 } else { self.store.layout.sidebar_width };
        let card_w = (self.window_size.width - sidebar - 48.0).min(1100.0) - 48.0;
        let path_room = (card_w - (128.0 + 13.0 + 170.0 + 70.0 + 96.0 + 5.0 * 12.0 + 20.0 + 12.0)).max(120.0);
        let mut rows = column![].spacing(1);
        let mut shown = 0;
        for it in self.history.iter().filter(|i| i.matches(q)).take(300) {
            shown += 1;
            let (ico, col) = match it.kind.as_str() {
                "envoi" => (ic::ARROW_UP, st::c().accent),
                "édition" => (ic::EDIT, st::c().violet),
                _ => (ic::ARROW_DOWN, st::c().success),
            };
            let md5: Element<Msg> = match &it.md5 {
                Some(m) => hint(
                    button(text(&m[..m.len().min(10)]).size(11).font(st::MONO).color(st::c().muted))
                        .style(st::ghost)
                        .padding([2, 4])
                        .on_press(Msg::CopyPath(m.clone())),
                    "MD5 complet : cliquer pour copier",
                )
                .into(),
                None => text("—").size(11).color(st::c().faint).into(),
            };
            rows = rows.push(
                container(
                    row![
                        text(fmt_full_date(it.when)).size(11.5).font(st::MONO).color(st::c().faint).width(128),
                        icon(if it.ok { ico } else { ic::ALERT }).size(13).color(if it.ok { col } else { st::c().danger }),
                        column![
                            text(crate::fit::file_name(&it.name, crate::fit::Face::Ui, 12.5, path_room)).size(12.5).wrapping(Wrapping::None),
                            text(crate::fit::middle(&it.remote_path, crate::fit::Face::Mono, 11.0, path_room, 24)).size(11).font(st::MONO).color(st::c().faint).wrapping(Wrapping::None),
                        ]
                        .spacing(1)
                        .width(Length::Fill)
                        .clip(true),
                        text(crate::fit::end(&it.session, crate::fit::Face::Ui, 12.0, 168.0)).size(12).color(st::c().muted).width(170).wrapping(Wrapping::None),
                        text(remote::human_size(it.size)).size(11).font(st::MONO).color(st::c().faint).width(70),
                        container(md5).width(96),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .padding([6, 10])
                .style(st::file_row(false, false)),
            );
        }
        if shown == 0 {
            rows = rows.push(
                container(text(if self.history.is_empty() { "Aucun transfert pour l'instant." } else { "Aucun résultat." }).size(12.5).color(st::c().muted))
                    .padding(16),
            );
        }
        let clear_label = if self.history_confirm_clear { "Confirmer l'effacement" } else { "Effacer l'historique" };
        let card = column![
            row![
                column![
                    text("Historique des transferts").size(18).font(st::UI_SEMI),
                    text("Quel fichier, sur quelle cible, quand, avec quel MD5.").size(12.5).color(st::c().muted),
                ]
                .spacing(4)
                .width(Length::Fill),
                button(text(clear_label).size(12)).style(if self.history_confirm_clear { st::danger_soft } else { st::outline }).padding([6, 12]).on_press(Msg::HistoryClear),
                button(icon(ic::X).size(14)).style(st::ghost).padding(7).on_press(Msg::CloseHistory),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            container(
                row![
                    icon(ic::SEARCH).size(13).color(st::c().faint),
                    text_input("Filtrer : nom, cible, chemin, début de MD5…", q).on_input(Msg::HistoryQuery).size(12.5).padding([7, 0]).style(st::input_bare),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([1, 10])
            .style(st::field_box),
            scrollable(rows).direction(thin_scroll()).height(Length::Fill),
        ]
        .spacing(14);
        container(container(card).padding(24).max_width(1100).height(Length::Fill).style(st::card))
            .center_x(Length::Fill)
            .padding(24)
            .height(Length::Fill)
            .style(st::bg(st::c().bg))
            .into()
    }
}

// ---------------------------------------------------------------------------

/// Date courte pour les listes : « 18/12 21:45 », ou « 18/12/2025 » si autre année.
pub(crate) fn fmt_date(ts: i64) -> String {
    use chrono::{Datelike, TimeZone};
    let Some(d) = chrono::Local.timestamp_opt(ts, 0).single() else { return String::new() };
    if d.year() == chrono::Local::now().year() {
        d.format("%d/%m %H:%M").to_string()
    } else {
        d.format("%d/%m/%Y").to_string()
    }
}

fn fmt_full_date(ts: i64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_opt(ts, 0).single().map(|d| d.format("%d/%m/%Y %H:%M:%S").to_string()).unwrap_or_default()
}

fn hline<'a>() -> Element<'a, Msg> {
    container(Space::new()).height(1).width(Length::Fill).style(st::hairline).into()
}

fn vline<'a>() -> Element<'a, Msg> {
    container(Space::new()).width(1).height(Length::Fill).style(st::hairline).into()
}

/// Séparateur déplaçable entre deux panneaux.
fn splitter<'a>(which: Split, drag: Option<Split>) -> Element<'a, Msg> {
    let active = drag == Some(which);
    mouse_area(
        row![
            Space::new().width(3),
            container(Space::new()).width(1).height(Length::Fill).style(st::splitter(active)),
            Space::new().width(3),
        ]
        .height(Length::Fill),
    )
    .interaction(iced::mouse::Interaction::ResizingHorizontally)
    .on_press(Msg::DragStart(which))
    .into()
}

/// Pastille du mode compact : les 3 premiers caractères du premier mot
/// (« Passerelle » → PAS, « Carte-12 V2 » → CAR).
fn initials(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric())
        .find(|w| !w.is_empty())
        .map(|w| w.chars().take(3).collect::<String>().to_uppercase())
        .unwrap_or_else(|| "?".into())
}

fn hint_right<'a>(content: impl Into<Element<'a, Msg>>, label: &'a str) -> Element<'a, Msg> {
    tooltip(content, container(text(label).size(11.5)).padding([4, 8]).style(st::tooltip_box), tooltip::Position::Right)
        .gap(6)
        .into()
}

fn thin_scroll() -> scrollable::Direction {
    scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(4).scroller_width(4).margin(2))
}

fn hint<'a>(content: impl Into<Element<'a, Msg>>, label: &'a str) -> Tooltip<'a, Msg> {
    tooltip(content, container(text(label).size(11.5)).padding([4, 8]).style(st::tooltip_box), tooltip::Position::Bottom)
        .gap(4)
}

fn empty_state<'a>() -> Element<'a, Msg> {
    container(
        column![
            container(icon(ic::TERMINAL).size(22).color(st::c().accent)).padding(14).style(st::notice(st::c().accent)),
            text("Aucune connexion").size(16).font(st::UI_SEMI),
            text("Choisis une session dans la liste, ou crée-en une nouvelle.").size(13).color(st::c().muted),
            row![
                button(row![icon(ic::PLUS).size(14), text("Nouvelle session").size(13)].spacing(8))
                    .style(st::primary)
                    .padding([8, 14])
                    .on_press(Msg::NewSession),
                button(row![icon(ic::LAPTOP).size(14), text("Terminal local").size(13)].spacing(8))
                    .style(st::outline)
                    .padding([8, 14])
                    .on_press(Msg::OpenLocalTerm),
            ]
            .spacing(8),
        ]
        .spacing(12)
        .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .style(st::bg(st::c().bg))
    .into()
}

// ---------------------------------------------------------------------------
// Terminal

fn view_terminal<'a>(
    tab: &'a Tab,
    mon_open: bool,
    mon_on: bool,
    snippet_bar: Element<'a, Msg>,
    confirm: Option<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    // Bandeau d'état (coupure, reconnexion, fin de session).
    let banner: Option<Element<Msg>> = match &tab.files.conn {
        Conn::Lost { attempts, last_error, .. } => Some(
            container(
                row![
                    icon(ic::WIFI_OFF).size(14),
                    column![
                        text("Connexion perdue — reconnexion automatique").size(12.5).font(st::UI_MEDIUM),
                        text(format!("Tentative {attempts} · {last_error}")).size(11).color(st::c().muted),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(text("Maintenant").size(12)).style(st::outline).padding([4, 10]).on_press(Msg::ReconnectNow),
                    button(text("Arrêter").size(12)).style(st::ghost).padding([4, 10]).on_press(Msg::StopReconnect),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .width(Length::Fill)
            .style(st::banner(st::c().star))
            .into(),
        ),
        _ if tab.shell_ended && (tab.local || matches!(tab.files.conn, Conn::Ready(_))) => Some(
            container(
                row![
                    text("Le shell s'est terminé.").size(12.5).width(Length::Fill),
                    button(row![icon(ic::RETRY).size(12), text("Nouveau shell").size(12)].spacing(6))
                        .style(st::outline)
                        .padding([4, 10])
                        .on_press(Msg::RestartShell),
                ]
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .width(Length::Fill)
            .style(st::banner(st::c().muted))
            .into(),
        ),
        _ => None,
    };

    let body: Element<Msg> = match &tab.term {
        Some(term) => {
            let screen = mouse_area(iced_term::TerminalView::show(term).map(Msg::Terminal))
                .on_move(Msg::TermCursor)
                .on_right_press(Msg::TermMenuOpen);
            // Barre de défilement fine à droite : visible dès qu'il y a de l'historique.
            let (offset, history) = term.scroll_state();
            let bar: Element<Msg> = if history > 0 {
                iced::widget::vertical_slider(0.0..=history as f64, offset as f64, |v: f64| Msg::TermScrollTo(v.round() as usize))
                    .step(1.0)
                    .width(8)
                    .height(Length::Fill)
                    .style(st::scrollbar_slider)
                    .into()
            } else {
                Space::new().width(8).into()
            };
            let screen = row![screen, bar].spacing(2);
            match tab.menu {
                Some(m) => stack![
                    screen,
                    // Clic n'importe où ailleurs : ferme le menu.
                    mouse_area(container(Space::new()).width(Length::Fill).height(Length::Fill))
                        .on_press(Msg::TermMenuClose)
                        .on_right_press(Msg::TermMenuClose),
                    container(term_menu(m.has_selection))
                        .padding(Padding { top: m.at.y, left: m.at.x, right: 0.0, bottom: 0.0 }),
                ]
                .into(),
                None => screen.into(),
            }
        }
        None => container(
            text(match tab.files.conn {
                Conn::Connecting => "Connexion…",
                Conn::Ready(_) => "Ouverture du shell…",
                _ => "Le terminal s'ouvrira une fois connecté.",
            })
            .size(12.5)
            .color(st::c().muted),
        )
        .center(Length::Fill)
        .into(),
    };

    let rec = tab.log_path.is_some();
    let caption = if tab.local { format!("Terminal local · {}", tab.session.host) } else { "Terminal".into() };
    let log_btn: Element<Msg> = if tab.local {
        Space::new().into()
    } else {
        row![
            hint(
                button(
                    row![
                        icon(ic::REC).size(13).color(if rec { st::c().danger } else { st::c().muted }),
                        text(if rec { "Arrêter le journal" } else { "Journal" }).size(11.5),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .style(st::ghost)
                .padding([4, 8])
                .on_press(Msg::ToggleLog),
                "Enregistrer tout ce qui s'affiche, horodaté, dans un fichier texte",
            ),
            hint(button(icon(ic::FOLDER_OPEN).size(13)).style(st::ghost).padding(5).on_press(Msg::OpenLogDir), "Dossier des journaux"),
        ]
        .spacing(4)
        .into()
    };
    let toolbar = row![
        st::caption(&caption),
        if rec {
            Element::from(
                row![icon(ic::REC).size(11).color(st::c().danger), text("journal en cours").size(11).color(st::c().danger)]
                    .spacing(5)
                    .align_y(Alignment::Center),
            )
        } else {
            Space::new().into()
        },
        Space::new().width(Length::Fill),
        log_btn,
        hint(button(icon(ic::ERASER).size(13)).style(st::ghost).padding(5).on_press(Msg::TermClear), "Tout effacer (écran + historique)"),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    // Hauteurs fixes : si le terminal change de taille, le shell (BusyBox
    // surtout) redessine son invite sur une nouvelle ligne.
    let mut col = column![toolbar, container(snippet_bar).height(26).clip(true)].spacing(8).height(Length::Fill);
    if let Some(b) = banner {
        col = col.push(b);
    }
    // Vue détaillée des performances à la place du terminal (qui continue de tourner).
    let ready = matches!(tab.files.conn, Conn::Ready(_));
    let main: Element<Msg> = if mon_open && mon_on && ready { mon_detail(&tab.mon) } else { body };
    // La confirmation se pose par-dessus le terminal, sans le redimensionner.
    col = col.push(match confirm {
        Some(c) => stack![main, container(c).width(Length::Fill).style(st::bg(st::c().surface))].height(Length::Fill).into(),
        None => main,
    });
    if mon_on && ready {
        col = col.push(container(mon_bar(&tab.mon, mon_open)).height(28).clip(true));
    }

    container(col)
        .padding(Padding { top: 6.0, left: 10.0, right: 6.0, bottom: 4.0 })
        .width(Length::Fill)
        .height(Length::Fill)
        .style(st::bg(st::c().bg_term))
        .into()
}

fn term_menu<'a>(has_selection: bool) -> Element<'a, Msg> {
    let item = |ico: char, label: &'a str, shortcut: &'a str, msg: Option<Msg>| {
        button(
            row![
                icon(ico).size(13),
                text(label).size(12.5).width(Length::Fill),
                text(shortcut).size(11).color(st::c().faint),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .style(st::menu_item)
        .padding([6, 10])
        .width(Length::Fill)
        .on_press_maybe(msg)
    };
    container(
        column![
            item(ic::COPY, "Copier", "", has_selection.then_some(Msg::TermCopy)),
            item(ic::PASTE, "Coller", "", Some(Msg::TermPaste)),
            container(Space::new()).height(1).width(Length::Fill).style(st::hairline),
            item(ic::ERASER, "Tout effacer", "écran + historique", Some(Msg::TermClear)),
        ]
        .spacing(2),
    )
    .padding(5)
    .width(240)
    .style(st::menu)
    .into()
}

// ---------------------------------------------------------------------------
// Panneau fichiers

fn view_files<'a>(
    tab: &'a Tab,
    hovering: bool,
    dnd: Option<&'a Dnd>,
    hover_pane: Option<Pane>,
    layout: &'a crate::session::Layout,
) -> Element<'a, Msg> {
    let f = &tab.files;
    let show_date = layout.files_width >= 360.0;
    let dragging_from = dnd.filter(|d| d.active).map(|d| d.src);
    let s = &tab.session;

    let state = match &f.conn {
        Conn::Ready(_) => "connecté".to_string(),
        Conn::Connecting => "connexion…".into(),
        Conn::Failed(_) => "déconnecté".into(),
        Conn::NeedSecret => "en attente".into(),
        Conn::Lost { attempts, .. } => format!("reconnexion… ({attempts})"),
    };
    let header = column![
        text(s.label()).size(15).font(st::UI_SEMI),
        row![
            container(Space::new().width(6).height(6)).style(st::dot(conn_color(&f.conn))),
            text(state).size(11.5).color(st::c().muted),
            text("·").size(11.5).color(st::c().faint),
            text(format!("{}@{}:{}", s.user, s.host, s.port)).size(11.5).font(st::MONO).color(st::c().faint),
        ]
        .push(if s.use_sudo || tab.sudo_now {
            Element::from(hint(
                container(text("sudo").size(10.5).font(st::UI_SEMI)).padding([1, 6]).style(st::notice(st::c().star)),
                "Les écritures passent par sudo (envoi dans /tmp puis déplacement en root)",
            ))
        } else {
            Space::new().into()
        })
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(4);

    let body: Element<Msg> = match &f.conn {
        Conn::Ready(_) => view_browser(f, hovering, dragging_from, hover_pane, layout, show_date),
        Conn::Lost { .. } => column![
            text("La liste reviendra à la reconnexion.").size(12.5).color(st::c().muted),
            container(file_list(Pane::Remote, &f.entries, &f.selected, f.hovered.as_deref(), (layout.remote_sort, layout.remote_desc), show_date, "")).height(Length::Fill),
        ]
        .spacing(10)
        .into(),
        Conn::Connecting => container(text("Connexion en cours…").size(12.5).color(st::c().muted)).padding([12, 0]).into(),
        Conn::NeedSecret => secret_form(s, f, None),
        Conn::Failed(ConnectError::UnknownHost { fingerprint, .. }) => host_key_form(fingerprint, false),
        Conn::Failed(ConnectError::KeyChanged { fingerprint, .. }) => host_key_form(fingerprint, true),
        Conn::Failed(ConnectError::Other(e)) => secret_form(s, f, Some(e)),
    };

    let mut col = column![header, body].spacing(14);

    if let Some((label, p)) = &f.transfer {
        let more = if f.queue.is_empty() { String::new() } else { format!("  +{} en attente", f.queue.len()) };
        // Vitesse (moyenne glissante) et temps restant.
        let rate = f.rate.as_ref().filter(|r| r.label == *label);
        let speed = rate.and_then(|r| r.speed()).map(|v| format!(" · {}", lucarne::rate::fmt_speed(v))).unwrap_or_default();
        let eta = rate.and_then(|r| r.eta()).filter(|d| d.as_secs() >= 2).map(|d| format!(" · reste {}", lucarne::rate::fmt_eta(d))).unwrap_or_default();
        col = col.push(
            column![
                row![
                    text(crate::fit::end(label, crate::fit::Face::Ui, 12.0, 150.0)).size(12).wrapping(Wrapping::None).width(Length::Fill),
                    text(format!("{:.0} %{speed}{eta}{more}", p * 100.0)).size(11.5).font(st::MONO).color(st::c().muted).wrapping(Wrapping::None),
                ]
                .spacing(8),
                progress_bar(0.0..=1.0, *p).girth(3).style(st::progress),
            ]
            .spacing(6),
        );
    }

    let top = container(col).padding(Padding { top: 16.0, left: 16.0, right: 16.0, bottom: 10.0 }).height(Length::Fill);

    if !layout.show_local {
        return top.into();
    }
    column![
        top,
        hsplitter(Split::Local),
        container(view_local(f, dragging_from, hover_pane, matches!(f.conn, Conn::Ready(_)), layout, show_date))
            .padding(Padding { top: 10.0, left: 16.0, right: 16.0, bottom: 12.0 })
            .height(layout.local_height),
    ]
    .into()
}

/// Séparateur horizontal déplaçable (entre la cible et le PC).
fn hsplitter<'a>(which: Split) -> Element<'a, Msg> {
    mouse_area(
        column![
            Space::new().height(3),
            container(Space::new()).height(1).width(Length::Fill).style(st::hairline),
            Space::new().height(3),
        ]
        .width(Length::Fill),
    )
    .interaction(iced::mouse::Interaction::ResizingVertically)
    .on_press(Msg::DragStart(which))
    .into()
}

/// Panneau du bas : fichiers du PC.
fn view_local<'a>(
    f: &'a Files,
    dragging_from: Option<Pane>,
    hover_pane: Option<Pane>,
    connected: bool,
    layout: &'a crate::session::Layout,
    show_date: bool,
) -> Element<'a, Msg> {
    let path_bar = container(
        row![
            button(icon(ic::UP).size(14)).style(st::ghost).padding(5).on_press(Msg::LocalUp),
            text_input("C:\\", &f.local_input)
                .on_input(Msg::LocalInput)
                .on_submit(Msg::LocalSubmit)
                .font(st::MONO)
                .size(12)
                .padding([6, 2])
                .style(st::input_bare),
            hint(button(icon(ic::FOLDER_OPEN).size(13)).style(st::ghost).padding(5).on_press(Msg::LocalBrowse), "Choisir un dossier…"),
            button(icon(ic::REFRESH).size(13)).style(st::ghost).padding(5).on_press(Msg::LocalRefresh),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .padding([1, 3])
    .style(st::field_box);

    let n_sel = f.local_selected.len();
    let upload_sel = (connected && n_sel > 0)
        .then(|| Msg::UploadPicked(f.local_selected.iter().map(|n| f.local_dir.join(n)).collect()));
    let header = row![
        icon(ic::LAPTOP).size(13).color(st::c().muted),
        st::caption("Ce PC"),
        Space::new().width(Length::Fill),
        if n_sel > 0 {
            Element::from(
                button(
                    row![icon(ic::UPLOAD).size(12), text(if n_sel == 1 { "Envoyer".to_string() } else { format!("Envoyer ({n_sel})") }).size(11.5)]
                        .spacing(6)
                        .align_y(Alignment::Center),
                )
                .style(st::outline)
                .padding([3, 9])
                .on_press_maybe(upload_sel),
            )
        } else {
            text(if connected { "glisse vers la cible ↑" } else { "" }).size(10.5).color(st::c().faint).into()
        },
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut col = column![header, path_bar].spacing(8);

    if let Some(o) = &f.overwrite {
        let msg = match o.conflicts.as_slice() {
            [one] => format!("« {one} » existe déjà sur le PC."),
            many => format!("{} fichiers existent déjà sur le PC : {}", many.len(), many.join(", ")),
        };
        let partial = o.conflicts.len() < o.all.len();
        let mut buttons = row![
            button(text(if o.conflicts.len() > 1 { "Tout remplacer" } else { "Remplacer" }).size(12))
                .style(st::danger_soft)
                .padding([5, 12])
                .on_press(Msg::OverwriteAll),
        ]
        .spacing(6);
        if partial {
            buttons = buttons.push(
                button(text("Garder les miens").size(12)).style(st::outline).padding([5, 12]).on_press(Msg::OverwriteSkip),
            );
        }
        buttons = buttons.push(button(text("Annuler").size(12)).style(st::outline).padding([5, 12]).on_press(Msg::OverwriteCancel));
        let buttons = buttons.wrap();
        col = col.push(
            container(
                column![text(msg).size(12.5), buttons]
                .spacing(8),
            )
            .padding(10)
            .width(Length::Fill)
            .style(st::notice(st::c().star)),
        );
    }

    let accepting = dragging_from == Some(Pane::Remote);
    let list = mouse_area(
        container(file_list(
            Pane::Local,
            &f.local_entries,
            &f.local_selected,
            f.local_hovered.as_deref(),
            (layout.local_sort, layout.local_desc),
            show_date,
            "Dossier vide",
        ))
        .padding(2)
        .style(st::drop_target(accepting && hover_pane == Some(Pane::Local))),
    )
    .on_move(|p| Msg::ListCursor(Pane::Local, p))
    .on_enter(Msg::HoverPane(Some(Pane::Local)))
    .on_exit(Msg::HoverPane(None));

    col.push(list).into()
}

/// Première connexion ou clé changée : on montre l'empreinte et on demande.
fn host_key_form<'a>(fingerprint: &'a str, changed: bool) -> Element<'a, Msg> {
    let (c, ico, title, explain, action, msg) = if changed {
        (
            st::c().danger,
            ic::SHIELD_ALERT,
            "La clé de la cible a changé",
            "Normal si la carte vient d'être reflashée. Sinon, quelqu'un pourrait se faire passer pour elle.",
            "Remplacer l'ancienne clé",
            Msg::ReplaceHostKey,
        )
    } else {
        (
            st::c().accent,
            ic::SHIELD_CHECK,
            "Première connexion à cette cible",
            "Vérifie l'empreinte (par ex. avec ssh-keygen -lf sur la cible) avant de lui faire confiance.",
            "Faire confiance et se connecter",
            Msg::TrustHost,
        )
    };
    container(
        column![
            row![icon(ico).size(15), text(title).size(13).font(st::UI_MEDIUM)].spacing(8).align_y(Alignment::Center),
            text(explain).size(12).color(st::c().muted),
            container(text(fingerprint).size(11.5).font(st::MONO).color(st::c().text))
                .padding([6, 8])
                .width(Length::Fill)
                .style(st::field_box),
            button(text(action).size(12.5))
                .style(if changed { st::danger_soft } else { st::primary })
                .padding([7, 14])
                .on_press(msg),
        ]
        .spacing(10),
    )
    .padding(12)
    .width(Length::Fill)
    .style(st::notice(c))
    .into()
}

fn secret_form<'a>(s: &'a Session, f: &'a Files, error: Option<&'a String>) -> Element<'a, Msg> {
    let (label, ico) = match s.auth {
        AuthMethod::Password => ("Mot de passe", ic::LOCK),
        AuthMethod::Key => ("Phrase de passe (si la clé est chiffrée)", ic::KEY),
    };
    let mut col = column![].spacing(10);
    if let Some(e) = error {
        col = col.push(
            container(row![icon(ic::ALERT).size(14), text(e).size(12)].spacing(8).align_y(Alignment::Start))
                .padding(10)
                .width(Length::Fill)
                .style(st::notice(st::c().danger)),
        );
    }
    col = col
        .push(
            container(
                row![
                    icon(ico).size(14).color(st::c().muted),
                    text_input(label, &f.secret)
                        .secure(true)
                        .on_input(Msg::Secret)
                        .on_submit(Msg::ConnectFiles)
                        .size(13)
                        .padding([6, 0])
                        .style(st::input_bare),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([2, 10])
            .style(st::field_box),
        )
        .push(
            button(text(if error.is_some() { "Réessayer" } else { "Connecter" }).size(13))
                .style(st::primary)
                .padding([7, 14])
                .on_press(Msg::ConnectFiles),
        );
    if s.auth == AuthMethod::Password && error.is_none() {
        col = col.push(
            text("Un seul mot de passe pour le terminal et les fichiers. Il reste en mémoire pour la reconnexion automatique, jamais sur le disque.")
                .size(11.5)
                .color(st::c().faint),
        );
    }
    col.into()
}

fn tool<'a>(ico: char, label: &'a str, msg: Option<Msg>) -> Element<'a, Msg> {
    hint(button(icon(ico).size(15)).style(st::ghost).padding(7).on_press_maybe(msg), label).into()
}

fn view_browser<'a>(
    f: &'a Files,
    hovering: bool,
    dragging_from: Option<Pane>,
    hover_pane: Option<Pane>,
    layout: &'a crate::session::Layout,
    show_date: bool,
) -> Element<'a, Msg> {
    let show_local = layout.show_local;
    let sel = !f.selected.is_empty();
    let one = f.selected_entry();
    let one_file = one.is_some_and(|e| !e.is_dir);

    let path_bar = container(
        row![
            button(icon(ic::UP).size(14)).style(st::ghost).padding(5).on_press(Msg::Up),
            text_input("/", &f.path_input)
                .on_input(Msg::PathInput)
                .on_submit(Msg::PathSubmit)
                .font(st::MONO)
                .size(12)
                .padding([6, 2])
                .style(st::input_bare),
            button(icon(ic::REFRESH).size(13)).style(st::ghost).padding(5).on_press(Msg::Refresh),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .padding([1, 3])
    .style(st::field_box);

    let toolbar = row![
        tool(ic::UPLOAD, "Envoyer des fichiers…", Some(Msg::UploadPick)),
        tool(
            ic::DOWNLOAD,
            if show_local { "Récupérer dans le dossier PC du bas" } else { "Récupérer sur le PC…" },
            match (sel, show_local) {
                (false, _) => None,
                (true, true) => Some(Msg::DownloadInto(f.selected.clone())),
                (true, false) => Some(Msg::Download),
            },
        ),
        tool(ic::EDIT, "Modifier sur le PC (renvoi auto à l'enregistrement)", one_file.then_some(Msg::EditRemote)),
        tool(ic::FOLDER_PLUS, "Nouveau dossier", Some(Msg::NewDirStart)),
        tool(ic::RENAME, "Renommer", one.is_some().then_some(Msg::RenameStart)),
        Space::new().width(Length::Fill),
        hint(
            button(icon(ic::PANEL_BOTTOM).size(15).color(if show_local { st::c().accent } else { st::c().muted }))
                .style(st::ghost)
                .padding(7)
                .on_press(Msg::ToggleLocal),
            if show_local { "Masquer le panneau PC" } else { "Afficher le panneau PC" },
        ),
        hint(
            button(icon(ic::TRASH).size(15)).style(st::ghost_danger).padding(7).on_press_maybe(sel.then_some(Msg::DeleteAsk)),
            "Supprimer",
        ),
    ]
    .spacing(2)
    .align_y(Alignment::Center);

    let mut col = column![path_bar, toolbar].spacing(8);

    if let Some(n) = &f.new_dir {
        col = col.push(inline_input(ic::FOLDER_PLUS, "Nom du nouveau dossier", n, Msg::NewDirName, Msg::NewDirOk));
    }
    if let Some(n) = &f.rename {
        col = col.push(inline_input(ic::RENAME, "Nouveau nom", n, Msg::RenameName, Msg::RenameOk));
    }
    if let Some(m) = &f.chmod {
        let what = match f.selected.as_slice() {
            [one] => format!("Droits de « {one} »"),
            many => format!("Droits de {} éléments", many.len()),
        };
        col = col.push(
            column![
                text(format!("{what} — octal (755, 644) ou symbolique (u+x, go-w)")).size(11).color(st::c().muted),
                inline_input(ic::LOCK_KEY, "755", m, Msg::ChmodInput, Msg::ChmodOk),
            ]
            .spacing(4),
        );
    }
    if f.confirm_delete {
        if !f.selected.is_empty() {
            let name = match f.selected.as_slice() {
                [one] => format!("« {one} »"),
                many => format!("{} éléments", many.len()),
            };
            col = col.push(
                container(
                    column![
                        text(format!("Supprimer {name} ?")).size(12.5),
                        text("Action définitive, sans corbeille.").size(11.5).color(st::c().muted),
                        row![
                            button(text("Supprimer").size(12)).style(st::danger_soft).padding([5, 12]).on_press(Msg::DeleteConfirm),
                            button(text("Annuler").size(12)).style(st::outline).padding([5, 12]).on_press(Msg::CancelInline),
                        ]
                        .spacing(6),
                    ]
                    .spacing(8),
                )
                .padding(12)
                .width(Length::Fill)
                .style(st::notice(st::c().danger)),
            );
        }
    }

    if let Some((d, pending)) = &f.denied {
        let what = match pending {
            crate::Pending::Upload(p) if p.len() > 1 => format!("{} fichiers à envoyer", p.len()),
            crate::Pending::Upload(_) => "l'envoi".to_string(),
            crate::Pending::Edit(_) => "l'enregistrement du fichier édité".into(),
            crate::Pending::Mkdir(_) => "la création du dossier".into(),
            crate::Pending::Rename(..) => "le renommage".into(),
            crate::Pending::Remove(_) => "la suppression".into(),
            crate::Pending::Download(p) if p.len() > 1 => format!("{} fichiers à récupérer", p.len()),
            crate::Pending::Download(_) => "la récupération".into(),
            crate::Pending::EditOpen(_) => "l'ouverture pour édition".into(),
            crate::Pending::Chmod(..) => "le changement de droits".into(),
        };
        let reading = matches!(pending, crate::Pending::Download(_) | crate::Pending::EditOpen(_));
        col = col.push(
            container(
                column![
                    row![
                        icon(ic::SHIELD_ALERT).size(14),
                        text(format!("{} refusée dans {}", if reading { "Lecture" } else { "Écriture" }, d.dir)).size(12.5).font(st::UI_MEDIUM)
                    ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    text(format!(
                        "Tu es connecté en « {} », et ce dossier appartient à « {} » : ton compte n'a pas le droit {} (même si tu es root dans le terminal via sudo/su).",
                        d.user, d.owner, if reading { "de lire ce fichier" } else { "d'y écrire" }
                    ))
                    .size(11.5)
                    .color(st::c().text),
                    text(if reading {
                        format!("Contournement : lire le fichier avec sudo. Concerne {what}.")
                    } else {
                        format!("Contournement : envoyer dans /tmp puis déplacer avec sudo, en gardant droits et propriétaire. Concerne {what}.")
                    })
                        .size(11)
                        .color(st::c().muted),
                    row![
                        button(text("Passer par sudo").size(12)).style(st::primary).padding([5, 12]).on_press(Msg::SudoOnce),
                        button(text("Toujours pour cette session").size(12)).style(st::outline).padding([5, 12]).on_press(Msg::SudoAlways),
                        button(text("Annuler").size(12)).style(st::ghost).padding([5, 10]).on_press(Msg::DeniedCancel),
                    ]
                    .spacing(6)
                    .wrap(),
                ]
                .spacing(8),
            )
            .padding(12)
            .width(Length::Fill)
            .style(st::notice(st::c().star)),
        );
    }
    if f.sudo_ask.is_some() {
        col = col.push(
            container(
                column![
                    row![icon(ic::LOCK).size(14), text("Mot de passe sudo").size(12.5).font(st::UI_MEDIUM)]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    text("sudo demande ton mot de passe (ou celui essayé était faux). Il reste en mémoire pour cette connexion.")
                        .size(11)
                        .color(st::c().muted),
                    text_input("Mot de passe", &f.sudo_input)
                        .secure(true)
                        .on_input(Msg::SudoInput)
                        .on_submit(Msg::SudoSubmit)
                        .size(13)
                        .padding([7, 10])
                        .style(st::input),
                    row![
                        button(text("Valider").size(12)).style(st::primary).padding([5, 12]).on_press(Msg::SudoSubmit),
                        button(text("Annuler").size(12)).style(st::ghost).padding([5, 10]).on_press(Msg::SudoCancel),
                    ]
                    .spacing(6),
                ]
                .spacing(8),
            )
            .padding(12)
            .width(Length::Fill)
            .style(st::notice(st::c().star)),
        );
    }

    if !f.edits.is_empty() {
        let mut eds = column![st::caption("En édition sur le PC")].spacing(4);
        for e in &f.edits {
            let name = e.remote_path.rsplit('/').next().unwrap_or_default().to_string();
            eds = eds.push(
                row![
                    icon(ic::EDIT).size(12).color(st::c().accent),
                    text(name).size(12).wrapping(Wrapping::None).width(Length::Fill),
                    text(if e.uploading {
                        "envoi…".to_string()
                    } else if e.saves == 0 {
                        "en attente".into()
                    } else {
                        format!("{} envoi(s)", e.saves)
                    })
                    .size(11)
                    .color(st::c().faint),
                    hint(
                        button(icon(ic::STOP).size(12)).style(st::ghost).padding(4).on_press(Msg::EditStop(e.local.clone())),
                        "Arrêter de suivre",
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        col = col.push(container(eds).padding([8, 10]).width(Length::Fill).style(st::notice(st::c().accent)));
    }

    let list: Element<Msg> = if hovering {
        container(
            column![
                icon(ic::UPLOAD).size(22),
                text("Déposer pour envoyer").size(13).font(st::UI_MEDIUM),
                text(&f.cwd).size(11.5).font(st::MONO),
            ]
            .spacing(8)
            .align_x(Alignment::Center),
        )
        .center(Length::Fill)
        .style(st::drop_zone)
        .into()
    } else {
        let accepting = dragging_from == Some(Pane::Local);
        mouse_area(
            container(file_list(
                Pane::Remote,
                &f.entries,
                &f.selected,
                f.hovered.as_deref(),
                (layout.remote_sort, layout.remote_desc),
                show_date,
                "Dossier vide — glisse des fichiers ici",
            ))
            .padding(2)
            .style(st::drop_target(accepting && hover_pane == Some(Pane::Remote))),
        )
        .on_move(|p| Msg::ListCursor(Pane::Remote, p))
        .on_enter(Msg::HoverPane(Some(Pane::Remote)))
        .on_exit(Msg::HoverPane(None))
        .into()
    };

    col.push(list).into()
}

/// Liste de fichiers avec en-tête triable, et menu clic droit éventuel.
#[allow(clippy::too_many_arguments)]
fn file_list<'a>(
    pane: Pane,
    entries: &'a [Entry],
    selected: &'a [String],
    hovered: Option<&'a str>,
    sort: (SortKey, bool),
    show_date: bool,
    empty: &'a str,
) -> Element<'a, Msg> {
    let head = |label: &'static str, key: SortKey, width: Length| {
        let active = sort.0 == key;
        let arrow = if !active { ' ' } else if sort.1 { ic::ARROW_DOWN } else { ic::ARROW_UP };
        button(
            row![
                text(label).size(10.5).font(st::UI_SEMI).color(if active { st::c().text } else { st::c().faint }),
                icon(arrow).size(10).color(st::c().muted),
            ]
            .spacing(3)
            .align_y(Alignment::Center),
        )
        .style(st::ghost)
        .padding([2, 4])
        .width(width)
        .on_press(Msg::SortBy(pane, key))
    };
    let mut header = row![head("NOM", SortKey::Name, Length::Fill), head("TAILLE", SortKey::Size, Length::Fixed(SIZE_COL + 8.0))].spacing(4);
    if show_date {
        header = header.push(head("MODIFIÉ", SortKey::Date, Length::Fixed(92.0)));
    }
    // La largeur réelle de la liste décide où couper les noms trop longs.
    let body = iced::widget::responsive(move |size| {
        let fixed = 16.0 + 14.0 + 10.0 + 10.0 + SIZE_COL + if show_date { 10.0 + DATE_COL } else { 0.0 } + 4.0;
        let name_max = (size.width - fixed).max(40.0);
        let mut rows = column![].spacing(1);
        for e in entries {
            rows = rows.push(entry_row(pane, e, selected.contains(&e.name), hovered == Some(e.name.as_str()), show_date, name_max));
        }
        if entries.is_empty() {
            rows = rows.push(container(text(empty).size(12).color(st::c().faint)).padding([16, 8]));
        }
        scrollable(rows).direction(thin_scroll()).height(Length::Fill).into()
    });
    column![container(header).padding(Padding { left: 26.0, right: 6.0, top: 0.0, bottom: 2.0 }), body].into()
}

const SIZE_COL: f32 = 50.0;
const DATE_COL: f32 = 92.0;

fn menu_item<'a>(ico: char, label: String, keys: &'a str, msg: Option<Msg>) -> Element<'a, Msg> {
    button(
        row![icon(ico).size(13), text(label).size(12.5).width(Length::Fill), text(keys).size(10.5).color(st::c().faint)]
            .spacing(10)
            .align_y(Alignment::Center),
    )
    .style(st::menu_item)
    .padding([6, 10])
    .width(Length::Fill)
    .on_press_maybe(msg)
    .into()
}

fn menu_sep<'a>() -> Element<'a, Msg> {
    container(Space::new()).height(1).width(Length::Fill).style(st::hairline).into()
}

/// Menu clic droit côté cible.
fn remote_menu(f: &Files, show_local: bool) -> Element<'_, Msg> {
    let n = f.selected.len();
    let one = f.selected_entry();
    let mut col = column![].spacing(2);
    if let Some(e) = one.filter(|e| e.is_dir) {
        col = col.push(menu_item(ic::FOLDER_OPEN, "Ouvrir".into(), "Double-clic", Some(Msg::Open(e.name.clone()))));
    }
    if n > 0 {
        let label = match one {
            Some(e) if e.is_dir => "Récupérer le dossier dans le PC".to_string(),
            Some(_) => "Récupérer dans le PC".to_string(),
            None => format!("Récupérer {n} éléments"),
        };
        let msg = if show_local { Msg::DownloadInto(f.selected.clone()) } else { Msg::Download };
        col = col.push(menu_item(ic::DOWNLOAD, label, "", Some(msg)));
    }
    if one.is_some_and(|e| !e.is_dir) {
        col = col.push(menu_item(ic::EDIT, "Modifier sur le PC".into(), "", Some(Msg::EditRemote)));
    }
    col = col
        .push(menu_sep())
        .push(menu_item(ic::RENAME, "Renommer".into(), "F2", one.is_some().then_some(Msg::RenameStart)))
        .push(menu_item(ic::LOCK_KEY, "Droits…".into(), "", (n > 0).then_some(Msg::ChmodStart)));
    if let Some(e) = one {
        col = col.push(menu_item(ic::CLIP_COPY, "Copier le chemin".into(), "", Some(Msg::CopyPath(remote::join(&f.cwd, &e.name)))));
    }
    col.push(menu_sep())
        .push(menu_item(ic::TRASH, if n > 1 { format!("Supprimer ({n})") } else { "Supprimer".into() }, "Suppr", (n > 0).then_some(Msg::DeleteAsk)))
        .into()
}

/// Menu clic droit côté PC.
fn local_menu(f: &Files, connected: bool) -> Element<'_, Msg> {
    let n = f.local_selected.len();
    let one = match f.local_selected.as_slice() {
        [x] => Some(x.clone()),
        _ => None,
    };
    let paths: Vec<std::path::PathBuf> = f.local_selected.iter().map(|x| f.local_dir.join(x)).collect();
    let label = if n > 1 { format!("Envoyer {n} éléments vers la cible") } else { "Envoyer vers la cible".into() };
    let mut col = column![menu_item(ic::UPLOAD, label, "", (connected && n > 0).then(|| Msg::UploadPicked(paths)))].spacing(2);
    if let Some(name) = one {
        col = col
            .push(menu_sep())
            .push(menu_item(ic::EXTERNAL, "Ouvrir".into(), "", Some(Msg::LocalOpenSystem(name.clone()))))
            .push(menu_item(ic::FOLDER_SEARCH, "Afficher dans l'explorateur".into(), "", Some(Msg::LocalReveal(name.clone()))))
            .push(menu_item(ic::CLIP_COPY, "Copier le chemin".into(), "", Some(Msg::CopyPath(f.local_dir.join(&name).display().to_string()))));
    }
    col.into()
}

/// Une ligne de fichier, côté cible ou côté PC.
fn entry_row<'a>(pane: Pane, e: &'a Entry, selected: bool, hovered: bool, show_date: bool, name_max: f32) -> Element<'a, Msg> {
    let (ico, ico_color) = st::file_icon(e);
    let name_color = if !selected && e.name.starts_with('.') { st::c().muted } else { st::c().text };
    let name_max = if e.is_link { name_max - 22.0 } else { name_max };
    let shown = crate::fit::file_name(&e.name, crate::fit::Face::Ui, 13.0, name_max);
    let cut = shown != e.name;

    let name: Element<Msg> = container(text(shown).size(13).color(name_color).wrapping(Wrapping::None)).width(Length::Fill).clip(true).into();
    let mut line = row![icon(ico).size(14).color(ico_color), name].spacing(10).align_y(Alignment::Center);
    if e.is_link {
        line = line.push(icon(ic::LINK).size(12).color(st::c().faint));
    }
    line = line.push(
        text(if e.is_dir { String::new() } else { remote::human_size(e.size) })
            .size(11)
            .font(st::MONO)
            .color(st::c().faint)
            .width(SIZE_COL)
            .align_x(iced::alignment::Horizontal::Right),
    );
    if show_date {
        line = line.push(
            text(e.mtime.map(super::view::fmt_date).unwrap_or_default())
                .size(11)
                .font(st::MONO)
                .color(st::c().faint)
                .width(DATE_COL),
        );
    }
    // Nom complet au survol quand il a été coupé.
    let line: Element<Msg> = if cut { hint(line, &e.name).into() } else { line.into() };

    let (open, hover_in, hover_out) = match pane {
        Pane::Remote => (Msg::Open(e.name.clone()), Msg::HoverFile(Some(e.name.clone())), Msg::HoverFile(None)),
        Pane::Local => (Msg::LocalOpen(e.name.clone()), Msg::LocalHover(Some(e.name.clone())), Msg::LocalHover(None)),
    };
    mouse_area(container(line).padding([5, 8]).width(Length::Fill).clip(true).style(st::file_row(selected, hovered)))
        .on_press(Msg::RowPress(pane, e.name.clone()))
        .on_right_press(Msg::FileMenuOpen(pane, e.name.clone()))
        .on_double_click(open)
        .on_enter(hover_in)
        .on_exit(hover_out)
        .into()
}

fn inline_input<'a>(
    ico: char,
    placeholder: &'a str,
    value: &'a str,
    on_input: fn(String) -> Msg,
    on_ok: Msg,
) -> Element<'a, Msg> {
    container(
        row![
            icon(ico).size(14).color(st::c().muted),
            text_input(placeholder, value).on_input(on_input).on_submit(on_ok.clone()).size(13).padding([6, 0]).style(st::input_bare),
            button(text("OK").size(12)).style(st::primary).padding([4, 10]).on_press(on_ok),
            button(icon(ic::X).size(12)).style(st::ghost).padding(5).on_press(Msg::CancelInline),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(Padding { left: 10.0, right: 4.0, top: 3.0, bottom: 3.0 })
    .style(st::field_box)
    .into()
}

// ---------------------------------------------------------------------------
// Fiche session

fn view_editor<'a>(s: &'a Session, groups: Vec<String>, ka: &'a KeyAssist, is_new: bool) -> Element<'a, Msg> {
    let e = |m: fn(String) -> Ed| move |v: String| Msg::Editor(m(v));

    let field = |label: &'static str, input: Element<'static, Msg>| -> Element<'static, Msg> {
        column![text(label).size(11.5).font(st::UI_MEDIUM).color(st::c().muted), input].spacing(6).into()
    };
    let input = |ph: &str, v: &str, m: fn(String) -> Ed| text_input(ph, v).on_input(e(m)).size(13).padding([8, 10]).style(st::input);

    let auth = container(
        row![
            button(row![icon(ic::KEY).size(13), text("Clé SSH").size(12.5)].spacing(6))
                .style(st::segment(s.auth == AuthMethod::Key))
                .padding([5, 12])
                .on_press(Msg::Editor(Ed::Auth(AuthMethod::Key))),
            button(row![icon(ic::LOCK).size(13), text("Mot de passe").size(12.5)].spacing(6))
                .style(st::segment(s.auth == AuthMethod::Password))
                .padding([5, 12])
                .on_press(Msg::Editor(Ed::Auth(AuthMethod::Password))),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(st::segment_box);

    let port_str = if s.port == 0 { String::new() } else { s.port.to_string() };

    // Groupes existants proposés en un clic.
    let mut chips = row![].spacing(6);
    for g in groups.into_iter().filter(|g| g != s.group.trim()).take(6) {
        chips = chips.push(
            button(text(g.clone()).size(11.5)).style(st::outline).padding([3, 9]).on_press(Msg::Editor(Ed::Group(g))),
        );
    }

    let mut form = column![
        row![
            column![
                text(if is_new { "Nouvelle session" } else { "Modifier la session" })
                    .size(18)
                    .font(st::UI_SEMI),
                text("Connexion SSH vers une cible").size(12.5).color(st::c().muted),
            ]
            .spacing(4)
            .width(Length::Fill),
            hint(
                button(icon(ic::STAR).size(16).color(if s.favorite { st::c().star } else { st::c().faint }))
                    .style(st::ghost)
                    .padding(8)
                    .on_press(Msg::Editor(Ed::Favorite(!s.favorite))),
                if s.favorite { "Retirer des favoris" } else { "Ajouter aux favoris" },
            ),
        ]
        .align_y(Alignment::Center),
        row![
            container(field("Nom", input("ex. Passerelle — labo", &s.name, Ed::Name).into())).width(Length::Fill),
            container(field("Groupe", input("ex. Labo", &s.group, Ed::Group).into())).width(170),
        ]
        .spacing(10),
    ]
    .spacing(16);

    form = form.push(chips);
    form = form
        .push(
            row![
                container(field("Hôte", input("192.168.1.50", &s.host, Ed::Host).font(st::MONO).into())).width(Length::Fill),
                container(field("Port", input("22", &port_str, Ed::Port).font(st::MONO).into())).width(90),
            ]
            .spacing(10),
        )
        .push(field("Utilisateur", input("root", &s.user, Ed::User).font(st::MONO).into()))
        .push(field("Authentification", auth.into()));

    if s.auth == AuthMethod::Key {
        form = form.push(field(
            "Clé privée",
            row![
                input("~/.ssh/id_ed25519", &s.key_path, Ed::KeyPath).font(st::MONO).size(12),
                button(text("Parcourir").size(12.5)).style(st::outline).padding([8, 12]).on_press(Msg::Editor(Ed::BrowseKey)),
            ]
            .spacing(8)
            .into(),
        ));
    }
    // Assistant : créer une clé et l'installer sur la cible, pour ne plus taper de mot de passe.
    {
        let target = if s.key_path.trim().is_empty() { "~/.ssh/lucarne_ed25519 (nouvelle clé)".to_string() } else { s.key_path.clone() };
        let mut card = column![
            row![icon(ic::SPARKLES).size(14).color(st::c().accent), text("Ne plus taper de mot de passe").size(12.5).font(st::UI_MEDIUM)]
                .spacing(8)
                .align_y(Alignment::Center),
            text(if s.host.trim().is_empty() {
                format!("Renseigne l'hôte, puis Lucarne installe la clé {target} sur la cible avec ton mot de passe, une seule fois.")
            } else {
                format!("Lucarne installe la clé {target} sur {}@{}, avec ton mot de passe, une seule fois.", s.user, s.host)
            })
            .size(11.5)
            .color(st::c().muted),
            row![
                text_input("Mot de passe de la cible", &ka.password)
                    .secure(true)
                    .on_input(Msg::KeyAssistPw)
                    .on_submit(Msg::KeyAssistRun)
                    .size(12.5)
                    .padding([7, 10])
                    .style(st::input),
                button(text(if ka.busy { "Installation…" } else { "Créer et installer" }).size(12.5))
                    .style(st::primary)
                    .padding([7, 12])
                    .on_press_maybe((!ka.busy && !ka.password.is_empty() && !s.host.trim().is_empty()).then_some(Msg::KeyAssistRun)),
            ]
            .spacing(8),
        ]
        .spacing(8);
        match &ka.result {
            Some(Ok(p)) => {
                card = card.push(text(format!("✓ Clé installée et vérifiée : {p}. La session utilisera désormais cette clé.")).size(11.5).color(st::c().success))
            }
            Some(Err(e)) => card = card.push(text(format!("Erreur : {e}")).size(11.5).color(st::c().danger)),
            None => {}
        }
        form = form.push(container(card).padding(12).width(Length::Fill).style(st::notice(st::c().accent)));
    }

    let remember = button(
        row![
            container(icon(if s.remember_dirs { '\u{e06c}' } else { ' ' }).size(11).color(st::c().bg))
                .center_x(16)
                .center_y(16)
                .style(st::bg(if s.remember_dirs { st::c().accent } else { st::c().border_strong })),
            column![
                text("Reprendre les derniers dossiers utilisés").size(12.5),
                text("Sinon, on repart toujours des dossiers ci-dessus.").size(11).color(st::c().faint),
            ]
            .spacing(2),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .style(st::ghost)
    .padding([4, 2])
    .on_press(Msg::Editor(Ed::Remember(!s.remember_dirs)));

    form = form
        .push(
            row![
                container(field(
                    "Dossier de départ — cible",
                    input("vide = dossier personnel", &s.start_dir, Ed::StartDir).font(st::MONO).size(12).into(),
                ))
                .width(Length::Fill),
                container(field(
                    "Dossier de départ — PC",
                    row![
                        input("vide = Téléchargements", &s.local_dir, Ed::LocalDir).font(st::MONO).size(12),
                        button(icon(ic::FOLDER_OPEN).size(14)).style(st::outline).padding([8, 10]).on_press(Msg::Editor(Ed::BrowseLocalDir)),
                    ]
                    .spacing(6)
                    .into(),
                ))
                .width(Length::Fill),
            ]
            .spacing(10),
        )
        .push(remember)
        .push(
            button(
                row![
                    container(icon(if s.use_sudo { '\u{e06c}' } else { ' ' }).size(11).color(st::c().bg))
                        .center_x(16)
                        .center_y(16)
                        .style(st::bg(if s.use_sudo { st::c().accent } else { st::c().border_strong })),
                    column![
                        text("Écrire les fichiers via sudo").size(12.5),
                        text("Pour un compte non root : envoi dans /tmp puis déplacement en root. Sinon, l'appli te le proposera au premier refus.")
                            .size(11)
                            .color(st::c().faint),
                    ]
                    .spacing(2),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .style(st::ghost)
            .padding([4, 2])
            .on_press(Msg::Editor(Ed::UseSudo(!s.use_sudo))),
        )
        .push(Space::new().height(4))
        .push(
            row![
                text("Mots de passe jamais enregistrés").size(11).color(st::c().faint).width(Length::Fill),
                button(text("Annuler").size(13)).style(st::outline).padding([8, 14]).on_press(Msg::Editor(Ed::Cancel)),
                button(text("Enregistrer").size(13))
                    .style(st::primary)
                    .padding([8, 16])
                    .on_press_maybe((!s.host.trim().is_empty() && s.port != 0).then_some(Msg::Editor(Ed::Save))),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );

    // Fiche longue (assistant clé, sudo…) : on la fait défiler plutôt que de l'écraser.
    container(
        scrollable(
            container(container(form).padding(28).max_width(620).style(st::card))
                .center_x(Length::Fill)
                .padding(Padding { top: 40.0, bottom: 40.0, ..Padding::ZERO }),
        )
        .direction(thin_scroll())
        .height(Length::Fill),
    )
    .height(Length::Fill)
    .style(st::bg(st::c().bg))
    .into()
}

// ---------------------------------------------------------------------------
// Préférences

fn view_prefs(p: &crate::session::Prefs) -> Element<'_, Msg> {
    let form = column![
        column![
            text("Préférences").size(18).font(st::UI_SEMI),
            text("Réglages communs à toutes les sessions").size(12.5).color(st::c().muted),
        ]
        .spacing(4),
        column![
            text("Éditeur de texte pour « Modifier sur le PC »").size(11.5).font(st::UI_MEDIUM).color(st::c().muted),
            row![
                text_input("vide = programme par défaut", &p.editor)
                    .on_input(Msg::PrefEditor)
                    .font(st::MONO)
                    .size(12)
                    .padding([8, 10])
                    .style(st::input),
                button(text("Parcourir").size(12.5)).style(st::outline).padding([8, 12]).on_press(Msg::PrefBrowseEditor),
            ]
            .spacing(8),
            text("Exemples : code, notepad++.exe, C:\\Program Files\\Notepad++\\notepad++.exe. Vide : le programme associé à l'extension, ou le Bloc-notes s'il n'y en a pas.")
                .size(11)
                .color(st::c().faint),
        ]
        .spacing(6),
        column![
            text("Shell du terminal local (Ctrl+Maj+L)").size(11.5).font(st::UI_MEDIUM).color(st::c().muted),
            row![
                text_input(&lucarne::local::shell_command("").0, &p.local_shell)
                    .on_input(Msg::PrefLocalShell)
                    .font(st::MONO)
                    .size(12)
                    .padding([8, 10])
                    .style(st::input),
                button(text("Parcourir").size(12.5)).style(st::outline).padding([8, 12]).on_press(Msg::PrefBrowseShell),
            ]
            .spacing(8),
            text("Vide : PowerShell 7 s'il est installé, sinon Windows PowerShell. Exemples : cmd.exe, wsl.exe, \"C:\\Program Files\\Git\\bin\\bash.exe\" --login -i. Pris en compte au prochain terminal ouvert.")
                .size(11)
                .color(st::c().faint),
        ]
        .spacing(6),
        pref_row(
            "Thème",
            row![
                button(row![icon(ic::MOON).size(13), text("Sombre").size(12.5)].spacing(6)).style(st::segment(!p.light)).padding([5, 12]).on_press_maybe(p.light.then_some(Msg::ToggleTheme)),
                button(row![icon(ic::SUN).size(13), text("Clair").size(12.5)].spacing(6)).style(st::segment(p.light)).padding([5, 12]).on_press_maybe((!p.light).then_some(Msg::ToggleTheme)),
            ]
            .spacing(2)
            .into(),
        ),
        pref_row("Taille de l'interface", stepper(format!("{:.0} %", p.ui_scale * 100.0), Msg::PrefScale(-0.1), Msg::PrefScale(0.1), Msg::PrefScale(0.0), "Ctrl + / Ctrl − / Ctrl 0")),
        pref_row("Texte du terminal", stepper(format!("{:.0} pt", p.term_font), Msg::PrefTermFont(-1.0), Msg::PrefTermFont(1.0), Msg::PrefTermFont(0.0), "")),
        pref_row(
            "Performances de la cible sous le terminal",
            button(
                row![
                    icon(ic::ACTIVITY).size(13),
                    text(if p.monitor { "Activé (relevé toutes les 2 s)" } else { "Désactivé" }).size(12.5),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .style(st::segment(p.monitor))
            .padding([5, 12])
            .on_press(Msg::PrefMonitor(!p.monitor))
            .into(),
        ),
        column![
            text("Journaux de session").size(11.5).font(st::UI_MEDIUM).color(st::c().muted),
            button(
                row![
                    container(icon(if p.log_auto { ic::CHECK } else { ' ' }).size(11).color(st::c().on_accent))
                        .center_x(16)
                        .center_y(16)
                        .style(st::bg(if p.log_auto { st::c().accent } else { st::c().border_strong })),
                    text("Enregistrer automatiquement chaque session").size(12.5),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .style(st::ghost)
            .padding([4, 2])
            .on_press(Msg::PrefLogAuto(!p.log_auto)),
            row![
                text_input(&p.log_folder().display().to_string(), &p.log_dir)
                    .on_input(Msg::PrefLogDir)
                    .font(st::MONO)
                    .size(12)
                    .padding([8, 10])
                    .style(st::input),
                button(text("Parcourir").size(12.5)).style(st::outline).padding([8, 12]).on_press(Msg::PrefBrowseLogDir),
                hint(button(icon(ic::FOLDER_OPEN).size(14)).style(st::outline).padding([8, 10]).on_press(Msg::OpenLogDir), "Ouvrir le dossier"),
            ]
            .spacing(8),
        ]
        .spacing(6),
        row![
            Space::new().width(Length::Fill),
            button(text("Fermer").size(13)).style(st::primary).padding([8, 16]).on_press(Msg::ClosePrefs),
        ],
    ]
    .spacing(18);

    container(container(form).padding(28).max_width(620).style(st::card))
        .center_x(Length::Fill)
        .padding(Padding { top: 40.0, ..Padding::ZERO })
        .height(Length::Fill)
        .style(st::bg(st::c().bg))
        .into()
}

#[cfg(test)]
mod tests {
    #[test]
    fn pastilles_du_mode_compact() {
        assert_eq!(super::initials("Passerelle labo"), "PAS");
        assert_eq!(super::initials("Carte-12 V2"), "CAR");
        assert_eq!(super::initials("ép"), "ÉP");
        assert_eq!(super::initials("  "), "?");
    }
}

fn pref_row<'a>(label: &'static str, ctrl: Element<'a, Msg>) -> Element<'a, Msg> {
    row![text(label).size(12.5).width(Length::Fill), ctrl].align_y(Alignment::Center).into()
}

fn stepper<'a>(value: String, minus: Msg, plus: Msg, reset: Msg, keys: &'static str) -> Element<'a, Msg> {
    row![
        text(keys).size(10.5).color(st::c().faint),
        button(text("−").size(14)).style(st::outline).padding([2, 10]).on_press(minus),
        container(text(value).size(12.5).font(st::MONO)).center_x(64),
        button(text("+").size(14)).style(st::outline).padding([2, 10]).on_press(plus),
        button(text("Réinitialiser").size(11.5)).style(st::ghost).padding([4, 8]).on_press(reset),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

// ---------------------------------------------------------------------------
// À propos

fn view_about<'a>() -> Element<'a, Msg> {
    let keys: &[(&str, &str)] = &[
        ("Ctrl+T  /  Ctrl+Maj+T", "Nouvelle session"),
        ("Ctrl+Maj+L", "Terminal local (shell du PC)"),
        ("Ctrl+W  /  Ctrl+Maj+W", "Fermer l'onglet"),
        ("Ctrl+Tab  /  Ctrl+Maj+Tab", "Onglet suivant / précédent"),
        ("Ctrl+F  /  Ctrl+Maj+F", "Rechercher une session"),
        ("F2", "Renommer"),
        ("Suppr", "Supprimer la sélection"),
        ("F5", "Actualiser les deux panneaux"),
        ("Ctrl+A", "Tout sélectionner (dernier panneau cliqué)"),
        ("Ctrl+clic  /  Maj+clic", "Sélection multiple / plage"),
        ("Ctrl + / Ctrl − / Ctrl 0", "Taille de l'interface"),
        ("Échap", "Fermer un menu, une boîte ou une fiche"),
        ("Tab / Maj+Tab", "Champ suivant / précédent"),
        ("Les vôtres", "Commandes favorites : ⚡ en bas à gauche"),
    ];
    let mut list = column![].spacing(6);
    for (k, v) in keys {
        list = list.push(
            row![text(*k).size(12).font(st::MONO).color(st::c().accent).width(230), text(*v).size(12.5)].align_y(Alignment::Center),
        );
    }
    let card = column![
        row![
            container(icon(ic::TERMINAL).size(22).color(st::c().accent)).padding(12).style(st::notice(st::c().accent)),
            column![
                text("Lucarne").size(20).font(st::UI_SEMI),
                text(format!("Version {}", env!("CARGO_PKG_VERSION"))).size(12.5).color(st::c().muted),
            ]
            .spacing(2)
            .width(Length::Fill),
            button(icon(ic::X).size(14)).style(st::ghost).padding(7).on_press(Msg::CloseAbout),
        ]
        .spacing(14)
        .align_y(Alignment::Center),
        text("Terminal SSH et explorateur de fichiers pour cibles embarquées sans SFTP : une seule connexion, BusyBox suffit.")
            .size(12.5)
            .color(st::c().muted),
        st::caption("Raccourcis clavier"),
        list,
        text("Dans le terminal, Ctrl+T, Ctrl+W, Ctrl+F et Suppr restent au shell : utilise alors les variantes avec Maj.").size(11).color(st::c().faint),
        st::caption("Composants libres"),
        text("iced · iced_term / Alacritty (MIT) · russh (Apache-2.0) · Inter, JetBrains Mono (OFL) · Lucide (ISC)").size(11.5).color(st::c().muted),
        row![
            button(row![icon(ic::FOLDER_OPEN).size(13), text("Dossier de configuration").size(12.5)].spacing(6)).style(st::outline).padding([6, 12]).on_press(Msg::OpenConfigDir),
            button(row![icon(ic::REC).size(13), text("Dossier des journaux").size(12.5)].spacing(6)).style(st::outline).padding([6, 12]).on_press(Msg::OpenLogDir),
        ]
        .spacing(8),
    ]
    .spacing(14);
    container(container(card).padding(28).max_width(640).style(st::card))
        .center_x(Length::Fill)
        .padding(Padding { top: 40.0, ..Padding::ZERO })
        .height(Length::Fill)
        .style(st::bg(st::c().bg))
        .into()
}

/// Nom d'onglet ; si la même session est ouverte plusieurs fois : « Banc (2) ».
fn tab_label(tabs: &[Tab], i: usize) -> String {
    let id = tabs[i].session.id;
    let rank = tabs[..i].iter().filter(|t| t.session.id == id).count();
    if rank == 0 { tabs[i].session.label() } else { format!("{} ({})", tabs[i].session.label(), rank + 1) }
}

// ---------------------------------------------------------------------------
// Performances de la cible

use lucarne::monitor::{self as mon, Monitor, ProcSort};

fn level_color(pct: f32) -> iced::Color {
    if pct >= 85.0 {
        st::c().danger
    } else if pct >= 60.0 {
        st::c().star
    } else {
        st::c().accent
    }
}

/// Jauge horizontale fine.
fn meter<'a>(pct: f32, color: iced::Color, width: Length, height: f32) -> Element<'a, Msg> {
    let filled = (pct.clamp(0.0, 100.0) * 10.0).round() as u16;
    let mut r = row![];
    if filled > 0 {
        r = r.push(container(Space::new()).width(Length::FillPortion(filled)).height(height).style(st::bg(color)));
    }
    if filled < 1000 {
        r = r.push(Space::new().width(Length::FillPortion(1000 - filled)).height(height));
    }
    container(r.width(Length::Fill)).width(width).style(st::bg(st::c().border)).clip(true).into()
}

/// Texte sur une ligne, coupé proprement s'il dépasse sa colonne.
fn cell<'a>(t: text::Text<'a>, w: Length) -> Element<'a, Msg> {
    container(t.wrapping(Wrapping::None)).width(w).clip(true).into()
}

/// Petite courbe en bâtons (historique CPU).
fn sparkline<'a>(hist: &std::collections::VecDeque<f32>, n: usize, height: f32, bar: f32) -> Element<'a, Msg> {
    let mut r = row![].spacing(1).align_y(Alignment::End).height(height);
    for _ in hist.len()..n {
        r = r.push(Space::new().width(bar).height(1));
    }
    for v in hist.iter().rev().take(n).rev() {
        let h = (v / 100.0 * height).max(1.0);
        r = r.push(container(Space::new()).width(bar).height(h).style(st::bg(st::alpha(level_color(*v), 0.85))));
    }
    r.into()
}

fn mon_chip<'a>(ico: char, label: &'a str, value: String, pct: Option<f32>) -> Element<'a, Msg> {
    let mut r = row![icon(ico).size(12).color(st::c().muted)].spacing(5).align_y(Alignment::Center);
    if let Some(p) = pct {
        r = r.push(meter(p, level_color(p), Length::Fixed(26.0), 4.0));
    }
    hint(r.push(text(value).size(11).font(st::MONO).wrapping(Wrapping::None)), label).into()
}

/// Barre résumée sous le terminal ; un clic ouvre (ou ferme) le détail.
fn mon_bar(m: &Monitor, open: bool) -> Element<'_, Msg> {
    let content: Element<Msg> = match (&m.stats, &m.error) {
        (Some(s), _) => {
            let cpu = s.cpu.map(|c| format!("{c:.0} %")).unwrap_or_else(|| "…".into());
            let mut r = row![
                sparkline(&m.cpu_history, m.cpu_history.len().min(16), 14.0, 2.0),
                mon_chip(ic::CPU, "Processeur (tous les cœurs)", cpu, s.cpu),
                mon_chip(
                    ic::MEMORY,
                    "Mémoire utilisée / totale",
                    format!("{}/{}", mon::kib(s.mem_used_k), mon::kib(s.mem_total_k)),
                    Some(s.mem_percent())
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            if let Some(d) = s.main_disk() {
                r = r.push(mon_chip(ic::HARD_DRIVE, "Disque principal", format!("{} {:.0} %", d.mount, d.percent()), Some(d.percent())));
            }
            r = r.push(mon_chip(
                ic::NETWORK,
                "Réseau : reçu / envoyé (hors lo)",
                format!("↓{} ↑{}", mon::rate(s.rx_bps), mon::rate(s.tx_bps)),
                None,
            ));
            if let Some(t) = s.max_temp() {
                let c = if t >= 80.0 { st::c().danger } else if t >= 65.0 { st::c().star } else { st::c().text };
                r = r.push(
                    row![icon(ic::THERMO).size(12).color(st::c().muted), text(format!("{t:.0} °C")).size(11).font(st::MONO).color(c)]
                        .spacing(4)
                        .align_y(Alignment::Center),
                );
            }
            r.into()
        }
        (None, Some(e)) => text(format!("Performances indisponibles : {e}")).size(11).color(st::c().faint).into(),
        (None, None) => text("Lecture des performances…").size(11).color(st::c().faint).into(),
    };
    let stale = m.error.is_some() && m.stats.is_some();
    button(
        row![
            container(content).width(Length::Fill).clip(true),
            if stale { Element::from(hint(icon(ic::WIFI_OFF).size(12).color(st::c().star), "Dernier relevé en échec")) } else { Space::new().into() },
            icon(if open { ic::CHEVRON_DOWN } else { ic::CHEVRON_UP }).size(12).color(st::c().muted),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .style(st::ghost)
    .padding([5, 8])
    .width(Length::Fill)
    .on_press(Msg::MonOpen(!open))
    .into()
}

fn mon_card<'a>(title: &'static str, extra: Element<'a, Msg>, body: Element<'a, Msg>) -> Element<'a, Msg> {
    container(
        column![row![st::caption(title), Space::new().width(Length::Fill), extra].align_y(Alignment::Center), body].spacing(10),
    )
    .padding(12)
    .width(Length::Fill)
    .style(st::card)
    .into()
}

fn bar_line<'a>(label: String, pct: f32, value: String) -> Element<'a, Msg> {
    row![
        cell(text(label).size(11.5).font(st::MONO), Length::Fixed(70.0)),
        meter(pct, level_color(pct), Length::Fill, 6.0),
        text(value).size(11.5).font(st::MONO).wrapping(Wrapping::None),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into()
}

/// Vue détaillée, façon htop / btop.
fn mon_detail(m: &Monitor) -> Element<'_, Msg> {
    let Some(s) = &m.stats else {
        return container(text(m.error.as_deref().unwrap_or("Lecture des performances…")).size(12.5).color(st::c().muted))
            .center(Length::Fill)
            .into();
    };
    let head = row![
        column![
            text(if s.host.is_empty() { "Cible".to_string() } else { s.host.clone() }).size(16).font(st::UI_SEMI),
            text(format!("Linux {} · allumée depuis {}", s.kernel, mon::uptime(s.uptime))).size(11.5).color(st::c().muted),
        ]
        .spacing(2)
        .width(Length::Fill),
        column![
            text(format!("charge  {:.2}  {:.2}  {:.2}", s.load[0], s.load[1], s.load[2])).size(11.5).font(st::MONO),
            text(format!("{} processus, {} actifs", s.tasks, s.running)).size(11).color(st::c().faint),
        ]
        .spacing(2)
        .align_x(iced::alignment::Horizontal::Right),
        hint(button(icon(ic::X).size(14)).style(st::ghost).padding(6).on_press(Msg::MonOpen(false)), "Retour au terminal"),
    ]
    .spacing(14)
    .align_y(Alignment::Center);

    // CPU : total + courbe, puis un trait par cœur sur deux colonnes.
    let mut cores = column![].spacing(6);
    for pair in s.cores.chunks(2).enumerate() {
        let (i, c) = pair;
        let mut r = row![].spacing(18);
        for (k, v) in c.iter().enumerate() {
            r = r.push(container(bar_line(format!("cœur {}", i * 2 + k), *v, format!("{v:.0} %"))).width(Length::Fill));
        }
        if c.len() == 1 {
            r = r.push(Space::new().width(Length::Fill));
        }
        cores = cores.push(r);
    }
    let cpu_total = s.cpu.unwrap_or(0.0);
    let cpu = mon_card(
        "Processeur",
        text(s.cpu.map(|c| format!("{c:.0} %")).unwrap_or_else(|| "…".into())).size(13).font(st::MONO).color(level_color(cpu_total)).into(),
        column![sparkline(&m.cpu_history, mon::HISTORY, 36.0, 5.0), cores].spacing(10).into(),
    );

    // Mémoire.
    let used_pct = s.mem_percent();
    let cache_pct = if s.mem_total_k == 0 { 0.0 } else { s.mem_cache_k as f32 * 100.0 / s.mem_total_k as f32 };
    let mut memb = column![
        bar_line("utilisée".into(), used_pct, format!("{} / {}", mon::kib(s.mem_used_k), mon::kib(s.mem_total_k))),
        bar_line("cache".into(), cache_pct, mon::kib(s.mem_cache_k)),
    ]
    .spacing(6);
    if s.swap_total_k > 0 {
        let p = s.swap_used_k as f32 * 100.0 / s.swap_total_k as f32;
        memb = memb.push(bar_line("swap".into(), p, format!("{} / {}", mon::kib(s.swap_used_k), mon::kib(s.swap_total_k))));
    } else {
        memb = memb.push(text("pas de swap").size(11).color(st::c().faint));
    }
    let memory = mon_card("Mémoire", text(format!("{used_pct:.0} %")).size(13).font(st::MONO).color(level_color(used_pct)).into(), memb.into());

    // Disques (sans les systèmes virtuels).
    let mut disks = column![].spacing(6);
    for d in s.disks.iter().filter(|d| !d.is_virtual()) {
        let p = d.percent();
        disks = disks.push(
            column![
                row![
                    cell(text(crate::fit::middle(&d.mount, crate::fit::Face::Mono, 11.5, 190.0, 12)).size(11.5).font(st::MONO), Length::Fill),
                    text(format!("{:.0} %", p)).size(11.5).font(st::MONO).color(level_color(p)),
                ]
                .spacing(8),
                meter(p, level_color(p), Length::Fill, 5.0),
                row![
                    cell(text(&d.fs).size(10.5).font(st::MONO).color(st::c().faint), Length::Fill),
                    text(format!("{} / {}", mon::kib(d.used_k), mon::kib(d.used_k + d.avail_k))).size(10.5).font(st::MONO).color(st::c().faint),
                ]
                .spacing(8),
            ]
            .spacing(3),
        );
    }
    let disks = mon_card("Disques", Space::new().into(), disks.into());

    // Réseau.
    let mut net = column![].spacing(7);
    for n in s.net.iter().filter(|n| n.iface != "lo" || n.rx_bps > 0.0) {
        let dim = n.iface == "lo" || (n.rx_total == 0 && n.tx_total == 0);
        let c = if dim { st::c().faint } else { st::c().text };
        net = net.push(
            column![
                row![
                    cell(text(&n.iface).size(11.5).font(st::MONO).color(c), Length::Fill),
                    text(format!("↓ {}", mon::rate(n.rx_bps))).size(11.5).font(st::MONO).color(c),
                    text(format!("↑ {}", mon::rate(n.tx_bps))).size(11.5).font(st::MONO).color(c),
                ]
                .spacing(10),
                text(format!("total ↓ {}  ↑ {}", mon::kib(n.rx_total / 1024), mon::kib(n.tx_total / 1024))).size(10).color(st::c().faint),
            ]
            .spacing(1),
        );
    }
    let network = mon_card("Réseau", Space::new().into(), net.into());

    let mut side = column![memory, disks, network].spacing(10);
    if !s.temps.is_empty() {
        let mut t = column![].spacing(6);
        for (n, v) in &s.temps {
            t = t.push(bar_line(n.clone(), (*v / 100.0 * 100.0).min(100.0), format!("{v:.1} °C")));
        }
        side = side.push(mon_card("Températures", Space::new().into(), t.into()));
    }

    // Processus, triables.
    let head_btn = |label: &'static str, key: ProcSort, w: Length| {
        let on = m.sort == key;
        button(text(label).size(10.5).font(st::UI_SEMI).color(if on { st::c().accent } else { st::c().faint }))
            .style(st::ghost)
            .padding([2, 4])
            .width(w)
            .on_press(Msg::MonSort(key))
    };
    let mut procs = column![row![
        head_btn("PID", ProcSort::Pid, Length::Fixed(48.0)),
        head_btn("NOM", ProcSort::Name, Length::Fill),
        text("É").size(10.5).font(st::UI_SEMI).color(st::c().faint).width(18),
        head_btn("CPU%", ProcSort::Cpu, Length::Fixed(50.0)),
        head_btn("MÉM", ProcSort::Mem, Length::Fixed(60.0)),
        text("THR").size(10.5).font(st::UI_SEMI).color(st::c().faint).width(30),
    ]
    .spacing(4)]
    .spacing(1);
    for p in s.procs.iter().take(60) {
        let cc = if p.cpu >= 50.0 { st::c().danger } else if p.cpu >= 10.0 { st::c().star } else { st::c().text };
        procs = procs.push(
            row![
                text(p.pid.to_string()).size(11.5).font(st::MONO).color(st::c().muted).width(48),
                cell(text(&p.comm).size(11.5).font(st::MONO), Length::Fill),
                text(p.state.to_string()).size(11.5).font(st::MONO).color(if p.state == 'R' { st::c().success } else { st::c().faint }).width(18),
                text(format!("{:.1}", p.cpu)).size(11.5).font(st::MONO).color(cc).width(50),
                text(mon::kib(p.rss_k)).size(11.5).font(st::MONO).width(60),
                text(p.threads.to_string()).size(11.5).font(st::MONO).color(st::c().faint).width(30),
            ]
            .spacing(4)
            .padding([2, 4]),
        );
    }
    let proc_note = if s.procs.is_empty() { "premier relevé…" } else { "" };
    let processes = mon_card("Processus", text(proc_note).size(11).color(st::c().faint).into(), procs.into());

    let body = row![column![cpu, processes].spacing(10).width(Length::FillPortion(3)), side.width(Length::FillPortion(2))].spacing(10);
    container(scrollable(column![head, body].spacing(12).padding(Padding { right: 10.0, ..Padding::ZERO })).direction(thin_scroll()).height(Length::Fill))
        .padding([4, 0])
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
pub(crate) fn tab_label_for_tests(tabs: &[Tab], i: usize) -> String {
    tab_label(tabs, i)
}

/// Session proposée dans la liste « Une session ».
#[derive(Debug, Clone, PartialEq)]
struct SessionChoice {
    id: u64,
    label: String,
}

impl std::fmt::Display for SessionChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// Case à cocher dans le style de l'appli.
fn check_row<'a>(on: bool, label: &'a str, msg: Msg) -> Element<'a, Msg> {
    button(
        row![
            container(icon(if on { ic::CHECK } else { ' ' }).size(11).color(st::c().on_accent))
                .center_x(16)
                .center_y(16)
                .style(st::bg(if on { st::c().accent } else { st::c().border_strong })),
            text(label).size(12.5),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .style(st::ghost)
    .padding([3, 2])
    .on_press(msg)
    .into()
}
