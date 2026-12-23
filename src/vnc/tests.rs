use super::decode::*;
use super::*;
use flate2::{Compress, Compression, FlushCompress};
use iced::futures::StreamExt;
use tokio::io::DuplexStream;
use tokio::net::TcpListener;

const CERT: &[u8] = include_bytes!("../../tests/support/vnc/cert.pem");
const KEY: &[u8] = include_bytes!("../../tests/support/vnc/cle.pem");
/// Donnée par `openssl x509 -fingerprint -sha256`.
const FINGERPRINT: &str = "1A:90:3F:20:D6:C5:01:E2:66:EA:22:E2:BC:C1:CF:49:FB:46:B7:6E:4E:09:99:87:08:83:2F:2A:A8:BA:67:DB";

const A: [u8; 3] = [200, 40, 90];
const B: [u8; 3] = [10, 20, 30];

#[test]
fn defi_du_mot_de_passe() {
    // Calculé à part avec `openssl enc -des-ecb`.
    let hex = |b: [u8; 16]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let challenge = std::array::from_fn(|i| i as u8);
    assert_eq!(hex(answer("cible", challenge)), "89db94ddfcdab25e8c8aea8ddbbaec36");
    assert_eq!(hex(answer("motdepasse-long", challenge)), "d8326a211830d377a1e5c8b406bc9eea", "8 octets utiles");
}

// ---------------------------------------------------------------- images

fn rect(x: u16, y: u16, w: u16, h: u16, encoding: i32, data: &[u8]) -> Vec<u8> {
    let mut v: Vec<u8> = [x, y, w, h].iter().flat_map(|n| n.to_be_bytes()).collect();
    v.extend(encoding.to_be_bytes());
    v.extend(data);
    v
}

async fn play(s: &mut Screen, rects: &[Vec<u8>]) -> Result<Changed, Problem> {
    let mut v = (rects.len() as u16).to_be_bytes().to_vec();
    v.extend(rects.concat());
    s.update(&mut v.as_slice()).await
}

fn deflate(z: &mut Compress, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 2 + 1024);
    z.compress_vec(data, &mut out, FlushCompress::Sync).unwrap();
    out
}

fn zlib() -> Compress {
    Compress::new(Compression::default(), true)
}

fn sized(b: Vec<u8>) -> Vec<u8> {
    [(b.len() as u32).to_be_bytes().to_vec(), b].concat()
}

