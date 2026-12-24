//! Écran « Dossier .ssh » : hôtes connus et machines de `~/.ssh/config`.

use super::*;
use crate::app::{HostField, HostForm, SshMsg, SshPage, SshScreen};
use iced::widget::{button, column, container, pick_list, row, scrollable, text, text_input};

const NO_RELAY: &str = "Aucun (connexion directe)";

fn send(m: SshMsg) -> Msg {
    Msg::Ssh(m)
}

fn muted<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).size(12).color(st::c().muted)
}

/// Bouton de suppression en deux clics.
fn delete<'a>(confirm: bool, m: SshMsg) -> Element<'a, Msg> {
    if confirm {
        button(text("Supprimer").size(11)).style(st::danger_soft).padding([3, 7]).on_press(send(m)).into()
    } else {
        hint(button(icon(ic::TRASH).size(13)).style(st::ghost_danger).padding(5).on_press(send(m)), "Supprimer").into()
    }
}

pub(super) fn view_ssh(s: &SshScreen) -> Element<'_, Msg> {
    let page = |p: SshPage, label: &'static str| {
        button(text(label).size(12.5)).style(st::segment(s.page == p)).padding([5, 12]).on_press(send(SshMsg::Open(p)))
    };
    let head = row![
        column![
            text("Dossier .ssh").size(18).font(st::UI_SEMI),
            text("Les fichiers d'OpenSSH, partagés avec ssh, VS Code, Git… Chaque modification garde une copie .bak.").size(12.5).color(st::c().muted),
        ]
        .spacing(4)
        .width(Length::Fill),
        hint(button(icon(ic::FOLDER_OPEN).size(14)).style(st::outline).padding([7, 10]).on_press(send(SshMsg::OpenDir)), "Ouvrir le dossier"),
        hint(button(icon(ic::X).size(14)).style(st::ghost).padding(7).on_press(send(SshMsg::Close)), "Fermer (Échap)"),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let pages = container(row![page(SshPage::Known, "Hôtes connus"), page(SshPage::Config, "Machines (config)")].spacing(2))
        .padding(3)
        .style(st::segment_box);

    let body = match (s.page, &s.form, &s.config) {
        (SshPage::Known, ..) => view_known(s),
        (_, _, Err(e)) => text(format!("config illisible : {e}")).size(12.5).color(st::c().danger).into(),
        (_, Some(f), _) => view_form(s, f),
        (_, None, Ok(config)) => view_hosts(s, config),
    };
    container(container(column![head, pages, body].spacing(14)).padding(24).max_width(960).height(Length::Fill).style(st::card))
        .center_x(Length::Fill)
        .padding(24)
        .height(Length::Fill)
        .style(st::bg(st::c().bg))
        .into()
}

