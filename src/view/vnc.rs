//! Onglet VNC ou RDP : barre, questions de connexion, écran distant (dessin, souris, clavier).

use super::*;
use crate::app::{EDGE, VncMsg};
use iced::keyboard::{Event as KeyEvent, Key, Location, Modifiers, key::Code, key::Named, key::Physical};
use iced::widget::canvas::{self, Action, Canvas, Frame, Geometry};
use iced::widget::{Space, button, column, container, image, row, sensor, text, text_input};
use iced::{Point, Rectangle, Renderer, Size, Theme, mouse};
use lucarne::vnc::{Input, Problem, Safety};
use std::collections::HashMap;

pub(super) fn view_vnc(tab: &Tab) -> Element<'_, Msg> {
    let Some(v) = &tab.vnc else { return Space::new().into() };
    let rdp = tab.session.rdp.is_some();
    let open = matches!(tab.files.conn, Conn::VncOpen);
    let on = |m: VncMsg, ok: bool| (open && ok).then_some(Msg::Vnc(m));
    let tool = |ico: char, label: &'static str, tip: &'static str, msg: Option<Msg>| {
        hint(button(row![icon(ico).size(12), text(label).size(11.5)].spacing(6).align_y(Alignment::Center)).style(st::ghost).padding([4, 8]).on_press_maybe(msg), tip)
    };
    let safety = open.then(|| {
        let (ico, label, c, tip) = match v.safety {
            Safety::Tls => (ic::LOCK, "TLS", st::c().success, "Chiffré, certificat reconnu"),
            Safety::Anonymous => (ic::LOCK, "TLS sans certificat", st::c().muted, "Chiffré, mais rien ne prouve l'identité du serveur"),
            Safety::Plain => (ic::ALERT, "non chiffré", st::c().star, "L'écran et ce que tu tapes circulent en clair sur le réseau"),
        };
        hint(row![icon(ico).size(11).color(c), text(label).size(11).color(c)].spacing(4).align_y(Alignment::Center), tip)
    });
    let size = v.shown.as_ref().filter(|_| open).map_or(String::new(), |a| format!("{} × {}", a.size().width, a.size().height));
    let bar = row![
        text(crate::fit::end(if rdp { "RDP" } else if v.name.is_empty() { "VNC" } else { &v.name }, crate::fit::Face::Ui, 11.5, 260.0)).size(11.5).font(st::UI_MEDIUM).color(st::c().muted),
        text(size).size(11).font(st::MONO).color(st::c().faint),
        container(safety).width(Length::Fill),
        tool(ic::CLIP_COPY, "Copier", "Copier sur le PC le presse-papiers de la machine distante", on(VncMsg::Copy, v.clipboard.is_some())),
        tool(ic::PASTE, "Envoyer le presse-papiers", "Donner le presse-papiers du PC à la machine distante, puis y coller avec Ctrl+V", on(VncMsg::Paste, true)),
        tool(ic::KEYBOARD, "Ctrl+Alt+Suppr", "Windows garde ces touches pour lui : ce bouton les envoie", on(VncMsg::CtrlAltDel, true)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let body: Element<Msg> = match &tab.files.conn {
        Conn::Connecting => container(
            column![text("Connexion en cours…").size(13).color(st::c().muted), super::files::cancel_connect()].spacing(12).align_x(Alignment::Center),
        )
        .center(Length::Fill)
        .into(),
        Conn::Failed(e) => question(
            st::c().danger,
            ic::ALERT,
            if matches!(v.problem, Some(Problem::Ended(_))) { "Session terminée" } else { "Connexion impossible" },
            column![text(e.message()).size(12.5), button(text("Réessayer").size(12.5)).style(st::primary).padding([7, 14]).on_press(Msg::ConnectFiles)].spacing(10),
        ),
        Conn::NeedSecret => match &v.problem {
            Some(p) => ask(tab, p),
            None => note("En attente"),
        },
        _ => match &v.shown {
            Some(a) => {
                // Liseré : le clavier va à l'écran distant.
                let edge = st::alpha(st::c().accent, if open && v.focused { 0.6 } else { 0.0 });
                container(Canvas::new(Display { image: a, live: open, focused: v.focused, rdp: v.area.map(|a| a.1) }).width(Length::Fill).height(Length::Fill))
                    .padding(EDGE)
                    .style(move |_| container::Style { border: iced::Border { color: edge, width: 1.0, radius: 3.0.into() }, ..Default::default() })
                    .into()
            }
            None => note("En attente de l'écran…"),
        },
    };
    // RDP : c'est ce PC qui choisit la taille de l'écran distant.
    let body = if rdp { sensor(body).key(tab.id).on_show(|s| Msg::Vnc(VncMsg::Room(tab.id, s))).on_resize(|s| Msg::Vnc(VncMsg::Room(tab.id, s))).into() } else { body };
    let lost = match &tab.files.conn {
        Conn::Lost { attempts, last_error, .. } => Some(
            container(
                row![
                    icon(ic::WIFI_OFF).size(14),
                    column![
                        text("Connexion perdue — reconnexion automatique").size(12.5).font(st::UI_MEDIUM),
                        text(format!("Tentative {attempts} · {last_error}")).size(11).color(st::c().muted),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(text("Maintenant").size(12)).style(st::outline).padding([4, 10]).on_press(Msg::ReconnectNow),
                    button(text("Arrêter").size(12)).style(st::ghost).padding([4, 10]).on_press(Msg::StopReconnect),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .width(Length::Fill)
            .style(st::banner(st::c().star)),
        ),
        _ => None,
    };
    container(column![bar].push(lost).push(body).spacing(8)).padding([8, 12]).width(Length::Fill).height(Length::Fill).style(st::bg(st::c().bg_term)).into()
}

fn note<'a>(t: &'a str) -> Element<'a, Msg> {
    container(text(t).size(13).color(st::c().muted)).center(Length::Fill).into()
}

fn question<'a>(c: Color, ico: char, title: &'a str, body: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    let card = column![row![icon(ico).size(15).color(c), text(title).size(14).font(st::UI_MEDIUM)].spacing(8).align_y(Alignment::Center), body.into()].spacing(10);
    container(container(card).padding(16).max_width(520).style(st::notice(c))).center(Length::Fill).into()
}

fn ask<'a>(tab: &'a Tab, p: &'a Problem) -> Element<'a, Msg> {
    let accept = |label: &'a str, danger: bool| {
        button(text(label).size(12.5)).style(if danger { st::danger_soft } else { st::primary }).padding([7, 14]).on_press(Msg::Vnc(VncMsg::Accept))
    };
    let grey = |t: &'a str| text(t).size(12).color(st::c().muted);
    match p {
        Problem::Password(refused) => {
            let mut col = column![].spacing(10);
            if let Some(why) = refused {
                let why = if why.is_empty() { "Mot de passe refusé.".into() } else { format!("Mot de passe refusé : {why}") };
                col = col.push(text(why).size(12.5).color(st::c().danger));
            }
            col = col
                .push(
                    text_input(if tab.session.rdp.is_some() { "Mot de passe Windows, ou du compte distant" } else { "Mot de passe VNC" }, &tab.files.secret).secure(true).on_input(Msg::Secret).on_submit(Msg::ConnectFiles).size(13).padding([8, 10]).style(st::input),
                )
                .push(button(text("Connecter").size(12.5)).style(st::primary).padding([7, 14]).on_press(Msg::ConnectFiles))
                .push(grey("Il reste en mémoire pour la reconnexion automatique, jamais sur le disque."));
            question(st::c().accent, ic::LOCK, "Mot de passe", col)
        }
        Problem::Certificate { fingerprint, changed } => {
            let (c, ico, title, explain, label) = if *changed {
                (st::c().danger, ic::SHIELD_ALERT, "Le certificat du serveur a changé", "Normal s'il vient d'être régénéré. Sinon, quelqu'un pourrait se faire passer pour ce serveur.", "Accepter le nouveau certificat")
            } else {
                (st::c().accent, ic::SHIELD_CHECK, "Première connexion à ce serveur", "Vérifie l'empreinte de son certificat avant de lui faire confiance. Sur le serveur : openssl x509 -in cert.pem -noout -fingerprint -sha256", "Faire confiance et se connecter")
            };
            let grey_cmd = "Sous Windows, dans PowerShell : (Get-ChildItem 'Cert:\\LocalMachine\\Remote Desktop').GetCertHashString('SHA256')";
            let explain = column![grey(explain)].push((!*changed).then(|| grey(if tab.session.rdp.is_some() { grey_cmd } else { "" }))).spacing(6);
            let print = container(text(fingerprint).size(11.5).font(st::MONO).wrapping(Wrapping::WordOrGlyph)).padding([6, 8]).width(Length::Fill).style(st::field_box);
            question(c, ico, title, column![explain, text(tab.session.address()).size(12).font(st::MONO), print, accept(label, *changed)].spacing(10))
        }
        Problem::Anonymous(why) => question(
            st::c().star,
            ic::SHIELD_ALERT,
            "TLS sans certificat",
            column![grey(why), accept("Se connecter", false), grey("Ce choix est retenu pour cette session.")].spacing(10),
        ),
        Problem::Plain(why) => question(
            st::c().star,
            ic::ALERT,
            "Connexion non chiffrée",
            column![grey(why), accept("Se connecter quand même", true), grey("Ce choix est retenu pour cette session.")].spacing(10),
        ),
        // Les autres passent par `Conn::Failed`.
        Problem::Ended(e) | Problem::Other(e) => note(e),
    }
}

