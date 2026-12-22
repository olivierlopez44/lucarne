//! Performances de la cible (barre sous le terminal et vue détaillée).

use super::*;

impl App {
    /// Relevés de performances.
    pub(super) fn update_monitor(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::MonTick => {
                let detail = self.mon_open;
                if !self.store.prefs.monitor {
                    return Task::none();
                }
                if let Some(t) = self.active_tab()
                    && let (Conn::Ready(r), false) = (&t.files.conn, t.mon.busy) {
                        let r = r.clone();
                        let id = t.id;
                        t.mon.busy = true;
                        return Task::perform(
                            async move {
                                match tokio::time::timeout(Duration::from_secs(8), r.exec_text(&lucarne::monitor::script(detail))).await {
                                    Ok(Ok((_, out, _))) => Ok(out),
                                    Ok(Err(e)) => Err(e),
                                    Err(_) => Err("pas de réponse".into()),
                                }
                            },
                            move |res| Msg::MonSample(id, res),
                        );
                    }
            }
            Msg::MonSample(id, res) => {
                if let Some(i) = self.tab_index(id) {
                    match res {
                        Ok(out) => self.tabs[i].mon.feed(&out),
                        Err(e) => self.tabs[i].mon.fail(e),
                    }
                }
            }
            Msg::MonOpen(open) => {
                self.mon_open = open;
                // Relevé immédiat pour remplir la liste des processus.
                if open {
                    return self.update(Msg::MonTick);
                }
            }
            Msg::MonSort(by) => {
                if let Some(t) = self.active_tab() {
                    t.mon.set_sort(by);
                }
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
