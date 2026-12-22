//! Assistant « ne plus taper de mot de passe » : création et installation d'une clé.

use super::*;

/// Crée une paire de clés ed25519 au format OpenSSH (`path` et `path.pub`).
/// Si la clé existe déjà, elle est simplement relue.
pub fn ensure_key(path: &std::path::Path, comment: &str) -> Result<PublicKey, String> {
    if path.exists() {
        let k = load_secret_key(path, None).map_err(|e| format!("clé existante {} : {e}", path.display()))?;
        return Ok(k.public_key().clone());
    }
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| e.to_string())?;
    let kp = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&seed);
    let mut key = russh::keys::PrivateKey::from(kp);
    key.set_comment(comment);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let pem = key.to_openssh(russh::keys::ssh_key::LineEnding::LF).map_err(|e| e.to_string())?;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    // Droits posés dès la création : la clé n'est jamais lisible par d'autres.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path).and_then(|mut f| std::io::Write::write_all(&mut f, pem.as_bytes())).map_err(|e| e.to_string())?;
    let public = key.public_key().clone();
    let line = public.to_openssh().map_err(|e| e.to_string())?;
    std::fs::write(path.with_extension("pub"), format!("{line}\n")).map_err(|e| e.to_string())?;
    Ok(public)
}

/// Script qui ajoute une clé publique à ~/.ssh/authorized_keys (sans doublon,
/// avec les droits que sshd et dropbear exigent).
pub fn install_key_script(public_line: &str) -> String {
    let k = quote(public_line.trim());
    format!(
        "umask 077; mkdir -p ~/.ssh && touch ~/.ssh/authorized_keys && \
         {{ grep -qxF {k} ~/.ssh/authorized_keys || echo {k} >> ~/.ssh/authorized_keys; }} && \
         chmod 700 ~/.ssh && chmod 600 ~/.ssh/authorized_keys"
    )
}

/// Assistant « plus de mot de passe » : crée (ou réutilise) la clé `key_path`,
/// se connecte une fois à `target` (avec son mot de passe), installe la clé, puis vérifie
/// qu'une connexion par clé fonctionne.
pub async fn install_key(target: ConnectParams, key_path: &std::path::Path) -> Result<(), String> {
    let public = ensure_key(key_path, &format!("lucarne@{}", target.user))?;
    let line = public.to_openssh().map_err(|e| e.to_string())?;
    let r = connect(target.clone()).await.map_err(|e| match e {
        ConnectError::UnknownHost { .. } | ConnectError::KeyChanged { .. } => {
            "Connecte-toi d'abord une fois à cette cible pour valider sa clé d'hôte, puis relance l'assistant.".to_string()
        }
        e => e.message(),
    })?;
    let out = r.run(&install_key_script(&line)).await?;
    r.close().await;
    if out.code != Some(0) {
        return Err(format!("installation de la clé : {}", out.stderr.trim()));
    }
    let k = Auth::Key { path: key_path.display().to_string(), passphrase: None };
    let check = connect(ConnectParams { auth: k, ..target })
        .await
        .map_err(|e| format!("clé installée mais refusée par la cible : {}", e.message()))?;
    check.close().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use super::super::testutil::{shells, which};
    use super::super::testutil::temp_dir;

    #[test]
    fn generation_de_cle() {
        let d = temp_dir("keygen");
        let p = d.join("lucarne_ed25519");
        let a = ensure_key(&p, "lucarne@test").unwrap();
        assert!(std::fs::read_to_string(&p).unwrap().contains("BEGIN OPENSSH PRIVATE KEY"));
        assert!(std::fs::read_to_string(p.with_extension("pub")).unwrap().starts_with("ssh-ed25519 "));
        let b = ensure_key(&p, "x").unwrap();
        assert_eq!(a, b, "clé existante réutilisée, pas écrasée");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[cfg(unix)]
    #[test]
    fn installation_de_cle_sans_doublon() {
        for (name, sh) in shells() {
            let home = temp_dir(&format!("akeys-{name}"));
            let mut path = sh.path.clone().map(|p| p.display().to_string()).unwrap_or_else(|| std::env::var("PATH").unwrap());
            if !path.contains("grep") && which("grep").is_ok() {
                path = format!("{path}:{}", std::env::var("PATH").unwrap());
            }
            let line = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl lucarne@x";
            for _ in 0..2 {
                let mut c = sh.cmd();
                c.env("HOME", &home).env("PATH", &path);
                let o = c.arg("-c").arg(install_key_script(line)).output().unwrap();
                assert!(o.status.success(), "[{name}] {}", String::from_utf8_lossy(&o.stderr));
            }
            let ak = home.join(".ssh/authorized_keys");
            assert_eq!(std::fs::read_to_string(&ak).unwrap().lines().filter(|l| *l == line).count(), 1, "[{name}] une seule fois");
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&ak).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(home.join(".ssh")).unwrap().permissions().mode() & 0o777, 0o700);
        }
    }
}
