//! Colonne du terminal : barre d'outils, bandeaux, écran, menu clic droit.

use super::*;
use iced::widget::{Space, button, column, container, mouse_area, row, stack, text, text_input};
use iced_term::SearchStep;

pub(super) fn view_terminal<'a>(
    tab: &'a Tab,
    mon_open: bool,
    mon_on: bool,
    snippet_bar: Element<'a, Msg>,
    confirm: Option<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    // Bandeau d'état (coupure, reconnexion, fin de session).
    let serial = tab.serial.is_some();
    let banner: Option<Element<Msg>> = match &tab.files.conn {
        Conn::SerialFree => Some(
            container(
                row![
                    column![
                        text("Port libéré").size(12.5).font(st::UI_MEDIUM),
                        text("Un autre programme (outil de flash…) peut l'utiliser.").size(11).color(st::c().muted),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(row![icon(ic::PLAY).size(12), text("Reprendre").size(12)].spacing(6))
                        .style(st::outline)
                        .padding([4, 10])
                        .on_press(Msg::SerialPause(false)),
                ]
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .width(Length::Fill)
            .style(st::banner(st::c().muted))
            .into(),
        ),
        Conn::Lost { attempts, last_error, .. } => Some(
            container(
                row![
                    icon(ic::WIFI_OFF).size(14),
                    column![
                        text(if serial { "Port série fermé — réouverture automatique" } else { "Connexion perdue — reconnexion automatique" }).size(12.5).font(st::UI_MEDIUM),
                        text(format!("Tentative {attempts} · {last_error}")).size(11).color(st::c().muted),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                ]
                .push(if serial { None } else { Some(button(text("Maintenant").size(12)).style(st::outline).padding([4, 10]).on_press(Msg::ReconnectNow)) })
                .push(button(text("Arrêter").size(12)).style(st::ghost).padding([4, 10]).on_press(if serial { Msg::SerialPause(true) } else { Msg::StopReconnect }))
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
    let caption = if tab.local {
        format!("Terminal local · {}", tab.session.host)
    } else if serial {
        format!("Port série · {}", tab.session.address())
    } else {
        "Terminal".into()
    };
    let free: Element<Msg> = if matches!(tab.files.conn, Conn::SerialOpen) {
        hint(
            button(row![icon(ic::STOP).size(13).color(st::c().muted), text("Libérer le port").size(11.5)].spacing(6).align_y(Alignment::Center))
                .style(st::ghost)
                .padding([4, 8])
                .on_press(Msg::SerialPause(true)),
            "Fermer le port le temps qu'un autre programme (outil de flash…) l'utilise",
        )
        .into()
    } else {
        Space::new().into()
    };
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
        free,
        hint(button(icon(ic::SEARCH).size(13)).style(st::ghost).padding(5).on_press_maybe(tab.term.is_some().then_some(Msg::FindOpen)), "Rechercher dans le terminal (Ctrl+Maj+F)"),
        log_btn,
        hint(button(icon(ic::ERASER).size(13)).style(st::ghost).padding(5).on_press(Msg::TermClear), "Tout effacer (écran + historique)"),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    // La recherche prend la place des commandes favorites, à la même hauteur.
    let snippet_bar = tab.find.as_ref().map_or(snippet_bar, find_bar);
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

fn find_bar(f: &crate::app::Find) -> Element<'_, Msg> {
    let step = |ico: char, label: &'static str, s: SearchStep| {
        hint(button(icon(ico).size(12)).style(st::ghost).padding(5).on_press_maybe((f.pos.1 > 0).then_some(Msg::FindStep(s))), label)
    };
    let count = match f.pos {
        _ if f.query.is_empty() => String::new(),
        (_, 0) => "aucun résultat".into(),
        (i, n) => format!("{i} / {n}"),
    };
    row![
        icon(ic::SEARCH).size(13).color(st::c().muted),
        text_input("Rechercher dans le terminal et son historique", &f.query)
            .id(crate::app::find_id())
            .on_input(Msg::FindQuery)
            .on_submit(Msg::FindStep(SearchStep::Older))
            .size(12)
            .padding([4, 8])
            .style(st::input),
        text(count).size(11.5).color(if f.pos.1 == 0 { st::c().danger } else { st::c().muted }).wrapping(Wrapping::None),
        step(ic::ARROW_UP, "Plus ancien (Entrée)", SearchStep::Older),
        step(ic::ARROW_DOWN, "Plus récent", SearchStep::Newer),
        hint(button(icon(ic::X).size(12)).style(st::ghost).padding(5).on_press(Msg::FindClose), "Fermer (Échap)"),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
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
            item(ic::COPY, "Copier", "Ctrl+Maj+C", has_selection.then_some(Msg::TermCopy)),
            item(ic::PASTE, "Coller", "Ctrl+Maj+V", Some(Msg::TermPaste)),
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
