//! Mise à jour : bandeau en haut de la fenêtre et réglage dans les préférences.

use super::*;
use iced::widget::{button, column, container, row, text};
use lucarne::update::Outcome;

impl App {
    pub(super) fn view_update_bar(&self) -> Option<Element<'_, Msg>> {
        let (title, detail, action, msg) = match &self.update {
            Some(Ok(Outcome::Installed { version, .. })) => {
                (format!("Lucarne {version} est installée"), "Elle sera utilisée au prochain démarrage.".into(), "Redémarrer", Msg::UpdateRestart)
            }
            Some(Ok(Outcome::Manual { version, why })) => {
                (format!("Lucarne {version} est disponible"), format!("À installer à la main ({why})."), "Télécharger", Msg::UpdatePage)
            }
            _ => return None,
        };
        self.update_bar.then(|| {
            container(
                row![
                    icon(ic::DOWNLOAD).size(14).color(st::c().accent),
                    column![text(title).size(12.5).font(st::UI_MEDIUM), text(detail).size(11).color(st::c().muted)].spacing(1).width(Length::Fill),
                    button(text(action).size(12.5)).style(st::primary).padding([7, 12]).on_press(msg),
                    hint(button(icon(ic::X).size(13)).style(st::ghost).padding(6).on_press(Msg::UpdateHide), "Masquer"),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([8, 14])
            .width(Length::Fill)
            .style(st::banner(st::c().accent))
            .into()
        })
    }

    pub(super) fn view_update_pref(&self) -> Element<'_, Msg> {
        let on = self.store.prefs.auto_update;
        let status = match &self.update {
            _ if self.update_busy => "Recherche et téléchargement en cours…".into(),
            None => format!("Version {}. Cherche sur GitHub à chaque démarrage si l'option est activée.", env!("CARGO_PKG_VERSION")),
            Some(Ok(Outcome::UpToDate)) => format!("Version {} : à jour.", env!("CARGO_PKG_VERSION")),
            Some(Ok(Outcome::Installed { version, .. })) => format!("Version {version} installée, utilisée au prochain démarrage."),
            Some(Ok(Outcome::Manual { version, why })) => format!("Version {version} disponible, à installer à la main ({why})."),
            Some(Err(e)) => format!("Recherche impossible : {e}"),
        };
        let installed = matches!(self.update, Some(Ok(Outcome::Installed { .. })));
        column![
            row![
                container(check_row(on, "Installer les mises à jour automatiquement", Msg::PrefAutoUpdate(!on))).width(Length::Fill),
                button(text("Mettre à jour maintenant").size(12.5))
                    .style(st::outline)
                    .padding([5, 12])
                    .on_press_maybe((!self.update_busy && !installed).then_some(Msg::UpdateRun)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(status).size(11).color(st::c().faint),
        ]
        .spacing(4)
        .into()
    }
}
