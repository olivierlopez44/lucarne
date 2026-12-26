//! Barre latérale (sessions, mode compact), barre d'onglets, bandeau de diffusion, notifications.

use super::*;
use iced::widget::{Space, button, column, container, mouse_area, row, scrollable, text, text_input, tooltip};

impl App {
    /// Barre latérale réduite : une seule colonne, favoris uniquement.
    pub(super) fn view_rail(&self) -> Element<'_, Msg> {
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
                text(s.address()).size(11).font(st::MONO).color(st::c().muted),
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

    pub(super) fn view_sidebar(&self) -> Element<'_, Msg> {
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
                    .id(crate::app::search_id())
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

    /// Boutons du bas : thème, historique, préférences, manuel, à propos.
    fn sidebar_footer(&self, vertical: bool) -> Element<'_, Msg> {
        let light = self.store.prefs.light;
        let b = |ico: char, msg: Msg, label: &'static str| -> Element<'static, Msg> {
            let btn = button(icon(ico).size(15)).style(st::ghost).padding([7, if vertical { 7 } else { 5 }]).on_press(msg);
            if vertical { hint_right(btn, label) } else { tooltip(btn, container(text(label).size(11.5)).padding([4, 8]).style(st::tooltip_box), tooltip::Position::Top).gap(4).into() }
        };
        let items = [
            b(if light { ic::MOON } else { ic::SUN }, Msg::ToggleTheme, if light { "Thème sombre" } else { "Thème clair" }),
            b(ic::ZAP, Msg::OpenSnippets(None), "Commandes favorites"),
            b(ic::KEY, Msg::Ssh(crate::app::SshMsg::Open(crate::app::SshPage::Known)), "Dossier .ssh : hôtes connus et config"),
            b(ic::HISTORY, Msg::OpenHistory, "Historique des transferts"),
            b(ic::SETTINGS, Msg::OpenPrefs, "Préférences"),
            b(ic::BOOK, Msg::OpenManual, "Manuel"),
            b(ic::INFO, Msg::OpenAbout, "À propos et raccourcis"),
        ];
        if vertical {
            column(items).spacing(2).align_x(Alignment::Center).into()
        } else {
            // Répartis sur la largeur : les sept tiennent dans la barre la plus étroite.
            let items = items.into_iter().map(|b| container(b).center_x(Length::Fill).into());
            container(row(items)).max_width(217).padding(Padding { top: 6.0, ..Padding::ZERO }).into()
        }
    }

    fn session_row<'a>(&'a self, s: &'a Session) -> Element<'a, Msg> {
        let tab = self.tabs.iter().find(|t| t.session.id == s.id);
        let open = tab.is_some();
        let confirm = self.confirm_delete_session == Some(s.id);
        let hovered = self.hovered_session == Some(s.id) || confirm;

        let leading = container(icon(if s.serial.is_some() { ic::CPU } else if s.is_screen() { ic::MONITOR } else { ic::SERVER }).size(14).color(if open { st::c().accent } else { st::c().muted }))
            .padding(7)
            .style(st::bg(if open { st::alpha(st::c().accent, 0.12) } else { st::c().surface }));

        let one_line = |t: text::Text<'a>| t.wrapping(Wrapping::None).width(Length::Fill);
        // Place réelle du texte : largeur de la barre moins l'icône, les marges
        // et, au survol, les boutons d'action.
        let room = self.store.layout.sidebar_width - 12.0 - 28.0 - 10.0 - 24.0 - if hovered { 5.0 * 24.0 } else { 0.0 };
        let name = crate::fit::end(&s.label(), crate::fit::Face::Ui, 13.0, room);
        let addr = crate::fit::middle(&s.address(), crate::fit::Face::Mono, 11.0, room, 6);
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
            let star = hint(
                button(icon(ic::STAR).size(13).color(if s.favorite { st::c().star } else { st::c().muted }))
                    .style(st::ghost)
                    .padding(5)
                    .on_press(Msg::ToggleFavorite(s.id)),
                if s.favorite { "Retirer des favoris" } else { "Ajouter aux favoris" },
            );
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
                hint(button(icon(ic::TRASH).size(13)).style(st::ghost_danger).padding(5).on_press(Msg::DeleteSession(s.id)), "Supprimer la session").into()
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

    pub(super) fn view_tabs(&self) -> Element<'_, Msg> {
        let mut r = row![].spacing(4).align_y(Alignment::Center);
        for (i, t) in self.tabs.iter().enumerate() {
            let active = self.active == Some(i) && self.editor.is_none();
            let mut chip = row![].spacing(8).align_y(Alignment::Center);
            if self.broadcast && !t.local && t.session.is_ssh() {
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
            chip = chip.push(hint(button(icon(ic::X).size(11)).style(st::ghost).padding(3).on_press(Msg::CloseTab(i)), "Fermer l'onglet (Ctrl+Maj+W)"));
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
    pub(super) fn view_broadcast_bar(&self) -> Element<'_, Msg> {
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
                hint(button(icon(ic::X).size(13)).style(st::ghost).padding(6).on_press(Msg::ToggleBroadcast), "Arrêter la diffusion"),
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
    pub(super) fn view_toasts(&self) -> Element<'_, Msg> {
        let mut col = column![].spacing(8).align_x(Alignment::End);
        for t in &self.toasts {
            let ico = if t.error { ic::ALERT } else { ic::CHECK };
            let color = if t.error { st::c().danger } else { st::c().success };
            col = col.push(
                container(
                    row![
                        icon(ico).size(14).color(color),
                        text(&t.text).size(12.5).wrapping(iced::widget::text::Wrapping::WordOrGlyph).width(Length::Fill),
                        hint(button(icon(ic::X).size(11)).style(st::ghost).padding(3).on_press(Msg::ToastClose(t.id)), "Fermer"),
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
}

/// Pastille du mode compact : les 3 premiers caractères du premier mot
/// (« Passerelle » → PAS, « Carte-12 V2 » → CAR).
fn initials(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric())
        .find(|w| !w.is_empty())
        .map(|w| w.chars().take(3).collect::<String>().to_uppercase())
        .unwrap_or_else(|| "?".into())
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