fn px(s: &Screen, x: usize, y: usize) -> [u8; 3] {
    let Handle::Rgba { width, pixels, .. } = s.image() else { panic!() };
    let i = (y * width as usize + x) * 4;
    assert_eq!(pixels[i + 3], 255, "toujours opaque");
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

fn four(c: [u8; 3]) -> [u8; 4] {
    [c[0], c[1], c[2], 0]
}

#[tokio::test]
async fn brut_copie_et_taille() {
    let mut s = Screen::new(4, 4).unwrap();
    let raw: Vec<u8> = [A, B].iter().flat_map(|c| four(*c)).collect();
    // Copie vers le bas qui se recouvre : lignes 0-2 vers 1-3.
    let lines: Vec<u8> = (0..4u8).flat_map(|y| [y, y, y, 0].repeat(4)).collect();
    play(&mut s, &[rect(0, 0, 4, 4, RAW, &lines), rect(0, 1, 4, 3, COPY_RECT, &[0, 0, 0, 0]), rect(1, 0, 2, 1, RAW, &raw)]).await.unwrap();
    assert_eq!((px(&s, 1, 0), px(&s, 2, 0)), (A, B));
    assert_eq!((px(&s, 0, 1), px(&s, 0, 2), px(&s, 0, 3)), ([0; 3], [1; 3], [2; 3]));

    let c = play(&mut s, &[rect(0, 0, 8, 2, DESKTOP_SIZE, &[])]).await.unwrap();
    assert!(c.resized && !c.drawn);
    assert_eq!(s.size(), (8, 2));
    for bad in [rect(7, 0, 2, 1, RAW, &[0; 8]), rect(0, 0, 8, 1, COPY_RECT, &[0, 1, 0, 0]), rect(0, 0, 0, 5, DESKTOP_SIZE, &[]), rect(0, 0, 65535, 65535, DESKTOP_SIZE, &[])] {
        assert!(play(&mut s, &[bad]).await.is_err());
    }
}

#[tokio::test]
async fn hextile() {
    let mut s = Screen::new(20, 16).unwrap();
    // Carreau 16×16 : fond A, un rectangle B de 2×3 en (4,5), un coloré en (0,0).
    let mut d = vec![2 | 4 | 8];
    d.extend(four(A));
    d.extend(four(B));
    d.extend([1, 0x45, 0x12]);
    // Carreau 4×16 : garde le fond, un point d'une couleur donnée.
    d.extend([8 | 16, 1]);
    d.extend(four([1, 2, 3]));
    d.extend([0x3f, 0x00]);
    play(&mut s, &[rect(0, 0, 20, 16, HEXTILE, &d)]).await.unwrap();
    assert_eq!((px(&s, 0, 0), px(&s, 4, 5), px(&s, 5, 7), px(&s, 6, 5), px(&s, 4, 8)), (A, B, B, A, A));
    assert_eq!((px(&s, 16, 0), px(&s, 19, 15)), (A, [1, 2, 3]));
}

#[tokio::test]
async fn zlib_garde_son_flux() {
    let mut s = Screen::new(2, 2).unwrap();
    let mut z = zlib();
    for c in [A, B] {
        let d = sized(deflate(&mut z, &four(c).repeat(4)));
        play(&mut s, &[rect(0, 0, 2, 2, ZLIB, &d)]).await.unwrap();
        assert_eq!((px(&s, 0, 0), px(&s, 1, 1)), (c, c));
    }
}

#[tokio::test]
async fn zrle_tous_les_carreaux() {
    let mut s = Screen::new(70, 3).unwrap();
    let mut z = zlib();
    let mut send = |tiles: Vec<u8>| rect(0, 0, 70, 3, ZRLE, &sized(deflate(&mut z, &tiles)));
    let solid = [&[1u8][..], &B].concat();

    // Brut, puis palette de 2 (1 bit par point, lignes complétées à l'octet).
    let raw = [&[0u8][..], &A.repeat(64 * 3)].concat();
    let two = [&[2u8][..], &A, &B, &[0b0100_0000, 0, 0b0000_0100]].concat();
    play(&mut s, &[send([raw, two].concat())]).await.unwrap();
    assert_eq!((px(&s, 0, 0), px(&s, 64, 0), px(&s, 65, 0), px(&s, 69, 2), px(&s, 68, 2)), (A, A, B, B, A));

    // Suites : 192 points en une fois (1 + 191), puis palette + suites.
    let run = [&[128u8][..], &A, &[191]].concat();
    let pal = [&[130u8][..], &B, &A, &[0, 1, 129, 15]].concat();
    play(&mut s, &[send([run, pal].concat())]).await.unwrap();
    assert_eq!((px(&s, 63, 2), px(&s, 64, 0), px(&s, 65, 0), px(&s, 69, 2)), (A, B, A, A));

    // 5 couleurs : 4 bits par point.
    let five = [&[5u8][..], &A, &A, &A, &A, &B, &[0x40, 0, 0], &[0, 0, 0], &[0, 0, 0x04]].concat();
    play(&mut s, &[send([solid.clone(), five].concat())]).await.unwrap();
    assert_eq!((px(&s, 0, 0), px(&s, 64, 0), px(&s, 65, 0), px(&s, 69, 2)), (B, B, A, B));

    // Suite trop longue, couleur hors palette, carreau manquant.
    for bad in [[&[128u8][..], &A, &[192]].concat(), [&[130u8][..], &A, &A, &[2]].concat(), solid] {
        assert!(play(&mut s, &[send(bad)]).await.is_err());
    }
}

#[tokio::test]
async fn tight() {
    let mut s = Screen::new(24, 16).unwrap();
    let mut z = zlib();
    let short = |n: usize| if n < 128 { vec![n as u8] } else { vec![n as u8 | 128, (n >> 7) as u8] };
    let mut packed = |d: Vec<u8>| {
        let c = deflate(&mut z, &d);
        [short(c.len()), c].concat()
    };
    let fill = rect(0, 0, 24, 16, TIGHT, &[&[0x80][..], &B].concat());
    let copy = rect(0, 0, 8, 2, TIGHT, &[vec![0x00], packed(A.repeat(16))].concat());
    // Deux couleurs, trop court pour être compressé ; puis trois, compressé.
    let two = rect(0, 2, 8, 1, TIGHT, &[&[0x40, 1, 1][..], &A, &B, &[0b0100_0000]].concat());
    let three = rect(0, 3, 12, 1, TIGHT, &[[&[0x40, 1, 2][..], &A, &B, &[7, 7, 7]].concat(), packed(vec![2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1])].concat());
    // Dégradé : seul le premier point porte la couleur, les autres sont prédits.
    let slope = rect(0, 4, 2, 2, TIGHT, &[vec![0x40, 2], packed([&A[..], &[0; 9]].concat())].concat());
    play(&mut s, &[fill, copy, two, three, slope]).await.unwrap();
    assert_eq!((px(&s, 23, 15), px(&s, 7, 1), px(&s, 0, 2), px(&s, 1, 2)), (B, A, A, B));
    assert_eq!((px(&s, 0, 3), px(&s, 1, 3), px(&s, 2, 3), px(&s, 11, 3)), ([7; 3], B, A, B));
    assert_eq!((px(&s, 0, 4), px(&s, 1, 4), px(&s, 0, 5), px(&s, 1, 5)), (A, A, A, A));

    // JPEG, comme `vnc-eglfs` ; refusé si ses dimensions ne sont pas celles annoncées.
    let jpg = include_bytes!("../../tests/support/vnc/image.jpg");
    let data = [&[0x90][..], &short(jpg.len()), jpg].concat();
    play(&mut s, &[rect(0, 0, 24, 16, TIGHT, &data)]).await.unwrap();
    for (got, want) in px(&s, 12, 8).into_iter().zip(A) {
        assert!(got.abs_diff(want) < 6, "{got} au lieu de {want}");
    }
    assert!(play(&mut s, &[rect(0, 0, 23, 16, TIGHT, &data)]).await.is_err());
}

/// Un serveur hostile ou défaillant donne une erreur, jamais un plantage.
#[tokio::test]
async fn donnees_quelconques() {
    let mut seed = 1u32;
    let mut rnd = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as u8
    };
    for i in 0..4000 {
        let mut s = Screen::new(40, 40).unwrap();
        let encoding = [RAW, COPY_RECT, HEXTILE, ZLIB, TIGHT, ZRLE][i % 6];
        let mut d: Vec<u8> = (0..300).map(|_| rnd()).collect();
        // Une fois sur deux, compression valable et contenu quelconque.
        if i / 6 % 2 == 0 && [ZLIB, ZRLE].contains(&encoding) {
            d = sized(deflate(&mut zlib(), &d));
        }
        let _ = play(&mut s, &[rect(0, 0, 40, 40, encoding, &d), rect(rnd() as u16 % 50, 0, rnd() as u16 % 50, 9, encoding, &d)]).await;
    }
}

