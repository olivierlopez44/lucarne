//! TLS 1.2 sans certificat (`TLSVnc`…), que `rustls` refuse par principe :
//! échange de clés Diffie-Hellman anonyme (RFC 5246 et 4492). Il protège de
//! l'écoute, pas de quelqu'un qui se placerait entre les deux : l'appelant
//! demande donc l'accord de l'utilisateur. Le chiffrement vient de `ring` et `aes`.

use super::Io;
use aes::cipher::{Block, BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use num_bigint::BigUint;
use ring::rand::{SecureRandom, SystemRandom};
use ring::{aead, agreement, digest, hmac};
use std::io::{Error, ErrorKind, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};

const VERSION: [u8; 2] = [3, 3];
const CHANGE_CIPHER: u8 = 20;
const ALERT: u8 = 21;
const HANDSHAKE: u8 = 22;
const DATA: u8 = 23;
const MAX_PLAIN: usize = 1 << 14;

struct Suite {
    id: u16,
    /// Courbe elliptique, sinon Diffie-Hellman classique.
    curve: bool,
    key: usize,
    /// AES-GCM, sinon AES-CBC et HMAC-SHA1.
    gcm: bool,
}

/// Par préférence. GnuTLS (TigerVNC) les a tous ; OpenSSL, selon sa configuration.
const SUITES: [Suite; 6] = [
    Suite { id: 0x00a7, curve: false, key: 32, gcm: true },
    Suite { id: 0x00a6, curve: false, key: 16, gcm: true },
    Suite { id: 0xc019, curve: true, key: 32, gcm: false },
    Suite { id: 0xc018, curve: true, key: 16, gcm: false },
    Suite { id: 0x003a, curve: false, key: 32, gcm: false },
    Suite { id: 0x0034, curve: false, key: 16, gcm: false },
];

fn bad(m: impl Into<String>) -> Error {
    Error::other(m.into())
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    SystemRandom::new().fill(&mut b).map_err(|_| bad("pas d'aléa disponible"))?;
    Ok(b)
}

/// Retire `n` octets du début.
fn take<'a>(b: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (head, tail) = b.split_at_checked(n).ok_or_else(|| bad("message TLS trop court"))?;
    *b = tail;
    Ok(head)
}

/// Champ précédé de sa longueur, sur `size` octets.
fn field<'a>(b: &mut &'a [u8], size: usize) -> Result<&'a [u8]> {
    let n = take(b, size)?.iter().fold(0, |n, x| n << 8 | *x as usize);
    take(b, n)
}

fn prefixed(size: usize, data: &[u8]) -> Vec<u8> {
    [&(data.len() as u32).to_be_bytes()[4 - size..], data].concat()
}

/// Fonction pseudo-aléatoire de TLS 1.2 (RFC 5246, 5).
fn prf(alg: hmac::Algorithm, secret: &[u8], label: &str, seed: &[u8], len: usize) -> Vec<u8> {
    let key = hmac::Key::new(alg, secret);
    let seed = [label.as_bytes(), seed].concat();
    let mut a = hmac::sign(&key, &seed);
    let mut out = vec![];
    while out.len() < len {
        out.extend(hmac::sign(&key, &[a.as_ref(), &seed].concat()).as_ref());
        a = hmac::sign(&key, a.as_ref());
    }
    out.truncate(len);
    out
}

// ---------------------------------------------------------------- enregistrements

enum Cipher {
    Gcm { key: aead::LessSafeKey, iv: [u8; 4] },
    Cbc { key: Vec<u8>, mac: hmac::Key },
}

/// Un sens de la connexion.
struct Lane {
    cipher: Cipher,
    seq: u64,
}