// ---------------------------------------------------------------- écran

struct Display<'a> {
    image: &'a image::Allocation,
    /// Connecté : la souris et le clavier sont envoyés.
    live: bool,
    focused: bool,
    /// RDP : points réels par point de l'interface.
    rdp: Option<f32>,
}

#[derive(Default)]
struct Held {
    buttons: u8,
    at: (u16, u16),
    /// Le caractère peut changer entre l'appui et le relâchement (Maj lâchée avant).
    keys: HashMap<Physical, u32>,
}

/// Place de l'image : entière, centrée, agrandie deux fois au plus.
/// `scale` : une image à la taille de l'écran, à un point près, reste nette.
fn place(image: Size<u32>, bounds: Size, scale: Option<f32>) -> Rectangle {
    let (w, h) = (image.width as f32, image.height as f32);
    let k = (bounds.width / w).min(bounds.height / h).min(2.0);
    let k = scale.map(|s| 1.0 / s).filter(|one| (1.0..1.02).contains(&(k / one))).unwrap_or(k);
    let size = Size::new(w * k, h * k);
    Rectangle::new(Point::new(((bounds.width - size.width) / 2.0).round(), ((bounds.height - size.height) / 2.0).round()), size)
}

/// Point de l'écran distant sous la souris, ramené au bord s'il est dehors.
fn target(image: Size<u32>, r: Rectangle, p: Point) -> (u16, u16) {
    let scale = |v: f32, len: f32, n: u32| (v / len * n as f32).clamp(0.0, (n - 1) as f32) as u16;
    (scale(p.x - r.x, r.width, image.width), scale(p.y - r.y, r.height, image.height))
}

