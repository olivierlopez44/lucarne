//! Préférences et écran « À propos ».

use super::*;
use iced::widget::{Space, button, column, container, row, text, text_input};

pub(super) fn view_prefs(app: &App) -> Element<'_, Msg> {
    let p = &app.store.prefs;
    let form = column![
        column![
            text("Préférences").size(18).font(st::UI_SEMI),
            text("Réglages communs à toutes les sessions").size(12.5).color(st::c().muted),
        ]
        .spacing(4),
        column![
            text("Éditeur de texte pour « Modifier sur le PC »").size(11.5).font(st::UI_MEDIUM).color(st::c().muted),
            row![
                text_input("vide = programme par défaut", &p.editor)
                    .on_input(Msg::PrefEditor)
                    .font(st::MONO)
                    .size(12)
                    .padding([8, 10])
                    .style(st::input),
                button(text("Parcourir").size(12.5)).style(st::outline).padding([8, 12]).on_press(Msg::PrefBrowseEditor),
            ]
            .spacing(8),
            text("Exemples : code, notepad++.exe, C:\\Program Files\\Notepad++\\notepad++.exe. Vide : le programme associé à l'extension, ou le Bloc-notes s'il n'y en a pas.")
                .size(11)
                .color(st::c().faint),
        ]
        .spacing(6),
        column![
            text("Shell du terminal local (Ctrl+Maj+L)").size(11.5).font(st::UI_MEDIUM).color(st::c().muted),
            row![
                text_input(&lucarne::local::shell_command("").0, &p.local_shell)
                    .on_input(Msg::PrefLocalShell)
                    .font(st::MONO)
                    .size(12)
                    .padding([8, 10])
                    .style(st::input),
                button(text("Parcourir").size(12.5)).style(st::outline).padding([8, 12]).on_press(Msg::PrefBrowseShell),
            ]
            .spacing(8),
            text("Vide : PowerShell 7 s'il est installé, sinon Windows PowerShell. Exemples : cmd.exe, wsl.exe, \"C:\\Program Files\\Git\\bin\\bash.exe\" --login -i. Pris en compte au prochain terminal ouvert.")
                .size(11)
                .color(st::c().faint),
        ]
        .spacing(6),
        pref_row(
            "Thème",
            row![
                button(row![icon(ic::MOON).size(13), text("Sombre").size(12.5)].spacing(6)).style(st::segment(!p.light)).padding([5, 12]).on_press_maybe(p.light.then_some(Msg::ToggleTheme)),
                button(row![icon(ic::SUN).size(13), text("Clair").size(12.5)].spacing(6)).style(st::segment(p.light)).padding([5, 12]).on_press_maybe((!p.light).then_some(Msg::ToggleTheme)),
            ]
            .spacing(2)
            .into(),
        ),
        pref_row("Taille de l'interface", stepper(format!("{:.0} %", p.ui_scale * 100.0), Msg::PrefScale(-0.1), Msg::PrefScale(0.1), Msg::PrefScale(0.0), "Ctrl + / Ctrl − / Ctrl 0")),
        pref_row("Texte du terminal", stepper(format!("{:.0} pt", p.term_font), Msg::PrefTermFont(-1.0), Msg::PrefTermFont(1.0), Msg::PrefTermFont(0.0), "")),
        pref_row(
            "Performances de la cible sous le terminal",
            button(
                row![
                    icon(ic::ACTIVITY).size(13),
                    text(if p.monitor { "Activé (relevé toutes les 2 s)" } else { "Désactivé" }).size(12.5),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .style(st::segment(p.monitor))
            .padding([5, 12])
            .on_press(Msg::PrefMonitor(!p.monitor))
            .into(),
        ),
        app.view_update_pref(),
        column![
            text("Journaux de session").size(11.5).font(st::UI_MEDIUM).color(st::c().muted),
            button(
                row![
                    container(icon(if p.log_auto { ic::CHECK } else { ' ' }).size(11).color(st::c().on_accent))
                        .center_x(16)
                        .center_y(16)
                        .style(st::bg(if p.log_auto { st::c().accent } else { st::c().border_strong })),
                    text("Enregistrer automatiquement chaque session").size(12.5),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .style(st::ghost)
            .padding([4, 2])
            .on_press(Msg::PrefLogAuto(!p.log_auto)),
            row![
                text_input(&p.log_folder().display().to_string(), &p.log_dir)
                    .on_input(Msg::PrefLogDir)
                    .font(st::MONO)
                    .size(12)
                    .padding([8, 10])
                    .style(st::input),
                button(text("Parcourir").size(12.5)).style(st::outline).padding([8, 12]).on_press(Msg::PrefBrowseLogDir),
                hint(button(icon(ic::FOLDER_OPEN).size(14)).style(st::outline).padding([8, 10]).on_press(Msg::OpenLogDir), "Ouvrir le dossier"),
            ]
            .spacing(8),
        ]
        .spacing(6),
        row![
            Space::new().width(Length::Fill),
            button(text("Fermer").size(13)).style(st::primary).padding([8, 16]).on_press(Msg::ClosePrefs),
        ],
    ]
    .spacing(18);

    container(container(form).padding(28).max_width(620).style(st::card))
        .center_x(Length::Fill)
        .padding(Padding { top: 40.0, ..Padding::ZERO })
        .height(Length::Fill)
        .style(st::bg(st::c().bg))
        .into()
}

fn pref_row<'a>(label: &'static str, ctrl: Element<'a, Msg>) -> Element<'a, Msg> {
    row![text(label).size(12.5).width(Length::Fill), ctrl].align_y(Alignment::Center).into()
}

fn stepper<'a>(value: String, minus: Msg, plus: Msg, reset: Msg, keys: &'static str) -> Element<'a, Msg> {
    row![
        text(keys).size(10.5).color(st::c().faint),
        button(text("−").size(14)).style(st::outline).padding([2, 10]).on_press(minus),
        container(text(value).size(12.5).font(st::MONO)).center_x(64),
        button(text("+").size(14)).style(st::outline).padding([2, 10]).on_press(plus),
        button(text("Réinitialiser").size(11.5)).style(st::ghost).padding([4, 8]).on_press(reset),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

pub(super) fn view_about<'a>() -> Element<'a, Msg> {
    let keys: &[(&str, &str)] = &[
        ("Ctrl+T  /  Ctrl+Maj+T", "Nouvelle session"),
        ("Ctrl+Maj+L", "Terminal local (shell du PC)"),
        ("Ctrl+W  /  Ctrl+Maj+W", "Fermer l'onglet"),
        ("Ctrl+Tab  /  Ctrl+Maj+Tab", "Onglet suivant / précédent"),
        ("Ctrl+Maj+F", "Rechercher dans le terminal"),
        ("Ctrl+F", "Rechercher une session"),
        ("F2", "Renommer (cible)"),
        ("Suppr", "Supprimer la sélection (cible)"),
        ("F5", "Actualiser les deux panneaux"),
        ("Ctrl+A", "Tout sélectionner (dernier panneau cliqué)"),
        ("Ctrl+clic  /  Maj+clic", "Sélection multiple / plage"),
        ("Ctrl + / Ctrl − / Ctrl 0", "Taille de l'interface"),
        ("Échap", "Fermer un menu, une boîte ou une fiche"),
        ("Tab / Maj+Tab", "Champ suivant / précédent"),
        ("Les vôtres", "Commandes favorites : ⚡ en bas à gauche"),
    ];
    let mut list = column![].spacing(6);
    for (k, v) in keys {
        list = list.push(
            row![text(*k).size(12).font(st::MONO).color(st::c().accent).width(230), text(*v).size(12.5)].align_y(Alignment::Center),
        );
    }
    let card = column![
        row![
            container(icon(ic::TERMINAL).size(22).color(st::c().accent)).padding(12).style(st::notice(st::c().accent)),
            column![
                text("Lucarne").size(20).font(st::UI_SEMI),
                text(format!("Version {}", env!("CARGO_PKG_VERSION"))).size(12.5).color(st::c().muted),
            ]
            .spacing(2)
            .width(Length::Fill),
            button(icon(ic::X).size(14)).style(st::ghost).padding(7).on_press(Msg::CloseAbout),
        ]
        .spacing(14)
        .align_y(Alignment::Center),
        text("Terminal SSH et série, et explorateur de fichiers pour cibles embarquées sans SFTP : une seule connexion, BusyBox suffit.")
            .size(12.5)
            .color(st::c().muted),
        st::caption("Raccourcis clavier"),
        list,
        text("Dans le terminal, Ctrl+T, Ctrl+W, Ctrl+F et Suppr restent au shell : utilise alors Ctrl+Maj+T et Ctrl+Maj+W.").size(11).color(st::c().faint),
        st::caption("Composants libres"),
        text("iced · iced_term / Alacritty (MIT) · russh (Apache-2.0) · serialport (MPL-2.0) · rustls, IronRDP (MIT) · Inter, JetBrains Mono (OFL) · Lucide (ISC)").size(11.5).color(st::c().muted),
        row![
            button(row![icon(ic::FOLDER_OPEN).size(13), text("Dossier de configuration").size(12.5)].spacing(6)).style(st::outline).padding([6, 12]).on_press(Msg::OpenConfigDir),
            button(row![icon(ic::REC).size(13), text("Dossier des journaux").size(12.5)].spacing(6)).style(st::outline).padding([6, 12]).on_press(Msg::OpenLogDir),
        ]
        .spacing(8),
    ]
    .spacing(14);
    container(container(card).padding(28).max_width(640).style(st::card))
        .center_x(Length::Fill)
        .padding(Padding { top: 40.0, ..Padding::ZERO })
        .height(Length::Fill)
        .style(st::bg(st::c().bg))
        .into()
}