impl Lane {
    fn new(s: &Suite, mac: &[u8], key: &[u8], iv: &[u8]) -> Self {
        let cipher = if s.gcm {
            let alg = if s.key == 32 { &aead::AES_256_GCM } else { &aead::AES_128_GCM };
            let key = aead::UnboundKey::new(alg, key).expect("taille fixée par la suite");
            Cipher::Gcm { key: aead::LessSafeKey::new(key), iv: iv.try_into().expect("4 octets") }
        } else {
            Cipher::Cbc { key: key.into(), mac: hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, mac) }
        };
        Self { cipher, seq: 0 }
    }

    /// Ce qui est authentifié en plus des données : numéro, type, version, taille.
    fn header(&mut self, kind: u8, len: usize) -> [u8; 13] {
        let mut h = [0; 13];
        h[..8].copy_from_slice(&self.seq.to_be_bytes());
        h[8] = kind;
        h[9..11].copy_from_slice(&VERSION);
        h[11..].copy_from_slice(&(len as u16).to_be_bytes());
        self.seq += 1;
        h
    }

    fn seal(&mut self, kind: u8, data: &[u8]) -> Result<Vec<u8>> {
        let h = self.header(kind, data.len());
        match &self.cipher {
            Cipher::Gcm { key, iv } => {
                let mut b = data.to_vec();
                key.seal_in_place_append_tag(nonce(iv, &h[..8]), aead::Aad::from(h), &mut b).map_err(|_| bad("chiffrement impossible"))?;
                Ok([&h[..8], &b].concat())
            }
            Cipher::Cbc { key, mac } => {
                let iv = random::<16>()?;
                let tag = hmac::sign(mac, &[&h, data].concat());
                let mut b = [data, tag.as_ref()].concat();
                let pad = 15 - b.len() % 16;
                b.resize(b.len() + pad + 1, pad as u8);
                let (blocks, _) = Block::<aes::Aes128>::slice_as_chunks_mut(&mut b);
                if key.len() == 32 {
                    cbc::Encryptor::<aes::Aes256>::new_from_slices(key, &iv).expect("tailles fixes").encrypt_blocks(blocks);
                } else {
                    cbc::Encryptor::<aes::Aes128>::new_from_slices(key, &iv).expect("tailles fixes").encrypt_blocks(blocks);
                }
                Ok([&iv[..], &b].concat())
            }
        }
    }

    fn open(&mut self, kind: u8, mut data: Vec<u8>) -> Result<Vec<u8>> {
        let corrupt = || bad("données chiffrées altérées");
        match &self.cipher {
            Cipher::Gcm { .. } => {
                let len = data.len().checked_sub(8 + 16).ok_or_else(corrupt)?;
                let h = self.header(kind, len);
                let Cipher::Gcm { key, iv } = &self.cipher else { unreachable!() };
                let nonce = nonce(iv, &data[..8]);
                key.open_within(nonce, aead::Aad::from(h), &mut data, 8..).map_err(|_| corrupt())?;
                // Le texte clair est ramené au début ; la suite est du chiffré.
                data.truncate(len);
            }
            Cipher::Cbc { key, .. } => {
                // Vecteur, puis au moins le code (20) et un octet de bourrage.
                if data.len() < 48 || !data.len().is_multiple_of(16) {
                    return Err(corrupt());
                }
                let (iv, body) = data.split_at_mut(16);
                let (blocks, _) = Block::<aes::Aes128>::slice_as_chunks_mut(body);
                if key.len() == 32 {
                    cbc::Decryptor::<aes::Aes256>::new_from_slices(key, iv).expect("tailles fixes").decrypt_blocks(blocks);
                } else {
                    cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv).expect("tailles fixes").decrypt_blocks(blocks);
                }
                data.drain(..16);
                let pad = data[data.len() - 1] as usize + 1;
                let good = pad + 20 <= data.len() && data[data.len() - pad..].iter().all(|b| *b as usize + 1 == pad);
                // Bourrage faux : le code est vérifié quand même, pour échouer pareil.
                data.truncate(data.len() - if good { pad } else { 1 });
                let tag = data.split_off(data.len() - 20);
                let h = self.header(kind, data.len());
                let Cipher::Cbc { mac, .. } = &self.cipher else { unreachable!() };
                hmac::verify(mac, &[&h, &data[..]].concat(), &tag).map_err(|_| corrupt())?;
                if !good {
                    return Err(corrupt());
                }
            }
        }
        Ok(data)
    }
}