// ---------------------------------------------------------------- connexion

#[derive(Clone, Copy)]
struct Server {
    minor: u8,
    types: &'static [u8],
    vencrypt: &'static [u32],
}

const PASSWORD: &str = "cible";

/// Sert un client : vraie négociation, puis une image unie et les entrées reçues.
async fn serve(l: &TcpListener, conf: Server) -> std::io::Result<Vec<u8>> {
    let mut io: Box<dyn Io> = Box::new(l.accept().await?.0);
    io.write_all(format!("RFB 003.00{}\n", conf.minor).as_bytes()).await?;
    io.read_exact(&mut [0; 12]).await?;
    let mut auth = conf.types[0];
    if conf.minor == 3 {
        io.write_u32(auth as u32).await?;
    } else {
        io.write_all(&[&[conf.types.len() as u8], conf.types].concat()).await?;
        auth = io.read_u8().await?;
    }
    if auth == VENCRYPT {
        io.write_all(&[0, 2]).await?;
        io.read_u16().await?;
        io.write_all(&[0, conf.vencrypt.len() as u8]).await?;
        for t in conf.vencrypt {
            io.write_u32(*t).await?;
        }
        let kind = io.read_u32().await?;
        io.write_u8(1).await?;
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
        #[allow(deprecated)]
        let ring = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ServerConfig::builder_with_provider(ring)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from_pem_slice(CERT).unwrap()], PrivateKeyDer::from_pem_slice(KEY).unwrap())
            .unwrap();
        io = Box::new(tokio_rustls::TlsAcceptor::from(Arc::new(tls)).accept(io).await?);
        if kind == X509_PLAIN {
            let mut b = vec![0; 8 + 5 + 5];
            io.read_exact(&mut b).await?;
            assert_eq!(b, [&[0, 0, 0, 5, 0, 0, 0, 5][..], b"admincible"].concat());
            io.write_u32(0).await?;
        }
        auth = if kind == X509_VNC { VNC_AUTH } else { 0 };
    }
    if auth == VNC_AUTH {
        let challenge = [7; 16];
        io.write_all(&challenge).await?;
        let mut got = [0; 16];
        io.read_exact(&mut got).await?;
        if got != answer(PASSWORD, challenge) {
            io.write_u32(1).await?;
            io.write_u32(3).await?;
            io.write_all(b"non").await?;
            return Ok(vec![]);
        }
        io.write_u32(0).await?;
    }
    io.read_u8().await?;
    let init = [&[0, 2, 0, 1][..], &[0; 16], &[0, 0, 0, 5], b"\xc9cran"].concat();
    io.write_all(&init).await?;
    // Format, encodages, première demande.
    let mut head = vec![0; 20 + 4 + ENCODINGS.len() * 4 + 10];
    io.read_exact(&mut head).await?;
    assert_eq!(head[head.len() - 10..], [3, 0, 0, 0, 0, 0, 0, 2, 0, 1], "tout l'écran, non incrémental");
    let image = [&[0, 0, 0, 1][..], &rect(0, 0, 2, 1, RAW, &[four(A), four(B)].concat()), &[3, 0, 0, 0, 0, 0, 0, 2], b"ok"].concat();
    io.write_all(&image).await?;
    let mut rest = vec![];
    let _ = tokio::time::timeout(Duration::from_millis(300), io.read_to_end(&mut rest)).await;
    Ok(rest)
}

