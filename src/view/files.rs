//! Panneaux de fichiers : cible (en haut) et PC (en bas), listes, menus, boîtes en ligne.

use super::*;
use iced::widget::{Space, button, column, container, mouse_area, progress_bar, row, scrollable, text, text_input};

pub(super) fn view_files<'a>(
    tab: &'a Tab,
    hovering: bool,
    dnd: Option<&'a Dnd>,
    hover_pane: Option<Pane>,
    layout: &'a lucarne::session::Layout,
    window_height: f32,
    scroll: [f32; 2],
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
        // Ces onglets n'ont pas de panneau de fichiers.
        Conn::SerialOpen | Conn::SerialFree | Conn::VncOpen => String::new(),
    };
    let ready = matches!(f.conn, Conn::Ready(_));
    let header = column![
        row![container(text(s.label()).size(15).font(st::UI_SEMI).wrapping(Wrapping::None)).width(Length::Fill).clip(true)]
            .push((ready && show_date).then(|| container(filter_input(f, Pane::Remote)).width(150)))
            .spacing(8)
            .align_y(Alignment::Center),
        row![
            container(Space::new().width(6).height(6)).style(st::dot(conn_color(&f.conn))),
            text(state).size(11.5).color(st::c().muted),
            text("·").size(11.5).color(st::c().faint),
            text(s.address()).size(11.5).font(st::MONO).color(st::c().faint),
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
    .push((!tab.tunnels.is_empty()).then(|| tunnels(tab)))
    .spacing(4);

    let body: Element<Msg> = match &f.conn {
        Conn::Ready(_) => view_browser(f, hovering, dragging_from, hover_pane, layout, show_date, scroll),
        Conn::Lost { .. } => column![
            text("La liste reviendra à la reconnexion.").size(12.5).color(st::c().muted),
            container(file_list(Pane::Remote, f.shown(Pane::Remote), &f.selected, f.hovered.as_deref(), (layout.remote_sort, layout.remote_desc), show_date, "", scroll)).height(Length::Fill),
        ]
        .spacing(10)
        .into(),
        Conn::Connecting => column![text("Connexion en cours…").size(12.5).color(st::c().muted), cancel_connect()].spacing(10).padding([12, 0]).into(),
        Conn::NeedSecret => secret_form(tab, None),
        Conn::SerialOpen | Conn::SerialFree | Conn::VncOpen => Space::new().into(),
        Conn::Failed(ConnectError::UnknownHost { host, port, fingerprint, .. }) => host_key_form(host, *port, fingerprint, false),
        Conn::Failed(ConnectError::KeyChanged { host, port, fingerprint, .. }) => host_key_form(host, *port, fingerprint, true),
        Conn::Failed(ConnectError::Other(e)) => secret_form(tab, Some(e)),
    };

    let mut col = column![header, body].spacing(14);

    if !f.jobs.is_empty() {
        col = col.push(jobs_box(&f.jobs));
    }

    let names = f.to_replace();
    if !names.is_empty() {
        let msg = match names.as_slice() {
            [one] => format!("« {one} » existe déjà sur la cible."),
            many => format!("{} éléments existent déjà sur la cible : {}", many.len(), many.join(", ")),
        };
        let replace = if names.len() > 1 { "Tout remplacer" } else { "Remplacer" };
        col = col.push(
            container(
                column![
                    text(msg).size(12.5),
                    row![
                        button(text(replace).size(12)).style(st::danger_soft).padding([5, 12]).on_press(Msg::UploadReplace(true)),
                        button(text("Ne pas envoyer").size(12)).style(st::outline).padding([5, 12]).on_press(Msg::UploadReplace(false)),
                    ]
                    .spacing(6),
                ]
                .spacing(8),
            )
            .padding(10)
            .width(Length::Fill)
            .style(st::notice(st::c().star)),
        );
    }

    let top = container(col).padding(Padding { top: 16.0, left: 16.0, right: 16.0, bottom: 10.0 });
    // Empreinte ou mot de passe à valider : toujours en entier, le panneau PC
    // prend le reste.
    let form = matches!(f.conn, Conn::NeedSecret | Conn::Failed(_));

    if !layout.show_local {
        return top.height(Length::Fill).into();
    }
    column![
        top.height(if form { Length::Shrink } else { Length::Fill }),
        hsplitter(Split::Local),
        container(view_local(f, dragging_from, hover_pane, ready, layout, show_date, scroll))
            .padding(Padding { top: 10.0, left: 16.0, right: 16.0, bottom: 12.0 })
            .height(if form { Length::Fill } else { layout.local_height_in(window_height).into() }),
    ]
    .into()
}

/// Tunnels ouverts avec la session ; un clic copie l'adresse à utiliser.
fn tunnels(tab: &Tab) -> Element<'_, Msg> {
    use lucarne::remote::TunnelState;
    let mut chips = row![].spacing(6);
    for (t, (_, state)) in tab.session.tunnels.iter().zip(&tab.tunnels) {
        let (color, note) = match state {
            TunnelState::Opening => (st::c().star, "ouverture…".to_string()),
            TunnelState::Open => (st::c().success, format!("Ouvert sur ce PC. Clic : copier {}", t.address())),
            TunnelState::Error(e) => (st::c().danger, e.clone()),
        };
        let chip = button(
            row![icon(ic::TUNNEL).size(11).color(color), text(t.to_string()).size(11).font(st::MONO)].spacing(6).align_y(Alignment::Center),
        )
        .style(st::outline)
        .padding([2, 8])
        .on_press(Msg::CopyPath(t.address()));
        let bubble = container(text(note).size(11.5)).padding([4, 8]).max_width(320).style(st::tooltip_box);
        chips = chips.push(iced::widget::tooltip(chip, bubble, iced::widget::tooltip::Position::Bottom).gap(4));
    }
    chips.wrap().into()
}

