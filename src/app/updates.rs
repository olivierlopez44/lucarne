//! Mise à jour de Lucarne : recherche, bandeau et redémarrage.

use super::*;

impl App {
    pub(super) fn update_updates(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::PrefAutoUpdate(v) => {
                self.store.prefs.auto_update = v;
                self.save_store();
            }
            Msg::UpdateRun => {
                // Déjà en place : une deuxième fois remplacerait la nouvelle version par elle-même.
                if self.update_busy || matches!(self.update, Some(Ok(update::Outcome::Installed { .. }))) {
                    return Task::none();
                }
                self.update_busy = true;
                return Task::perform(
                    async { tokio::task::spawn_blocking(update::run).await.unwrap_or_else(|e| Err(e.to_string())) },
                    Msg::UpdateDone,
                );
            }
            Msg::UpdateDone(res) => {
                self.update_busy = false;
                // Une recherche ratée (hors ligne) ne se voit que dans les préférences.
                self.update_bar = !matches!(res, Err(_) | Ok(update::Outcome::UpToDate));
                self.update = Some(res);
            }
            Msg::UpdateRestart => {
                self.restart = true;
                return self.update_sessions(Msg::CloseWindow);
            }
            Msg::UpdatePage => {
                if let Err(e) = opener::open_browser(update::PAGE) {
                    self.notify(format!("Erreur : navigateur : {e}"));
                }
            }
            Msg::UpdateHide => self.update_bar = false,
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