async fn first(conf: Server, change: impl Fn(&mut Params)) -> Event {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut p = Params { host: "127.0.0.1".into(), port: l.local_addr().unwrap().port(), user: String::new(), password: PASSWORD.into(), settings: Settings::default() };
    change(&mut p);
    let mut s = Box::pin(session(p));
    let server = async {
        loop {
            let _ = serve(&l, conf).await;
        }
    };
    tokio::select! {
        e = s.next() => e.unwrap(),
        () = server => unreachable!(),
    }
}

fn problem(e: Event) -> Problem {
    match e {
        Event::Closed(p) => p,
        e => panic!("refus attendu : {e:?}"),
    }
}

fn opened(e: Event) -> bool {
    safety(e) != Safety::Plain
}

fn safety(e: Event) -> Safety {
    match e {
        Event::Open { name, safety, .. } => {
            assert_eq!(name, "Écran");
            safety
        }
        e => panic!("ouverture attendue : {e:?}"),
    }
}

#[tokio::test]
async fn sans_tls_seulement_si_accepte() {
    for minor in [3, 7, 8] {
        let conf = Server { minor, types: &[VNC_AUTH], vencrypt: &[] };
        assert!(matches!(problem(first(conf, |_| ()).await), Problem::Plain(_)), "rien n'est envoyé sans accord");
        assert!(!opened(first(conf, |p| p.settings.plain = true).await));
        assert_eq!(problem(first(conf, |p| (p.settings.plain, p.password) = (true, String::new())).await), Problem::Password(None));
        let Problem::Password(Some(why)) = problem(first(conf, |p| (p.settings.plain, p.password) = (true, "faux".into())).await) else { panic!() };
        assert_eq!(why, if minor == 8 { "non" } else { "" });
        let open = Server { types: &[NONE], ..conf };
        if minor != 8 {
            assert!(!opened(first(open, |p| (p.settings.plain, p.password) = (true, String::new())).await));
        }
    }
}