fn view_known(s: &SshScreen) -> Element<'_, Msg> {
    let q = s.query.trim().to_lowercase();
    let hit = |h: &remote::KnownHost| {
        q.is_empty() || s.found.contains(&h.line) || [&h.hosts, &h.kind, &h.fingerprint].iter().any(|f| f.to_lowercase().contains(&q))
    };
    let mut rows = column![].spacing(1);
    let mut shown = 0;
    // Au-delà, l'affichage ralentit : la recherche prend le relais.
    for h in s.known.iter().filter(|h| hit(h)).take(300) {
        shown += 1;
        let name: Element<Msg> = if h.hosts.is_empty() {
            let label = if s.found.contains(&h.line) { format!("{} (nom masqué)", s.query.trim()) } else { "nom masqué".into() };
            row![icon(ic::LOCK).size(11).color(st::c().faint), text(label).size(12.5).color(st::c().muted)].spacing(6).align_y(Alignment::Center).into()
        } else {
            text(crate::fit::end(&h.hosts, crate::fit::Face::Mono, 12.5, 270.0)).size(12.5).font(st::MONO).wrapping(Wrapping::None).into()
        };
        let print = if h.fingerprint.is_empty() { "ligne illisible, ignorée par ssh" } else { &h.fingerprint };
        rows = rows.push(
            container(
                row![
                    container(name).width(280).clip(true),
                    text(h.kind.trim_start_matches("ssh-")).size(11.5).color(st::c().muted).width(130),
                    container(text(print).size(11).font(st::MONO).color(st::c().faint).wrapping(Wrapping::None)).width(Length::Fill).clip(true),
                    delete(s.confirm == Some(h.line), SshMsg::RemoveKnown(h.line)),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([5, 10])
            .style(st::file_row(false, false)),
        );
    }
    if shown == 0 {
        rows = rows.push(container(muted(if s.known.is_empty() { "Aucun hôte connu pour l'instant." } else { "Aucun résultat." })).padding(16));
    }
    let masked = s.known.iter().filter(|h| h.hosts.is_empty()).count();
    let mut col = column![
        muted("La clé de chaque machine déjà acceptée. Supprime une ligne quand la carte a été reflashée ou remplacée : son empreinte te sera redemandée à la prochaine connexion."),
        container(
            row![
                icon(ic::SEARCH).size(13).color(st::c().faint),
                text_input("Chercher : nom, adresse, nom:port, empreinte…", &s.query)
                    .on_input(|q| send(SshMsg::Query(q)))
                    .size(12.5)
                    .padding([7, 0])
                    .style(st::input_bare),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([1, 10])
        .style(st::field_box),
    ]
    .spacing(12);
    if masked > 0 {
        col = col.push(muted(format!("{masked} nom(s) masqué(s) par OpenSSH : tape le nom exact (ou nom:port) pour retrouver la ligne.")));
    }
    col.push(scrollable(rows).direction(thin_scroll()).height(Length::Fill)).into()
}

fn view_hosts<'a>(s: &'a SshScreen, config: &str) -> Element<'a, Msg> {
    let mut rows = column![].spacing(1);
    for b in &s.hosts {
        let (at, e) = (b.lines.start, &b.entry);
        let user = if e.user.is_empty() { String::new() } else { format!("{}@", e.user) };
        let port = if e.port.is_empty() { String::new() } else { format!(":{}", e.port) };
        let mut detail = format!("{user}{}{port}", if e.hostname.is_empty() { "…" } else { &e.hostname });
        if !e.jump.is_empty() {
            detail.push_str(&format!("  via {}", e.jump));
        }
        if !b.others.is_empty() {
            detail.push_str(&format!("  + {} autre(s) option(s)", b.others.len()));
        }
        rows = rows.push(
            container(
                row![
                    text(crate::fit::end(&e.names, crate::fit::Face::Mono, 12.5, 250.0)).size(12.5).font(st::MONO).wrapping(Wrapping::None).width(260),
                    container(text(detail).size(11.5).font(st::MONO).color(st::c().muted).wrapping(Wrapping::None)).width(Length::Fill).clip(true),
                    hint(button(icon(ic::PENCIL).size(13)).style(st::ghost).padding(5).on_press(send(SshMsg::EditHost(at))), "Modifier"),
                    delete(s.confirm == Some(at), SshMsg::RemoveHost(at)),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .padding([5, 10])
            .style(st::file_row(false, false)),
        );
    }
    if s.hosts.is_empty() {
        rows = rows.push(container(muted("Aucune machine pour l'instant.")).padding(16));
    }
    let mut col = column![
        row![
            muted("Un nom court par machine : « ssh carte » suffit ensuite, dans n'importe quel terminal.").width(Length::Fill),
            button(row![icon(ic::PLUS).size(13), text("Ajouter une machine").size(12.5)].spacing(6)).style(st::primary).padding([7, 12]).on_press(send(SshMsg::NewHost)),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    ]
    .spacing(12);
    let ignored = lucarne::sshconfig::unmanaged(config);
    if !ignored.is_empty() {
        col = col.push(muted(format!("Présent dans le fichier, laissé tel quel et non affiché ici : {}.", ignored.join(", "))));
    }
    col.push(scrollable(rows).direction(thin_scroll()).height(Length::Fill)).into()
}

fn view_form<'a>(s: &'a SshScreen, f: &'a HostForm) -> Element<'a, Msg> {
    let field = |label: &'static str, help: &'static str, input: Element<'a, Msg>| {
        column![
            text(label).size(11.5).font(st::UI_MEDIUM).color(st::c().muted),
            input,
            text(help).size(11).color(st::c().faint),
        ]
        .spacing(5)
        .width(Length::Fill)
    };
    let input = |ph: &str, v: &str, which: HostField| {
        text_input(ph, v).on_input(move |v| send(SshMsg::Set(which, v))).font(st::MONO).size(12.5).padding([8, 10]).style(st::input)
    };
    let e = &f.e;

    let mut keys = row![].spacing(6);
    for k in s.keys.iter().filter(|k| **k != e.key).take(5) {
        keys = keys.push(button(text(k).size(11).font(st::MONO)).style(st::outline).padding([3, 8]).on_press(send(SshMsg::Set(HostField::Key, k.clone()))));
    }

    // Relais : les autres machines du fichier, et la valeur actuelle quelle qu'elle soit.
    let mut relays = vec![NO_RELAY.to_string()];
    for b in s.hosts.iter().filter(|b| Some(b.lines.start) != f.at) {
        relays.extend(b.entry.names.split_whitespace().filter(|n| !n.contains(['*', '?', '!'])).map(str::to_string));
    }
    if !e.jump.is_empty() && !relays.contains(&e.jump) {
        relays.push(e.jump.clone());
    }
    let relay = if e.jump.is_empty() { NO_RELAY.to_string() } else { e.jump.clone() };
    let relays = pick_list(relays, Some(relay), |r: String| send(SshMsg::Set(HostField::Jump, if r == NO_RELAY { String::new() } else { r })))
        .text_size(13)
        .padding([8, 10])
        .width(Length::Fill);

    let mut form = column![
        text(if f.at.is_some() { "Modifier la machine" } else { "Nouvelle machine" }).size(15).font(st::UI_SEMI),
        row![
            field("Nom court (Host)", "Ce que tu taperas après « ssh ». Plusieurs noms possibles, séparés par des espaces.", input("carte", &e.names, HostField::Names).into()),
            field("Adresse (HostName)", "Adresse IP ou nom réseau. Vide : le nom court sert d'adresse.", input("192.168.1.50", &e.hostname, HostField::HostName).into()),
        ]
        .spacing(12),
        row![
            field("Utilisateur (User)", "Compte sur la machine. Vide : ton nom d'utilisateur du PC.", input("root", &e.user, HostField::User).into()),
            field("Port (Port)", "Vide : 22, le port habituel.", input("22", &e.port, HostField::Port).into()),
        ]
        .spacing(12),
        field(
            "Clé privée (IdentityFile)",
            "Le fichier sans « .pub ». Vide : ssh essaie tes clés habituelles, puis demande le mot de passe.",
            row![
                input("~/.ssh/id_ed25519", &e.key, HostField::Key),
                button(text("Parcourir").size(12.5)).style(st::outline).padding([8, 12]).on_press(send(SshMsg::BrowseKey)),
            ]
            .spacing(8)
            .into(),
        ),
        keys.wrap(),
        field("Passer par un relais (ProxyJump)", "Machine intermédiaire, si celle-ci n'est pas joignable directement.", relays.into()),
    ]
    .spacing(14);

    for m in &f.errors {
        form = form.push(text(m).size(12).color(st::c().danger));
    }
    for m in &f.warnings {
        form = form.push(row![icon(ic::ALERT).size(12).color(st::c().star), text(m).size(12)].spacing(8).align_y(Alignment::Center));
    }
    if !f.preview.is_empty() {
        form = form.push(
            column![
                text("Ce qui sera écrit").size(11.5).font(st::UI_MEDIUM).color(st::c().muted),
                container(text(&f.preview).size(12).font(st::MONO)).padding(12).width(Length::Fill).style(st::field_box),
            ]
            .spacing(5),
        );
    }
    form = form.push(
        row![
            Space::new().width(Length::Fill),
            button(text("Annuler").size(13)).style(st::outline).padding([8, 14]).on_press(send(SshMsg::CancelHost)),
            button(text("Enregistrer").size(13)).style(st::primary).padding([8, 16]).on_press_maybe(f.errors.is_empty().then_some(send(SshMsg::SaveHost))),
        ]
        .spacing(8),
    );
    scrollable(container(form).padding(Padding { right: 12.0, ..Padding::ZERO })).direction(thin_scroll()).height(Length::Fill).into()
}