/// Synchronisation : comparaison en cours, ou ce qui va partir.
fn sync_box(s: &crate::app::Sync, width: f32) -> Element<'_, Msg> {
    use crate::app::Sync;
    let cancel = || button(text("Annuler").size(12)).style(st::outline).padding([5, 12]).on_press(Msg::SyncCancel);
    let path = |s: String| {
        let s = crate::fit::middle(&s, crate::fit::Face::Mono, 11.0, width, 30);
        text(s).size(11).font(st::MONO).color(st::c().muted).wrapping(Wrapping::None)
    };
    let body: Element<Msg> = match s {
        Sync::Comparing(_) => row![text("Comparaison avec la cible…").size(12.5).width(Length::Fill), cancel()].align_y(Alignment::Center).into(),
        Sync::Ready(p) => {
            const SHOWN: usize = 200;
            let mut list = column![].spacing(3);
            for d in p.new_dirs.iter().take(SHOWN) {
                list = list.push(text(format!("+ {d}/")).size(11).font(st::MONO).color(st::c().success));
            }
            for c in p.changes.iter().take(SHOWN) {
                let (sign, color) = if c.new { ('+', st::c().success) } else { ('~', st::c().star) };
                list = list.push(
                    row![
                        text(format!("{sign} {}", c.rel)).size(11).font(st::MONO).color(color).wrapping(Wrapping::WordOrGlyph).width(Length::Fill),
                        text(remote::human_size(c.size)).size(11).font(st::MONO).color(st::c().faint).wrapping(Wrapping::None),
                    ]
                    .spacing(8),
                );
            }
            let hidden = p.new_dirs.len().saturating_sub(SHOWN) + p.changes.len().saturating_sub(SHOWN);
            if hidden > 0 {
                list = list.push(text(format!("… et {hidden} autre(s)")).size(11).color(st::c().faint));
            }
            let new = p.changes.iter().filter(|c| c.new).count();
            let mut kept = vec![format!("{} identique(s)", p.same)];
            if p.extra > 0 {
                kept.push(format!("{} seulement sur la cible, laissé(s)", p.extra));
            }
            if p.links > 0 {
                kept.push(format!("{} lien(s) sur la cible, non remplacé(s)", p.links));
            }
            column![
                text(format!("{} nouveau(x), {} modifié(s) · {}", new, p.changes.len() - new, remote::human_size(p.size()))).size(12.5).font(st::UI_MEDIUM),
                path(format!("PC    {}", p.local.display())),
                path(format!("cible {}", p.remote)),
                container(scrollable(container(list).padding(Padding { right: 10.0, ..Padding::ZERO })).direction(thin_scroll())).height(Length::Fill),
                text(kept.join(" · ")).size(11).color(st::c().muted),
                row![
                    button(text(format!("Envoyer ({})", p.changes.len())).size(12)).style(st::primary).padding([5, 12]).on_press(Msg::SyncSend),
                    cancel(),
                ]
                .spacing(6),
            ]
            .spacing(8)
            .into()
        }
    };
    container(body).padding(10).width(Length::Fill).style(st::notice(st::c().accent)).into()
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
pub(super) fn view_local<'a>(
    f: &'a Files,
    dragging_from: Option<Pane>,
    hover_pane: Option<Pane>,
    connected: bool,
    layout: &'a lucarne::session::Layout,
    show_date: bool,
    scroll: [f32; 2],
) -> Element<'a, Msg> {
    let path_bar = container(
        row![
            hint(button(icon(ic::UP).size(14)).style(st::ghost).padding(5).on_press(Msg::LocalUp), "Dossier parent"),
            text_input("C:\\", &f.local_input)
                .on_input(Msg::LocalInput)
                .on_submit(Msg::LocalSubmit)
                .font(st::MONO)
                .size(12)
                .padding([6, 2])
                .style(st::input_bare),
            hint(button(icon(ic::FOLDER_OPEN).size(13)).style(st::ghost).padding(5).on_press(Msg::LocalBrowse), "Choisir un dossier…"),
            refresh(&f.local_listing, Msg::LocalRefresh),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .padding([1, 3])
    .style(st::field_box);

    let n_sel = f.local_selected.len();
    let upload_sel = (connected && n_sel > 0)
        .then(|| Msg::UploadPicked(None, f.local_selected.iter().map(|n| f.local_dir.join(n)).collect()));
    let header = row![
        icon(ic::LAPTOP).size(13).color(st::c().muted),
        st::caption("Ce PC"),
        if show_date { filter_input(f, Pane::Local) } else { Space::new().width(Length::Fill).into() },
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
    .push(connected.then(|| {
        hint(
            button(icon(ic::FOLDER_SYNC).size(14)).style(st::ghost).padding(4).on_press_maybe((f.sync.is_none() && f.jobs.is_empty()).then_some(Msg::SyncCompare)),
            "Synchroniser : comparer ce dossier à celui de la cible, puis envoyer les différences",
        )
    }))
    .spacing(8)
    .align_y(Alignment::Center);

    let mut col = column![header, path_bar].push((!show_date).then(|| filter_input(f, Pane::Local))).spacing(8);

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

    if let Some(b) = f.sync.as_ref().map(|s| sync_box(s, layout.files_width - 52.0)) {
        col = col.push(b);
        // Le résultat prend la place de la liste : le panneau est souvent court.
        if matches!(f.sync, Some(crate::app::Sync::Ready(_))) {
            return col.into();
        }
    }

    let accepting = dragging_from == Some(Pane::Remote);
    let list = mouse_area(
        container(file_list(
            Pane::Local,
            f.shown(Pane::Local),
            &f.local_selected,
            f.local_hovered.as_deref(),
            (layout.local_sort, layout.local_desc),
            show_date,
            if f.local_listing.pending() { "Chargement…" } else if f.local_entries.is_empty() { "Dossier vide" } else { NO_MATCH },
            scroll,
        ))
        .padding(2)
        .style(st::drop_target(accepting && hover_pane == Some(Pane::Local))),
    )
    .on_enter(Msg::HoverPane(Some(Pane::Local)))
    .on_exit(Msg::HoverPane(None));

    col.push(list).into()
}

/// Première connexion ou clé changée : on montre l'empreinte et on demande.
fn host_key_form<'a>(host: &'a str, port: u16, fingerprint: &'a str, changed: bool) -> Element<'a, Msg> {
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
            text(format!("{host}:{port}")).size(12).font(st::MONO),
            container(text(fingerprint).size(11.5).font(st::MONO).color(st::c().text))
                .padding([6, 8])
                .width(Length::Fill)
                .style(st::field_box),
            row![
                button(text(action).size(12.5))
                    .style(if changed { st::danger_soft } else { st::primary })
                    .padding([7, 14])
                    .on_press(msg),
                cancel_connect(),
            ]
            .spacing(6)
            .wrap(),
        ]
        .spacing(10),
    )
    .padding(12)
    .width(Length::Fill)
    .style(st::notice(c))
    .into()
}