fn send(l: Vec<Input>) -> Option<Action<Msg>> {
    (!l.is_empty()).then(|| Action::publish(Msg::Vnc(VncMsg::Input(l))))
}

impl canvas::Program<Msg> for Display<'_> {
    type State = Held;

    fn update(&self, s: &mut Held, event: &canvas::Event, bounds: Rectangle, cursor: mouse::Cursor) -> Option<Action<Msg>> {
        if !self.live {
            return None;
        }
        let r = place(self.image.size(), bounds.size(), self.rdp);
        let at = cursor.position().map(|p| Point::new(p.x - bounds.x, p.y - bounds.y));
        let inside = cursor.is_over(bounds) && at.is_some_and(|p| r.contains(p));
        let to = at.map(|p| target(self.image.size(), r, p));
        match event {
            canvas::Event::Mouse(m) => {
                let bit = |b: &mouse::Button| match b {
                    mouse::Button::Left => 1,
                    mouse::Button::Middle => 2,
                    mouse::Button::Right => 4,
                    _ => 0,
                };
                match m {
                    mouse::Event::CursorMoved { .. } if inside || s.buttons != 0 => {
                        let to = to?;
                        if to == s.at {
                            return None;
                        }
                        s.at = to;
                        send(vec![Input::Pointer(s.buttons, to.0, to.1)])
                    }
                    mouse::Event::ButtonPressed(b) if inside => {
                        s.at = to?;
                        s.buttons |= bit(b);
                        send(vec![Input::Pointer(s.buttons, s.at.0, s.at.1)]).map(Action::and_capture)
                    }
                    mouse::Event::ButtonPressed(_) if self.focused => Some(Action::publish(Msg::Vnc(VncMsg::Blur))),
                    mouse::Event::ButtonReleased(b) if s.buttons & bit(b) != 0 => {
                        s.at = to.unwrap_or(s.at);
                        s.buttons &= !bit(b);
                        send(vec![Input::Pointer(s.buttons, s.at.0, s.at.1)])
                    }
                    mouse::Event::WheelScrolled { delta } if inside => {
                        let (x, y) = match delta {
                            mouse::ScrollDelta::Lines { x, y } => (*x, *y),
                            mouse::ScrollDelta::Pixels { x, y } => (x / 40.0, y / 40.0),
                        };
                        let (dir, n) = if y.abs() >= x.abs() { (if y > 0.0 { 8 } else { 16 }, y) } else { (if x > 0.0 { 32 } else { 64 }, x) };
                        if n == 0.0 {
                            return None;
                        }
                        let (px, py) = to?;
                        let step = [Input::Pointer(s.buttons | dir, px, py), Input::Pointer(s.buttons, px, py)];
                        send(step.iter().cloned().cycle().take(2 * n.abs().round().clamp(1.0, 5.0) as usize).collect()).map(Action::and_capture)
                    }
                    _ => None,
                }
            }
            canvas::Event::Keyboard(KeyEvent::KeyPressed { key, modified_key, physical_key, location, modifiers, text, .. }) if self.focused => {
                // Ctrl+Tab, Ctrl+Maj+W… restent à Lucarne.
                if crate::app::app_key(key, *modifiers) {
                    return None;
                }
                if self.rdp.is_some() {
                    let code = scancode(*physical_key, modified_key)?;
                    let mut l = vec![];
                    if code == ALT_GR {
                        l.push(Input::Key(false, 0x1d));
                    }
                    l.extend(caps_lock(key, modified_key, *modifiers).map(Input::Caps));
                    l.push(Input::Key(true, code));
                    s.keys.insert(*physical_key, code);
                    return send(l).map(Action::and_capture);
                }
                // AltGr : Windows l'annonce par Ctrl, qui fausserait le caractère.
                if matches!(key, Key::Named(Named::AltGraph)) {
                    return send(vec![Input::Key(false, 0xffe3)]).map(Action::and_capture);
                }
                let syms = keysyms(modified_key, *location, text.as_deref());
                match syms.as_slice() {
                    [] => None,
                    [k] => {
                        s.keys.insert(*physical_key, *k);
                        send(vec![Input::Key(true, *k)])
                    }
                    many => send(many.iter().flat_map(|k| [Input::Key(true, *k), Input::Key(false, *k)]).collect()),
                }
                .map(Action::and_capture)
            }
            // Même sans le clavier : une touche enfoncée avant doit être relâchée.
            canvas::Event::Keyboard(KeyEvent::KeyReleased { physical_key, .. }) => send(s.keys.remove(physical_key).map(|k| Input::Key(false, k)).into_iter().collect()),
            canvas::Event::Window(iced::window::Event::Unfocused) => {
                *s = Held { at: s.at, ..Held::default() };
                Some(Action::publish(Msg::Vnc(VncMsg::Release)))
            }
            _ => None,
        }
    }

    fn draw(&self, _: &Held, renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut f = Frame::new(renderer, bounds.size());
        let r = place(self.image.size(), bounds.size(), self.rdp);
        f.draw_image(r, canvas::Image::new(self.image.handle().clone()).snap(true));
        vec![f.into_geometry()]
    }
}