fn nonce(iv: &[u8; 4], explicit: &[u8]) -> aead::Nonce {
    let mut n = [0; 12];
    n[..4].copy_from_slice(iv);
    n[4..].copy_from_slice(explicit);
    aead::Nonce::assume_unique_for_key(n)
}

fn frame(kind: u8, data: &[u8]) -> Vec<u8> {
    [&[kind], &VERSION[..], &prefixed(2, data)].concat()
}

/// Enregistrement suivant, déchiffré. Les alertes sont traitées ici.
async fn record<R: AsyncRead + Unpin + ?Sized>(io: &mut R, lane: Option<&mut Lane>) -> Result<(u8, Vec<u8>)> {
    let mut h = [0; 5];
    io.read_exact(&mut h).await?;
    let len = u16::from_be_bytes([h[3], h[4]]) as usize;
    if !(CHANGE_CIPHER..=DATA).contains(&h[0]) || h[1] != 3 || len > MAX_PLAIN + 2048 {
        return Err(bad("réponse qui n'est pas du TLS"));
    }
    let mut data = vec![0; len];
    io.read_exact(&mut data).await?;
    if let Some(l) = lane {
        data = l.open(h[0], data)?;
    }
    match (h[0], &data[..]) {
        (ALERT, [_, 0]) => Err(ErrorKind::UnexpectedEof.into()),
        (ALERT, [_, 40]) => Err(bad("aucun chiffrement sans certificat en commun avec le serveur")),
        (ALERT, [_, 70]) => Err(bad("le serveur n'accepte pas TLS 1.2")),
        (ALERT, d) => Err(bad(format!("alerte du serveur {d:?}"))),
        _ => Ok((h[0], data)),
    }
}

// ---------------------------------------------------------------- négociation

struct Handshake {
    io: Box<dyn Io>,
    /// Messages reçus, pas encore lus (plusieurs peuvent partager un enregistrement).
    pending: Vec<u8>,
    /// Tous les messages échangés : leur empreinte clôt la négociation.
    log: Vec<u8>,
}

impl Handshake {
    fn message(&mut self, kind: u8, body: &[u8]) -> Vec<u8> {
        let m = [&[kind], &prefixed(3, body)[..]].concat();
        self.log.extend(&m);
        m
    }

    /// Message attendu ; tout autre est une erreur.
    async fn expect(&mut self, kind: u8, mut lane: Option<&mut Lane>) -> Result<Vec<u8>> {
        loop {
            if let [k, a, b, c, ..] = self.pending[..] {
                let end = 4 + u32::from_be_bytes([0, a, b, c]) as usize;
                if k != kind || end > 1 << 16 {
                    return Err(bad(format!("message {k} reçu au lieu de {kind}")));
                }
                if self.pending.len() >= end {
                    let m: Vec<u8> = self.pending.drain(..end).collect();
                    self.log.extend(&m);
                    return Ok(m[4..].to_vec());
                }
            }
            match record(&mut *self.io, lane.as_deref_mut()).await? {
                (HANDSHAKE, d) if !d.is_empty() => self.pending.extend(d),
                (k, _) => return Err(bad(format!("enregistrement {k} inattendu"))),
            }
        }
    }
}

fn client_hello(random: &[u8; 32]) -> Vec<u8> {
    let list = |l: &[u16]| l.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<_>>();
    // Le dernier (0x00ff) n'est pas un chiffrement : il interdit une renégociation piégée.
    let suites: Vec<u16> = SUITES.iter().map(|s| s.id).chain([0x00ff]).collect();
    let extension = |id: u16, body: Vec<u8>| [&id.to_be_bytes()[..], &prefixed(2, &body)].concat();
    let extensions = [
        // Groupes : x25519, P-256, P-384, ffdhe2048, ffdhe3072.
        extension(10, prefixed(2, &list(&[29, 23, 24, 256, 257]))),
        extension(11, vec![1, 0]),
        // Signatures : rien n'est signé ici, mais des serveurs exigent la liste.
        extension(13, prefixed(2, &list(&[0x0401, 0x0403]))),
    ]
    .concat();
    [&VERSION[..], random, &[0], &prefixed(2, &list(&suites)), &[1, 0], &prefixed(2, &extensions)].concat()
}