fn secret_form<'a>(tab: &'a Tab, error: Option<&'a String>) -> Element<'a, Msg> {
    let (s, f) = (&tab.session, &tab.files);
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
    let field = |ico: char, label: &str, value: &str, msg: fn(String) -> Msg| {
        container(
            row![
                icon(ico).size(14).color(st::c().muted),
                text_input(label, value)
                    .secure(true)
                    .on_input(msg)
                    .on_submit(Msg::ConnectFiles)
                    .size(13)
                    .padding([6, 0])
                    .style(st::input_bare),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([2, 10])
        .style(st::field_box)
    };
    if let Ok(Some(r)) = &tab.relay {
        let (what, ico) = match r.auth {
            AuthMethod::Password => ("Mot de passe", ic::LOCK),
            AuthMethod::Key => ("Phrase de passe", ic::KEY),
        };
        col = col.push(field(ico, &format!("{what} du relais {}", r.label()), &f.relay_secret, Msg::RelaySecret));
    }
    col = col
        .push(field(ico, label, &f.secret, Msg::Secret))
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

pub(super) fn cancel_connect<'a>() -> Element<'a, Msg> {
    button(text("Annuler").size(12.5)).style(st::outline).padding([7, 14]).on_press(Msg::CancelConnect).into()
}

/// Bouton « Actualiser », remplacé par « Chargement… » quand la réponse tarde.
fn refresh<'a>(l: &crate::app::Listing, msg: Msg) -> Element<'a, Msg> {
    if l.slow() {
        return container(text("Chargement…").size(11).color(st::c().muted).wrapping(Wrapping::None)).padding([0, 5]).into();
    }
    hint(button(icon(ic::REFRESH).size(13)).style(st::ghost).padding(5).on_press(msg), "Actualiser (F5)").into()
}

/// Ne garde dans la liste que les noms qui contiennent ce texte.
fn filter_input(f: &Files, pane: Pane) -> Element<'_, Msg> {
    let q = &f.filter[pane as usize];
    container(
        row![
            icon(ic::SEARCH).size(12).color(if q.is_empty() { st::c().faint } else { st::c().accent }),
            text_input("Filtrer", q)
                .on_input(move |v| Msg::Filter(pane, v))
                .on_submit(Msg::FilterOpen(pane))
                .size(12)
                .padding([4, 0])
                .style(st::input_bare),
        ]
        .push((!q.is_empty()).then(|| hint(button(icon(ic::X).size(11)).style(st::ghost).padding(3).on_press(Msg::Filter(pane, String::new())), "Tout afficher")))
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([0, 7])
    .width(Length::Fill)
    .style(st::field_box)
    .into()
}

const NO_MATCH: &str = "Aucun nom ne contient le texte du filtre";

/// Transferts en cours et en attente.
fn jobs_box<'a>(jobs: &[Job]) -> Element<'a, Msg> {
    let line = |j: &Job| -> Element<'a, Msg> {
        let state = match &j.run {
            Some(r) => {
                // Vitesse (moyenne glissante) et temps restant.
                let speed = r.rate.speed().map(|v| format!(" · {}", lucarne::rate::fmt_speed(v))).unwrap_or_default();
                let eta = r.rate.eta().filter(|d| d.as_secs() >= 2).map(|d| format!(" · reste {}", lucarne::rate::fmt_eta(d))).unwrap_or_default();
                format!("{:.0} %{speed}{eta}", r.progress * 100.0)
            }
            None => "en attente".into(),
        };
        column![
            row![
                text(crate::fit::end(&j.work.label(), crate::fit::Face::Ui, 12.0, 150.0)).size(12).wrapping(Wrapping::None).width(Length::Fill),
                text(state).size(11.5).font(st::MONO).color(st::c().muted).wrapping(Wrapping::None),
                hint(
                    button(icon(ic::X).size(11)).style(st::ghost).padding(3).on_press(Msg::TransferCancel(Some(j.id))),
                    if j.run.is_some() { "Annuler ce transfert" } else { "Retirer de la liste" },
                ),
            ]
            .align_y(Alignment::Center)
            .spacing(8),
        ]
        .push(j.run.as_ref().map(|r| progress_bar(0.0..=1.0, r.progress).girth(3).style(st::progress)))
        .spacing(6)
        .into()
    };
    let lines = column(jobs.iter().map(line)).spacing(8);
    if jobs.len() == 1 {
        return lines.into();
    }
    column![
        row![
            st::caption(&format!("Transferts ({})", jobs.len())),
            Space::new().width(Length::Fill),
            button(text("Tout annuler").size(11.5)).style(st::ghost).padding([2, 8]).on_press(Msg::TransferCancel(None)),
        ]
        .align_y(Alignment::Center),
        container(scrollable(container(lines).padding(Padding { right: 10.0, ..Padding::ZERO })).direction(thin_scroll())).max_height(150),
    ]
    .spacing(6)
    .into()
}

/// Bouton de la barre d'outils ; `name` est écrit à côté de l'icône.
fn tool<'a>(ico: char, name: Option<&'a str>, tip: &'a str, msg: Option<Msg>) -> Element<'a, Msg> {
    let body = row![icon(ico).size(15)].push(name.map(|n| text(n).size(12))).spacing(6).align_y(Alignment::Center);
    hint(button(body).style(st::ghost).padding(7).on_press_maybe(msg), tip).into()
}

fn view_browser<'a>(
    f: &'a Files,
    hovering: bool,
    dragging_from: Option<Pane>,
    hover_pane: Option<Pane>,
    layout: &'a lucarne::session::Layout,
    show_date: bool,
    scroll: [f32; 2],
) -> Element<'a, Msg> {
    let show_local = layout.show_local;
    let sel = !f.selected.is_empty();
    let one = f.selected_entry();
    let one_file = one.is_some_and(|e| !e.is_dir);

    let path_bar = container(
        row![
            hint(button(icon(ic::UP).size(14)).style(st::ghost).padding(5).on_press(Msg::Up), "Dossier parent"),
            text_input("/", &f.path_input)
                .on_input(Msg::PathInput)
                .on_submit(Msg::PathSubmit)
                .font(st::MONO)
                .size(12)
                .padding([6, 2])
                .style(st::input_bare),
            refresh(&f.listing, Msg::Refresh),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .padding([1, 3])
    .style(st::field_box);

    // Les deux gestes principaux en toutes lettres, dès que la place le permet.
    let named = |n| (layout.files_width >= 380.0).then_some(n);
    let toolbar = row![
        tool(ic::UPLOAD, named("Envoyer…"), "Envoyer des fichiers…", Some(Msg::UploadPick)),
        tool(
            ic::DOWNLOAD,
            named(if show_local { "Récupérer" } else { "Récupérer…" }),
            if show_local { "Récupérer dans le dossier PC du bas" } else { "Récupérer sur le PC…" },
            match (sel, show_local) {
                (false, _) => None,
                (true, true) => Some(Msg::DownloadInto(f.selected.clone())),
                (true, false) => Some(Msg::Download),
            },
        ),
        tool(ic::EDIT, None, "Modifier sur le PC (renvoi auto à l'enregistrement)", one_file.then_some(Msg::EditRemote)),
        tool(ic::FOLDER_PLUS, None, "Nouveau dossier", Some(Msg::NewDirStart)),
        tool(ic::RENAME, None, "Renommer", one.is_some().then_some(Msg::RenameStart)),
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

    let mut col = column![path_bar, toolbar].push((!show_date).then(|| filter_input(f, Pane::Remote))).spacing(8);

    if let Some(n) = &f.new_dir {
        col = col.push(inline_input(ic::FOLDER_PLUS, "Nom du nouveau dossier", n, Msg::NewDirName, Msg::NewDirOk));
    }
    if let Some((path, n)) = &f.rename {
        let old = path.rsplit('/').next().unwrap_or_default();
        col = col.push(
            column![
                text(format!("Renommer « {old} »")).size(11).color(st::c().muted),
                inline_input(ic::RENAME, "Nouveau nom", n, Msg::RenameName, Msg::RenameOk),
            ]
            .spacing(4),
        );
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
    if f.confirm_delete
        && !f.selected.is_empty() {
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

    if let Some((d, pending)) = &f.denied {
        let job = f.jobs.iter().find(|j| matches!(pending, Pending::Job(id) if *id == j.id)).map(|j| &j.work);
        let what = match pending {
            Pending::Job(_) => match job {
                Some(Work::Upload { paths, .. }) if paths.len() > 1 => format!("{} fichiers à envoyer", paths.len()),
                Some(Work::Download(p)) if p.len() > 1 => format!("{} fichiers à récupérer", p.len()),
                Some(Work::Download(_)) => "la récupération".into(),
                Some(Work::Edit { .. }) => "l'ouverture pour édition".into(),
                Some(Work::Sync(_)) => "la synchronisation".into(),
                _ => "l'envoi".to_string(),
            },
            Pending::Edit(_) => "l'enregistrement du fichier édité".into(),
            Pending::Mkdir(_) => "la création du dossier".into(),
            Pending::Rename(..) => "le renommage".into(),
            Pending::Remove(_) => "la suppression".into(),
            Pending::Chmod(..) => "le changement de droits".into(),
            Pending::Compare => "la comparaison".into(),
        };
        let reading = matches!(pending, Pending::Compare) || matches!(job, Some(Work::Download(_) | Work::Edit { .. }));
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
                        .id(crate::app::sudo_id())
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
                    text(if e.conflict.is_some() {
                        "changé sur la cible".to_string()
                    } else if e.uploading {
                        "envoi…".to_string()
                    } else if e.unsent {
                        "non envoyé".to_string()
                    } else if e.saves == 0 {
                        "en attente".into()
                    } else {
                        format!("{} envoi(s)", e.saves)
                    })
                    .size(11)
                    .color(if e.unsent { st::c().star } else { st::c().faint }),
                    hint(
                        button(icon(ic::STOP).size(12))
                            .style(if e.abandon { st::danger_soft } else { st::ghost })
                            .padding(4)
                            .on_press(Msg::EditStop(e.local.clone())),
                        if e.abandon { "Abandonner la modification non envoyée" } else { "Arrêter de suivre" },
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
            if e.conflict.is_some() {
                eds = eds.push(edit_conflict(&e.local));
            }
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
                f.shown(Pane::Remote),
                &f.selected,
                f.hovered.as_deref(),
                (layout.remote_sort, layout.remote_desc),
                show_date,
                if f.listing.pending() { "Chargement…" } else if f.entries.is_empty() { "Dossier vide — glisse des fichiers ici" } else { NO_MATCH },
                scroll,
            ))
            .padding(2)
            .style(st::drop_target(accepting && hover_pane == Some(Pane::Remote))),
        )
        .on_enter(Msg::HoverPane(Some(Pane::Remote)))
        .on_exit(Msg::HoverPane(None))
        .into()
    };

    col.push(list).into()
}

/// Hauteur d'une ligne de fichier, et pas d'une ligne à la suivante.
pub(crate) const ROW: f32 = 27.0;
pub(crate) const PITCH: f32 = ROW + 1.0;

/// Découpe `n` lignes en blocs ; pour chacun : faut-il le construire ? Un
/// dossier de 5000 fichiers se redessine alors aussi vite qu'un petit. Les
/// blocs ont une place fixe : une ligne garde son survol quand on défile.
fn blocks(n: usize, scroll: f32, height: f32) -> impl Iterator<Item = (std::ops::Range<usize>, bool)> {
    const BLOCK: usize = 16;
    // La liste a pu raccourcir depuis le dernier défilement connu.
    let from = scroll.min(n as f32 * PITCH - height).max(0.0);
    let margin = BLOCK as f32 * PITCH;
    (0..n).step_by(BLOCK).map(move |a| {
        let b = (a + BLOCK).min(n);
        (a..b, b as f32 * PITCH + margin > from && a as f32 * PITCH < from + height + margin)
    })
}

/// Liste de fichiers avec en-tête triable, et menu clic droit éventuel.
#[allow(clippy::too_many_arguments)]
fn file_list<'a>(
    pane: Pane,
    entries: Vec<&'a Entry>,
    selected: &'a [String],
    hovered: Option<&'a str>,
    sort: (SortKey, bool),
    show_date: bool,
    empty: &'a str,
    scroll: [f32; 2],
) -> Element<'a, Msg> {
    // Mêmes bords que les colonnes de `entry_row` : 4 px de marge de bouton, 2 px entre deux.
    let head = |label: &'static str, key: SortKey, width: Length| {
        let active = sort.0 == key;
        let arrow = || active.then(|| icon(if sort.1 { ic::ARROW_DOWN } else { ic::ARROW_UP }).size(10).color(st::c().muted));
        let right = key == SortKey::Size;
        let label = row![]
            .push(if right { arrow() } else { None })
            .push(text(label).size(10.5).font(st::UI_SEMI).color(if active { st::c().text } else { st::c().faint }))
            .push(if right { None } else { arrow() })
            .spacing(3)
            .align_y(Alignment::Center);
        button(container(label).width(Length::Fill).align_x(if right { Alignment::End } else { Alignment::Start }))
        .style(st::ghost)
        .padding([2, 4])
        .width(width)
        .on_press(Msg::SortBy(pane, key))
    };
    let mut header = row![head("NOM", SortKey::Name, Length::Fill), head("TAILLE", SortKey::Size, Length::Fixed(SIZE_COL + 8.0))].spacing(2);
    if show_date {
        header = header.push(head("MODIFIÉ", SortKey::Date, Length::Fixed(DATE_COL + 8.0)));
    }
    // La largeur réelle de la liste décide où couper les noms trop longs.
    let body = iced::widget::responsive(move |size| {
        let fixed = 16.0 + 14.0 + 10.0 + 10.0 + SIZE_COL + if show_date { 10.0 + DATE_COL } else { 0.0 } + 4.0;
        let name_max = (size.width - fixed).max(40.0);
        let mut rows = column![].spacing(PITCH - ROW);
        for (r, shown) in blocks(entries.len(), scroll[pane as usize], size.height) {
            rows = rows.push(if shown {
                let line = |e: &&'a Entry| entry_row(pane, e, selected.contains(&e.name), hovered == Some(e.name.as_str()), show_date, name_max);
                Element::from(column(entries[r].iter().map(line)).spacing(PITCH - ROW))
            } else {
                Space::new().height(r.len() as f32 * PITCH - (PITCH - ROW)).into()
            });
        }
        if entries.is_empty() {
            rows = rows.push(container(text(empty).size(12).color(st::c().faint)).padding([16, 8]));
        }
        scrollable(rows)
            .id(crate::app::list_id(pane))
            .on_scroll(move |v| Msg::ListScroll(pane, v.absolute_offset().y))
            .direction(thin_scroll())
            .height(Length::Fill)
            .into()
    });
    column![container(header).padding(Padding { left: 28.0, right: 4.0, top: 0.0, bottom: 2.0 }), body].into()
}

