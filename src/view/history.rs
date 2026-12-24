//! Historique des transferts.

use super::*;
use iced::widget::{button, column, container, row, scrollable, text, text_input};

impl App {
    pub(super) fn view_history(&self) -> Element<'_, Msg> {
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
                hint(button(icon(ic::X).size(14)).style(st::ghost).padding(7).on_press(Msg::CloseHistory), "Fermer (Échap)"),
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

fn fmt_full_date(ts: i64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_opt(ts, 0).single().map(|d| d.format("%d/%m/%Y %H:%M:%S").to_string()).unwrap_or_default()
}
