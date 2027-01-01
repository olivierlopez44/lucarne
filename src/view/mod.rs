//! Affichage. `App::view` assemble la fenêtre ; chaque écran ou panneau a
//! son module. Les petits éléments communs (séparateurs, info-bulles,
//! cases à cocher) sont ici.

mod editor;
mod files;
mod history;
mod monitor;
mod prefs;
mod sidebar;
mod snippets;
mod ssh;
mod terminal;
mod update;
mod vnc;

use editor::view_editor;
pub(crate) use files::{PITCH, ROW};
use files::{local_menu, remote_menu, view_files, view_local};
use monitor::{mon_bar, mon_detail};
use prefs::{view_about, view_prefs};
use ssh::view_ssh;
use terminal::view_terminal;

use crate::app::{App, COMPACT_WIDTH, Conn, Dnd, Ed, EditChoice, Files, Job, Msg, Pane, Pending, Split, Tab, Work};
use lucarne::remote::{self, ConnectError, Entry, SortKey};
use lucarne::session::{AuthMethod, Session};
use crate::style::{self as st, ic, icon};
use iced::widget::text::Wrapping;
use iced::widget::{
    Space, Tooltip, button, column, container, mouse_area, row, scrollable, stack, text, tooltip,
};
use iced::{Alignment, Color, Element, Length, Padding};

/// Couleur du point d'état d'une connexion.
fn conn_color(c: &Conn) -> Color {
    match c {
        Conn::Ready(_) | Conn::SerialOpen | Conn::VncOpen => st::c().success,
        Conn::Failed(_) => st::c().danger,
        Conn::Lost { .. } | Conn::Connecting => st::c().star,
        Conn::NeedSecret | Conn::SerialFree => st::c().faint,
    }
}

impl App {
    /// Largeur de la barre latérale.
    fn left_width(&self) -> f32 {
        let l = &self.store.layout;
        if l.compact { COMPACT_WIDTH } else { l.sidebar_width }
    }

