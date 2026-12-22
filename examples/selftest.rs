//! Test de la couche fichiers contre un vrai serveur SSH (sans SFTP).
//! cargo run --example selftest -- <hôte> <port> <user> <clé>
use lucarne::remote;
use iced::futures::StreamExt;

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (host, port, user, key) = (a[1].clone(), a[2].parse().unwrap(), a[3].clone(), a[4].clone());
    let pass = a.get(5).cloned();
    let auth = if key == "-" { remote::Auth::Password(pass.clone().unwrap()) }
               else { remote::Auth::Key { path: key, passphrase: pass } };
    let r = remote::connect(remote::ConnectParams { host, port, user, auth, via: None }).await.expect("connexion");
    let (cwd, list) = r.list("").await.unwrap();
    println!("home = {cwd}, {} entrées", list.len());

    // dossier avec espace et apostrophe
    let dir = remote::join(&cwd, "test l'eau 1");
    let _ = r.remove(&dir).await;
    r.mkdir(&dir, &remote::Sudo::default()).await.unwrap();

    // fichier binaire 3 Mo
    let local = std::env::temp_dir().join("blob.bin");
    let data: Vec<u8> = (0..3_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    std::fs::write(&local, &data).unwrap();
    let mut s = Box::pin(remote::upload(r.clone(), local.clone(), dir.clone(), remote::Sudo::default()));
    let mut n = 0;
    while let Some(t) = s.next().await { n += 1; if let remote::Transfer::Finished(res) = t { println!("upload: {res:?} ({n} events)"); } }

    // dossier récursif
    let tree = std::env::temp_dir().join("arbo");
    std::fs::create_dir_all(tree.join("sous dossier")).unwrap();
    std::fs::write(tree.join("a.txt"), "A").unwrap();
    std::fs::write(tree.join("sous dossier/b.txt"), "BB").unwrap();
    let mut s = Box::pin(remote::upload(r.clone(), tree.clone(), dir.clone(), remote::Sudo::default()));
    while let Some(t) = s.next().await { if let remote::Transfer::Finished(res) = t { println!("upload dossier: {res:?}"); } }

    let (_, l) = r.list(&dir).await.unwrap();
    println!("contenu: {:?}", l);

    let back = std::env::temp_dir().join("back.bin");
    let mut s = Box::pin(remote::download(r.clone(), remote::join(&dir, "blob.bin"), data.len() as u64, back.clone(), remote::Sudo::default()));
    while let Some(t) = s.next().await { if let remote::Transfer::Finished(res) = t { println!("download: {res:?}"); } }
    println!("identique: {}", std::fs::read(&back).unwrap() == data);

    r.rename(&remote::join(&dir, "blob.bin"), &remote::join(&dir, "renommé.bin"), &remote::Sudo::default()).await.unwrap();
    println!("après rename: {:?}", r.list(&dir).await.unwrap().1.iter().map(|e| &e.name).collect::<Vec<_>>());
    println!("dossier inexistant: {:?}", r.list("/nexiste/pas").await.err());
    r.remove(&dir).await.unwrap();
    println!("supprimé: {}", !r.list(&cwd).await.unwrap().1.iter().any(|e| e.name == "test l'eau 1"));
    println!("/ : {:?}", r.list("/").await.unwrap().1.iter().take(5).map(|e| (&e.name, e.is_dir, e.is_link)).collect::<Vec<_>>());
    r.close().await;
}
