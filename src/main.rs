#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Lucarne — terminal SSH + explorateur de fichiers par glisser-déposer,
//! pour des cibles embarquées qui n'ont ni FTP ni SFTP.
//!
//! Une seule connexion SSH (russh) par onglet :
//! - un canal shell avec PTY pour le terminal (widget iced_term) ;
//! - des canaux « exec » invisibles pour l'explorateur de fichiers.
//!
//! Organisation : `app` (état et traitement des messages), `view`
//! (affichage), `style` (thèmes, icônes), `fit` (noms coupés avec « … »).
//! La partie sans interface (SSH, sessions, scripts) est dans la
//! bibliothèque `lucarne`.

mod app;
mod fit;
mod style;
mod view;

use app::App;
use iced::{Size, window};

fn main() -> iced::Result {
    let icon = window::icon::from_file_data(include_bytes!("../assets/icon.png"), None).ok();
    iced::application(App::new, App::update, App::view)
        .title("Lucarne")
        .window(window::Settings { size: Size::new(1400.0, 820.0), icon, exit_on_close_request: false, ..Default::default() })
        .scale_factor(|a: &App| a.store.prefs.ui_scale)
        .subscription(App::subscription)
        .theme(|_: &App| style::theme())
        .font(style::INTER_BYTES)
        .font(style::inter(500))
        .font(style::inter(600))
        .font(style::MONO_BYTES)
        .font(style::MONO_BOLD_BYTES)
        .font(style::MONO_ITALIC_BYTES)
        .font(style::MONO_BOLD_ITALIC_BYTES)
        .font(style::ICONS_BYTES)
        .default_font(style::UI)
        .run()
}