    pub(crate) fn view(&self) -> Element<'_, Msg> {
        let layout = &self.store.layout;
        // Terminal assez large pour un titre et des boutons en toutes lettres.
        let wide = |files: f32| self.window_size.width - self.left_width() - files >= 640.0;
        let content: Element<Msg> = if self.prefs_open {
            view_prefs(self)
        } else if self.about_open {
            view_about()
        } else if self.history_open {
            self.view_history()
        } else if self.snippets_open {
            self.view_snippets()
        } else if let Some(s) = &self.ssh {
            view_ssh(s)
        } else if let Some(s) = &self.editor {
            view_editor(self, s)
        } else if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)).filter(|t| t.local) {
            let f = &tab.files;
            let dragging_from = self.dnd.as_ref().filter(|d| d.active).map(|d| d.src);
            row![
                container(view_local(f, dragging_from, self.hover_pane, false, layout, layout.files_width >= 360.0, self.list_scroll))
                    .padding(Padding { top: 16.0, left: 16.0, right: 16.0, bottom: 12.0 })
                    .width(layout.files_width)
                    .height(Length::Fill)
                    .style(st::bg(st::c().bg)),
                splitter(Split::Files, self.drag),
                view_terminal(tab, wide(layout.files_width), false, false, self.snippet_bar(tab), self.snippet_confirm_banner()),
            ]
            .height(Length::Fill)
            .into()
        } else if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)).filter(|t| t.serial.is_some()) {
            // Port série : pas de fichiers, toute la largeur pour le terminal.
            view_terminal(tab, wide(0.0), false, false, self.snippet_bar(tab), self.snippet_confirm_banner())
        } else if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)).filter(|t| t.vnc.is_some()) {
            vnc::view_vnc(tab)
        } else if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) {
            row![
                container(view_files(tab, self.hovering_file, self.dnd.as_ref(), self.hover_pane, layout, self.window_size.height, self.list_scroll))
                    .width(layout.files_width)
                    .height(Length::Fill)
                    .style(st::bg(st::c().bg)),
                splitter(Split::Files, self.drag),
                view_terminal(tab, wide(layout.files_width), self.mon_open, self.store.prefs.monitor, self.snippet_bar(tab), self.snippet_confirm_banner()),
            ]
            .height(Length::Fill)
            .into()
        } else {
            self.empty_state()
        };

        let left: Element<Msg> = if layout.compact {
            row![self.view_rail(), vline()].into()
        } else {
            row![self.view_sidebar(), splitter(Split::Sidebar, self.drag)].into()
        };

        let mut main_col = column![self.view_tabs(), hline()];
        if let Some(bar) = self.view_update_bar() {
            main_col = main_col.push(bar).push(hline());
        }
        if self.broadcast {
            main_col = main_col.push(self.view_broadcast_bar()).push(hline());
        }
        let root: Element<Msg> = row![left, main_col.push(content).width(Length::Fill)].into();
        let root: Element<Msg> = if self.toasts.is_empty() { root } else { stack![root, self.view_toasts()].into() };
        // Menu clic droit des fichiers, dessiné par-dessus tout, là où on a cliqué.
        let root: Element<Msg> = match (self.file_menu, self.active.and_then(|i| self.tabs.get(i))) {
            (Some(m), Some(tab)) if self.editor.is_none() => {
                let f = &tab.files;
                let others: Vec<_> = (self.tabs.iter().enumerate())
                    .filter(|(_, t)| m.pane == Pane::Remote && t.id != tab.id && t.files.remote().is_some() && !t.files.cwd.is_empty())
                    .map(|(i, t)| (t.id, tab_label(&self.tabs, i), t.files.cwd.clone()))
                    .collect();
                let more = others.len() as f32;
                let items = match m.pane {
                    Pane::Remote => remote_menu(f, self.store.layout.show_local, others),
                    Pane::Local => local_menu(f, matches!(f.conn, Conn::Ready(_))),
                };
                let (w, h) = (if more > 0.0 { 340.0 } else { 230.0 }, if m.pane == Pane::Remote { 230.0 + 30.0 * more } else { 160.0 });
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

        // Fermeture à confirmer, par-dessus tout.
        let root: Element<Msg> = if self.closing.is_some() {
            let mut body = column![text("Fermer quand même ?").size(16).font(st::UI_SEMI)].spacing(10);
            for r in self.closing_risks() {
                body = body.push(text(r).size(12.5).color(st::c().muted));
            }
            body = body.push(
                row![
                    button(text("Fermer").size(13)).style(st::danger_soft).padding([7, 14]).on_press(Msg::CloseConfirm(true)),
                    button(text("Revenir").size(13)).style(st::primary).padding([7, 14]).on_press(Msg::CloseConfirm(false)),
                ]
                .spacing(8),
            );
            stack![root, iced::widget::opaque(container(container(body).padding(22).max_width(520).style(st::card)).center(Length::Fill))].into()
        } else {
            root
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
}

// ---------------------------------------------------------------------------

/// Date courte pour les listes, comme `ls` : « 18/12 21:45 », ou « 18/12/2025 » à plus de six mois.
pub(crate) fn fmt_date(ts: i64) -> String {
    use chrono::TimeZone;
    let Some(d) = chrono::Local.timestamp_opt(ts, 0).single() else { return String::new() };
    // Les films du manuel ont leur propre date : leurs images ne changent pas avec le calendrier.
    #[cfg(test)]
    let now = crate::app::tests::manuel::NOW;
    #[cfg(not(test))]
    let now = chrono::Local::now().timestamp();
    if ts.abs_diff(now) < 182 * 24 * 3600 {
        d.format("%d/%m %H:%M").to_string()
    } else {
        d.format("%d/%m/%Y").to_string()
    }
}

#[cfg(test)]
#[test]
fn heure_affichee_pendant_six_mois() {
    let now = crate::app::tests::manuel::NOW;
    let day = 24 * 3600;
    // Le 1er janvier, un fichier de la veille garde son heure.
    assert!(fmt_date(now - 30 * day).contains(':'));
    assert!(!fmt_date(now - 200 * day).contains(':'));
    // Horloge de la cible déréglée : l'année aide à le voir.
    assert!(!fmt_date(now + 400 * day).contains(':'));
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

impl App {
    fn empty_state(&self) -> Element<'_, Msg> {
        // Sessions de la dernière fois, à rouvrir en un clic.
        let names: Vec<String> = self.reopen.iter().filter_map(|id| self.store.sessions.iter().find(|s| s.id == *id)).map(|s| s.label()).collect();
        let reopen = (!names.is_empty()).then(|| {
            let label = if names.len() == 1 { "Rouvrir la session de la dernière fois".to_string() } else { format!("Rouvrir les {} sessions de la dernière fois", names.len()) };
            column![
                button(row![icon(ic::HISTORY).size(14), text(label).size(13)].spacing(8)).style(st::outline).padding([8, 14]).on_press(Msg::ReopenTabs),
                container(text(names.join(", ")).size(11.5).color(st::c().faint)).max_width(420),
            ]
            .spacing(6)
            .align_x(Alignment::Center)
        });
        let buttons = row![
            button(row![icon(ic::PLUS).size(14), text("Nouvelle session").size(13)].spacing(8)).style(st::primary).padding([8, 14]).on_press(Msg::NewSession),
            button(row![icon(ic::LAPTOP).size(14), text("Terminal local").size(13)].spacing(8)).style(st::outline).padding([8, 14]).on_press(Msg::OpenLocalTerm),
            button(row![icon(ic::BOOK).size(14), text("Manuel").size(13)].spacing(8)).style(st::outline).padding([8, 14]).on_press(Msg::OpenManual),
        ]
        .spacing(8);

        let (recent, favorites) = self.home_sessions();
        let none = recent.is_empty() && favorites.is_empty();
        let mut col = column![
            st::logo(50),
            text(if none { "Aucune connexion" } else { "Ouvrir une session" }).size(18).font(st::UI_SEMI),
            text(if none { "Choisis une session dans la liste, ou crée-en une nouvelle." } else { "Un clic sur une carte connecte." }).size(13).color(st::c().muted),
            buttons,
        ]
        .push(reopen)
        .spacing(12)
        .align_x(Alignment::Center);
        for (title, list) in [("Récentes", recent), ("Favoris", favorites)] {
            if !list.is_empty() {
                let cards = row(list.into_iter().map(session_card)).spacing(CARD_GAP).wrap().vertical_spacing(CARD_GAP);
                let section = column![st::caption(title), cards].spacing(8).width(3.0 * CARD + 2.0 * CARD_GAP);
                col = col.push(container(section).padding(Padding { top: 14.0, ..Padding::ZERO }));
            }
        }
        container(scrollable(container(col).center_x(Length::Fill).padding(24)).direction(thin_scroll()))
            .center(Length::Fill)
            .style(st::bg(st::c().bg))
            .into()
    }

    /// Cartes de l'accueil : dernières sessions ouvertes, puis favoris qui n'y sont pas déjà.
    pub(crate) fn home_sessions(&self) -> (Vec<&Session>, Vec<&Session>) {
        let recent: Vec<&Session> = self.store.layout.recent.iter().filter_map(|id| self.store.sessions.iter().find(|s| s.id == *id)).take(6).collect();
        let favorites = self.store.sorted().into_iter().filter(|s| s.favorite && !recent.iter().any(|r| r.id == s.id)).take(6).collect();
        (recent, favorites)
    }
}

const CARD: f32 = 230.0;
const CARD_GAP: f32 = 12.0;

fn session_card(s: &Session) -> Element<'_, Msg> {
    let room = CARD - 2.0 * 12.0 - 28.0 - 10.0 - if s.favorite { 22.0 } else { 0.0 };
    let name = crate::fit::end(&s.label(), crate::fit::Face::Ui, 13.0, room);
    let addr = crate::fit::middle(&s.address(), crate::fit::Face::Mono, 11.0, room, 6);
    let line = row![
        container(icon(sidebar::session_icon(s)).size(14).color(st::c().accent)).padding(7).style(st::bg_round(st::alpha(st::c().accent, 0.12), 7.0)),
        column![
            text(name).size(13).font(st::UI_MEDIUM).wrapping(Wrapping::None),
            text(addr).size(11).font(st::MONO).color(st::c().faint).wrapping(Wrapping::None),
        ]
        .spacing(2)
        .width(Length::Fill),
    ]
    .push(s.favorite.then(|| icon(ic::STAR).size(12).color(st::c().star)))
    .spacing(10)
    .align_y(Alignment::Center);
    button(line).style(st::session_card).padding(12).width(CARD).on_press(Msg::Connect(s.id)).into()
}

/// Nom d'onglet ; si la même session est ouverte plusieurs fois : « Banc (2) ».
pub(crate) fn tab_label(tabs: &[Tab], i: usize) -> String {
    let id = tabs[i].session.id;
    let rank = tabs[..i].iter().filter(|t| t.session.id == id).count();
    if rank == 0 { tabs[i].session.label() } else { format!("{} ({})", tabs[i].session.label(), rank + 1) }
}

/// Case à cocher dans le style de l'appli.
fn check_row<'a>(on: bool, label: &'a str, msg: Msg) -> Element<'a, Msg> {
    button(
        row![
            container(icon(if on { ic::CHECK } else { ' ' }).size(11).color(st::c().on_accent))
                .center_x(16)
                .center_y(16)
                .style(st::bg_round(if on { st::c().accent } else { st::c().border_strong }, 4.0)),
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
