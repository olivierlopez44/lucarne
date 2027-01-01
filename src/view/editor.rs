//! Fiche d'une session.

use super::*;
use iced::widget::{Space, button, column, container, row, scrollable, text, text_input};
use lucarne::serial::{BAUDS, Flow, Parity, Settings};

pub(super) fn view_editor<'a>(app: &'a App, s: &'a Session) -> Element<'a, Msg> {
    let (groups, sessions, ka) = (app.store.groups(), &app.store.sessions, &app.key_assist);
    let saved = sessions.iter().find(|x| x.id == s.id);
    let is_new = saved.is_none();
    let e = |m: fn(String) -> Ed| move |v: String| Msg::Editor(m(v));

    let field = |label: &'static str, input: Element<'static, Msg>| -> Element<'static, Msg> {
        column![text(label).size(11.5).font(st::UI_MEDIUM).color(st::c().muted), input].spacing(6).into()
    };
    let input = |ph: &str, v: &str, m: fn(String) -> Ed| text_input(ph, v).on_input(e(m)).size(13).padding([8, 10]).style(st::input);

    let auth = container(
        row![
            button(row![icon(ic::KEY).size(13), text("Clé SSH").size(12.5)].spacing(6))
                .style(st::segment(s.auth == AuthMethod::Key))
                .padding([5, 12])
                .on_press(Msg::Editor(Ed::Auth(AuthMethod::Key))),
            button(row![icon(ic::LOCK).size(13), text("Mot de passe").size(12.5)].spacing(6))
                .style(st::segment(s.auth == AuthMethod::Password))
                .padding([5, 12])
                .on_press(Msg::Editor(Ed::Auth(AuthMethod::Password))),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(st::segment_box);

    let port_str = if s.port == 0 { String::new() } else { s.port.to_string() };

    // Groupes existants proposés en un clic.
    let mut chips = row![].spacing(6);
    for g in groups.into_iter().filter(|g| g != s.group.trim()).take(6) {
        chips = chips.push(
            button(text(g.clone()).size(11.5)).style(st::outline).padding([3, 9]).on_press(Msg::Editor(Ed::Group(g))),
        );
    }

    let mut form = column![
        row![
            column![
                text(if is_new { "Nouvelle session" } else { "Modifier la session" })
                    .size(18)
                    .font(st::UI_SEMI),
                text(if s.serial.is_some() { "Console sur un port série" } else if s.vnc.is_some() { "Écran distant (VNC)" } else if s.rdp.is_some() { "Bureau à distance (RDP)" } else { "Connexion SSH vers une cible" }).size(12.5).color(st::c().muted),
            ]
            .spacing(4)
            .width(Length::Fill),
            if !s.is_ssh() {
                Element::from(Space::new())
            } else if is_new {
                hint(
                    button(text("Importer ~/.ssh/config").size(12)).style(st::outline).padding([6, 10]).on_press(Msg::ImportSsh),
                    "Ajouter une session par machine de ton fichier OpenSSH, relais compris",
                )
                .into()
            } else {
                // La fiche se ferme : seulement s'il n'y a rien à perdre.
                hint(
                    button(text("Écrire dans ~/.ssh/config").size(12))
                        .style(st::outline)
                        .padding([6, 10])
                        .on_press_maybe((saved == Some(s)).then_some(Msg::Ssh(crate::app::SshMsg::FromSession(s.id)))),
                    if saved == Some(s) { "Pour s'y connecter aussi avec « ssh nom », VS Code…" } else { "Enregistre d'abord tes changements" },
                )
                .into()
            },
            hint(
                button(icon(ic::STAR).size(16).color(if s.favorite { st::c().star } else { st::c().faint }))
                    .style(st::ghost)
                    .padding(8)
                    .on_press(Msg::Editor(Ed::Favorite(!s.favorite))),
                if s.favorite { "Retirer des favoris" } else { "Ajouter aux favoris" },
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        row![
            container(field("Nom", input("ex. Passerelle — labo", &s.name, Ed::Name).into())).width(Length::Fill),
            container(field("Groupe", input("ex. Labo", &s.group, Ed::Group).into())).width(170),
        ]
        .spacing(10),
    ]
    .spacing(16);

    form = form.push(chips);
    if is_new {
        let kind = |on: bool, label: &'static str, ed: Ed| {
            button(text(label).size(12.5)).style(st::segment(on)).padding([5, 12]).on_press_maybe((!on).then_some(Msg::Editor(ed)))
        };
        form = form.push(
            container(
                row![
                    kind(s.is_ssh(), "SSH", Ed::Serial(None)),
                    kind(s.vnc.is_some(), "VNC", Ed::Vnc(Default::default())),
                    kind(s.rdp.is_some(), "RDP", Ed::Rdp(Default::default())),
                    kind(s.serial.is_some(), "Port série", Ed::Serial(Some(Settings::default()))),
                ]
                .spacing(2),
            )
            .padding(3)
            .style(st::segment_box),
        );
    }
    if let Some(p) = &s.serial {
        return page(form.push(serial_fields(app, p)), Some(footer(s)));
    }
    form = form
        .push(
            row![
                container(field("Hôte", input("192.168.1.50", &s.host, Ed::Host).font(st::MONO).into())).width(Length::Fill),
                container(field("Port", input(if s.vnc.is_some() { "5900" } else if s.rdp.is_some() { "3389" } else { "22" }, &port_str, Ed::Port).font(st::MONO).into())).width(90),
            ]
            .spacing(10),
        )
        .push(field(
            if s.vnc.is_some() { "Utilisateur (seulement si le serveur en demande un)" } else if s.rdp.is_some() { "Utilisateur (DOMAINE\\nom pour un compte de domaine)" } else { "Utilisateur" },
            input(if s.is_screen() { "" } else { "root" }, &s.user, Ed::User).font(st::MONO).into(),
        ));
    if let Some(v) = &s.vnc {
        return page(form.push(vnc_fields(v)), Some(footer(s)));
    }
    if let Some(r) = &s.rdp {
        let note = text("La connexion est toujours chiffrée. Lucarne te montre l'empreinte du certificat au premier contact, puis vérifie que c'est toujours le même. Le mot de passe est demandé à la connexion.");
        form = form.push(note.size(11.5).color(st::c().muted)).push(r.cert.as_ref().map(|f| kept_cert(f, Ed::Rdp(Default::default()))));
        return page(form, Some(footer(s)));
    }
    form = form.push(field("Authentification", auth.into()));

    if s.auth == AuthMethod::Key {
        form = form.push(field(
            "Clé privée",
            row![
                input("~/.ssh/id_ed25519", &s.key_path, Ed::KeyPath).font(st::MONO).size(12),
                button(text("Parcourir").size(12.5)).style(st::outline).padding([8, 12]).on_press(Msg::Editor(Ed::BrowseKey)),
            ]
            .spacing(8)
            .into(),
        ));
    }
    // Assistant : créer une clé et l'installer sur la cible, pour ne plus taper de mot de passe.
    {
        let target = if s.key_path.trim().is_empty() { "~/.ssh/lucarne_ed25519 (nouvelle clé)".to_string() } else { s.key_path.clone() };
        let mut card = column![
            row![icon(ic::SPARKLES).size(14).color(st::c().accent), text("Ne plus taper de mot de passe").size(12.5).font(st::UI_MEDIUM)]
                .spacing(8)
                .align_y(Alignment::Center),
            text(if s.host.trim().is_empty() {
                format!("Renseigne l'hôte, puis Lucarne installe la clé {target} sur la cible avec ton mot de passe, une seule fois.")
            } else {
                format!("Lucarne installe la clé {target} sur {}@{}, avec ton mot de passe, une seule fois.", s.user, s.host)
            })
            .size(11.5)
            .color(st::c().muted),
            row![
                text_input("Mot de passe de la cible", &ka.password)
                    .secure(true)
                    .on_input(Msg::KeyAssistPw)
                    .on_submit(Msg::KeyAssistRun)
                    .size(12.5)
                    .padding([7, 10])
                    .style(st::input),
                button(text(if ka.task.is_some() { "Installation…" } else { "Créer et installer" }).size(12.5))
                    .style(st::primary)
                    .padding([7, 12])
                    .on_press_maybe((ka.task.is_none() && !ka.password.is_empty() && !s.host.trim().is_empty()).then_some(Msg::KeyAssistRun)),
            ]
            .spacing(8),
        ]
        .spacing(8);
        match &ka.result {
            Some(Ok(p)) => {
                card = card.push(text(format!("✓ Clé installée et vérifiée : {p}. La session utilisera désormais cette clé.")).size(11.5).color(st::c().success))
            }
            Some(Err(e)) => card = card.push(text(format!("Erreur : {e}")).size(11.5).color(st::c().danger)),
            None => {}
        }
        form = form.push(container(card).padding(12).width(Length::Fill).style(st::notice(st::c().accent)));
    }

    // Un tunnel incomplet empêche d'enregistrer : ne pas le cacher.
    let open = app.editor_advanced || s.tunnels.iter().any(|t| !t.is_complete());
    let summary = if open { String::new() } else { crate::fit::end(&advanced_summary(s), crate::fit::Face::Ui, 11.5, 380.0) };
    form = form.push(
        button(
            row![
                icon(if open { ic::CHEVRON_DOWN } else { ic::CHEVRON_RIGHT }).size(13).color(st::c().muted),
                text("Options avancées").size(12.5).font(st::UI_MEDIUM),
                text(summary).size(11.5).color(st::c().faint).width(Length::Fill).align_x(Alignment::End).wrapping(Wrapping::None),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .style(st::outline)
        .padding([9, 12])
        .width(Length::Fill)
        .on_press(Msg::Editor(Ed::Advanced(!open))),
    );
    if !open {
        return page(form, Some(footer(s)));
    }

    // Relais : une autre session, elle-même jointe en direct.
    let mut relays = vec![Relay { id: None, label: "Aucun (connexion directe)".into() }];
    relays.extend(sessions.iter().filter(|r| r.id != s.id && r.jump.is_none() && r.is_ssh()).map(|r| Relay { id: Some(r.id), label: r.label() }));
    if relays.len() > 1 || s.jump.is_some() {
        let chosen = relays.iter().find(|r| r.id == s.jump).cloned();
        form = form.push(field(
            "Passer par un relais (ProxyJump)",
            st::select(relays, chosen, |r: Relay| Msg::Editor(Ed::Jump(r.id)))
                .placeholder("Relais introuvable ou inutilisable")
                .text_size(13)
                .padding([8, 10])
                .width(Length::Fill)
                .into(),
        ));
    }
    form = form
        .push(
            row![
                container(field(
                    "Dossier de départ — cible",
                    input("vide = dossier personnel", &s.start_dir, Ed::StartDir).font(st::MONO).size(12).into(),
                ))
                .width(Length::Fill),
                container(field(
                    "Dossier de départ — PC",
                    row![
                        input("vide = Téléchargements", &s.local_dir, Ed::LocalDir).font(st::MONO).size(12),
                        button(icon(ic::FOLDER_OPEN).size(14)).style(st::outline).padding([8, 10]).on_press(Msg::Editor(Ed::BrowseLocalDir)),
                    ]
                    .spacing(6)
                    .into(),
                ))
                .width(Length::Fill),
            ]
            .spacing(10),
        )
        .push(field(
            "Commande lancée à chaque connexion, reconnexions comprises",
            input("ex. cd /opt/app && tail -f app.log", &s.on_connect, Ed::OnConnect).font(st::MONO).size(12).into(),
        ))
        .push(field("Tunnels", tunnel_fields(s)))
        .push(option(
            s.remember_dirs,
            "Reprendre les derniers dossiers utilisés",
            "Sinon, on repart toujours des dossiers ci-dessus.",
            Ed::Remember(!s.remember_dirs),
        ))
        .push(option(
            s.follow_cd,
            "Le panneau de fichiers suit le terminal",
            "Après un cd dans le terminal, le panneau de la cible va dans le même dossier.",
            Ed::FollowCd(!s.follow_cd),
        ))
        .push(option(
            s.use_sudo,
            "Écrire les fichiers via sudo",
            "Pour un compte non root : envoi dans /tmp puis déplacement en root. Sinon, l'appli te le proposera au premier refus.",
            Ed::UseSudo(!s.use_sudo),
        ));
    page(form, Some(footer(s)))
}

fn footer(s: &Session) -> Element<'_, Msg> {
    row![
        text(if s.serial.is_some() { "" } else { "Mots de passe jamais enregistrés" }).size(11).color(st::c().faint).width(Length::Fill),
        button(text("Annuler").size(13)).style(st::outline).padding([8, 14]).on_press(Msg::Editor(Ed::Cancel)),
        button(text("Enregistrer").size(13)).style(st::primary).padding([8, 16]).on_press_maybe(s.is_complete().then_some(Msg::Editor(Ed::Save))),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

/// Ce qui est réglé dans les options avancées repliées ; rien : ce qu'on y trouve.
fn advanced_summary(s: &Session) -> String {
    let n = s.tunnels.len();
    let set: Vec<String> = [
        (s.jump.is_some(), "relais".into()),
        (!s.start_dir.trim().is_empty() || !s.local_dir.trim().is_empty(), "dossiers de départ".into()),
        (!s.on_connect.trim().is_empty(), "commande".into()),
        (n > 0, if n > 1 { format!("{n} tunnels") } else { "1 tunnel".into() }),
        (!s.remember_dirs, "derniers dossiers ignorés".into()),
        (s.follow_cd, "suit le terminal".into()),
        (s.use_sudo, "sudo".into()),
    ]
    .into_iter()
    .filter_map(|(on, label)| on.then_some(label))
    .collect();
    if set.is_empty() { "Relais, dossiers, commande, tunnels, sudo".into() } else { format!("Actif : {}", set.join(", ")) }
}

/// Ports de la cible ouverts sur le PC.
fn tunnel_fields(s: &Session) -> Element<'static, Msg> {
    use crate::app::TunnelEd;
    let cell = |ph: &str, v: &str, f: fn(usize, String) -> TunnelEd, i: usize| {
        text_input(ph, v).on_input(move |v| Msg::Editor(Ed::Tunnel(f(i, v)))).font(st::MONO).size(12).padding([7, 10]).style(st::input)
    };
    let port = |p: u16| if p == 0 { String::new() } else { p.to_string() };
    let mut col = column![].spacing(6);
    for (i, t) in s.tunnels.iter().enumerate() {
        col = col.push(
            row![
                cell("8080", &port(t.port), TunnelEd::Port, i).width(80),
                text("→").size(13).color(st::c().muted),
                cell("127.0.0.1 (la cible)", &t.host, TunnelEd::Host, i),
                text(":").size(13).color(st::c().muted),
                cell("80", &port(t.dest), TunnelEd::Dest, i).width(80),
                hint(button(icon(ic::X).size(12)).style(st::ghost).padding(6).on_press(Msg::Editor(Ed::Tunnel(TunnelEd::Remove(i)))), "Retirer ce tunnel"),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }
    col.push(
        row![
            button(row![icon(ic::PLUS).size(12), text("Tunnel").size(12)].spacing(6).align_y(Alignment::Center))
                .style(st::outline)
                .padding([5, 10])
                .on_press(Msg::Editor(Ed::Tunnel(TunnelEd::Add))),
            text("Port de ce PC → adresse et port vus depuis la cible. Ex. 8080 → 127.0.0.1:80 : son interface web s'ouvre sur http://localhost:8080.")
                .size(11)
                .color(st::c().faint),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .into()
}

/// Sécurité d'un écran VNC.
fn vnc_fields(v: &lucarne::vnc::Settings) -> Element<'_, Msg> {
    let mut col = column![
        text("Avec TLS (X509), Lucarne te montre l'empreinte du certificat au premier contact, puis vérifie que c'est toujours le même.").size(11.5).color(st::c().muted),
        option(
            v.plain,
            "Accepter une connexion non chiffrée",
            "Pour un serveur sans TLS : l'écran et ce que tu tapes circulent en clair. Sinon, Lucarne te le demandera.",
            Ed::Vnc(lucarne::vnc::Settings { plain: !v.plain, ..v.clone() }),
        ),
        option(
            v.anon,
            "Accepter un TLS sans certificat",
            "Pour un serveur TLSVnc : chiffré, mais rien ne prouve que c'est bien lui. Sinon, Lucarne te le demandera.",
            Ed::Vnc(lucarne::vnc::Settings { anon: !v.anon, ..v.clone() }),
        ),
    ]
    .spacing(10);
    if let Some(f) = &v.cert {
        col = col.push(kept_cert(f, Ed::Vnc(lucarne::vnc::Settings { cert: None, ..v.clone() })));
    }
    col.into()
}

/// Certificat accepté pour cette machine, et bouton pour l'oublier.
fn kept_cert(fingerprint: &str, forget: Ed) -> Element<'_, Msg> {
    row![
        column![
            text("Certificat retenu").size(11.5).font(st::UI_MEDIUM).color(st::c().muted),
            text(fingerprint).size(11).font(st::MONO).color(st::c().faint).wrapping(Wrapping::WordOrGlyph),
        ]
        .spacing(4)
        .width(Length::Fill),
        button(text("Oublier").size(12)).style(st::outline).padding([5, 10]).on_press(Msg::Editor(forget)),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into()
}

/// Réglages d'un port série.
fn serial_fields<'a>(app: &'a App, p: &'a Settings) -> Element<'a, Msg> {
    let set = |f: &dyn Fn(&mut Settings)| {
        let mut n = p.clone();
        f(&mut n);
        Msg::Editor(Ed::Serial(Some(n)))
    };
    let field = |label: &'static str, w: Element<'a, Msg>| {
        column![text(label).size(11.5).font(st::UI_MEDIUM).color(st::c().muted), w].spacing(6).width(Length::Fill)
    };

    let mut ports = row![].spacing(6);
    for x in &app.serial_ports {
        let label = if x.detail.is_empty() { x.name.clone() } else { format!("{} · {}", x.name, x.detail) };
        ports = ports.push(button(text(label).size(11.5)).style(st::segment(x.name == p.port)).padding([4, 10]).on_press(set(&|n| n.port = x.name.clone())));
    }
    if app.serial_ports.is_empty() {
        ports = ports.push(text("Aucun port détecté : branche l'adaptateur puis actualise.").size(11.5).color(st::c().faint));
    }
    let mut bauds = row![].spacing(6);
    for b in BAUDS {
        bauds = bauds.push(button(text(b.to_string()).size(11.5).font(st::MONO)).style(st::segment(b == p.baud)).padding([4, 8]).on_press(set(&|n| n.baud = b)));
    }
    let baud = if p.baud == 0 { String::new() } else { p.baud.to_string() };
    let (by_name, by_baud, by_data, by_parity, by_stop, by_flow) = (p.clone(), p.clone(), p.clone(), p.clone(), p.clone(), p.clone());
    let send = |n: Settings| Msg::Editor(Ed::Serial(Some(n)));

    column![
        field(
            "Port",
            row![
                text_input(if cfg!(windows) { "COM3" } else { "/dev/ttyUSB0" }, &p.port)
                    .on_input(move |v| send(Settings { port: v, ..by_name.clone() }))
                    .font(st::MONO)
                    .size(13)
                    .padding([8, 10])
                    .style(st::input),
                hint(button(icon(ic::REFRESH).size(14)).style(st::outline).padding([8, 10]).on_press(Msg::SerialScan), "Chercher les ports du PC"),
            ]
            .spacing(8)
            .into(),
        ),
        ports.wrap(),
        field(
            "Vitesse (bauds)",
            text_input("115200", &baud)
                .on_input(move |v| {
                    let baud = if v.is_empty() { 0 } else { v.parse().unwrap_or(by_baud.baud) };
                    send(Settings { baud, ..by_baud.clone() })
                })
                .font(st::MONO)
                .size(13)
                .padding([8, 10])
                .style(st::input)
                .into(),
        ),
        bauds.wrap(),
        row![
            field("Bits de données", st::select([8u8, 7], Some(p.data_bits), move |v| send(Settings { data_bits: v, ..by_data.clone() })).text_size(13).padding([8, 10]).width(Length::Fill).into()),
            field("Parité", st::select([Parity::None, Parity::Even, Parity::Odd], Some(p.parity), move |v| send(Settings { parity: v, ..by_parity.clone() })).text_size(13).padding([8, 10]).width(Length::Fill).into()),
            field("Bits d'arrêt", st::select([1u8, 2], Some(p.stop_bits), move |v| send(Settings { stop_bits: v, ..by_stop.clone() })).text_size(13).padding([8, 10]).width(Length::Fill).into()),
        ]
        .spacing(10),
        field("Contrôle de flux", st::select([Flow::None, Flow::Hardware, Flow::Software], Some(p.flow), move |v| send(Settings { flow: v, ..by_flow.clone() })).text_size(13).padding([8, 10]).width(Length::Fill).into()),
        text("Une console de boot est presque toujours en 115200, 8 bits, sans parité, 1 bit d'arrêt, sans contrôle de flux.").size(11).color(st::c().faint),
    ]
    .spacing(12)
    .into()
}

/// Page centrée : défile quand la fenêtre est trop courte (petit écran, zoom).
/// Les boutons de `footer` restent visibles sous la partie qui défile.
pub(super) fn page<'a>(form: iced::widget::Column<'a, Msg>, footer: Option<Element<'a, Msg>>) -> Element<'a, Msg> {
    let scroll = scrollable(
            container(container(form).padding(28).max_width(620).style(st::card))
                .center_x(Length::Fill)
                .padding(Padding { top: 40.0, bottom: 40.0, ..Padding::ZERO }),
        )
        .direction(thin_scroll())
        .height(Length::Fill);
    let footer = footer.map(|f| column![hline(), container(container(f).padding([12, 28]).max_width(620)).center_x(Length::Fill)]);
    container(column![scroll].push(footer)).height(Length::Fill).style(st::bg(st::c().bg)).into()
}

/// Choix de la session relais.
#[derive(Clone, PartialEq)]
struct Relay {
    id: Option<u64>,
    label: String,
}

impl std::fmt::Display for Relay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// Case à cocher de la fiche, avec une explication sous le libellé.
fn option<'a>(on: bool, label: &'a str, detail: &'a str, ed: Ed) -> Element<'a, Msg> {
    button(
        row![
            container(icon(if on { ic::CHECK } else { ' ' }).size(11).color(st::c().bg))
                .center_x(16)
                .center_y(16)
                .style(st::bg_round(if on { st::c().accent } else { st::c().border_strong }, 4.0)),
            column![text(label).size(12.5), text(detail).size(11).color(st::c().faint)].spacing(2),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .style(st::ghost)
    .padding([4, 2])
    .on_press(Msg::Editor(ed))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_repliees_resumees() {
        let mut s = Session::new(1);
        assert!(!advanced_summary(&s).starts_with("Actif"), "une session neuve n'a rien de réglé");
        s.use_sudo = true;
        s.tunnels = vec![Default::default(); 2];
        assert_eq!(advanced_summary(&s), "Actif : 2 tunnels, sudo");
    }
}