const ALT_GR: u32 = 0xe038;

/// Code clavier PC d'une touche (jeu 1), attendu par RDP. Le serveur en tire
/// le caractère, d'après la disposition annoncée à la connexion.
fn scancode(key: Physical, modified: &Key) -> Option<u32> {
    use Code::*;
    // De 0x01 à 0x53, dans l'ordre.
    const MAIN: [Code; 0x53] = [
        Escape, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0, Minus, Equal, Backspace, Tab,
        KeyQ, KeyW, KeyE, KeyR, KeyT, KeyY, KeyU, KeyI, KeyO, KeyP, BracketLeft, BracketRight, Enter, ControlLeft,
        KeyA, KeyS, KeyD, KeyF, KeyG, KeyH, KeyJ, KeyK, KeyL, Semicolon, Quote, Backquote, ShiftLeft, Backslash,
        KeyZ, KeyX, KeyC, KeyV, KeyB, KeyN, KeyM, Comma, Period, Slash, ShiftRight, NumpadMultiply, AltLeft, Space, CapsLock,
        F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, NumLock, ScrollLock,
        Numpad7, Numpad8, Numpad9, NumpadSubtract, Numpad4, Numpad5, Numpad6, NumpadAdd, Numpad1, Numpad2, Numpad3, Numpad0, NumpadDecimal,
    ];
    let Physical::Code(c) = key else { return None };
    Some(match c {
        // Verr Num est toujours actif là-bas ; sans lui ici, le pavé donne les flèches à part.
        NumLock => return None,
        IntlBackslash => 0x56,
        F11 => 0x57,
        F12 => 0x58,
        KanaMode => 0x70,
        IntlRo => 0x73,
        Convert => 0x79,
        NonConvert => 0x7b,
        IntlYen => 0x7d,
        NumpadEnter => 0xe01c,
        ControlRight => 0xe01d,
        NumpadDivide => 0xe035,
        PrintScreen => 0xe037,
        AltRight => ALT_GR,
        Home => 0xe047,
        ArrowUp => 0xe048,
        PageUp => 0xe049,
        ArrowLeft => 0xe04b,
        ArrowRight => 0xe04d,
        End => 0xe04f,
        ArrowDown => 0xe050,
        PageDown => 0xe051,
        Insert => 0xe052,
        Delete => 0xe053,
        SuperLeft => 0xe05b,
        SuperRight => 0xe05c,
        ContextMenu => 0xe05d,
        c => {
            let n = MAIN.iter().position(|m| *m == c)? as u32 + 1;
            let arrow = matches!(modified, Key::Named(_)) && matches!(c, Numpad0 | Numpad1 | Numpad2 | Numpad3 | Numpad4 | Numpad6 | Numpad7 | Numpad8 | Numpad9 | NumpadDecimal);
            if arrow { 0xe000 | n } else { n }
        }
    })
}

