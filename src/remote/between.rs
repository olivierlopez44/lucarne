//! Copie d'une cible à l'autre : les données traversent le PC en mémoire, sans
//! toucher à son disque. L'arrivée suit le chemin d'un envoi ordinaire
//! (`.lucarne-part`, MD5, sudo).

use super::transfer::{Check, GONE, Meter, Out, Source, put, send_stream, sudo_exec, verified};
use super::*;

/// Fichiers à lire sur une autre cible.
#[derive(Debug, Clone)]
pub struct Origin {
    pub remote: Arc<Remote>,
    /// Nom de sa session, pour les messages.
    pub name: String,
    pub sudo: Sudo,
    /// Chemins complets.
    pub paths: Vec<String>,
}

/// Copie des fichiers d'une autre cible dans `dir`. Voir [`upload_many`] pour
/// les droits et sudo, qui concernent l'arrivée.
pub fn copy_between(to: Arc<Remote>, from: Origin, dir: String, sudo: Sudo) -> impl Stream<Item = Transfer> {
    put(to, Source::Target(from), dir, sudo)
}

pub fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl Origin {
    pub(super) async fn send(&self, to: &Remote, dir: &str, out: &Out) -> Result<String, String> {
        if self.remote.is_closed() {
            return Err(format!("{} n'est plus connecté : relance l'envoi depuis son onglet", self.name));
        }
        let sizes = self.sizes().await?;
        let _ = out.clone().send(Transfer::Sizes(sizes.clone())).await;
        let total = sizes.iter().sum();
        let meter = Meter::new(total, out.clone());
        let mut unverified = 0;
        {
            let meter = &meter;
            let mut jobs = stream::iter(self.paths.iter().cloned().zip(sizes).map(|(path, size)| async move {
                let dest = join(dir, base_name(&path));
                self.copy_file(to, &path, size, &dest, meter).await.map(|done| (path, done))
            }))
            .buffer_unordered(PARALLEL);
            while let Some(r) = jobs.next().await {
                let (path, (md5, check)) = r?;
                let _ = out.clone().send(Transfer::Hashed(path.into(), md5)).await;
                if let Check::Unverified = check {
                    unverified += 1;
                }
            }
        }
        meter.flush().await;
        let what = match self.paths.as_slice() {
            [one] => format!("{} copié", base_name(one)),
            many => format!("{} fichiers copiés", many.len()),
        };
        Ok(verified(format!("{what} depuis {} ({})", self.name, human_size(total)), self.paths.len(), unverified))
    }

    /// Tailles actuelles : une compilation a pu refaire les fichiers depuis
    /// l'affichage de la liste.
    async fn sizes(&self) -> Result<Vec<u64>, String> {
        let one = |p: &String| {
            let p = quote(p);
            // `wc -c < f` donnerait l'erreur du shell, que BusyBox écrit à sa façon.
            format!("stat -L -c %s -- {p} 2>/dev/null || wc -c -- {p} || exit 1")
        };
        let mut sizes = vec![];
        for script in batches(self.paths.iter().map(one), "\n") {
            let out = if self.sudo.enabled {
                self.remote.sudo(&script, self.sudo.password.as_deref()).await.map_err(|e| match e {
                    OpError::Msg(m) => format!("{} : {m}", self.name),
                    _ => format!("sudo refuse le mot de passe sur {}", self.name),
                })?
            } else {
                self.remote.run(&format!("sh -c {}", quote(&script))).await?
            };
            if out.code != Some(0) {
                return Err(self.refusal(if let [one] = self.paths.as_slice() { base_name(one) } else { "un des fichiers" }, &out));
            }
            sizes.extend(String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.split_whitespace().next()?.parse::<u64>().ok()));
        }
        if sizes.len() != self.paths.len() {
            return Err(format!("taille des fichiers illisible sur {}", self.name));
        }
        Ok(sizes)
    }

    /// Raison d'un échec de lecture. « Permission denied » n'y reste pas : il
    /// passerait pour un refus d'écriture à l'arrivée, et sudo y serait proposé.
    fn refusal(&self, what: &str, out: &Output) -> String {
        if is_denied(&out.stderr) {
            return format!("{what} : lecture refusée sur {}. Récupère-le d'abord sur le PC : Lucarne y propose sudo", self.name);
        }
        if out.stderr.contains(GONE) {
            return format!("{what} : n'existe plus sur {}", self.name);
        }
        format!("{what} : {} (sur {})", out.why(), self.name)
    }

    // shortcut: tant que l'arrivée est plus lente que la source, russh retient toute la connexion source, dont
    // le terminal répond avec retard ; lire par blocs demandés un à un si cela gêne.
    async fn copy_file(&self, to: &Remote, path: &str, size: u64, dest: &str, meter: &Meter) -> Result<(String, Check), String> {
        // Toujours dans le même ordre : deux copies croisées s'attendraient sans fin.
        let from = &*self.remote;
        let (a, b) = if std::ptr::from_ref(from) < std::ptr::from_ref(to) { (from, to) } else { (to, from) };
        let _slots = (a.streams.acquire().await, b.streams.acquire().await);
        let (mut tx, rx) = tokio::io::duplex(CHUNK);
        let read = async move {
            let mut ch = sudo_exec(from, &format!("cat -- {}", quote(path)), &self.sudo).await?;
            let mut end = Output { stdout: vec![], stderr: String::new(), code: None };
            while let Some(msg) = ch.next().await? {
                match msg {
                    ChannelMsg::Data { data } => {
                        // Le fichier a grossi : l'arrivée s'est arrêtée à la taille relevée.
                        if tx.write_all(&data).await.is_err() {
                            return Ok(());
                        }
                    }
                    ChannelMsg::ExtendedData { data, .. } => end.stderr.push_str(&String::from_utf8_lossy(&data)),
                    ChannelMsg::ExitStatus { exit_status } => end.code = Some(exit_status),
                    _ => {}
                }
            }
            drop(tx); // fin du fichier, pour l'arrivée
            if end.code == Some(0) { Ok(()) } else { Err(self.refusal(base_name(path), &end)) }
        };
        // La première erreur arrête l'autre côté ; l'ancien fichier reste alors en place.
        let ((), sent) = tokio::try_join!(read, send_stream(to, rx, size, dest, meter))?;
        Ok(sent)
    }
}