/// Notre moitié de l'échange de clés, et le secret commun.
fn exchange(suite: &Suite, mut b: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let b = &mut b;
    if suite.curve {
        if take(b, 1)? != [3] {
            return Err(bad("courbe non gérée"));
        }
        let alg = match take(b, 2)? {
            [0, 29] => &agreement::X25519,
            [0, 23] => &agreement::ECDH_P256,
            [0, 24] => &agreement::ECDH_P384,
            _ => return Err(bad("courbe non gérée")),
        };
        let theirs = agreement::UnparsedPublicKey::new(alg, field(b, 1)?);
        let failed = |_| bad("échange de clés refusé");
        let ours = agreement::EphemeralPrivateKey::generate(alg, &SystemRandom::new()).map_err(failed)?;
        let public = prefixed(1, ours.compute_public_key().map_err(failed)?.as_ref());
        return Ok((public, agreement::agree_ephemeral(ours, &theirs, |s| s.to_vec()).map_err(failed)?));
    }
    let mut number = || field(b, 2).map(BigUint::from_bytes_be);
    let (p, g, theirs) = (number()?, number()?, number()?);
    let one = BigUint::from(1u8);
    // 1024 bits : le minimum des vieux serveurs. Au-delà de 8192, calcul sans fin.
    if !(1024..=8192).contains(&p.bits()) || !p.bit(0) {
        return Err(bad(format!("échange de clés de {} bits refusé", p.bits())));
    }
    if [&g, &theirs].iter().any(|n| **n <= one || **n >= &p - &one) {
        return Err(bad("échange de clés invalide"));
    }
    let ours = BigUint::from_bytes_be(&random::<48>()?);
    let public = prefixed(2, &g.modpow(&ours, &p).to_bytes_be());
    Ok((public, theirs.modpow(&ours, &p).to_bytes_be()))
}