/// État de Verr Maj, déduit du caractère tapé : la touche a pu servir dans une autre fenêtre.
fn caps_lock(key: &Key, modified: &Key, m: Modifiers) -> Option<bool> {
    let (Key::Character(plain), Key::Character(typed)) = (key, modified) else { return None };
    if m.control() || m.alt() || m.logo() {
        return None;
    }
    let on = (plain != typed) != m.shift();
    // Un chiffre inchangé ne dit rien : Verr Maj n'agit pas sur lui partout.
    (on || plain.chars().all(char::is_alphabetic)).then_some(on)
}

/// Keysyms X11 d'une touche. Plusieurs quand une touche morte donne deux caractères.
fn keysyms(key: &Key, location: Location, text: Option<&str>) -> Vec<u32> {
    let chars = |t: &str| -> Vec<u32> {
        // Latin-1 : même numéro ; le reste : Unicode décalé.
        t.chars().map(|c| match c as u32 { n @ (0x20..=0x7e | 0xa0..=0xff) => n, n => 0x0100_0000 | n }).collect()
    };
    if let Some(t) = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
        return chars(t);
    }
    let right = location == Location::Right;
    let k = match key {
        Key::Character(c) => return chars(c),
        Key::Named(n) => match n {
            Named::Space => 0x20,
            Named::Backspace => 0xff08,
            Named::Tab => 0xff09,
            Named::Enter => 0xff0d,
            Named::Pause => 0xff13,
            Named::ScrollLock => 0xff14,
            Named::Escape => 0xff1b,
            Named::Home => 0xff50,
            Named::ArrowLeft => 0xff51,
            Named::ArrowUp => 0xff52,
            Named::ArrowRight => 0xff53,
            Named::ArrowDown => 0xff54,
            Named::PageUp => 0xff55,
            Named::PageDown => 0xff56,
            Named::End => 0xff57,
            Named::PrintScreen => 0xff61,
            Named::Insert => 0xff63,
            Named::ContextMenu => 0xff67,
            Named::Shift => 0xffe1 + right as u32,
            Named::Control => 0xffe3 + right as u32,
            Named::Alt => 0xffe9 + right as u32,
            Named::Super => 0xffeb + right as u32,
            Named::Delete => 0xffff,
            n => match crate::app::F_KEYS.iter().position(|f| f == n) {
                Some(i) => 0xffbe + i as u32,
                None => return vec![],
            },
        },
        Key::Unidentified => return vec![],
    };
    vec![k]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_entiere_et_souris_au_bon_endroit() {
        let (img, bounds) = (Size::new(800, 480), Size::new(400.0, 400.0));
        let r = place(img, bounds, None);
        assert_eq!(r, Rectangle::new(Point::new(0.0, 80.0), Size::new(400.0, 240.0)));
        assert_eq!(target(img, r, Point::new(200.0, 200.0)), (400, 240));
        assert_eq!(target(img, r, Point::new(-50.0, 900.0)), (0, 479), "glissé hors de l'écran");
        assert_eq!(place(Size::new(100, 100), Size::new(900.0, 900.0), None).width, 200.0, "petit écran : deux fois au plus");
    }

    #[test]
    fn souris_et_clavier_envoyes() {
        use canvas::{Event, Program};
        let handle = image::Handle::from_rgba(100, 50, vec![0; 100 * 50 * 4]);
        // Sûr : rien n'est dessiné.
        let img = unsafe { iced::advanced::image::allocate(&handle, Size::new(100, 50)) };
        let bounds = Rectangle::new(Point::new(10.0, 10.0), Size::new(200.0, 200.0)); // image en (0, 50), 200 × 100
        let mut s = Held::default();
        let mut go = |focused: bool, e: Event, x: f32, y: f32| {
            let (msg, _, status) = Display { image: &img, live: true, focused, rdp: None }.update(&mut s, &e, bounds, mouse::Cursor::Available(Point::new(x, y)))?.into_inner();
            Some((msg, status == iced::event::Status::Captured))
        };
        let sent = |r: Option<(Option<Msg>, bool)>| match r {
            Some((Some(Msg::Vnc(VncMsg::Input(l))), captured)) => (l, captured),
            r => panic!("{r:?}"),
        };
        let left = mouse::Button::Left;
        let moved = || Event::Mouse(mouse::Event::CursorMoved { position: Point::ORIGIN });
        assert_eq!(sent(go(true, moved(), 110.0, 110.0)).0, [Input::Pointer(0, 50, 25)]);
        assert!(go(true, moved(), 110.0, 110.0).is_none(), "même point");
        assert!(go(true, moved(), 110.0, 20.0).is_none(), "bande vide au-dessus de l'image");
        assert_eq!(sent(go(false, Event::Mouse(mouse::Event::ButtonPressed(left)), 110.0, 110.0)), (vec![Input::Pointer(1, 50, 25)], true));
        assert_eq!(sent(go(true, moved(), 900.0, 110.0)).0, [Input::Pointer(1, 99, 25)], "glissé jusqu'au bord");
        assert_eq!(sent(go(true, Event::Mouse(mouse::Event::ButtonReleased(left)), 900.0, 110.0)).0, [Input::Pointer(0, 99, 25)]);
        let wheel = Event::Mouse(mouse::Event::WheelScrolled { delta: mouse::ScrollDelta::Lines { x: 0.0, y: -2.0 } });
        let notch = [Input::Pointer(16, 50, 25), Input::Pointer(0, 50, 25)];
        assert_eq!(sent(go(true, wheel, 110.0, 110.0)).0, [notch.clone(), notch].concat());
        let blur = go(true, Event::Mouse(mouse::Event::ButtonPressed(left)), 5.0, 5.0);
        assert!(matches!(blur, Some((Some(Msg::Vnc(VncMsg::Blur)), false))), "clic ailleurs");

        let code = Physical::Code(iced::keyboard::key::Code::KeyA);
        let press = |c: &str, modifiers| {
            let key = Key::Character(c.into());
            Event::Keyboard(KeyEvent::KeyPressed { modified_key: key.clone(), key, physical_key: code, location: Location::Standard, modifiers, text: Some(c.into()), repeat: false })
        };
        let none = iced::keyboard::Modifiers::empty();
        let ctrl_shift = iced::keyboard::Modifiers::CTRL | iced::keyboard::Modifiers::SHIFT;
        assert!(go(false, press("a", none), 0.0, 0.0).is_none(), "clavier pas donné à l'écran");
        assert!(go(true, press("w", ctrl_shift), 0.0, 0.0).is_none(), "raccourci de l'appli");
        assert_eq!(sent(go(true, press("A", none), 0.0, 0.0)), (vec![Input::Key(true, 0x41)], true));
        // Maj relâchée avant : c'est bien « A » qui est relâché.
        let key = Key::Character("a".into());
        let up = Event::Keyboard(KeyEvent::KeyReleased { modified_key: key.clone(), key, physical_key: code, location: Location::Standard, modifiers: none });
        assert_eq!(sent(go(false, up, 0.0, 0.0)).0, [Input::Key(false, 0x41)]);
    }

    #[test]
    fn image_nette_en_rdp() {
        // Écran à 125 % : 1000 points demandés pour 801 × 1,25 = 1001 disponibles.
        let r = place(Size::new(1000, 750), Size::new(801.0, 600.5), Some(1.25));
        assert_eq!((r.width, r.height), (800.0, 600.0));
        assert!(place(Size::new(800, 600), Size::new(1000.0, 1000.0), Some(1.0)).width > 990.0, "serveur qui garde sa taille : agrandie");
    }

    #[test]
    fn codes_clavier_rdp() {
        let c = |s: &str| Key::Character(s.into());
        let code = |k, m: Key| scancode(Physical::Code(k), &m);
        assert_eq!(code(Code::Escape, Key::Named(Named::Escape)), Some(0x01));
        assert_eq!(code(Code::KeyQ, c("a")), Some(0x10), "AZERTY : la place de la touche, pas la lettre");
        assert_eq!(code(Code::Enter, Key::Named(Named::Enter)), Some(0x1c));
        assert_eq!(code(Code::KeyA, c("q")), Some(0x1e));
        assert_eq!(code(Code::KeyZ, c("w")), Some(0x2c));
        assert_eq!(code(Code::Space, Key::Named(Named::Space)), Some(0x39));
        assert_eq!(code(Code::CapsLock, Key::Named(Named::CapsLock)), Some(0x3a));
        assert_eq!(code(Code::F10, Key::Named(Named::F10)), Some(0x44));
        assert_eq!(code(Code::NumpadDecimal, c(".")), Some(0x53));
        assert_eq!((code(Code::Numpad7, c("7")), code(Code::Numpad7, Key::Named(Named::Home))), (Some(0x47), Some(0xe047)), "Verr Num ici");
        assert_eq!(code(Code::NumpadEnter, Key::Named(Named::Enter)), Some(0xe01c));
        assert_eq!((code(Code::NumLock, Key::Named(Named::NumLock)), code(Code::Pause, Key::Named(Named::Pause))), (None, None));

        let (none, shift) = (Modifiers::empty(), Modifiers::SHIFT);
        assert_eq!((caps_lock(&c("a"), &c("a"), none), caps_lock(&c("a"), &c("A"), shift)), (Some(false), Some(false)));
        assert_eq!((caps_lock(&c("a"), &c("A"), none), caps_lock(&c("a"), &c("a"), shift)), (Some(true), Some(true)));
        assert_eq!((caps_lock(&c("&"), &c("1"), none), caps_lock(&c("1"), &c("1"), none)), (Some(true), None));
        assert_eq!(caps_lock(&c("c"), &c("c"), Modifiers::CTRL), None);
    }

    #[test]
    fn altgr_en_rdp() {
        use canvas::Program;
        let handle = image::Handle::from_rgba(100, 50, vec![0; 100 * 50 * 4]);
        // Sûr : rien n'est dessiné.
        let img = unsafe { iced::advanced::image::allocate(&handle, Size::new(100, 50)) };
        let key = Key::Named(Named::AltGraph);
        let e = canvas::Event::Keyboard(KeyEvent::KeyPressed {
            modified_key: key.clone(),
            key,
            physical_key: Physical::Code(Code::AltRight),
            location: Location::Right,
            modifiers: Modifiers::CTRL | Modifiers::ALT,
            text: None,
            repeat: false,
        });
        let d = Display { image: &img, live: true, focused: true, rdp: Some(1.0) };
        let msg = d.update(&mut Held::default(), &e, Rectangle::with_size(Size::new(100.0, 50.0)), mouse::Cursor::Unavailable).unwrap().into_inner().0;
        let Some(Msg::Vnc(VncMsg::Input(l))) = msg else { panic!("{msg:?}") };
        assert_eq!(l, [Input::Key(false, 0x1d), Input::Key(true, 0xe038)], "sans le Ctrl que Windows ajoute");
    }

    #[test]
    fn touches() {
        let c = |s: &str| Key::Character(s.into());
        let std = Location::Standard;
        assert_eq!(keysyms(&c("a"), std, Some("a")), [0x61]);
        assert_eq!(keysyms(&c("c"), std, Some("\u{3}")), [0x63], "Ctrl+C : la lettre, Ctrl est envoyé à part");
        assert_eq!(keysyms(&c("é"), std, Some("é")), [0xe9]);
        assert_eq!(keysyms(&c("€"), std, Some("€")), [0x0100_20ac]);
        assert_eq!(keysyms(&c("e"), std, Some("ê")), [0xea], "touche morte composée");
        assert_eq!(keysyms(&Key::Named(Named::Enter), std, Some("\r")), [0xff0d]);
        assert_eq!(keysyms(&Key::Named(Named::Shift), Location::Right, None), [0xffe2]);
        assert_eq!(keysyms(&Key::Named(Named::F12), std, None), [0xffc9]);
        assert_eq!(keysyms(&Key::Named(Named::Home), Location::Numpad, None), [0xff50], "pavé sans Verr Num");
        assert!(keysyms(&Key::Unidentified, std, None).is_empty());
    }
}