/// « 1023.9 Ko » en 11 px, police à chasse fixe.
const SIZE_COL: f32 = 62.0;
/// « 22/12 09:02 ».
const DATE_COL: f32 = 76.0;

fn menu_item<'a>(ico: char, label: String, keys: impl text::IntoFragment<'a>, msg: Option<Msg>) -> Element<'a, Msg> {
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

/// Menu clic droit côté cible. `others` : onglets où l'on peut copier (numéro,
/// nom, dossier affiché).
pub(super) fn remote_menu(f: &Files, show_local: bool, others: Vec<(u64, String, String)>) -> Element<'_, Msg> {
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
        // shortcut: fichiers seulement ; pour un dossier, passer par `tree` et `tar` comme les envois.
        let files_only = !f.entries.iter().any(|e| e.is_dir && f.selected.contains(&e.name));
        for (id, name, dir) in others {
            let label = crate::fit::end(&format!("Envoyer vers {name}"), crate::fit::Face::Ui, 12.5, 170.0);
            let dir = if files_only { crate::fit::middle(&dir, crate::fit::Face::Ui, 10.5, 95.0, 12) } else { "fichiers seulement".into() };
            col = col.push(menu_item(ic::SEND, label, dir, files_only.then_some(Msg::SendToTab(id))));
        }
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
pub(super) fn local_menu(f: &Files, connected: bool) -> Element<'_, Msg> {
    let n = f.local_selected.len();
    let one = match f.local_selected.as_slice() {
        [x] => Some(x.clone()),
        _ => None,
    };
    let paths: Vec<std::path::PathBuf> = f.local_selected.iter().map(|x| f.local_dir.join(x)).collect();
    let label = if n > 1 { format!("Envoyer {n} éléments vers la cible") } else { "Envoyer vers la cible".into() };
    let mut col = column![menu_item(ic::UPLOAD, label, "", (connected && n > 0).then(|| Msg::UploadPicked(None, paths)))].spacing(2);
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
            .wrapping(Wrapping::None)
            .align_x(iced::alignment::Horizontal::Right),
    );
    if show_date {
        line = line.push(
            text(e.mtime.map(super::fmt_date).unwrap_or_default())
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
    mouse_area(container(line).padding([0, 8]).width(Length::Fill).center_y(ROW).clip(true).style(st::file_row(selected, hovered)))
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
            text_input(placeholder, value).id(crate::app::inline_id()).on_input(on_input).on_submit(on_ok.clone()).size(13).padding([6, 0]).style(st::input_bare),
            button(text("OK").size(12)).style(st::primary).padding([4, 10]).on_press(on_ok),
            hint(button(icon(ic::X).size(12)).style(st::ghost).padding(5).on_press(Msg::CancelInline), "Annuler (Échap)"),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(Padding { left: 10.0, right: 4.0, top: 3.0, bottom: 3.0 })
    .style(st::field_box)
    .into()
}

/// Le fichier en édition a changé sur la cible depuis son ouverture.
fn edit_conflict(local: &std::path::Path) -> Element<'static, Msg> {
    let choice = |c| Msg::EditConflict(local.to_path_buf(), c);
    container(
        column![
            text("Quelqu'un d'autre a modifié ce fichier sur la cible. Ta copie n'a pas été envoyée.")
                .size(11)
                .color(st::c().danger),
            row![
                hint(
                    button(text("Écraser").size(11.5)).style(st::danger_soft).padding([4, 10]).on_press(choice(EditChoice::Overwrite)),
                    "Envoyer ta copie à la place de la leur",
                ),
                hint(
                    button(text("Ouvrir leur version").size(11.5)).style(st::outline).padding([4, 10]).on_press(choice(EditChoice::Theirs)),
                    "La récupérer à côté de ta copie pour comparer",
                ),
                button(text("Plus tard").size(11.5)).style(st::ghost).padding([4, 10]).on_press(choice(EditChoice::Later)),
            ]
            .spacing(6),
        ]
        .spacing(6),
    )
    .padding(Padding { left: 20.0, ..Padding::ZERO })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gros_dossier_seules_les_lignes_visibles_sont_construites() {
        let built = |n, scroll, h| -> Vec<usize> { blocks(n, scroll, h).filter(|(_, shown)| *shown).flat_map(|(r, _)| r).collect() };
        // Toutes les lignes sont comptées une fois, construites ou non.
        assert!(blocks(5000, 0.0, 600.0).flat_map(|(r, _)| r).eq(0..5000));
        for scroll in [0.0, 1.0, 70_000.0, 5000.0 * PITCH - 600.0] {
            let b = built(5000, scroll, 600.0);
            assert!(b.len() < 80, "{} lignes construites", b.len());
            let (first, last) = ((scroll / PITCH) as usize, (((scroll + 600.0) / PITCH) as usize).min(4999));
            assert!((first..=last).all(|i| b.contains(&i)), "lignes visibles absentes à {scroll}");
        }
        // Liste raccourcie alors qu'on était en bas : la fin reste visible.
        assert!(built(100, 70_000.0, 600.0).contains(&99));
        assert_eq!(built(5, 70_000.0, 600.0), [0, 1, 2, 3, 4]);
        assert!(built(0, 0.0, 600.0).is_empty());
    }
}
