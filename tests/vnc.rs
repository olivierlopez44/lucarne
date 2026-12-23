//! Tests d'intégration contre un vrai serveur TigerVNC (`Xvnc`), monté par
//! `tests/support/setup_target.sh`. Sans lui, « ignoré », comme dans `ssh.rs`.

use iced::futures::{Stream, StreamExt};
use iced::widget::image::Handle;
use lucarne::vnc::{Event, Input, Params, Problem, Safety, Settings, session};
use std::pin::Pin;
use std::time::Duration;

fn var(k: &str) -> Option<String> {
    let v = std::env::var(k).ok();
    if v.is_none() {
        eprintln!("ignoré : pas de serveur VNC de test (voir tests/support/setup_target.sh)");
    }
    v
}

fn start(port: &str, password: &str, settings: Settings) -> Pin<Box<dyn Stream<Item = Event>>> {
    Box::pin(session(Params { host: "127.0.0.1".into(), port: port.parse().unwrap(), user: String::new(), password: password.into(), settings }))
}

async fn next(s: &mut Pin<Box<dyn Stream<Item = Event>>>) -> Event {
    tokio::time::timeout(Duration::from_secs(20), s.next()).await.expect("rien reçu en 20 s").expect("flux terminé")
}

/// Connecté, première image, puis clavier et souris sans coupure.
async fn works(mut s: Pin<Box<dyn Stream<Item = Event>>>, want: Safety) {
    let Event::Open { safety, input, .. } = next(&mut s).await else { panic!("pas connecté") };
    assert_eq!(safety, want);
    loop {
        match next(&mut s).await {
            Event::Frame(Handle::Rgba { width, height, pixels, .. }) => {
                assert_eq!((width, height, pixels.len()), (640, 400, 640 * 400 * 4));
                break;
            }
            Event::Clipboard(_) => {}
            e => panic!("{e:?}"),
        }
    }
    for i in [Input::Next, Input::Pointer(1, 10, 20), Input::Pointer(0, 10, 20), Input::Key(true, 0x61), Input::Key(false, 0x61), Input::Clipboard("été".into())] {
        input.send(i).unwrap();
    }
    if let Ok(Some(Event::Closed(p))) = tokio::time::timeout(Duration::from_secs(2), s.next()).await {
        panic!("coupé après le clavier et la souris : {p:?}");
    }
}

#[tokio::test]
async fn mot_de_passe_sans_tls() {
    let (Some(port), Some(pw)) = (var("LUCARNE_TEST_VNC"), var("LUCARNE_TEST_VNC_PASSWORD")) else { return };
    let e = next(&mut start(&port, &pw, Settings::default())).await;
    assert!(matches!(e, Event::Closed(Problem::Plain(_))), "demande avant d'envoyer quoi que ce soit : {e:?}");
    let plain = Settings { plain: true, ..Default::default() };
    let e = next(&mut start(&port, "", plain.clone())).await;
    assert!(matches!(e, Event::Closed(Problem::Password(None))), "{e:?}");
    let e = next(&mut start(&port, "faux", plain.clone())).await;
    assert!(matches!(e, Event::Closed(Problem::Password(Some(_)))), "{e:?}");
    works(start(&port, &pw, plain), Safety::Plain).await;
}

#[tokio::test]
async fn mot_de_passe_sous_tls() {
    let (Some(port), Some(pw), Some(cert)) = (var("LUCARNE_TEST_VNC_TLS"), var("LUCARNE_TEST_VNC_PASSWORD"), var("LUCARNE_TEST_VNC_CERT")) else { return };
    let e = next(&mut start(&port, &pw, Settings::default())).await;
    assert!(matches!(&e, Event::Closed(Problem::Certificate { fingerprint, changed: false }) if *fingerprint == cert), "même empreinte qu'openssl : {e:?}");
    let wrong = Settings { plain: true, cert: Some("AA:BB".into()), ..Default::default() };
    let e = next(&mut start(&port, &pw, wrong)).await;
    assert!(matches!(e, Event::Closed(Problem::Certificate { changed: true, .. })), "{e:?}");
    works(start(&port, &pw, Settings { cert: Some(cert), ..Default::default() }), Safety::Tls).await;
}

#[tokio::test]
async fn mot_de_passe_sous_tls_sans_certificat() {
    let (Some(port), Some(pw)) = (var("LUCARNE_TEST_VNC_ANON"), var("LUCARNE_TEST_VNC_PASSWORD")) else { return };
    let e = next(&mut start(&port, &pw, Settings::default())).await;
    assert!(matches!(e, Event::Closed(Problem::Anonymous(_))), "{e:?}");
    let anon = Settings { anon: true, ..Default::default() };
    let e = next(&mut start(&port, "faux", anon.clone())).await;
    assert!(matches!(e, Event::Closed(Problem::Password(Some(_)))), "{e:?}");
    works(start(&port, &pw, anon), Safety::Anonymous).await;
}