pub(super) async fn connect(io: Box<dyn Io>) -> Result<DuplexStream> {
    let mut hs = Handshake { io, pending: vec![], log: vec![] };
    let client = random::<32>()?;
    let hello = hs.message(1, &client_hello(&client));
    hs.io.write_all(&frame(HANDSHAKE, &hello)).await?;

    let answer = hs.expect(2, None).await?;
    let b = &mut &answer[..];
    if take(b, 2)? != VERSION {
        return Err(bad("le serveur n'accepte pas TLS 1.2"));
    }
    let server = take(b, 32)?;
    field(b, 1)?;
    let id = take(b, 2)?;
    let suite = SUITES.iter().find(|s| s.id.to_be_bytes() == id).ok_or_else(|| bad("chiffrement jamais proposé"))?;
    let theirs = hs.expect(12, None).await?;
    hs.expect(14, None).await?;
    let (public, secret) = exchange(suite, &theirs)?;

    let (mac, hash) = if suite.id == 0x00a7 { (hmac::HMAC_SHA384, &digest::SHA384) } else { (hmac::HMAC_SHA256, &digest::SHA256) };
    let master = prf(mac, &secret, "master secret", &[&client, server].concat(), 48);
    let (m, k, v) = if suite.gcm { (0, suite.key, 4) } else { (20, suite.key, 0) };
    let keys = prf(mac, &master, "key expansion", &[server, &client].concat(), 2 * (m + k + v));
    let mut rest = &keys[..];
    let [m1, m2, k1, k2, v1, v2] = [m, m, k, k, v, v].map(|n| take(&mut rest, n).expect("longueur demandée"));
    let (mut up, mut down) = (Lane::new(suite, m1, k1, v1), Lane::new(suite, m2, k2, v2));
    let finished = |who: &str, log: &[u8]| prf(mac, &master, who, digest::digest(hash, log).as_ref(), 12);

    let key = hs.message(16, &public);
    let proof = finished("client finished", &hs.log);
    let proof = hs.message(20, &proof);
    let out = [frame(HANDSHAKE, &key), frame(CHANGE_CIPHER, &[1]), frame(HANDSHAKE, &up.seal(HANDSHAKE, &proof)?)].concat();
    hs.io.write_all(&out).await?;

    let want = finished("server finished", &hs.log);
    if !hs.pending.is_empty() || record(&mut *hs.io, None).await? != (CHANGE_CIPHER, vec![1]) {
        return Err(bad("négociation interrompue"));
    }
    if hs.expect(20, Some(&mut down)).await? != want || !hs.pending.is_empty() {
        return Err(bad("négociation altérée en route"));
    }

    // Le reste de l'appli lit et écrit en clair dans `app` ; lâcher `app` ferme tout.
    let (app, inner) = tokio::io::duplex(4 * MAX_PLAIN);
    let (net_in, mut net_out) = tokio::io::split(hs.io);
    let (mut app_in, mut app_out) = tokio::io::split(inner);
    tokio::spawn(async move {
        let receive = async {
            let mut net_in = BufReader::with_capacity(4 * MAX_PLAIN, net_in);
            loop {
                match record(&mut net_in, Some(&mut down)).await? {
                    (DATA, d) => app_out.write_all(&d).await?,
                    // Demande de renégociation : on a le droit de l'ignorer.
                    (HANDSHAKE, _) => {}
                    (k, _) => return Err(bad(format!("enregistrement {k} inattendu"))),
                }
            }
        };
        let send = async {
            let mut buf = vec![0; MAX_PLAIN];
            loop {
                let n = app_in.read(&mut buf).await?;
                let (kind, data) = if n == 0 { (ALERT, &[1, 0][..]) } else { (DATA, &buf[..n]) };
                net_out.write_all(&frame(kind, &up.seal(kind, data)?)).await?;
                net_out.flush().await?;
                if n == 0 {
                    return Ok(());
                }
            }
        };
        // La fin de l'un arrête l'autre. L'appelant voit une connexion fermée.
        let _: Result<()> = tokio::select! { r = receive => r, r = send => r };
    });
    Ok(app)
}

#[cfg(test)]
pub(super) async fn hostile() {
    let mut seed = 7u32;
    let mut rnd = |n: usize| -> Vec<u8> {
        (0..n).map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 16) as u8 }).collect()
    };
    for s in &SUITES {
        let lane = || Lane::new(s, &[1; 20], &vec![2; s.key], &[3; 4]);
        for n in 0..70 {
            let data = rnd(n);
            let sealed = lane().seal(DATA, &data).unwrap();
            assert_eq!(lane().open(DATA, sealed.clone()).unwrap(), data);
            assert!(lane().open(ALERT, sealed.clone()).is_err(), "autre type");
            let mut later = lane();
            later.seq = 1;
            assert!(later.open(DATA, sealed.clone()).is_err(), "rejoué");
            for i in 0..sealed.len() {
                let mut x = sealed.clone();
                x[i] ^= 1;
                assert!(lane().open(DATA, x).is_err(), "octet {i} modifié");
            }
            assert!(lane().open(DATA, rnd(n * 3)).is_err());
        }
        for _ in 0..200 {
            let _ = exchange(s, &rnd(60));
        }
    }
    // Clé publique du serveur qui rendrait le secret prévisible (p impair de 1024 bits).
    let dh = |y: &[u8]| exchange(&SUITES[0], &[prefixed(2, &[0xff; 128]), prefixed(2, &[2]), prefixed(2, y)].concat()).is_ok();
    assert!(dh(&[5]) && !dh(&[0]) && !dh(&[1]) && !dh(&[&[0xff; 127][..], &[0xfe]].concat()));
    for i in 0..500 {
        let answer = [frame(HANDSHAKE, &[&[2, 0, 0, 60][..], &rnd(i % 90)].concat()), rnd(100)].concat();
        let (client, mut server) = tokio::io::duplex(1 << 16);
        server.write_all(&answer).await.unwrap();
        server.shutdown().await.unwrap();
        assert!(connect(Box::new(client)).await.is_err());
    }
}
