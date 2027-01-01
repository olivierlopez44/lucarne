//! Commandes favorites : boutons au-dessus du terminal, confirmation, écran de gestion.

use super::*;
use iced::widget::{Space, button, column, container, mouse_area, row, scrollable, text, text_input, tooltip};

impl App {
    /// Boutons des commandes favorites de la session, au-dessus du terminal.
    pub(super) fn snippet_bar<'a>(&'a self, tab: &'a Tab) -> Element<'a, Msg> {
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
            row![icon(ic::PLUS).size(12)]
                .push(list.is_empty().then(|| text("Commande favorite").size(11.5)))
                .spacing(4)
                .align_y(Alignment::Center),
        )
        .style(st::ghost)
        .padding([3, 6])
        .on_press(Msg::NewSnippet);
        let mut manage = row![hint(add, "Nouvelle commande favorite (bouton, raccourci, abréviation)")];
        if !list.is_empty() {
            manage = manage.push(hint(button(icon(ic::SETTINGS).size(12)).style(st::ghost).padding([3, 6]).on_press(Msg::OpenSnippets(None)), "Gérer les commandes"));
        }
        scrollable(r.push(manage))
            .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::new().width(3).scroller_width(3)))
            .width(Length::Fill)
            .into()
    }

    /// Bandeau « Envoyer cette commande ? » (commande dangereuse ou demandée).
    pub(super) fn snippet_confirm_banner(&self) -> Option<Element<'_, Msg>> {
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
    pub(super) fn view_snippets(&self) -> Element<'_, Msg> {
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
            hint(button(icon(ic::X).size(14)).style(st::ghost).padding(7).on_press(Msg::CloseSnippets), "Fermer sans enregistrer"),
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

    fn snippet_form_view<'a>(&'a self, f: &'a crate::app::SnippetForm) -> Element<'a, Msg> {
        use crate::app::SnippetEd as E;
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
                    st::select(groups.clone(), Some(g.clone()), move |g| Msg::SnippetEdit(E::Scope(Scope::Groupe(g)))).text_size(12.5).padding([6, 10]),
                )
            }
            Scope::Session(id) => {
                let cur = sessions.iter().find(|x| x.id == *id).cloned();
                scope = scope.push(
                    st::select(sessions.clone(), cur, |c: SessionChoice| Msg::SnippetEdit(E::Scope(Scope::Session(c.id)))).text_size(12.5).padding([6, 10]),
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
            column![label("Nom"), text_input("ex. Arrêt de la cible", &s.name).id(crate::app::snippet_name_id()).on_input(|v| Msg::SnippetEdit(E::Name(v))).size(13).padding([8, 10]).style(st::input)].spacing(5),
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