#[tokio::test]
async fn tls_avec_certificat_retenu() {
    let conf = Server { minor: 8, types: &[VNC_AUTH, VENCRYPT], vencrypt: &[258, X509_VNC] };
    let unknown = Problem::Certificate { fingerprint: FINGERPRINT.into(), changed: false };
    assert_eq!(problem(first(conf, |_| ()).await), unknown, "avant tout mot de passe");
    assert_eq!(problem(first(conf, |p| p.settings.plain = true).await), unknown, "TLS préféré même si le clair est accepté");
    let good = |p: &mut Params| p.settings.cert = Some(FINGERPRINT.into());
    assert!(opened(first(conf, good).await));
    assert_eq!(problem(first(conf, |p| (p.settings.cert, p.password) = (Some(FINGERPRINT.into()), "faux".into())).await), Problem::Password(Some("non".into())));
    let changed = problem(first(conf, |p| p.settings.cert = Some("00".into())).await);
    assert_eq!(changed, Problem::Certificate { fingerprint: FINGERPRINT.into(), changed: true });
    let named = Server { vencrypt: &[X509_VNC, X509_PLAIN], ..conf };
    assert!(opened(first(named, |p| (p.settings.cert, p.user) = (Some(FINGERPRINT.into()), "admin".into())).await));
}

#[tokio::test]
async fn pas_de_retour_en_clair_en_silence() {
    // Le serveur ne propose plus TLS alors qu'un certificat est connu.
    let conf = Server { minor: 8, types: &[VNC_AUTH], vencrypt: &[] };
    let p = problem(first(conf, |p| p.settings = Settings { plain: true, anon: true, cert: Some(FINGERPRINT.into()) }).await);
    assert!(matches!(p, Problem::Plain(m) if m.contains("jusqu'ici")));
    // TLS sans certificat : à accepter, et plus jamais en silence si un certificat est connu.
    let conf = Server { types: &[VENCRYPT, VNC_AUTH], vencrypt: &[TLS_VNC], ..conf };
    assert!(matches!(problem(first(conf, |_| ()).await), Problem::Anonymous(_)));
    let p = problem(first(conf, |p| p.settings = Settings { plain: true, anon: true, cert: Some(FINGERPRINT.into()) }).await);
    assert!(matches!(p, Problem::Anonymous(m) if m.contains("jusqu'ici")));
    // L'accord pour ce mode ne vaut pas pour le clair.
    let conf = Server { types: &[VNC_AUTH], ..conf };
    assert!(matches!(problem(first(conf, |p| p.settings.anon = true).await), Problem::Plain(_)));
}

/// Contre le vrai OpenSSL (`s_server -rev` renvoie chaque ligne à l'envers).
#[tokio::test]
async fn tls_sans_certificat_contre_openssl() {
    use tokio::io::AsyncBufReadExt;
    if std::process::Command::new("openssl").arg("version").output().is_err() {
        return eprintln!("ignoré : openssl absent");
    }
    for cipher in ["ADH-AES256-GCM-SHA384", "ADH-AES128-GCM-SHA256", "AECDH-AES256-SHA", "AECDH-AES128-SHA", "ADH-AES256-SHA", "ADH-AES128-SHA", "aNULL"] {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut server = tokio::process::Command::new("openssl")
            .args(["s_server", "-accept", &format!("127.0.0.1:{port}"), "-nocert", "-tls1_2", "-rev", "-quiet", "-cipher", &format!("{cipher}:@SECLEVEL=0")])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut tries = 0;
        let tcp = loop {
            match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                Ok(s) => break s,
                Err(e) if tries == 100 => panic!("{cipher} : {e}"),
                Err(_) => tries += 1,
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let mut io = BufReader::new(anon::connect(Box::new(tcp)).await.unwrap_or_else(|e| panic!("{cipher} : {e}")));
        // De quoi passer par toutes les longueurs de bourrage.
        for n in 1..40 {
            let line: String = ('a'..='z').cycle().take(n).collect();
            io.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            let mut back = String::new();
            io.read_line(&mut back).await.unwrap();
            assert_eq!(back.trim_end(), line.chars().rev().collect::<String>(), "{cipher}");
        }
        server.kill().await.unwrap();
    }
}

/// Données altérées ou quelconques : une erreur, jamais un plantage.
#[tokio::test]
async fn tls_sans_certificat_donnees_quelconques() {
    anon::hostile().await;
}

#[tokio::test]
async fn image_puis_clavier_et_souris() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let settings = Settings { plain: true, ..Default::default() };
    let p = Params { host: "127.0.0.1".into(), port: l.local_addr().unwrap().port(), user: String::new(), password: PASSWORD.into(), settings };
    let client = async {
        let mut s = Box::pin(session(p));
        let Some(Event::Open { input, .. }) = s.next().await else { panic!() };
        let Some(Event::Frame(Handle::Rgba { pixels, .. })) = s.next().await else { panic!() };
        assert_eq!(&pixels[..], [200, 40, 90, 255, 10, 20, 30, 255]);
        assert!(matches!(s.next().await, Some(Event::Clipboard(t)) if t == "ok"));
        for i in [Input::Pointer(0, 1, 0), Input::Pointer(0, 0, 0), Input::Pointer(1, 0, 0), Input::Key(true, 0xff0d), Input::Clipboard("é€".into()), Input::Next] {
            input.send(i).unwrap();
        }
        assert!(matches!(s.next().await, Some(Event::Closed(Problem::Other(m))) if m.contains("fermé")));
    };
    let (_, got) = tokio::join!(client, serve(&l, Server { minor: 3, types: &[VNC_AUTH], vencrypt: &[] }));
    let want = [&[5, 0, 0, 0, 0, 0][..], &[5, 1, 0, 0, 0, 0], &[4, 1, 0, 0, 0, 0, 0xff, 0x0d], &[6, 0, 0, 0, 0, 0, 0, 2, 0xe9, b'?'], &[3, 1, 0, 0, 0, 0, 0, 2, 0, 1]].concat();
    assert_eq!(got.unwrap(), want, "un seul déplacement, et tout dans l'ordre");
}

#[tokio::test]
async fn autre_chose_que_vnc() {
    let (mut a, b): (DuplexStream, DuplexStream) = tokio::io::duplex(64);
    a.write_all(b"SSH-2.0-dropbear").await.unwrap();
    let p = Params { host: String::new(), port: 0, user: String::new(), password: String::new(), settings: Settings::default() };
    assert!(matches!(handshake(Box::new(b), &p).await, Err(Problem::Other(m)) if m.contains("VNC")));
}
